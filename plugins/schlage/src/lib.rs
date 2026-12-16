//! Schlage Wi-Fi locks (Encode, Encode Plus, Encode Lever and others) through the Schlage
//! cloud. The API is unofficial: it is the one the Schlage Home app uses, as the open
//! `pyschlage` library documents it.
//!
//! Sign-in is the account's email address and password, checked with AWS Cognito's SRP
//! password check (the password itself never leaves Runewatt). The access token lasts an
//! hour and is renewed with the refresh token; when that is refused too, the plugin signs in
//! again with the saved password. A refused password stops the plugin until the settings
//! change, so the account isn't locked by repeated attempts.
//!
//! Each poll (a minute by default) reads every lock (state, battery, connection) in one
//! request and each lock's log. New log entries become the lock's `changed_by`, a "Last
//! activity" sensor (so they show in the logbook with the person's name) and a
//! `schlage_activity` event. Names come from the lock's users and, for keypad entries, its
//! access code names (the codes themselves are never read or kept). Commands are sent once
//! and the lock is read again 5 and 20 seconds later.
use lock_common::{Activity, Seen, UnlockCode, new_since};
use runewatt_plugin_sdk::entity;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod api;
mod srp;
mod time;

use api::Device;

const BASE: &str = "https://api.allegion.yonomi.cloud/v1";
/// The app's public API key (it identifies the app, not the account).
const API_KEY: &str = "hnuu9jbbJr7MssFDWm5nU2Z7nG5Q5rxsaqWsE7e9";
const COGNITO: &str = "https://cognito-idp.us-west-2.amazonaws.com/";
/// The user pool `us-west-2_2zhrVs9d4`: the part after `_` goes into the SRP claim.
const POOL: &str = "2zhrVs9d4";
/// The app's Cognito client and its secret, as the app ships them.
const CLIENT_ID: &str = "t5836cptp2s1il0u9lki03j5";
const CLIENT_SECRET: &str = "1kfmt18bgaig51in4j4v1j3jbe7ioqtjhle5o6knqc5dat0tpuvo";
const TIMEOUT: Duration = Duration::from_secs(20);
/// Commands wait longer: the cloud reaches the lock over its Wi-Fi.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// The access token is renewed when less than this is left.
const RENEW_BEFORE_MS: u64 = 5 * 60 * 1000;
/// After a command, everything is read again after these many seconds.
const FOLLOW_UPS: [u64; 2] = [5, 20];
/// A command's in-between state is kept at most this long.
const MOVING_MS: u64 = 45_000;
/// Access code names are read at most this often per lock, and only for a code not yet named.
const CODES_EVERY_MS: u64 = 10 * 60 * 1000;
const MAX_BACKOFF_MS: u64 = 30 * 60 * 1000;
const UNAVAILABLE_AFTER: u32 = 2;
/// New log entries announced per lock per poll, at most.
const MAX_NEW: usize = 10;
const MIN_POLL: u64 = 30;
const MAX_POLL: u64 = 3600;

fn d_poll() -> u64 {
    60
}

#[derive(Deserialize, Default, Clone, PartialEq)]
struct Cfg {
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    unlock_code: String,
    #[serde(default = "d_poll")]
    poll_seconds: u64,
}

impl Cfg {
    fn email(&self) -> String {
        self.email.trim().to_owned()
    }
    fn who(&self) -> String {
        self.email().to_lowercase()
    }
    fn poll_ms(&self) -> u64 {
        self.poll_seconds.clamp(MIN_POLL, MAX_POLL) * 1000
    }
}

/// The saved sign-in. Never shown or logged.
#[derive(Serialize, Deserialize, Clone)]
struct Tokens {
    /// The account (lowercase email) these are for.
    who: String,
    /// Cognito's user name for the account, from the SRP challenge.
    user: String,
    access: String,
    refresh: String,
    expires_at_ms: u64,
    /// The account's identity id, which a bridged lock's commands carry.
    #[serde(default)]
    identity: Option<String>,
}

