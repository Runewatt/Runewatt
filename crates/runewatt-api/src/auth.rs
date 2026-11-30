//! Users, long-lived access tokens and failed-login throttling.
//!
//! Tokens are 256-bit random values (`runewatt_` + 43 base64url chars) shown exactly once; only
//! their SHA-256 digest is persisted (`<config>/.storage/auth`, mode 0600). Lookup is by digest,
//! so no plaintext secret ever touches disk or is compared byte-by-byte. Each token carries
//! scopes ([`crate::scope`]), a kind, an optional expiry and a last-used time. Tokens from before
//! scopes existed (`hth_…`) keep working with the `admin` scope.

use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use runewatt_core::storage::{StorageError, Store, write_atomic};
use runewatt_core::time;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

use crate::scope::{Scope, ScopeSet, ShareGrant};

/// Sign-ins in progress one address may have at once (an IPv6 address counts by its /64).
pub(crate) const PENDING_PER_ADDRESS: usize = 16;

/// Who a sign-in in progress counts against: the address, or for IPv6 its /64 (one household,
/// or one attacker's whole range).
pub fn address_of(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) if v6.to_ipv4_mapped().is_none() => {
            let s = v6.segments();
            IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
        IpAddr::V6(v6) => IpAddr::V4(v6.to_ipv4_mapped().expect("mapped")),
        v4 => v4,
    }
}

/// Make room in a table of sign-ins in progress for one more from `from`: forget expired ones,
/// then `from`'s oldest if it has [`PENDING_PER_ADDRESS`] already, then, while the table is full,
/// the oldest of whichever address has the most. Starting sign-ins needs no token, so a loop of
/// them from one place pushed out everyone's (v0.4 review); now it pushes out its own.
pub(crate) fn make_room_from<T>(
    m: &mut HashMap<String, T>,
    from: IpAddr,
    max: usize,
    life: Duration,
    started: impl Fn(&T) -> Instant,
    address: impl Fn(&T) -> IpAddr,
) {
    m.retain(|_, v| started(v).elapsed() < life);
    let oldest_of = |m: &HashMap<String, T>, who: IpAddr| {
        m.iter().filter(|(_, v)| address(v) == who).min_by_key(|(_, v)| started(v)).map(|(k, _)| k.clone())
    };
    if m.values().filter(|v| address(v) == from).count() >= PENDING_PER_ADDRESS
        && let Some(k) = oldest_of(m, from)
    {
        m.remove(&k);
    }
    while m.len() >= max {
        let mut counts: HashMap<IpAddr, usize> = HashMap::new();
        for v in m.values() {
            *counts.entry(address(v)).or_default() += 1;
        }
        let Some(busiest) = counts.into_iter().max_by_key(|&(_, n)| n).map(|(a, _)| a) else { break };
        let Some(k) = oldest_of(m, busiest) else { break };
        m.remove(&k);
    }
}

mod accounts;
mod passkeys;
mod push_devices;
pub use accounts::*;
pub use passkeys::{MAX_PASSKEYS, PasskeyError, rp_id_for};
pub use push_devices::{MAX_PUSH_DEVICES, PushOutcome, PushTargets};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub name: String,
    pub is_owner: bool,
    pub is_admin: bool,
    #[serde(default)]
    pub system_generated: bool,
    #[serde(default = "yes")]
    pub is_active: bool,
}

fn yes() -> bool {
    true
}

impl User {
    /// WS `auth/current_user` payload.
    pub fn as_current_user_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "is_owner": self.is_owner,
            "is_admin": self.is_admin,
            "credentials": [],
            "mfa_modules": [],
        })
    }
}

/// What a token is for (contract §1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenKind {
    /// Made by a person in the UI or CLI.
    #[default]
    User,
    /// For an AI agent using `/api/mcp`.
    Mcp,
    /// Short-lived, minted for a sandboxed dashboard card.
    Card,
    /// A share link for one dashboard (docs/sharing.md).
    Share,
    /// Someone signed in with their username and password (docs/accounts.md): the refresh
    /// token an app keeps, which it trades for short-lived access tokens. Never made by
    /// `mint`, never accepted as a bearer token itself.
    Session,
}

impl TokenKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "user" => Some(Self::User),
            "mcp" => Some(Self::Mcp),
            "card" => Some(Self::Card),
            "share" => Some(Self::Share),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Mcp => "mcp",
            Self::Card => "card",
            Self::Share => "share",
            Self::Session => "session",
        }
    }
}

fn legacy_scopes() -> Vec<String> {
    // Tokens created before scopes existed (`hth_…`) keep full access.
    vec!["admin".into()]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenRecord {
    pub id: String,
    /// The user the token acts as (`created_by` in the API).
    pub user_id: String,
    /// Client name shown in the UI ("Living room tablet").
    pub name: String,
    /// Hex SHA-256 of the token.
    pub token_hash: String,
    #[serde(with = "time::serde_iso")]
    pub created_at: DateTime<Utc>,
    #[serde(default = "legacy_scopes")]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub kind: TokenKind,
    /// Last 4 characters of the secret (empty for legacy tokens).
    #[serde(default)]
    pub hint: String,
    #[serde(default, with = "time::serde_iso_opt", skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default, with = "time::serde_iso_opt", skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<DateTime<Utc>>,
    /// The token that minted this one, if any. Revoking a token revokes everything it minted,
    /// transitively (v0.3 review L2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Share links only: `<salt hex>$<sha256 hex of salt + PIN>`. Locks, alarms, garage doors
    /// and other sensitive controls on the dashboard work only with this PIN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_hash: Option<String>,
    /// Sessions only: the app that signed in (an OAuth `client_id`, a URL). Refreshing needs
    /// the same one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Sessions only: the key (hex) its short-lived access tokens are signed with, so they
    /// work across restarts without being stored. Like Home Assistant's `jwt_key`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_key: Option<String>,
}

impl TokenRecord {
    /// The API shape (never contains the secret or its hash).
    pub fn public_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "hint": self.hint,
            "scopes": self.scopes,
            "created_at": time::isoformat(&self.created_at),
            "created_by": self.user_id,
            "expires_at": self.expires_at.as_ref().map(time::isoformat),
            "last_used_at": self.last_used_at.as_ref().map(time::isoformat),
            "kind": self.kind,
            "parent_id": self.parent_id,
            "pin": self.pin_hash.is_some(),
            "client_id": self.client_id,
        })
    }

    pub fn expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|e| e <= now)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct AuthData {
    users: Vec<User>,
    tokens: Vec<TokenRecord>,
    /// Usernames and passwords (Home Assistant's `homeassistant` auth provider).
    #[serde(default)]
    credentials: Vec<Credential>,
    /// Passkeys (WebAuthn public keys) for signing in without a password.
    #[serde(default)]
    passkeys: Vec<passkeys::Passkey>,
    /// Devices that get notifications (Web Push subscriptions).
    #[serde(default)]
    push_devices: Vec<push_devices::PushDevice>,
    /// The key that signs notifications (VAPID, P-256 PKCS#8, base64), made when first needed.
    #[serde(default)]
    vapid_key: Option<String>,
}