/// Why a request failed.
#[derive(Debug, Clone)]
enum Fail {
    /// The sign-in was refused.
    Auth,
    /// Too many requests.
    Limited,
    /// The cloud couldn't be reached or didn't answer in time.
    Down(String),
    /// An error status, with Schlage's message when it gave one.
    Status(u16, String),
}

impl Fail {
    fn text(&self) -> String {
        match self {
            Self::Auth => "Schlage refused the sign-in.".into(),
            Self::Limited => "Schlage is limiting requests; trying again later.".into(),
            Self::Down(m) => m.clone(),
            Self::Status(s, m) if m.is_empty() => format!("The Schlage cloud answered with error {s}."),
            Self::Status(s, m) => format!("The Schlage cloud answered with error {s}: {m}"),
        }
    }
}

enum Cognito {
    Ok(Value),
    /// The account or password was refused: (kind, message).
    Refused(String, String),
}

struct Dev {
    lock_info: Device,
    lock: Entity,
    battery: Option<Entity>,
    activity: Entity,
    changed_by: Option<String>,
    moving: Option<(&'static str, &'static str, u64)>,
    /// Access code names by id, and when they were read.
    codes: BTreeMap<String, String>,
    codes_read_at: Option<u64>,
}

struct Schlage {
    cfg: Cfg,
    tokens: Option<Tokens>,
    status: Entity,
    code: UnlockCode,
    devs: BTreeMap<String, Dev>,
    seen: BTreeMap<String, Option<Seen>>,
    /// Settings must change before the plugin tries again: why.
    stop: Option<String>,
    failures: u32,
    due_ms: u64,
    error: Option<Fail>,
}

fn now() -> u64 {
    timers::now_ms()
}

fn unreachable(e: &Error, what: &str) -> String {
    if matches!(e, Error::Host(HostError::Timeout(_))) || e.to_string().contains("timed out") {
        format!("{what} didn't answer in time.")
    } else if e.is_denied() {
        format!("Runewatt isn't allowed to reach {what}. Allow the plugin's internet permission.")
    } else {
        format!("{what} can't be reached. Check this server's internet connection.")
    }
}

fn refused_text(kind: &str, message: &str) -> String {
    match kind {
        "UserNotConfirmedException" => {
            "This Schlage account isn't confirmed yet. Finish creating it in the Schlage Home app.".into()
        }
        "PasswordResetRequiredException" => {
            "Schlage wants this account's password reset. Reset it in the Schlage Home app, then save the new password here."
                .into()
        }
        _ if message.to_ascii_lowercase().contains("attempts exceeded") => {
            "Schlage paused sign-in after too many wrong passwords. Check the password, wait a while, then save the settings."
                .into()
        }
        _ => "Schlage didn't accept that email address and password.".into(),
    }
}

fn busy(_: Error) -> Fail {
    Fail::Down("Runewatt is busy.".into())
}

impl Schlage {
    // ---- signing in ----

    fn cognito(&self, target: &str, body: Value) -> Result<Cognito, Fail> {
        let r = Request::post(COGNITO)
            .header("Content-Type", "application/x-amz-json-1.1")
            .header("X-Amz-Target", format!("AWSCognitoIdentityProviderService.{target}"))
            .body(body.to_string())
            .timeout(TIMEOUT)
            .send()
            .map_err(|e| Fail::Down(unreachable(&e, "Schlage's sign-in service")))?;
        let v: Value = r.json().unwrap_or(Value::Null);
        if r.ok() {
            return Ok(Cognito::Ok(v));
        }
        let kind = v["__type"].as_str().unwrap_or("").rsplit('#').next().unwrap_or("").to_owned();
        let message = v["message"].as_str().or(v["Message"].as_str()).unwrap_or("").to_owned();
        match kind.as_str() {
            "NotAuthorizedException"
            | "UserNotFoundException"
            | "UserNotConfirmedException"
            | "PasswordResetRequiredException"
            | "InvalidPasswordException" => Ok(Cognito::Refused(kind, message)),
            "TooManyRequestsException" | "LimitExceededException" => Err(Fail::Limited),
            _ => Err(Fail::Status(r.status, kind)),
        }
    }