/// A username and password for signing in as a user. At most one per user.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Credential {
    user_id: String,
    /// Trimmed and lowercased, unique.
    username: String,
    /// Argon2id, in PHC string form.
    password_hash: String,
}

/// The authenticated principal behind a request or WebSocket connection.
#[derive(Debug, Clone)]
pub struct Principal {
    pub user: User,
    pub token_id: String,
    pub token_name: String,
    pub kind: TokenKind,
    pub scopes: Arc<ScopeSet>,
    pub expires_at: Option<DateTime<Utc>>,
    /// How this request reached the server, for the activity log. Set by the enforcement
    /// layer (MCP calls) and the WebSocket handshake; REST otherwise.
    pub via: crate::activity::Via,
}

impl Principal {
    /// Full admin: an admin user *and* a token holding the `admin` scope.
    pub fn is_admin(&self) -> bool {
        self.user.is_admin && self.scopes.is_admin()
    }

    /// The person themselves: signed in with their password or a passkey, or holding a full
    /// admin token. Adding a phone or a browser that later acts for the account needs this, so
    /// a narrow token (a wall display's, an agent's) can't add one that does more than it may.
    pub fn is_the_person(&self) -> bool {
        self.kind == TokenKind::Session || self.is_admin()
    }
}

/// Requested lifetime of a new token.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Expiry {
    /// 90 days.
    Default,
    /// A positive number of days (fractions allowed, e.g. short-lived card tokens).
    Days(f64),
    /// No expiry (admins only).
    Never,
}

pub const DEFAULT_TOKEN_DAYS: f64 = 90.0;
pub const MAX_TOKEN_DAYS: f64 = 365.0;
/// The most dashboards one share link can open.
pub const MAX_SHARED_DASHBOARDS: usize = 16;
pub const MAX_TOKENS_PER_USER: usize = 500;

#[derive(Debug, Clone)]
pub struct MintRequest {
    pub name: String,
    pub scopes: Vec<String>,
    pub expiry: Expiry,
    pub kind: TokenKind,
    /// Share links only: 4-8 digits needed for sensitive controls.
    pub pin: Option<String>,
}

/// Expands a share link's `dashboard:` scope into what the dashboard shows and can do. The
/// server implements it (runewatt-server `DashboardSystem`); without one, links can't see anything.
pub trait ShareResolver: Send + Sync {
    /// `cap` is what the token that made the link holds now: the result never exceeds it.
    /// `None` when the dashboard doesn't exist.
    fn expand(
        &self,
        dashboard_id: &str,
        control: bool,
        has_pin: bool,
        cap: &ScopeSet,
    ) -> Option<(Vec<Scope>, ShareGrant)>;
}

/// Why a PIN was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinError {
    /// The link has no PIN, so its sensitive controls are off.
    NoPin,
    Wrong {
        tries_left: u32,
    },
    Locked {
        seconds: u64,
    },
}

impl PinError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoPin => "pin_not_set",
            Self::Wrong { .. } => "pin_wrong",
            Self::Locked { .. } => "pin_locked",
        }
    }
    pub fn message(&self) -> String {
        match self {
            Self::NoPin => "This shared dashboard has no PIN, so its locks, alarms and doors are view-only.".into(),
            Self::Wrong { tries_left } => format!(
                "Wrong PIN. {tries_left} more {} before it locks for 15 minutes.",
                if *tries_left == 1 { "try" } else { "tries" }
            ),
            Self::Locked { seconds } => {
                format!("Too many wrong PINs. Try again in {} min.", seconds.div_ceil(60).max(1))
            }
        }
    }
}

pub const PIN_TRIES: u32 = 5;
pub const PIN_LOCKOUT: Duration = Duration::from_secs(15 * 60);

fn hash_pin(salt: &str, pin: &str) -> String {
    hex::encode(Sha256::digest(format!("{salt}{pin}").as_bytes()))
}

#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("{0}")]
    Invalid(String),
    /// Asked for more than the creating token holds.
    #[error("{0}")]
    NotAllowed(String),
    #[error("token not found")]
    NotFound,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Persistent user + token store.