    fn save_tokens(&mut self, t: Option<Tokens>) -> Result<(), Fail> {
        match &t {
            Some(t) => storage::set_json("tokens", t).map_err(busy)?,
            None => storage::delete("tokens").map_err(busy)?,
        }
        self.tokens = t;
        Ok(())
    }

    fn signed_in(&mut self, result: &Value, user: String, old_refresh: Option<String>) -> Result<(), Fail> {
        let field = |k: &str| result[k].as_str().filter(|s| !s.is_empty() && s.len() <= 8192).map(str::to_owned);
        let no_tokens = || Fail::Down("Schlage signed in but sent no tokens.".into());
        let access = field("AccessToken").ok_or_else(no_tokens)?;
        let refresh = field("RefreshToken").or(old_refresh).ok_or_else(no_tokens)?;
        let expires_in = result["ExpiresIn"].as_u64().unwrap_or(3600).clamp(60, 86_400);
        let identity = self.tokens.as_ref().filter(|t| t.who == self.cfg.who()).and_then(|t| t.identity.clone());
        self.save_tokens(Some(Tokens {
            who: self.cfg.who(),
            user,
            access,
            refresh,
            expires_at_ms: now() + expires_in * 1000,
            identity,
        }))
    }

    /// A full SRP sign-in with the email and password. A refusal stops the plugin until the
    /// settings change.
    fn sign_in(&mut self) -> Result<(), Fail> {
        let email = self.cfg.email();
        if email.is_empty() || self.cfg.password.is_empty() {
            self.stop = Some("Enter the email address and password of your Schlage Home account.".into());
            return Err(Fail::Auth);
        }
        let secret = CLIENT_SECRET.as_bytes();
        let srp = srp::Client::new().map_err(busy)?;
        let start = self.cognito(
            "InitiateAuth",
            json!({
                "AuthFlow": "USER_SRP_AUTH",
                "ClientId": CLIENT_ID,
                "AuthParameters": {
                    "USERNAME": email,
                    "SRP_A": srp.public_hex(),
                    "SECRET_HASH": srp::secret_hash(secret, &email, CLIENT_ID),
                },
            }),
        )?;
        let challenge = match start {
            Cognito::Ok(v) => v,
            Cognito::Refused(kind, message) => {
                self.stop = Some(refused_text(&kind, &message));
                return Err(Fail::Auth);
            }
        };
        if challenge["ChallengeName"] != "PASSWORD_VERIFIER" {
            return Err(Fail::Down("Schlage's sign-in started an unexpected step.".into()));
        }
        let p = &challenge["ChallengeParameters"];
        let param = |k: &str| {
            p[k].as_str().map(str::to_owned).ok_or_else(|| Fail::Down(format!("Schlage's sign-in sent no {k}.")))
        };
        let user_id = param("USER_ID_FOR_SRP")?;
        let username = p["USERNAME"].as_str().map_or_else(|| user_id.clone(), str::to_owned);
        let block = param("SECRET_BLOCK")?;
        let timestamp = time::cognito(now());
        let signature = srp
            .signature(POOL, &user_id, &self.cfg.password, &param("SALT")?, &param("SRP_B")?, &block, &timestamp)
            .map_err(|e| Fail::Down(e.to_string()))?;
        let answer = self.cognito(
            "RespondToAuthChallenge",
            json!({
                "ChallengeName": "PASSWORD_VERIFIER",
                "ClientId": CLIENT_ID,
                "ChallengeResponses": {
                    "USERNAME": username,
                    "TIMESTAMP": timestamp,
                    "PASSWORD_CLAIM_SECRET_BLOCK": block,
                    "PASSWORD_CLAIM_SIGNATURE": signature,
                    "SECRET_HASH": srp::secret_hash(secret, &username, CLIENT_ID),
                },
            }),
        )?;
        let v = match answer {
            Cognito::Ok(v) => v,
            Cognito::Refused(kind, message) => {
                self.stop = Some(refused_text(&kind, &message));
                return Err(Fail::Auth);
            }
        };
        if let Some(next) = v["ChallengeName"].as_str() {
            self.stop = Some(format!(
                "Schlage asked for another sign-in step ({}) that this plugin can't answer. Use an account without it.",
                lock_common::clip(next, 40)
            ));
            return Err(Fail::Auth);
        }
        self.signed_in(&v["AuthenticationResult"], username, None)?;
        info!("Signed in to Schlage");
        Ok(())
    }

    /// Renew the access token with the refresh token; a full sign-in if that is refused.
    fn refresh(&mut self) -> Result<(), Fail> {
        let Some(t) = self.tokens.clone() else { return self.sign_in() };
        let reply = self.cognito(
            "InitiateAuth",
            json!({
                "AuthFlow": "REFRESH_TOKEN_AUTH",
                "ClientId": CLIENT_ID,
                "AuthParameters": {
                    "REFRESH_TOKEN": t.refresh,
                    "SECRET_HASH": srp::secret_hash(CLIENT_SECRET.as_bytes(), &t.user, CLIENT_ID),
                },
            }),
        )?;
        match reply {
            Cognito::Ok(v) => {
                self.signed_in(&v["AuthenticationResult"], t.user, Some(t.refresh))?;
                debug!("Schlage access token renewed");
                Ok(())
            }
            Cognito::Refused(..) => {
                info!("Schlage no longer accepts the saved sign-in; signing in again");
                self.save_tokens(None)?;
                self.sign_in()
            }
        }
    }

    fn access_token(&mut self, renew: bool) -> Result<String, Fail> {
        match &self.tokens {
            None => self.sign_in()?,
            Some(t) if renew || now() + RENEW_BEFORE_MS >= t.expires_at_ms => self.refresh()?,
            Some(_) => {}
        }
        Ok(self.tokens.as_ref().map(|t| t.access.clone()).unwrap_or_default())
    }

    // ---- requests ----

    fn try_send(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        timeout: Duration,
        token: &str,
    ) -> Result<Response, Fail> {
        let mut r = Request::new(method, format!("{BASE}/{path}"))
            .header("X-Api-Key", API_KEY)
            .header("Authorization", format!("Bearer {token}"))
            .timeout(timeout);
        if let Some(b) = body {
            r = r.json(b).map_err(busy)?;
        }
        r.send().map_err(|e| Fail::Down(unreachable(&e, "The Schlage cloud")))
    }