pub struct AuthStore {
    data: RwLock<AuthData>,
    store: Option<Store>,
    /// mtime of the file when we last read or wrote it: the CLI (`token revoke`) edits the
    /// file from another process, and those changes must reach the running server (review L9).
    seen: Mutex<Option<std::time::SystemTime>>,
    /// Revoked token ids, so live sessions close immediately.
    revoked: broadcast::Sender<String>,
    /// Expands share links (set by the server once dashboards are loaded).
    share_resolver: RwLock<Option<Arc<dyn ShareResolver>>>,
    /// Wrong PINs per share link: (count, locked until).
    pin_failures: Mutex<HashMap<String, (u32, Option<Instant>)>>,
    /// Passkeys being added, and passkey sign-ins, waiting for the browser's answer.
    passkey_challenges: Mutex<HashMap<String, passkeys::Challenge>>,
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn new_user_id() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

fn new_token_id() -> String {
    format!("tok_{}", ulid::Ulid::generate())
}

/// `runewatt_` + 43 base64url characters (256 random bits).
fn new_token() -> String {
    use base64::Engine as _;
    format!("runewatt_{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()))
}

/// Persist `last_used_at` at most this often per token (it's informational).
const LAST_USED_GRANULARITY: chrono::TimeDelta = chrono::TimeDelta::minutes(5);

impl AuthStore {
    pub fn load(dir: Option<&Path>) -> Result<Self, StorageError> {
        let store = Store::new(dir, "auth", 1, 1);
        let data = match &store {
            Some(s) => s.load()?.unwrap_or_default(),
            None => AuthData::default(),
        };
        let (revoked, _) = broadcast::channel(64);
        let me = Self {
            data: RwLock::new(data),
            store,
            seen: Mutex::new(None),
            revoked,
            share_resolver: RwLock::new(None),
            pin_failures: Mutex::new(HashMap::new()),
            passkey_challenges: Mutex::new(HashMap::new()),
        };
        *me.seen.lock() = me.mtime();
        Ok(me)
    }

    fn mtime(&self) -> Option<std::time::SystemTime> {
        self.store.as_ref().and_then(|s| std::fs::metadata(s.path()).ok()).and_then(|m| m.modified().ok())
    }

    fn save(&self, data: &AuthData) -> Result<(), StorageError> {
        match &self.store {
            Some(s) => {
                s.save(data)?;
                *self.seen.lock() = self.mtime();
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Re-read the store if another process changed it (e.g. `runewatt-server token revoke`).
    pub fn reload_if_changed(&self) {
        let Some(store) = &self.store else { return };
        if self.mtime() == *self.seen.lock() {
            return;
        }
        // Every save holds the write lock until `seen` matches the file it wrote. Checking and
        // reading again under that lock means the file is newer than anything this process
        // saved, never an older copy read while another thread was saving.
        let mut data = self.data.write();
        let now = self.mtime();
        if now == *self.seen.lock() {
            return;
        }
        match store.load::<AuthData>() {
            Ok(Some(d)) => {
                *data = d;
                *self.seen.lock() = now;
                tracing::info!("auth store changed on disk; reloaded");
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("auth store changed but could not be read: {e}"),
        }
    }

    /// Revocation notifications (token ids), for closing live sessions immediately.
    pub fn subscribe_revocations(&self) -> broadcast::Receiver<String> {
        self.revoked.subscribe()
    }

    /// The id of the stored token `token` is, if it's still there (not marked as used).
    pub fn token_id_of(&self, token: &str) -> Option<String> {
        self.reload_if_changed();
        let h = hash_token(token.trim());
        self.data.read().tokens.iter().find(|t| t.token_hash == h).map(|t| t.id.clone())
    }

    /// Whether a token id is still valid (not revoked or expired, user still active).
    pub fn token_active(&self, token_id: &str) -> bool {
        self.reload_if_changed();
        let d = self.data.read();
        let now = time::now();
        d.tokens
            .iter()
            .find(|t| t.id == token_id)
            .is_some_and(|t| !t.expired(now) && d.users.iter().any(|u| u.id == t.user_id && u.is_active))
    }

    pub fn users(&self) -> Vec<User> {
        self.data.read().users.clone()
    }

    pub fn tokens(&self) -> Vec<TokenRecord> {
        self.data.read().tokens.clone()
    }

    /// First run: create the owner (admin) user and an initial token.
    /// Returns the plaintext token when one was created, `None` if users already exist.
    pub fn ensure_owner(&self) -> Result<Option<String>, StorageError> {
        if !self.data.read().users.is_empty() {
            return Ok(None);
        }
        let owner = User {
            id: new_user_id(),
            name: "Owner".into(),
            is_owner: true,
            is_admin: true,
            system_generated: false,
            is_active: true,
        };
        {
            let mut d = self.data.write();
            d.users.push(owner.clone());
            self.save(&d)?;
        }
        let (_, token) = self.create_token(&owner.id, "initial owner token")?;
        Ok(Some(token))
    }

    pub fn create_user(&self, name: &str, is_admin: bool) -> Result<User, StorageError> {
        let user = User {
            id: new_user_id(),
            name: name.into(),
            is_owner: false,
            is_admin,
            system_generated: false,
            is_active: true,
        };
        let mut d = self.data.write();
        d.users.push(user.clone());
        self.save(&d)?;
        Ok(user)
    }

    /// Mint a full-access (`admin`), non-expiring token for `user_id` — onboarding and the
    /// owner CLI. The plaintext is returned once.
    pub fn create_token(&self, user_id: &str, name: &str) -> Result<(TokenRecord, String), StorageError> {
        self.insert_token(user_id, name, vec!["admin".into()], TokenKind::User, None, None, None)
    }

    /// Mint without policy checks (trusted callers: the CLI acting as the owner).
    pub fn create_token_with(
        &self,
        user_id: &str,
        name: &str,
        scopes: &ScopeSet,
        kind: TokenKind,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<(TokenRecord, String), StorageError> {
        self.insert_token(user_id, name, scopes.to_strings(), kind, expires_at, None, None)
    }

    #[allow(clippy::too_many_arguments, reason = "one private constructor for every kind of token")]
    fn insert_token(
        &self,
        user_id: &str,
        name: &str,
        scopes: Vec<String>,
        kind: TokenKind,
        expires_at: Option<DateTime<Utc>>,
        parent_id: Option<String>,
        pin_hash: Option<String>,
    ) -> Result<(TokenRecord, String), StorageError> {
        let token = new_token();
        let rec = TokenRecord {
            id: new_token_id(),
            user_id: user_id.into(),
            name: name.into(),
            token_hash: hash_token(&token),
            created_at: time::now(),
            scopes,
            kind,
            hint: token[token.len() - 4..].to_owned(),
            expires_at,
            last_used_at: None,
            parent_id,
            pin_hash,
            client_id: None,
            signing_key: None,
        };
        let mut d = self.data.write();
        d.tokens.push(rec.clone());
        self.save(&d)?;
        Ok((rec, token))
    }

    /// A code card's token for `viewer` (docs/code-cards.md, [`crate::card`]): `scopes`, which
    /// the caller has intersected with the viewer's ([`crate::card::card_scopes`]), for an hour
    /// but never past the viewer's own token, and revoked with it. Expired card tokens are
    /// forgotten here, and a card keeps at most [`crate::card::MAX_PER_VIEWER`] live ones per
    /// viewer's token: making another revokes the oldest.
    pub fn mint_card(
        &self,
        viewer: &Principal,
        card_id: &str,
        scopes: Vec<String>,
    ) -> Result<(TokenRecord, String), TokenError> {
        if viewer.scopes.is_share() || viewer.scopes.is_card() {
            return Err(TokenError::NotAllowed("code cards don't run here".into()));
        }
        let parsed = ScopeSet::parse_all(&scopes).map_err(|e| TokenError::Invalid(e.0))?;
        if let Err(missing) = viewer.scopes.covers_all(&parsed) {
            return Err(TokenError::NotAllowed(format!("can't grant {missing}: the viewer doesn't hold it")));
        }
        let now = time::now();
        let hour = now + chrono::Duration::hours(1);
        let expires_at = Some(viewer.expires_at.map_or(hour, |e| e.min(hour)));
        let name: String = format!("code card {card_id}").chars().take(64).collect();
        let token = new_token();
        let rec = TokenRecord {
            id: new_token_id(),
            user_id: viewer.user.id.clone(),
            name: name.clone(),
            token_hash: hash_token(&token),
            created_at: now,
            scopes,
            kind: TokenKind::Card,
            hint: token[token.len() - 4..].to_owned(),
            expires_at,
            last_used_at: None,
            parent_id: Some(viewer.token_id.clone()),
            pin_hash: None,
            client_id: None,
            signing_key: None,
        };
        let gone: Vec<String> = {
            let mut d = self.data.write();
            let mut gone: Vec<String> =
                d.tokens.iter().filter(|t| t.kind == TokenKind::Card && t.expired(now)).map(|t| t.id.clone()).collect();
            let mut mine: Vec<(DateTime<Utc>, String)> = d
                .tokens
                .iter()
                .filter(|t| {
                    t.kind == TokenKind::Card
                        && !t.expired(now)
                        && t.name == name
                        && t.parent_id.as_deref() == Some(viewer.token_id.as_str())
                })
                .map(|t| (t.created_at, t.id.clone()))
                .collect();
            mine.sort();
            let extra = (mine.len() + 1).saturating_sub(crate::card::MAX_PER_VIEWER);
            gone.extend(mine.into_iter().take(extra).map(|(_, id)| id));
            let mut users: Vec<(DateTime<Utc>, String)> = d
                .tokens
                .iter()
                .filter(|t| {
                    t.kind == TokenKind::Card && t.user_id == viewer.user.id && !t.expired(now) && !gone.contains(&t.id)
                })
                .map(|t| (t.created_at, t.id.clone()))
                .collect();
            users.sort();
            let extra = (users.len() + 1).saturating_sub(crate::card::MAX_PER_USER);
            gone.extend(users.into_iter().take(extra).map(|(_, id)| id));
            d.tokens.retain(|t| !gone.contains(&t.id));
            d.tokens.push(rec.clone());
            self.save(&d)?;
            gone
        };
        for id in gone {
            let _ = self.revoked.send(id);
        }
        Ok((rec, token))
    }

    /// Revoke the tokens of one code card (`Some(id)`), or of every code card, and close their
    /// sessions: the card was changed or deleted, or code cards were turned off. Answers how many.
    pub fn revoke_cards(&self, card_id: Option<&str>) -> Result<usize, StorageError> {
        let name = card_id.map(|id| format!("code card {id}").chars().take(64).collect::<String>());
        let gone: Vec<String> = {
            let mut d = self.data.write();
            let gone: Vec<String> = d
                .tokens
                .iter()
                .filter(|t| t.kind == TokenKind::Card && name.as_ref().is_none_or(|n| &t.name == n))
                .map(|t| t.id.clone())
                .collect();
            if gone.is_empty() {
                return Ok(0);
            }
            d.tokens.retain(|t| !gone.contains(&t.id));
            self.save(&d)?;
            gone
        };
        for id in &gone {
            let _ = self.revoked.send(id.clone());
        }
        Ok(gone.len())
    }

    /// Mint a token on behalf of `creator`, enforcing the contract's rules: it acts as the same
    /// user, it never holds a scope the creator lacks, it never outlives the creator's own token,
    /// and "never expires" is for admins only.
    pub fn mint(&self, creator: &Principal, req: MintRequest) -> Result<(TokenRecord, String), TokenError> {
        if req.kind == TokenKind::Session {
            return Err(TokenError::Invalid("sessions are made by signing in".into()));
        }
        if req.kind == TokenKind::Card {
            return Err(TokenError::Invalid("a code card's token is made when the card is shown".into()));
        }
        let name = req.name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(TokenError::Invalid("name must be 1-64 printable characters".into()));
        }
        if req.scopes.is_empty() {
            return Err(TokenError::Invalid("a token needs at least one scope".into()));
        }
        if req.scopes.len() > 64 {
            return Err(TokenError::Invalid("too many scopes (max 64)".into()));
        }
        let scopes = ScopeSet::parse_all(&req.scopes).map_err(|e| TokenError::Invalid(e.0))?;
        if let Err(missing) = creator.scopes.covers_all(&scopes) {
            return Err(TokenError::NotAllowed(format!("can't grant {missing}: the creating token doesn't hold it")));
        }
        if scopes.is_admin() && !creator.is_admin() {
            return Err(TokenError::NotAllowed("only an admin can create admin tokens".into()));
        }
        // A share link holds only dashboard scopes (1-16), and only share links hold them.
        let dashboards = scopes.shared_dashboards();
        let mut unique = dashboards.clone();
        unique.sort_unstable();
        unique.dedup();
        if req.kind == TokenKind::Share
            && (dashboards.is_empty()
                || dashboards.len() > MAX_SHARED_DASHBOARDS
                || dashboards.len() != scopes.scopes().len()
                || unique.len() != dashboards.len())
        {
            return Err(TokenError::Invalid(format!(
                "a share link holds 1 to {MAX_SHARED_DASHBOARDS} dashboard scopes (dashboard:<id> or dashboard:<id>:control), each dashboard once"
            )));
        }
        let dashboards = dashboards.len();
        if req.kind != TokenKind::Share && dashboards > 0 {
            return Err(TokenError::Invalid("dashboard:<id> scopes are for share links (kind \"share\")".into()));
        }
        if creator.scopes.is_share() {
            return Err(TokenError::NotAllowed("a share link can't create tokens".into()));
        }
        let pin_hash = match req.pin.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            None => None,
            Some(_) if req.kind != TokenKind::Share => {
                return Err(TokenError::Invalid("only share links have a PIN".into()));
            }
            Some(pin) if !(4..=8).contains(&pin.len()) || !pin.chars().all(|c| c.is_ascii_digit()) => {
                return Err(TokenError::Invalid("the PIN must be 4 to 8 digits".into()));
            }
            Some(pin) => {
                let salt = hex::encode(rand::random::<[u8; 16]>());
                Some(format!("{salt}${}", hash_pin(&salt, pin)))
            }
        };
        let now = time::now();
        // A share link can't do more than its maker and stops when the maker's token does, so
        // anyone who can make one may make it last until it's turned off.
        let share = req.kind == TokenKind::Share;
        let expires_at = match req.expiry {
            Expiry::Never => {
                if !creator.is_admin() && !share {
                    return Err(TokenError::NotAllowed("only an admin can create a token that never expires".into()));
                }
                None
            }
            Expiry::Default => Some(now + days(DEFAULT_TOKEN_DAYS)),
            Expiry::Days(d) => {
                if !d.is_finite() || d <= 0.0 {
                    return Err(TokenError::Invalid("expires_in_days must be a positive number or \"never\"".into()));
                }
                if d > MAX_TOKEN_DAYS {
                    return Err(TokenError::Invalid(format!(
                        "expires_in_days can be at most {MAX_TOKEN_DAYS} (admins may choose \"never\")"
                    )));
                }
                Some(now + days(d))
            }
        };
        // Someone signed in with their password is the person themselves, not a token they
        // made: what they make doesn't stop when they sign out of that browser.
        let signed_in = creator.kind == TokenKind::Session;
        // A child never outlives its parent (a short-lived token can't mint a long-lived one).
        let expires_at = match (creator.expires_at.filter(|_| !signed_in), expires_at) {
            (Some(_), None) if share => None,
            (Some(parent), None) => {
                return Err(TokenError::NotAllowed(format!(
                    "the creating token expires at {}; a token it creates must expire too",
                    time::isoformat(&parent)
                )));
            }
            (Some(parent), Some(e)) if e > parent => Some(parent),
            (_, e) => e,
        };
        {
            let d = self.data.read();
            // Code cards' tokens come and go with the cards on screen; they don't count.
            if d.tokens.iter().filter(|t| t.user_id == creator.user.id && t.kind != TokenKind::Card).count()
                >= MAX_TOKENS_PER_USER
            {
                return Err(TokenError::Invalid(format!(
                    "too many tokens (max {MAX_TOKENS_PER_USER}); revoke some first"
                )));
            }
        }
        let parent = (!creator.token_id.is_empty() && !signed_in).then(|| creator.token_id.clone());
        Ok(self.insert_token(&creator.user.id, name, scopes.to_strings(), req.kind, expires_at, parent, pin_hash)?)
    }

    /// Tokens visible to `p`: an admin sees all, others see their own user's.
    pub fn list_for(&self, p: &Principal) -> Vec<TokenRecord> {
        self.reload_if_changed();
        let mut v: Vec<TokenRecord> =
            self.data.read().tokens.iter().filter(|t| p.is_admin() || t.user_id == p.user.id).cloned().collect();
        v.sort_by_key(|t| std::cmp::Reverse(t.created_at));
        v
    }

    /// Revoke on behalf of `p`: own user's tokens only (admins: any), and never a token with
    /// scopes `p` doesn't hold itself.
    pub fn revoke_as(&self, p: &Principal, token_id: &str) -> Result<(), TokenError> {
        let target = self.data.read().tokens.iter().find(|t| t.id == token_id).cloned();
        let Some(t) = target else { return Err(TokenError::NotFound) };
        if !p.is_admin() {
            if t.user_id != p.user.id {
                return Err(TokenError::NotFound);
            }
            let theirs = ScopeSet::parse_all(&t.scopes).unwrap_or_else(|_| ScopeSet::admin());
            if p.scopes.covers_all(&theirs).is_err() {
                return Err(TokenError::NotAllowed("can't revoke a token with more access than this one".into()));
            }
        }
        self.revoke(token_id)?;
        Ok(())
    }

    /// Revoke a token and, transitively, every token it minted (v0.3 review L2). Live
    /// sessions of all of them are closed.
    pub fn revoke(&self, token_id: &str) -> Result<bool, StorageError> {
        let gone: Vec<String> = {
            let mut d = self.data.write();
            if !d.tokens.iter().any(|t| t.id == token_id) {
                return Ok(false);
            }
            let mut gone = vec![token_id.to_owned()];
            let mut i = 0;
            while i < gone.len() {
                let parent = gone[i].clone();
                for t in &d.tokens {
                    if t.parent_id.as_deref() == Some(parent.as_str()) && !gone.contains(&t.id) {
                        gone.push(t.id.clone());
                    }
                }
                i += 1;
            }
            d.tokens.retain(|t| !gone.contains(&t.id));
            self.save(&d)?;
            gone
        };
        for id in &gone {
            let _ = self.revoked.send(id.clone());
        }
        if gone.len() > 1 {
            tracing::info!(target: "runewatt::audit", token_id = ?token_id, descendants = gone.len() - 1, "token revoked with the tokens it created");
        }
        Ok(true)
    }

    /// Build the principal for a stored token (`None` if expired, user inactive, or scopes
    /// unreadable).
    fn principal_of(d: &AuthData, rec: &TokenRecord, now: DateTime<Utc>) -> Option<Principal> {
        if rec.expired(now) {
            return None;
        }
        let user = d.users.iter().find(|u| u.id == rec.user_id && u.is_active)?;
        let parsed = if rec.kind == TokenKind::Session {
            // Signed in: whatever the account may do now, as an admin or a member.
            Ok(role_scopes(user))
        } else {
            ScopeSet::parse_all(&rec.scopes)
        };
        let mut scopes = match parsed {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(token = %rec.id, "token has an invalid scope ({e}); refusing it");
                return None;
            }
        };
        if !user.is_admin && scopes.is_admin() {
            // Defense in depth: a non-admin user's token never acts as admin.
            scopes = ScopeSet::new(scopes.scopes().iter().filter(|s| **s != Scope::Admin).cloned().collect());
        }
        if rec.kind == TokenKind::Card {
            scopes = scopes.into_card();
        }
        Some(Principal {
            user: user.clone(),
            token_id: rec.id.clone(),
            token_name: rec.name.clone(),
            kind: rec.kind,
            scopes: Arc::new(scopes),
            expires_at: rec.expires_at,
            via: crate::activity::Via::Rest,
        })
    }

    /// The principal of a live token by id (for WebSocket sessions acting on their own token).
    pub fn principal_by_token_id(&self, token_id: &str) -> Option<Principal> {
        self.reload_if_changed();
        let (p, cap) = {
            let d = self.data.read();
            let rec = d.tokens.iter().find(|t| t.id == token_id)?;
            let p = Self::principal_of(&d, rec, time::now())?;
            let cap = Self::share_cap(&d, rec, &p).ok()?;
            (p, cap)
        };
        self.expand_share(p, cap)
    }

    /// What the token that made a share link holds now (the link never exceeds it): `Ok(None)`
    /// for other tokens, `Err` when the maker's token has expired (the link stops with it).
    fn share_cap(d: &AuthData, rec: &TokenRecord, p: &Principal) -> Result<Option<(ScopeSet, bool)>, ()> {
        if !p.scopes.is_share() {
            return Ok(None);
        }
        let has_pin = rec.pin_hash.is_some();
        let cap = match &rec.parent_id {
            Some(parent) => {
                let maker = d
                    .tokens
                    .iter()
                    .find(|t| &t.id == parent)
                    .and_then(|t| Self::principal_of(d, t, time::now()))
                    .ok_or(())?;
                if maker.scopes.is_share() { ScopeSet::default() } else { (*maker.scopes).clone() }
            }
            // Made by the CLI acting as the owner, or by someone signed in: what their account
            // may do.
            None => role_scopes(&p.user),
        };
        Ok(Some((cap, has_pin)))
    }

    /// Replace a share link's `dashboard:` scopes with what its dashboards show and can do now.
    fn expand_share(&self, mut p: Principal, cap: Option<(ScopeSet, bool)>) -> Option<Principal> {
        let Some((cap, has_pin)) = cap else { return Some(p) };
        let shared: Vec<(String, bool)> = p
            .scopes
            .scopes()
            .iter()
            .filter_map(|s| match s {
                Scope::Dashboard { id, control } => Some((id.clone(), *control)),
                _ => None,
            })
            .collect();
        if shared.is_empty() {
            return None;
        }
        let resolver = self.share_resolver.read().clone();
        let mut reads: Vec<Scope> = Vec::new();
        let mut grant = ShareGrant { has_pin, ..Default::default() };
        for (id, control) in &shared {
            // A dashboard that's gone (or the unsaved home) shares nothing, but stays listed.
            grant.dashboards.push((id.clone(), *control));
            if let Some((r, g)) = resolver.as_ref().and_then(|r| r.expand(id, *control, has_pin, &cap)) {
                reads.extend(r);
                grant.merge(g);
            }
        }
        // Only reads come from the resolver; anything broader is dropped.
        reads.retain(|s| {
            matches!(s, Scope::StatesRead(g) if !g.as_str().contains('*')) || matches!(s, Scope::HistoryRead)
        });
        reads.extend(shared.into_iter().map(|(id, control)| Scope::Dashboard { id, control }));
        p.scopes = Arc::new(ScopeSet::new(reads).with_share(grant));
        Some(p)
    }

    /// Set the server's share-link resolver.
    pub fn set_share_resolver(&self, r: Arc<dyn ShareResolver>) {
        *self.share_resolver.write() = Some(r);
    }

    /// Check a share link's PIN (5 wrong tries lock it for 15 minutes).
    pub fn check_pin(&self, token_id: &str, pin: &str) -> Result<(), PinError> {
        let stored = {
            let d = self.data.read();
            d.tokens.iter().find(|t| t.id == token_id).and_then(|t| t.pin_hash.clone())
        };
        let Some(stored) = stored else { return Err(PinError::NoPin) };
        let mut fails = self.pin_failures.lock();
        let now = Instant::now();
        let entry = fails.entry(token_id.to_owned()).or_insert((0, None));
        if let Some(until) = entry.1 {
            if until > now {
                return Err(PinError::Locked { seconds: (until - now).as_secs() });
            }
            *entry = (0, None);
        }
        let ok = stored.split_once('$').is_some_and(|(salt, h)| {
            let got = hash_pin(salt, pin.trim());
            // Constant-time compare of two hex digests.
            got.len() == h.len() && got.bytes().zip(h.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
        });
        if ok {
            fails.remove(token_id);
            return Ok(());
        }
        entry.0 += 1;
        if entry.0 >= PIN_TRIES {
            entry.1 = Some(now + PIN_LOCKOUT);
            tracing::warn!(target: "runewatt::audit", token_id = ?token_id, "share link PIN locked after {PIN_TRIES} wrong tries");
            return Err(PinError::Locked { seconds: PIN_LOCKOUT.as_secs() });
        }
        Err(PinError::Wrong { tries_left: PIN_TRIES - entry.0 })
    }

    /// Resolve a presented token to a principal.
    pub fn verify(&self, token: &str) -> Option<Principal> {
        if token.len() > 512 {
            return None;
        }
        self.reload_if_changed();
        if token.starts_with(ACCESS_PREFIX) {
            return self.verify_access(token);
        }
        let h = hash_token(token);
        let now = time::now();
        let (principal, persist, cap) = {
            let d = self.data.read();
            // A session's refresh token is only for getting access tokens (`/auth/token`).
            let rec = d.tokens.iter().find(|t| t.token_hash == h && t.kind != TokenKind::Session)?;
            let p = Self::principal_of(&d, rec, now)?;
            let cap = Self::share_cap(&d, rec, &p).ok()?;
            (p, rec.last_used_at.is_none_or(|t| now - t >= LAST_USED_GRANULARITY), cap)
        };
        let principal = self.expand_share(principal, cap)?;
        if persist {
            let mut d = self.data.write();
            if let Some(rec) = d.tokens.iter_mut().find(|t| t.id == principal.token_id) {
                rec.last_used_at = Some(now);
            }
            if let Err(e) = self.save(&d) {
                tracing::warn!("could not record token use: {e}");
            }
        }
        Some(principal)
    }
}

fn days(d: f64) -> chrono::TimeDelta {
    chrono::TimeDelta::milliseconds((d * 86_400_000.0) as i64)
}

/// Write the onboarding token to `path` with mode 0600.
pub fn write_secret_file(path: &Path, contents: &str) -> std::io::Result<()> {
    write_atomic(path, contents.as_bytes())
}

/// Cap on addresses the limiter tracks at once.
pub const MAX_TRACKED_IPS: usize = 10_000;

/// Per-IP failed-authentication throttle (HA's `ip_ban` equivalent, in memory).
pub struct LoginLimiter {
    max_failures: u32,
    window: Duration,
    ban: Duration,
    state: Mutex<HashMap<IpAddr, Entry>>,
}

struct Entry {
    failures: u32,
    first: Instant,
    banned_until: Option<Instant>,
}

impl Default for LoginLimiter {
    fn default() -> Self {
        Self::new(10, Duration::from_secs(600), Duration::from_secs(900))
    }
}

impl LoginLimiter {
    pub fn new(max_failures: u32, window: Duration, ban: Duration) -> Self {
        Self { max_failures, window, ban, state: Mutex::new(HashMap::new()) }
    }

    pub fn is_banned(&self, ip: IpAddr) -> bool {
        let mut s = self.state.lock();
        match s.get(&ip).and_then(|e| e.banned_until) {
            Some(until) if until > Instant::now() => true,
            Some(_) => {
                s.remove(&ip);
                false
            }
            None => false,
        }
    }

    pub fn record_failure(&self, ip: IpAddr) {
        let now = Instant::now();
        let mut s = self.state.lock();
        // Bound memory under many source addresses (review L10): drop expired entries, and if
        // still huge, forget the oldest non-banned ones.
        if s.len() >= MAX_TRACKED_IPS {
            let (window, ban) = (self.window, self.ban);
            s.retain(|_, e| e.banned_until.is_some_and(|u| u > now) || now.duration_since(e.first) <= window.min(ban));
            if s.len() >= MAX_TRACKED_IPS {
                let mut ages: Vec<(IpAddr, Instant)> =
                    s.iter().filter(|(_, e)| e.banned_until.is_none()).map(|(k, e)| (*k, e.first)).collect();
                ages.sort_by_key(|(_, t)| *t);
                for (k, _) in ages.into_iter().take(MAX_TRACKED_IPS / 4) {
                    s.remove(&k);
                }
            }
        }
        let e = s.entry(ip).or_insert(Entry { failures: 0, first: now, banned_until: None });
        if now.duration_since(e.first) > self.window {
            e.failures = 0;
            e.first = now;
        }
        e.failures += 1;
        if e.failures >= self.max_failures {
            tracing::warn!(%ip, "too many failed authentication attempts; banning temporarily");
            e.banned_until = Some(now + self.ban);
        }
    }

    pub fn record_success(&self, ip: IpAddr) {
        self.state.lock().remove(&ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loop of sign-ins from one place pushes out its own, not everyone's (v0.4 review).
    #[test]
    fn sign_ins_in_progress_count_against_their_address() {
        use std::time::{Duration, Instant};
        let life = Duration::from_secs(600);
        let (a, b, c): (IpAddr, IpAddr, IpAddr) =
            ("203.0.113.1".parse().unwrap(), "198.51.100.2".parse().unwrap(), "192.0.2.3".parse().unwrap());
        let mut m: HashMap<String, (Instant, IpAddr)> = HashMap::new();
        let add = |m: &mut HashMap<String, (Instant, IpAddr)>, who: IpAddr, max: usize| {
            make_room_from(m, who, max, life, |v| v.0, |v| v.1);
            m.insert(format!("{who}-{}", m.len() + rand::random::<u32>() as usize), (Instant::now(), who));
        };
        add(&mut m, b, 1000);
        for _ in 0..100 {
            add(&mut m, a, 1000);
        }
        assert_eq!(m.values().filter(|v| v.1 == a).count(), PENDING_PER_ADDRESS);
        assert_eq!(m.values().filter(|v| v.1 == b).count(), 1, "b's sign-in is still there");
        // Full: the busiest address gives way.
        add(&mut m, c, PENDING_PER_ADDRESS + 1);
        assert_eq!(m.values().filter(|v| v.1 == b).count(), 1);
        assert_eq!(m.values().filter(|v| v.1 == c).count(), 1);
        // An IPv6 range counts as one.
        let x: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let y: IpAddr = "2001:db8:1:2:bbbb::2".parse().unwrap();
        assert_eq!(address_of(x), address_of(y));
        assert_eq!(address_of("::ffff:192.0.2.3".parse().unwrap()), c);
    }

    /// v0.3 review L2: revoking a (stolen) token revokes every token it minted, transitively,
    /// and nothing else. Survives a reload.
    #[test]
    fn revoking_a_token_revokes_what_it_minted() {
        let dir = tempfile::tempdir().unwrap();
        let store = AuthStore::load(Some(dir.path())).unwrap();
        let owner = store.ensure_owner().unwrap().unwrap();
        let p = store.verify(&owner).unwrap();
        let mint = |name: &str, parent: &str| {
            store
                .insert_token(&p.user.id, name, vec!["admin".into()], TokenKind::User, None, Some(parent.into()), None)
                .unwrap()
        };
        let (stolen, stolen_t) = mint("stolen", &p.token_id);
        let (child, child_t) = mint("child", &stolen.id);
        let (_, grand_t) = mint("grandchild", &child.id);
        let (_, sibling_t) = mint("sibling", &p.token_id);
        let mut gone = store.revoked.subscribe();
        assert!(store.revoke(&stolen.id).unwrap());
        for t in [&stolen_t, &child_t, &grand_t] {
            assert!(store.verify(t).is_none(), "a descendant still works");
        }
        assert!(store.verify(&sibling_t).is_some() && store.verify(&owner).is_some());
        let mut ids: Vec<String> = std::iter::from_fn(|| gone.try_recv().ok()).collect();
        ids.sort();
        assert_eq!(ids.len(), 3, "live sessions of all three are closed");
        let reloaded = AuthStore::load(Some(dir.path())).unwrap();
        assert!(reloaded.verify(&grand_t).is_none());
        assert!(reloaded.verify(&sibling_t).is_some());
    }

    /// A code card's token: only its scopes, a card's fence, an hour at most and never past the
    /// viewer's token, revoked with it, a few per card and viewer, and never from `mint`.
    #[test]
    fn a_code_cards_token() {
        let dir = tempfile::tempdir().unwrap();
        let store = AuthStore::load(Some(dir.path())).unwrap();
        let owner = store.ensure_owner().unwrap().unwrap();
        let admin = store.verify(&owner).unwrap();
        let soon = time::now() + chrono::Duration::minutes(10);
        let (viewer_rec, viewer_t) = store
            .insert_token(
                &admin.user.id,
                "wall",
                vec!["states:read:light.*".into()],
                TokenKind::User,
                Some(soon),
                None,
                None,
            )
            .unwrap();
        let viewer = store.verify(&viewer_t).unwrap();
        assert!(store.mint_card(&viewer, "plan", vec!["states:read:*".into()]).is_err(), "more than the viewer");
        let (rec, t) = store.mint_card(&viewer, "plan", vec!["states:read:light.kitchen".into()]).unwrap();
        assert_eq!(rec.expires_at, Some(soon), "not past the viewer's own token");
        let p = store.verify(&t).unwrap();
        assert!(
            p.scopes.is_card() && p.scopes.can_read_entity("light.kitchen") && !p.scopes.can_read_entity("light.hall")
        );
        assert!(store.mint_card(&p, "plan", vec![]).is_err(), "a card's token can't make another");
        let req = MintRequest {
            name: "x".into(),
            scopes: vec!["states:read:light.kitchen".into()],
            expiry: Expiry::Default,
            kind: TokenKind::Card,
            pin: None,
        };
        assert!(store.mint(&admin, req).is_err(), "only the server makes them");
        // The oldest goes once there are too many for one card and viewer.
        let more: Vec<String> =
            (0..crate::card::MAX_PER_VIEWER).map(|_| store.mint_card(&viewer, "plan", vec![]).unwrap().1).collect();
        assert!(store.verify(&t).is_none(), "the oldest was revoked");
        assert!(more.iter().all(|t| store.verify(t).is_some()));
        // One account keeps at most MAX_PER_USER card tokens, whatever the cards.
        let many: Vec<String> = (0..crate::card::MAX_PER_USER)
            .map(|i| store.mint_card(&viewer, &format!("c{}", i % 20), vec![]).unwrap().1)
            .collect();
        assert!(more.iter().all(|t| store.verify(t).is_none()), "the oldest went first");
        assert!(many.iter().all(|t| store.verify(t).is_some()));
        store.revoke_cards(None).unwrap();
        let more: Vec<String> = more.iter().map(|_| store.mint_card(&viewer, "plan", vec![]).unwrap().1).collect();
        // Another card's tokens stay when one card's are revoked; all go when code cards do.
        let (_, other) = store.mint_card(&viewer, "clock", vec![]).unwrap();
        assert_eq!(store.revoke_cards(Some("plan")).unwrap(), more.len());
        assert!(more.iter().all(|t| store.verify(t).is_none()));
        assert!(store.verify(&other).is_some());
        let more: Vec<String> = (0..3).map(|_| store.mint_card(&viewer, "plan", vec![]).unwrap().1).collect();
        assert_eq!(store.revoke_cards(None).unwrap(), 4);
        assert!(store.verify(&other).is_none());
        // Revoking the viewer's token revokes its cards' tokens.
        let more: Vec<String> = more.iter().map(|_| store.mint_card(&viewer, "plan", vec![]).unwrap().1).collect();
        assert!(store.revoke(&viewer_rec.id).unwrap());
        assert!(more.iter().all(|t| store.verify(t).is_none()));
    }

    /// Checking for changes made by another process (`runewatt-server token ...`) must never
    /// undo a save made by this one. Found by `tests/crash.rs`: a reload that read the file
    /// while another thread was saving put back an older copy, and a token that had just been
    /// confirmed stopped working, here and after the next save, on disk.
    #[test]
    fn a_reload_never_loses_a_token_minted_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let store = AuthStore::load(Some(dir.path())).unwrap();
        let owner = store.ensure_owner().unwrap().unwrap();
        let p = store.verify(&owner).unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let minted = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        store.reload_if_changed();
                    }
                });
            }
            let minters: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        for i in 0..40 {
                            let (_, t) = store
                                .insert_token(
                                    &p.user.id,
                                    &format!("t{i}"),
                                    vec!["config:read".into()],
                                    TokenKind::User,
                                    None,
                                    None,
                                    None,
                                )
                                .unwrap();
                            minted.lock().push(t);
                        }
                    })
                })
                .collect();
            for m in minters {
                m.join().unwrap();
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let minted = minted.into_inner();
        let lost = minted.iter().filter(|t| store.verify(t).is_none()).count();
        assert_eq!(lost, 0, "{lost} of {} tokens lost in memory", minted.len());
        let reloaded = AuthStore::load(Some(dir.path())).unwrap();
        let lost = minted.iter().filter(|t| reloaded.verify(t).is_none()).count();
        assert_eq!(lost, 0, "{lost} of {} tokens lost on disk", minted.len());
    }

    #[test]
    fn tokens_hashed_and_verifiable() {
        let dir = tempfile::tempdir().unwrap();
        let store = AuthStore::load(Some(dir.path())).unwrap();
        let token = store.ensure_owner().unwrap().unwrap();
        assert!(store.ensure_owner().unwrap().is_none());
        let p = store.verify(&token).unwrap();
        assert!(p.user.is_admin && p.user.is_owner);
        assert!(store.verify("hth_nope").is_none());
        assert!(token.starts_with("runewatt_") && token.len() == "runewatt_".len() + 43);
        let raw = std::fs::read_to_string(dir.path().join(".storage/auth")).unwrap();
        assert!(!raw.contains(&token));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(".storage/auth")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let reloaded = AuthStore::load(Some(dir.path())).unwrap();
        assert!(reloaded.verify(&token).is_some());
        assert!(reloaded.revoke(&p.token_id).unwrap());
        assert!(reloaded.verify(&token).is_none());
    }

    #[test]
    fn limiter_bans() {
        let l = LoginLimiter::new(3, Duration::from_secs(60), Duration::from_secs(60));
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        for _ in 0..2 {
            l.record_failure(ip);
        }
        assert!(!l.is_banned(ip));
        l.record_failure(ip);
        assert!(l.is_banned(ip));
    }
}