    /// A request with the access token. A refused token is renewed and the request sent once
    /// more (the cloud refused it before acting on it).
    fn call(&mut self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, Fail> {
        let token = self.access_token(false)?;
        let mut r = self.try_send(method, path, body, timeout, &token)?;
        if matches!(r.status, 401 | 403) {
            let token = self.access_token(true)?;
            r = self.try_send(method, path, body, timeout, &token)?;
        }
        match r.status {
            401 | 403 => Err(Fail::Auth),
            429 => Err(Fail::Limited),
            s if !(200..300).contains(&s) => {
                let v = r.json::<Value>().unwrap_or(Value::Null);
                let m = v["message"].as_str().or(v["error"]["message"].as_str()).map(|m| lock_common::clip(m, 160));
                Err(Fail::Status(s, m.unwrap_or_default()))
            }
            _ => Ok(r.json::<Value>().unwrap_or(Value::Null)),
        }
    }

    // ---- reading ----

    fn read(&mut self) -> Result<(), Fail> {
        let v = self.call("GET", "devices?archetype=lock", None, TIMEOUT)?;
        if !v.is_array() {
            return Err(Fail::Down("The Schlage cloud answered with something unexpected.".into()));
        }
        let list = api::devices(&v);
        for gone in self.devs.keys().filter(|id| !list.iter().any(|d| &d.id == *id)).cloned().collect::<Vec<_>>() {
            let d = self.devs.get_mut(&gone).expect("listed");
            d.lock.unavailable().map_err(busy)?;
        }
        for d in list {
            let id = d.id.clone();
            self.show(d).map_err(busy)?;
            let logs = self.call("GET", &format!("devices/{id}/logs?limit=20&sort=desc"), None, TIMEOUT)?;
            self.names_for(&id, &logs)?;
            let dev = &self.devs[&id];
            let list = api::logs(&logs, &dev.lock_info.users, &dev.codes);
            self.activity(&id, &list).map_err(busy)?;
        }
        Ok(())
    }

    /// Read the lock's access code names when its log names a code not known yet (at most
    /// every ten minutes). A failure here only leaves those entries without a name.
    fn names_for(&mut self, id: &str, logs: &Value) -> Result<(), Fail> {
        let d = &self.devs[id];
        if !api::unknown_codes(logs, &d.codes) || d.codes_read_at.is_some_and(|at| now() < at + CODES_EVERY_MS) {
            return Ok(());
        }
        let limit = d.lock_info.max_codes;
        let result = self.call("GET", &format!("devices/{id}/storage/accesscode?limit={limit}"), None, TIMEOUT);
        let d = self.devs.get_mut(id).expect("listed");
        d.codes_read_at = Some(now());
        match result {
            Ok(v) => d.codes = api::code_names(&v),
            Err(Fail::Auth) => return Err(Fail::Auth),
            Err(f) => debug!("access code names unread: {}", f.text()),
        }
        Ok(())
    }

    fn lock_attrs(&self, d: &Device, changed_by: Option<&str>) -> Value {
        json!({
            "code_format": self.code.code_format(),
            "changed_by": changed_by,
            "connected": d.connected,
        })
    }

    fn show(&mut self, info: Device) -> Result<()> {
        let id = info.id.clone();
        if !self.devs.contains_key(&id) {
            let mut device = DeviceInfo::new(format!("schlage:{id}"), info.name.clone()).manufacturer("Schlage");
            if let Some(m) = &info.model {
                device = device.model(m.clone());
            }
            if let Some(f) = &info.firmware {
                device = device.sw_version(f.clone());
            }
            if let Some(s) = &info.serial {
                device = device.serial_number(s.clone());
            }
            let lock = Entity::register(
                EntityDescription::new("lock", id.clone()).name(info.name.clone()).device(&device),
                "unknown",
                self.lock_attrs(&info, None),
            )?;
            let activity = Entity::register(
                EntityDescription::new("sensor", format!("{id}-activity")).translation_key("activity").device(&device),
                "unknown",
                json!({}),
            )?;
            let battery = Entity::register(
                EntityDescription::new("sensor", format!("{id}-battery"))
                    .translation_key("battery")
                    .device_class("battery")
                    .unit("%")
                    .state_class("measurement")
                    .diagnostic()
                    .device(&device),
                "unknown",
                json!({}),
            )?;
            self.seen.entry(id.clone()).or_default();
            self.devs.insert(
                id.clone(),
                Dev {
                    lock_info: info.clone(),
                    lock,
                    battery: Some(battery),
                    activity,
                    changed_by: None,
                    moving: None,
                    codes: BTreeMap::new(),
                    codes_read_at: None,
                },
            );
        }
        let changed_by = self.devs[&id].changed_by.clone();
        let attrs = self.lock_attrs(&info, changed_by.as_deref());
        let d = self.devs.get_mut(&id).expect("added above");
        let shown = match d.moving {
            Some((moving, before, until)) if now() < until && info.state == before => moving,
            _ => {
                d.moving = None;
                info.state
            }
        };
        if info.connected {
            d.lock.set(shown, attrs)?;
        } else {
            // The cloud can't reach a lock that is off its Wi-Fi: its state is old.
            d.lock.unavailable()?;
        }
        if let Some(e) = d.battery.as_mut() {
            match info.battery {
                Some(p) => {
                    e.set(&p.to_string(), json!({}))?;
                }
                None => {
                    e.unavailable()?;
                }
            }
        }
        d.lock_info = info;
        Ok(())
    }

    /// The lock's log: the newest entry on its sensor and `changed_by`, and an event for each
    /// entry not seen before.
    fn activity(&mut self, id: &str, list: &[Activity]) -> Result<()> {
        let Some(latest) = lock_common::latest(list).cloned() else { return Ok(()) };
        let seen = self.seen.entry(id.to_owned()).or_default();
        let before = seen.clone();
        let fresh = new_since(seen, list, MAX_NEW);
        let changed = *seen != before;
        let d = self.devs.get_mut(id).expect("listed");
        d.activity.set(&latest.text(), latest.data())?;
        let person = list
            .iter()
            .filter(|a| matches!(a.action.as_str(), "locked" | "unlocked"))
            .max_by_key(|a| a.time_ms)
            .and_then(|a| a.person.clone());
        if d.changed_by != person {
            d.changed_by = person;
            let (info, by) = (d.lock_info.clone(), d.changed_by.clone());
            let attrs = self.lock_attrs(&info, by.as_deref());
            let d = self.devs.get_mut(id).expect("listed");
            if let Some(state) = d.lock.state().map(str::to_owned).filter(|s| s != "unavailable") {
                d.lock.set(&state, attrs)?;
            }
        }
        let entity_id = self.devs[id].lock.id.clone();
        for a in fresh {
            let mut data = a.data();
            data["entity_id"] = json!(entity_id);
            data["text"] = json!(a.text());
            events::fire("schlage_activity", &data)?;
        }
        if changed {
            storage::set_json("seen", &self.seen)?;
        }
        Ok(())
    }

    /// Read everything if due (or now, when forced).
    fn poll(&mut self, force: bool) -> Result<()> {
        if self.stop.is_some() {
            return self.show_status();
        }
        if !force && self.due_ms > now() {
            return Ok(());
        }
        match self.read() {
            Ok(()) => {
                self.failures = 0;
                self.error = None;
                self.due_ms = 0;
            }
            Err(Fail::Auth) => {
                if self.stop.is_none() {
                    // A fresh token was refused as well.
                    self.stop = Some(
                        "Schlage keeps refusing the sign-in. Check the account in the Schlage Home app, then save the settings."
                            .into(),
                    );
                }
                warn!("Schlage refused the sign-in; waiting for the settings to change");
                self.unavailable_all()?;
            }
            Err(f) => self.failed(f)?,
        }
        self.show_status()
    }

    fn failed(&mut self, f: Fail) -> Result<()> {
        self.failures = self.failures.saturating_add(1);
        let poll_ms = self.cfg.poll_ms();
        let wait = match f {
            Fail::Limited => (poll_ms << self.failures.min(4)).max(10 * 60 * 1000),
            _ => poll_ms << self.failures.min(4).saturating_sub(1),
        };
        self.due_ms = now() + wait.min(MAX_BACKOFF_MS);
        self.error = Some(f);
        if self.failures >= UNAVAILABLE_AFTER {
            self.unavailable_all()?;
        }
        Ok(())
    }

    fn unavailable_all(&mut self) -> Result<()> {
        for d in self.devs.values_mut() {
            d.lock.unavailable()?;
            d.activity.unavailable()?;
            if let Some(e) = d.battery.as_mut() {
                e.unavailable()?;
            }
        }
        Ok(())
    }

    fn status_text(&self) -> String {
        if let Some(m) = &self.stop {
            return m.clone();
        }
        match &self.error {
            Some(f) => f.text(),
            None if self.tokens.is_none() => "Signing in.".into(),
            None => format!(
                "Connected to Schlage with {} lock{}. Read every {} seconds through the Schlage cloud.",
                self.devs.len(),
                if self.devs.len() == 1 { "" } else { "s" },
                self.cfg.poll_ms() / 1000
            ),
        }
    }

    fn show_status(&mut self) -> Result<()> {
        let text = self.status_text();
        let (state, attrs) = if self.stop.is_some() {
            ("needs_setup", json!({ "error": text }))
        } else if self.tokens.is_none()
            || self.error.is_some() && (self.failures >= UNAVAILABLE_AFTER || self.devs.is_empty())
        {
            ("unavailable", json!({ "error": text }))
        } else {
            (
                "connected",
                json!({ "error": if self.error.is_some() { Some(text) } else { None }, "locks": self.devs.len() }),
            )
        };
        self.status.set(state, attrs)?;
        Ok(())
    }

    // ---- commands ----

    fn command(&mut self, entity_id: &str, service: &str, data: &Value) -> Result<()> {
        let id = self
            .devs
            .iter()
            .find(|(_, d)| d.lock.id == entity_id)
            .map(|(k, _)| k.clone())
            .ok_or_else(|| Error::not_found(format!("{entity_id} isn't a Schlage lock")))?;
        let (state, moving) = match service {
            "lock" => (1, "locking"),
            "unlock" => (0, "unlocking"),
            _ => return Err(Error::unsupported("Schlage locks here can lock and unlock only")),
        };
        self.code.check(service, data, now())?;
        if self.stop.is_some() {
            return Err(Error::needs_setup(self.status_text()));
        }
        let info = self.devs[&id].lock_info.clone();
        let name = info.name.clone();
        if !info.connected {
            return Err(Error::unavailable(format!("{name} is offline, so the Schlage cloud can't reach it.")));
        }
        let result = if info.wifi() {
            let body = json!({ "attributes": { "lockState": state } });
            self.call("PUT", &format!("devices/{id}"), Some(&body), COMMAND_TIMEOUT)
        } else {
            self.bridged(&info, state)
        };
        for (i, s) in FOLLOW_UPS.iter().enumerate() {
            timers::after(&format!("follow-{i}"), Duration::from_secs(*s))?;
        }
        match result {
            Ok(reply) => {
                info!("{service} sent to {name}");
                let d = self.devs.get_mut(&id).expect("found above");
                let before = d.lock.state().unwrap_or("unknown");
                let before = ["locked", "unlocked", "jammed", "unknown"].into_iter().find(|s| *s == before);
                d.moving = before.map(|b| (moving, b, now() + MOVING_MS));
                // A Wi-Fi lock's reply is the lock as it is now.
                match api::device(&reply).filter(|d| d.id == id) {
                    Some(fresh) => self.show(fresh)?,
                    None => {
                        let by = self.devs[&id].changed_by.clone();
                        let attrs = self.lock_attrs(&info, by.as_deref());
                        self.devs.get_mut(&id).expect("found above").lock.set(moving, attrs)?;
                    }
                }
                Ok(())
            }
            Err(Fail::Status(408 | 504, _)) => Err(Error::unavailable(format!(
                "{name} didn't answer in time. It may still have moved: check its state before trying again."
            ))),
            Err(Fail::Auth) => {
                self.show_status()?;
                Err(Error::needs_setup(self.status_text()))
            }
            Err(Fail::Down(m)) => {
                warn!("{service} for {name}: no answer from the cloud");
                Err(Error::unavailable(format!(
                    "{m} {name} may still have moved: check its state before trying again."
                )))
            }
            Err(f) => Err(Error::unavailable(f.text())),
        }
    }

    /// A lock behind a bridge: the `changelockstate` command, which carries the lock's key and
    /// the account's identity id.
    fn bridged(&mut self, info: &Device, state: u8) -> Result<Value, Fail> {
        let identity = match self.tokens.as_ref().and_then(|t| t.identity.clone()) {
            Some(i) => i,
            None => {
                let me = self.call("GET", "users/@me", None, TIMEOUT)?;
                let i = me["identityId"]
                    .as_str()
                    .filter(|s| api::safe_id(s))
                    .ok_or_else(|| Fail::Down("The Schlage cloud sent no account id.".into()))?
                    .to_owned();
                if let Some(mut t) = self.tokens.clone() {
                    t.identity = Some(i.clone());
                    self.save_tokens(Some(t))?;
                }
                i
            }
        };
        let id = &info.id;
        let body = json!({
            "name": "changelockstate",
            "data": { "CAT": info.cat, "deviceId": id, "state": state, "userId": identity },
        });
        let reply = self.call("POST", &format!("devices/{id}/commands"), Some(&body), COMMAND_TIMEOUT)?;
        if !reply["result"].is_object() {
            let m = reply["error"]["message"].as_str().map(|m| lock_common::clip(m, 160)).unwrap_or_default();
            let s = reply["error"]["statusCode"].as_u64().and_then(|s| u16::try_from(s).ok()).unwrap_or(502);
            return Err(Fail::Status(s, m));
        }
        Ok(Value::Null)
    }

    // ---- settings ----

    fn apply(&mut self, cfg: Cfg, first: bool) -> Result<()> {
        let old = std::mem::replace(&mut self.cfg, cfg);
        self.code.set(Some(self.cfg.unlock_code.as_str()));
        timers::every("poll", Duration::from_millis(self.cfg.poll_ms()))?;
        if !first && old.who() != self.cfg.who() {
            // Another account: its locks are other locks.
            for (_, d) in std::mem::take(&mut self.devs) {
                remove(&d)?;
            }
            self.seen.clear();
            storage::delete("seen")?;
        }
        let new_password = !first && old.password != self.cfg.password;
        if self.tokens.as_ref().is_some_and(|t| t.who != self.cfg.who()) || new_password {
            self.save_tokens(None).map_err(|f| Error::msg(f.text()))?;
        }
        if !first {
            self.stop = None;
            self.error = None;
            self.failures = 0;
            self.due_ms = 0;
        }
        let keys: Vec<String> = self.devs.keys().cloned().collect();
        for k in keys {
            let d = &self.devs[&k];
            if let Some(state) = d.lock.state().filter(|s| *s != "unavailable").map(str::to_owned) {
                let attrs = self.lock_attrs(&d.lock_info, d.changed_by.as_deref());
                self.devs.get_mut(&k).expect("listed").lock.set(&state, attrs)?;
            }
        }
        Ok(())
    }
}

/// Take a lock's entities away.
fn remove(d: &Dev) -> Result<()> {
    entity::remove(&d.lock.id)?;
    entity::remove(&d.activity.id)?;
    if let Some(e) = &d.battery {
        entity::remove(&e.id)?;
    }
    Ok(())
}

impl Plugin for Schlage {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("schlage", "test_connection")
            .description("Sign in if needed and read every lock now.")
            .response(ResponseSupport::Optional)
            .register()?;
        let status = Entity::register(
            EntityDescription::new("sensor", "connection")
                .translation_key("connection")
                .diagnostic()
                .device(&DeviceInfo::new("schlage:account", "Schlage account").manufacturer("Schlage")),
            "unavailable",
            json!({"error": "Signing in."}),
        )?;
        let tokens: Option<Tokens> = storage::get_json("tokens")?;
        let seen = storage::get_json("seen")?.unwrap_or_default();
        let mut me = Self {
            cfg: Cfg::default(),
            // A saved sign-in for the same account is used as is.
            tokens: tokens.filter(|t| t.who == cfg.who()),
            status,
            code: UnlockCode::default(),
            devs: BTreeMap::new(),
            seen,
            stop: None,
            failures: 0,
            due_ms: 0,
            error: None,
        };
        me.apply(cfg, true)?;
        me.poll(true)?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "poll" => self.poll(false),
            // A follow-up after a command; a failing cloud waits for its backoff instead.
            t if t.starts_with("follow-") && self.error.is_none() && self.stop.is_none() => self.poll(true),
            _ => Ok(()),
        }
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let cfg: Cfg = config.de()?;
        self.apply(cfg, false)?;
        self.poll(true)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let data = call.data.clone();
        match (call.domain.as_str(), call.service.as_str()) {
            ("lock", service @ ("lock" | "unlock" | "open")) => {
                if call.entity_ids.is_empty() {
                    bail!("Name the lock to {service}.");
                }
                for id in &call.entity_ids {
                    self.command(id, service, &data)?;
                }
                Ok(None)
            }
            ("schlage", "test_connection") => {
                // An explicit test tries a refused sign-in once more.
                self.stop = None;
                self.poll(true)?;
                match self.status.state() {
                    Some("connected") => Ok(Some(json!({ "result": self.status_text() }))),
                    Some("needs_setup") => Err(Error::needs_setup(self.status_text())),
                    _ => Err(Error::unavailable(self.status_text())),
                }
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(Schlage);
