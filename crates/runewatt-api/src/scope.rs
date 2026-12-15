//! Token scopes (docs/contracts/v0.3-api.md §1) and the per-route / per-command requirement
//! ([`Need`]) that every REST route and WebSocket command must declare.
//!
//! Grammar (same shape as plugin capabilities):
//!
//! | Scope | Grants |
//! |---|---|
//! | `states:read:<glob>` | read matching entities (states, subscribe_entities, events, history, registries) |
//! | `services:call:<domain>[.<service>]` | call services; every resolved target must also be readable |
//! | `events:subscribe:<glob>` / `events:fire:<glob>` | subscribe to / fire matching event types |
//! | `history:read`, `registry:read`, `registry:write`, `config:read` | as named |
//! | `plugins:read`, `plugins:manage`, `dashboards:read`, `dashboards:write` | as named |
//! | `automations:read`, `automations:propose`, `automations:write` | read automations (those whose entities the token can read) / save disabled drafts / save, enable and run |
//! | `tokens:manage` | create/revoke tokens, never beyond the creator's own scopes |
//! | `mcp` | use `/api/mcp` (still limited by the other scopes) |
//! | `admin` | everything |
//!
//! Globs: lowercase `[a-z0-9_.]` with an optional single trailing `*` (`light.*`, `sensor.kitchen_*`,
//! `*`). Trailing-only globs keep "does scope A cover scope B" exact and cheap.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;

/// A glob over entity ids or event types: exact, or a prefix ending in `*`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Glob(String);

impl Glob {
    pub fn parse(s: &str) -> Result<Self, ScopeError> {
        let ok_chars = s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '*'));
        let star_ok = match s.find('*') {
            None => true,
            Some(i) => i == s.len() - 1,
        };
        if s.is_empty() || s.len() > 255 || !ok_chars || !star_ok {
            return Err(ScopeError(format!("invalid pattern {s:?}: use lowercase ids with an optional trailing *")));
        }
        Ok(Glob(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn matches(&self, s: &str) -> bool {
        match self.0.strip_suffix('*') {
            Some(prefix) => s.starts_with(prefix),
            None => self.0 == s,
        }
    }

    /// Every string `other` matches is also matched by `self`.
    pub fn covers(&self, other: &Glob) -> bool {
        match self.0.strip_suffix('*') {
            // `other` (exact or prefix*) only matches strings starting with its own text minus
            // the star, and that text starts with our prefix.
            Some(prefix) => other.0.trim_end_matches('*').starts_with(prefix),
            None => self.0 == other.0,
        }
    }

    pub fn is_everything(&self) -> bool {
        self.0 == "*"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ScopeError(pub String);

/// One granted scope.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Scope {
    StatesRead(Glob),
    /// `domain` may be `*`; `service` is `None` for a whole domain.
    ServicesCall {
        domain: String,
        service: Option<String>,
    },
    EventsSubscribe(Glob),
    EventsFire(Glob),
    HistoryRead,
    RegistryRead,
    RegistryWrite,
    ConfigRead,
    PluginsRead,
    PluginsManage,
    DashboardsRead,
    DashboardsWrite,
    AutomationsRead,
    AutomationsPropose,
    AutomationsWrite,
    TokensManage,
    Mcp,
    Admin,
    /// A share link for one dashboard (`dashboard:<id>`, or `dashboard:<id>:control` when its
    /// controls work). At authentication it is expanded into exact `states:read` scopes and a
    /// [`ShareGrant`] derived from the dashboard as it is now (docs/sharing.md).
    Dashboard {
        id: String,
        control: bool,
    },
}

/// Dashboard ids: lowercase letters, digits, `-` and `_`.
pub fn dashboard_id_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn ident_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !s.starts_with(|c: char| c.is_ascii_digit())
}

impl Scope {
    pub fn parse(s: &str) -> Result<Self, ScopeError> {
        let s = s.trim();
        let simple = match s {
            "history:read" => Some(Scope::HistoryRead),
            "registry:read" => Some(Scope::RegistryRead),
            "registry:write" => Some(Scope::RegistryWrite),
            "config:read" => Some(Scope::ConfigRead),
            "plugins:read" => Some(Scope::PluginsRead),
            "plugins:manage" => Some(Scope::PluginsManage),
            "dashboards:read" => Some(Scope::DashboardsRead),
            "dashboards:write" => Some(Scope::DashboardsWrite),
            "automations:read" => Some(Scope::AutomationsRead),
            "automations:propose" => Some(Scope::AutomationsPropose),
            "automations:write" => Some(Scope::AutomationsWrite),
            "tokens:manage" => Some(Scope::TokensManage),
            "mcp" => Some(Scope::Mcp),
            "admin" => Some(Scope::Admin),
            _ => None,
        };
        if let Some(sc) = simple {
            return Ok(sc);
        }
        if let Some(g) = s.strip_prefix("states:read:") {
            return Ok(Scope::StatesRead(Glob::parse(g)?));
        }
        if let Some(rest) = s.strip_prefix("dashboard:") {
            let (id, control) = match rest.strip_suffix(":control") {
                Some(id) => (id, true),
                None => (rest, false),
            };
            if dashboard_id_ok(id) {
                return Ok(Scope::Dashboard { id: id.into(), control });
            }
            return Err(ScopeError(format!(
                "invalid dashboard scope {s:?}: use dashboard:<id> or dashboard:<id>:control"
            )));
        }
        if let Some(g) = s.strip_prefix("events:subscribe:") {
            return Ok(Scope::EventsSubscribe(Glob::parse(g)?));
        }
        if let Some(g) = s.strip_prefix("events:fire:") {
            return Ok(Scope::EventsFire(Glob::parse(g)?));
        }
        if let Some(rest) = s.strip_prefix("services:call:") {
            if rest == "*" {
                return Ok(Scope::ServicesCall { domain: "*".into(), service: None });
            }
            let (domain, service) = match rest.split_once('.') {
                Some((d, sv)) => (d, Some(sv)),
                None => (rest, None),
            };
            if ident_ok(domain) && service.is_none_or(ident_ok) {
                return Ok(Scope::ServicesCall { domain: domain.into(), service: service.map(str::to_owned) });
            }
            return Err(ScopeError(format!(
                "invalid service scope {s:?}: use services:call:<domain>[.<service>] or services:call:*"
            )));
        }
        Err(ScopeError(format!("unknown scope {s:?}")))
    }

    /// Does holding `self` imply holding `other`? (Used to refuse minting broader tokens.)
    pub fn covers(&self, other: &Scope) -> bool {
        use Scope::*;
        match (self, other) {
            (Admin, _) => true,
            (StatesRead(a), StatesRead(b))
            | (EventsSubscribe(a), EventsSubscribe(b))
            | (EventsFire(a), EventsFire(b)) => a.covers(b),
            (ServicesCall { domain: d1, service: s1 }, ServicesCall { domain: d2, service: s2 }) => {
                d1 == "*" || (d1 == d2 && (s1.is_none() || s1 == s2))
            }
            (RegistryWrite, RegistryRead) | (PluginsManage, PluginsRead) | (DashboardsWrite, DashboardsRead) => true,
            // Anyone who can read dashboards may share one. What the link can do is capped
            // again, at every use, by the scopes of the token that made it.
            (DashboardsRead | DashboardsWrite, Dashboard { .. }) => true,
            (Dashboard { id: a, control: c1 }, Dashboard { id: b, control: c2 }) => a == b && (*c1 || !*c2),
            (AutomationsWrite, AutomationsRead | AutomationsPropose) | (AutomationsPropose, AutomationsRead) => true,
            (a, b) => a == b,
        }
    }

    /// Risk shown to people (mirrors the web UI's rules).
    pub fn risk(&self) -> Risk {
        use Scope::*;
        match self {
            StatesRead(g) => {
                if g.is_everything() {
                    Risk::Review
                } else {
                    Risk::Low
                }
            }
            ServicesCall { domain, .. } => {
                if domain == "*" || SENSITIVE_DOMAINS.contains(&domain.as_str()) {
                    Risk::High
                } else {
                    Risk::Review
                }
            }
            // State changes and actions are filtered to what the token may read, with codes
            // removed (event_filter), so they show nothing reading those entities doesn't.
            // Other events go out as whoever fired them wrote them.
            EventsSubscribe(g) => {
                if ["state_changed", "state_reported", "call_service"].contains(&g.as_str()) {
                    Risk::Low
                } else {
                    Risk::Review
                }
            }
            EventsFire(_) | RegistryWrite | PluginsManage | TokensManage | Admin => Risk::High,
            HistoryRead | DashboardsWrite | AutomationsWrite | AutomationsPropose => Risk::Review,
            RegistryRead | ConfigRead | PluginsRead | DashboardsRead | AutomationsRead | Mcp => Risk::Low,
            Dashboard { control, .. } => {
                if *control {
                    Risk::Review
                } else {
                    Risk::Low
                }
            }
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use Scope::*;
        match self {
            StatesRead(g) => write!(f, "states:read:{}", g.0),
            ServicesCall { domain, service: None } => write!(f, "services:call:{domain}"),
            ServicesCall { domain, service: Some(s) } => write!(f, "services:call:{domain}.{s}"),
            EventsSubscribe(g) => write!(f, "events:subscribe:{}", g.0),
            EventsFire(g) => write!(f, "events:fire:{}", g.0),
            HistoryRead => f.write_str("history:read"),
            RegistryRead => f.write_str("registry:read"),
            RegistryWrite => f.write_str("registry:write"),
            ConfigRead => f.write_str("config:read"),
            PluginsRead => f.write_str("plugins:read"),
            PluginsManage => f.write_str("plugins:manage"),
            DashboardsRead => f.write_str("dashboards:read"),
            DashboardsWrite => f.write_str("dashboards:write"),
            AutomationsRead => f.write_str("automations:read"),
            AutomationsPropose => f.write_str("automations:propose"),
            AutomationsWrite => f.write_str("automations:write"),
            TokensManage => f.write_str("tokens:manage"),
            Mcp => f.write_str("mcp"),
            Admin => f.write_str("admin"),
            Dashboard { id, control: false } => write!(f, "dashboard:{id}"),
            Dashboard { id, control: true } => write!(f, "dashboard:{id}:control"),
        }
    }
}

impl Serialize for Scope {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Scope::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Domains where control is physical security.
pub const SENSITIVE_DOMAINS: &[&str] = &["lock", "alarm_control_panel", "cover", "valve", "siren", "camera"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Low,
    Review,
    High,
}

/// HA event types a principal with registry access may follow (the registry half of HA's
/// non-admin `SUBSCRIBE_ALLOWLIST`).
const REGISTRY_EVENTS: &[&str] = &[
    "area_registry_updated",
    "device_registry_updated",
    "entity_registry_updated",
    "floor_registry_updated",
    "label_registry_updated",
];

/// The rest of HA's non-admin allowlist: harmless "something changed, refetch" signals.
const CONFIG_EVENTS: &[&str] = &[
    "component_loaded",
    "core_config_updated",
    "lovelace_updated",
    "panels_updated",
    "persistent_notifications_updated",
    "service_registered",
    "service_removed",
    "themes_updated",
];

/// What a share link may do, derived from its dashboards when the link is used: exact
/// `(service, entity)` pairs, each marked when it needs the link's PIN. Reads are ordinary
/// `states:read:<entity>` scopes next to it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShareGrant {
    /// The shared dashboards in the order the link lists them, each with "controls work".
    pub dashboards: Vec<(String, bool)>,
    /// The link has a PIN (sensitive controls are only granted when it does).
    pub has_pin: bool,
    /// `domain.service` -> entity id -> needs the PIN.
    pub calls: std::collections::BTreeMap<String, std::collections::BTreeMap<String, bool>>,
    /// Entities whose position the link shows, because a map card has them. Every other
    /// entity reaches the link without its position ([`POSITION_ATTRS`]): a who's-home card
    /// says "Home" or "At Work", never where someone is standing.
    pub places: std::collections::BTreeSet<String>,
}

/// The attributes that say where something is, hidden from share links except on map cards.
pub const POSITION_ATTRS: &[&str] =
    &["latitude", "longitude", "gps_accuracy", "altitude", "vertical_accuracy", "course", "speed"];

/// Whether a share link may make a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareVerdict {
    Allowed,
    NeedsPin,
    Refused,
}

impl ShareGrant {
    pub fn allow(&mut self, service: &str, entity_id: &str, pin: bool) {
        let p = self.calls.entry(service.to_owned()).or_default().entry(entity_id.to_owned()).or_insert(pin);
        *p |= pin;
    }

    /// Any of the link's dashboards has "controls work".
    pub fn control(&self) -> bool {
        self.dashboards.iter().any(|(_, c)| *c)
    }

    /// Add another dashboard's grant (a link to several dashboards gets the union).
    pub fn merge(&mut self, other: ShareGrant) {
        for d in other.dashboards {
            if !self.dashboards.iter().any(|(id, _)| *id == d.0) {
                self.dashboards.push(d);
            }
        }
        for (svc, ents) in other.calls {
            for (e, pin) in ents {
                self.allow(&svc, &e, pin);
            }
        }
        self.places.extend(other.places);
    }

    /// Every target must be one of the pairs; any pair that needs the PIN makes the call need it.
    pub fn verdict(&self, service: &str, targets: &[String]) -> ShareVerdict {
        let Some(allowed) = self.calls.get(service) else { return ShareVerdict::Refused };
        if targets.is_empty() {
            return ShareVerdict::Refused;
        }
        let mut pin = false;
        for t in targets {
            match allowed.get(t.as_str()) {
                Some(p) => pin |= *p,
                None => return ShareVerdict::Refused,
            }
        }
        if pin { ShareVerdict::NeedsPin } else { ShareVerdict::Allowed }
    }

    pub fn to_json(&self) -> Value {
        let calls: Vec<Value> = self
            .calls
            .iter()
            .flat_map(|(svc, ents)| {
                ents.iter().map(move |(e, pin)| json!({"service": svc, "entity_id": e, "pin": pin}))
            })
            .collect();
        let dashboards: Vec<Value> = self.dashboards.iter().map(|(id, c)| json!({"id": id, "control": c})).collect();
        json!({"dashboards": dashboards, "control": self.control(), "pin": self.has_pin, "calls": calls})
    }
}

/// The scopes held by one principal (a token).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeSet {
    scopes: Vec<Scope>,
    /// Set for share links, after expansion (see [`Scope::Dashboard`]).
    share: Option<std::sync::Arc<ShareGrant>>,
    /// A code card's token (docs/code-cards.md): it reads states and calls services, and
    /// nothing else, whatever its scopes say ([`crate::card`]).
    card: bool,
}

impl ScopeSet {
    pub fn new(scopes: Vec<Scope>) -> Self {
        let mut s = Self { scopes: Vec::new(), share: None, card: false };
        for sc in scopes {
            if !s.scopes.contains(&sc) {
                s.scopes.push(sc);
            }
        }
        s
    }

    pub fn admin() -> Self {
        Self::new(vec![Scope::Admin])
    }

    pub fn parse_all<S: AsRef<str>>(items: &[S]) -> Result<Self, ScopeError> {
        items.iter().map(|s| Scope::parse(s.as_ref())).collect::<Result<Vec<_>, _>>().map(Self::new)
    }

    pub fn scopes(&self) -> &[Scope] {
        &self.scopes
    }

    /// Mark these as a code card's: see [`ScopeSet::satisfies`] and [`crate::card`].
    pub fn into_card(mut self) -> Self {
        self.card = true;
        self
    }

    /// A code card's token.
    pub fn is_card(&self) -> bool {
        self.card
    }

    /// Attach a share link's derived grant.
    pub fn with_share(mut self, grant: ShareGrant) -> Self {
        self.share = Some(std::sync::Arc::new(grant));
        self
    }

    /// The share link's grant, once expanded.
    pub fn share(&self) -> Option<&ShareGrant> {
        self.share.as_deref()
    }

    /// A share link: holds a `dashboard:` scope. Such tokens only ever reach their dashboard.
    pub fn is_share(&self) -> bool {
        self.share.is_some() || self.scopes.iter().any(|s| matches!(s, Scope::Dashboard { .. }))
    }

    /// The dashboards a share link may open (empty for other tokens).
    pub fn shared_dashboards(&self) -> Vec<&str> {
        self.scopes
            .iter()
            .filter_map(|s| match s {
                Scope::Dashboard { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn to_strings(&self) -> Vec<String> {
        self.scopes.iter().map(ToString::to_string).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }

    pub fn is_admin(&self) -> bool {
        self.scopes.contains(&Scope::Admin)
    }

    /// Holds `registry:read` (or better): full registry metadata, unfiltered.
    pub fn reads_registry(&self) -> bool {
        self.has(&Scope::RegistryRead)
    }

    pub(crate) fn has(&self, s: &Scope) -> bool {
        self.scopes.iter().any(|h| h.covers(s))
    }

    /// Whether `entity_id` reaches this principal without its position: a share link, unless
    /// one of its map cards shows the entity ([`ShareGrant::places`]).
    pub fn hides_position(&self, entity_id: &str) -> bool {
        self.is_share() && self.share.as_ref().is_none_or(|g| !g.places.contains(entity_id))
    }

    /// Take the position out of `entity_id`'s attributes when [`Self::hides_position`].
    pub fn redact_position(&self, entity_id: &str, attributes: &mut serde_json::Map<String, Value>) {
        if self.hides_position(entity_id) {
            attributes.retain(|k, _| !POSITION_ATTRS.contains(&k.as_str()));
        }
    }

    /// [`Self::redact_position`] on a state as JSON (`attributes`, or `a` when compressed).
    pub fn redact_state_json(&self, entity_id: &str, state: &mut Value) {
        if !self.hides_position(entity_id) {
            return;
        }
        for key in ["attributes", "a"] {
            if let Some(Value::Object(m)) = state.get_mut(key) {
                self.redact_position(entity_id, m);
            }
        }
    }

    /// May this principal see `entity_id` (state, history, registry entry, events about it)?
    pub fn can_read_entity(&self, entity_id: &str) -> bool {
        self.scopes.iter().any(|s| match s {
            Scope::Admin => true,
            Scope::StatesRead(g) => g.matches(entity_id),
            _ => false,
        })
    }

    /// Reads everything (no entity filtering needed).
    pub fn reads_all_entities(&self) -> bool {
        self.scopes.iter().any(|s| matches!(s, Scope::Admin) || matches!(s, Scope::StatesRead(g) if g.is_everything()))
    }

    /// Holds `services:call` for this domain/service (targets are checked separately).
    pub fn can_call(&self, domain: &str, service: &str) -> bool {
        if let Some(g) = &self.share {
            return g.calls.contains_key(&format!("{domain}.{service}"));
        }
        self.scopes.iter().any(|s| match s {
            Scope::Admin => true,
            Scope::ServicesCall { domain: d, service: sv } => {
                d == "*" || (d == domain && sv.as_deref().is_none_or(|x| x == service))
            }
            _ => false,
        })
    }

    /// May subscribe to events of `event_type` (payloads are still entity-filtered).
    pub fn can_subscribe(&self, event_type: &str) -> bool {
        if self.is_admin() {
            return true;
        }
        let glob = self.scopes.iter().any(|s| matches!(s, Scope::EventsSubscribe(g) if g.matches(event_type)));
        let any_state_read = self.scopes.iter().any(|s| matches!(s, Scope::StatesRead(_)));
        glob || (event_type == "state_changed" && any_state_read)
            || (REGISTRY_EVENTS.contains(&event_type) && self.has(&Scope::RegistryRead))
            || (CONFIG_EVENTS.contains(&event_type) && (self.has(&Scope::ConfigRead) || any_state_read))
    }

    /// May subscribe to *all* events (HA: admin only).
    pub fn can_subscribe_all(&self) -> bool {
        self.is_admin() || self.scopes.iter().any(|s| matches!(s, Scope::EventsSubscribe(g) if g.is_everything()))
    }

    pub fn can_fire(&self, event_type: &str) -> bool {
        self.scopes.iter().any(|s| match s {
            Scope::Admin => true,
            Scope::EventsFire(g) => g.matches(event_type),
            _ => false,
        })
    }

    /// Does this set imply every scope in `other`? (No minting beyond your own scopes.)
    pub fn covers_all(&self, other: &ScopeSet) -> Result<(), Scope> {
        match other.scopes.iter().find(|s| !self.has(s)) {
            Some(missing) => Err(missing.clone()),
            None => Ok(()),
        }
    }

    pub fn satisfies(&self, need: Need) -> bool {
        use Need::*;
        // A code card reads states and calls services: nothing about the home, its accounts or
        // its settings, even with a scope that would say otherwise.
        if self.card && !matches!(need, Public | Authenticated | StatesRead | ServicesCall | EventsSubscribe) {
            return false;
        }
        if self.is_admin() {
            return true;
        }
        let any = |f: fn(&Scope) -> bool| self.scopes.iter().any(f);
        match need {
            Public | Authenticated => true,
            Admin => false,
            StatesRead => any(|s| matches!(s, Scope::StatesRead(_))),
            Browse => any(|s| matches!(s, Scope::StatesRead(_) | Scope::RegistryRead | Scope::RegistryWrite)),
            ServicesCall => {
                any(|s| matches!(s, Scope::ServicesCall { .. }))
                    || self.share.as_ref().is_some_and(|g| !g.calls.is_empty())
            }
            EventsSubscribe => any(|s| {
                matches!(
                    s,
                    Scope::EventsSubscribe(_)
                        | Scope::StatesRead(_)
                        | Scope::RegistryRead
                        | Scope::RegistryWrite
                        | Scope::ConfigRead
                )
            }),
            EventsFire => any(|s| matches!(s, Scope::EventsFire(_))),
            HistoryRead => self.has(&Scope::HistoryRead),
            RegistryRead => self.has(&Scope::RegistryRead),
            RegistryWrite => self.has(&Scope::RegistryWrite),
            // Share links get a trimmed configuration (no location) and services list.
            ConfigRead => self.has(&Scope::ConfigRead) || self.is_share(),
            PluginsRead => self.has(&Scope::PluginsRead),
            PluginsManage => self.has(&Scope::PluginsManage),
            DashboardsRead => self.has(&Scope::DashboardsRead) || any(|s| matches!(s, Scope::Dashboard { .. })),
            DashboardsWrite => self.has(&Scope::DashboardsWrite),
            AutomationsRead => self.has(&Scope::AutomationsRead),
            AutomationsPropose => self.has(&Scope::AutomationsPropose),
            AutomationsWrite => self.has(&Scope::AutomationsWrite),
            TokensManage => self.has(&Scope::TokensManage),
            Mcp => self.has(&Scope::Mcp),
        }
    }

    pub fn max_risk(&self) -> Risk {
        self.scopes.iter().map(Scope::risk).max().unwrap_or(Risk::Low)
    }
}

/// What a REST route or WebSocket command requires. Every route and command declares one;
/// anything undeclared is refused (default deny).
///
/// Families with arguments (`StatesRead`, `ServicesCall`, `EventsSubscribe`, `EventsFire`) are
/// satisfied by holding *any* scope of that family; the handler then narrows to the specific
/// entities / services / event types with [`ScopeSet::can_read_entity`] and friends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Need {
    /// No bearer token: the route authenticates in-band (the WebSocket handshake).
    Public,
    /// Any valid token.
    Authenticated,
    StatesRead,
    /// Browse names/areas/devices: any `states:read` (results filtered to readable entities)
    /// or `registry:read` (full registry metadata, never states).
    Browse,
    ServicesCall,
    EventsSubscribe,
    EventsFire,
    HistoryRead,
    RegistryRead,
    RegistryWrite,
    ConfigRead,
    PluginsRead,
    PluginsManage,
    DashboardsRead,
    DashboardsWrite,
    AutomationsRead,
    AutomationsPropose,
    AutomationsWrite,
    TokensManage,
    Mcp,
    Admin,
}

impl Need {
    /// The value published as `x-runewatt-scope`.
    pub fn as_scope_str(self) -> &'static str {
        use Need::*;
        match self {
            Public => "none",
            Authenticated => "authenticated",
            StatesRead => "states:read:<glob>",
            Browse => "states:read:<glob> | registry:read",
            ServicesCall => "services:call:<domain>",
            EventsSubscribe => "events:subscribe:<glob>",
            EventsFire => "events:fire:<glob>",
            HistoryRead => "history:read",
            RegistryRead => "registry:read",
            RegistryWrite => "registry:write",
            ConfigRead => "config:read",
            PluginsRead => "plugins:read",
            PluginsManage => "plugins:manage",
            DashboardsRead => "dashboards:read",
            DashboardsWrite => "dashboards:write",
            AutomationsRead => "automations:read",
            AutomationsPropose => "automations:propose",
            AutomationsWrite => "automations:write",
            TokensManage => "tokens:manage",
            Mcp => "mcp",
            Admin => "admin",
        }
    }
}

/// `runewatt/tokens/scopes`: the catalog the token builder shows.
pub fn catalog() -> Value {
    let e = |scope: &str, title: &str, description: &str, risk: &str, pattern: bool| json!({"scope": scope, "title": title, "description": description, "risk": risk, "pattern": pattern});
    json!([
        e(
            "states:read:<glob>",
            "See devices",
            "Read the state of matching devices and follow their changes.",
            "review",
            true
        ),
        e(
            "services:call:<domain>",
            "Control devices",
            "Run actions such as light.turn_on. Only on devices it can also see.",
            "review",
            true
        ),
        e("events:subscribe:<glob>", "Listen to events", "Receive matching events from the event bus.", "review", true),
        e("events:fire:<glob>", "Fire events", "Put events on the bus that automations may react to.", "high", true),
        e("history:read", "Read history", "Past states of the devices it can see.", "review", false),
        e(
            "registry:read",
            "Read rooms and devices",
            "Areas, devices and entity settings (entities filtered by what it can see).",
            "low",
            false
        ),
        e(
            "registry:write",
            "Edit rooms and devices",
            "Rename, move, hide or remove entities and devices.",
            "high",
            false
        ),
        e("config:read", "Read home settings", "Name, location, units, version and the list of actions.", "low", false),
        e(
            "plugins:read",
            "See plugins",
            "Installed plugins, their status and permissions. Never their settings.",
            "low",
            false
        ),
        e(
            "plugins:manage",
            "Manage plugins",
            "Install, start, stop and remove plugins, and see their settings (secrets stay hidden). Can approve only permissions this token itself holds; network access, lock/alarm-type devices and changing settings need admin.",
            "high",
            false
        ),
        e("dashboards:read", "Read dashboards", "Dashboard layouts and themes.", "low", false),
        e("dashboards:write", "Edit dashboards", "Create and change dashboards.", "review", false),
        e(
            "automations:read",
            "Read automations",
            "Automations and their traces, for automations whose devices it can see.",
            "low",
            false
        ),
        e(
            "automations:propose",
            "Propose automations",
            "Save automations as drafts that stay off until someone with Edit automations turns them on. Only with devices and actions it has itself.",
            "review",
            false
        ),
        e(
            "automations:write",
            "Edit automations",
            "Create, change, turn on and run automations. An automation can only use devices and actions this token has itself.",
            "review",
            false
        ),
        e(
            "tokens:manage",
            "Manage tokens",
            "Create and revoke tokens, never with more access than its own.",
            "high",
            false
        ),
        e(
            "mcp",
            "Use the MCP endpoint",
            "Lets an AI agent connect. What it can do is still limited by the other permissions.",
            "low",
            false
        ),
        e("admin", "Full admin", "Everything, including security settings.", "high", false),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(s: &[&str]) -> ScopeSet {
        ScopeSet::parse_all(s).unwrap()
    }

    #[test]
    fn parse_roundtrip_and_reject() {
        for s in [
            "states:read:*",
            "states:read:light.*",
            "states:read:sensor.kitchen_temp",
            "services:call:light",
            "services:call:light.turn_on",
            "services:call:*",
            "events:subscribe:state_changed",
            "events:fire:my_*",
            "admin",
            "mcp",
            "tokens:manage",
        ] {
            assert_eq!(Scope::parse(s).unwrap().to_string(), s);
        }
        for bad in [
            "states:read:",
            "states:read:*.light",
            "states:read:Light.X",
            "services:call:li ght",
            "root",
            "services:call:light.*",
            "states:read:a*b*",
        ] {
            assert!(Scope::parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn entity_and_service_checks() {
        let s = set(&["states:read:light.*", "services:call:light"]);
        assert!(s.can_read_entity("light.kitchen"));
        assert!(!s.can_read_entity("lock.front_door"));
        assert!(s.can_call("light", "turn_on"));
        assert!(!s.can_call("lock", "unlock"));
        assert!(!s.reads_all_entities());
        let one = set(&["services:call:light.turn_on"]);
        assert!(one.can_call("light", "turn_on") && !one.can_call("light", "turn_off"));
    }

    #[test]
    fn covers_prevents_escalation() {
        let parent = set(&["states:read:light.*", "services:call:light", "tokens:manage"]);
        assert!(parent.covers_all(&set(&["states:read:light.kitchen", "services:call:light.turn_on"])).is_ok());
        assert!(parent.covers_all(&set(&["states:read:light.k*"])).is_ok());
        assert!(parent.covers_all(&set(&["states:read:*"])).is_err());
        assert!(parent.covers_all(&set(&["states:read:light*"])).is_err(), "light* matches lightning.x too");
        assert!(parent.covers_all(&set(&["services:call:*"])).is_err());
        assert!(parent.covers_all(&set(&["admin"])).is_err());
        assert!(ScopeSet::admin().covers_all(&set(&["admin", "services:call:*"])).is_ok());
        assert!(set(&["plugins:manage"]).covers_all(&set(&["plugins:read"])).is_ok());
    }

    #[test]
    fn subscribe_rules() {
        let reader = set(&["states:read:light.*"]);
        assert!(reader.can_subscribe("state_changed"));
        assert!(!reader.can_subscribe("call_service"));
        assert!(!reader.can_subscribe_all());
        assert!(set(&["registry:read"]).can_subscribe("entity_registry_updated"));
        assert!(set(&["events:subscribe:zha_*"]).can_subscribe("zha_event"));
    }

    #[test]
    fn needs() {
        let s = set(&["states:read:light.*", "mcp"]);
        assert!(s.satisfies(Need::StatesRead) && s.satisfies(Need::Mcp) && s.satisfies(Need::Authenticated));
        assert!(!s.satisfies(Need::ServicesCall) && !s.satisfies(Need::Admin) && !s.satisfies(Need::TokensManage));
        assert!(ScopeSet::admin().satisfies(Need::Admin));
    }

    #[test]
    fn dashboard_scopes() {
        assert_eq!(Scope::parse("dashboard:home").unwrap(), Scope::Dashboard { id: "home".into(), control: false });
        assert_eq!(Scope::parse("dashboard:wall-tablet:control").unwrap().to_string(), "dashboard:wall-tablet:control");
        for bad in ["dashboard:", "dashboard:Home", "dashboard:a b", "dashboard:x:admin"] {
            assert!(Scope::parse(bad).is_err(), "{bad} should be rejected");
        }
        assert!(set(&["dashboards:read"]).covers_all(&set(&["dashboard:home:control"])).is_ok());
        assert!(set(&["dashboard:home:control"]).covers_all(&set(&["dashboard:home"])).is_ok());
        assert!(set(&["dashboard:home"]).covers_all(&set(&["dashboard:home:control"])).is_err());
        assert!(set(&["dashboard:home"]).covers_all(&set(&["dashboard:other"])).is_err());
        assert!(
            set(&["dashboard:home"]).covers_all(&set(&["dashboards:read"])).is_err(),
            "a link never reads every dashboard"
        );
        let link = set(&["dashboard:home"]);
        assert!(link.is_share() && link.satisfies(Need::DashboardsRead) && !link.satisfies(Need::ServicesCall));
        assert_eq!(link.shared_dashboards(), vec!["home"]);
    }

    #[test]
    fn share_links_see_positions_only_on_map_cards() {
        let mut g = ShareGrant { dashboards: vec![("home".into(), false)], ..Default::default() };
        g.merge(ShareGrant { places: ["person.alex".to_owned()].into(), ..Default::default() });
        let link = ScopeSet::new(vec![Scope::parse("states:read:person.alex").unwrap()]).with_share(g);
        let mut st = json!({"state": "home", "attributes": {"friendly_name": "Sam", "latitude": 1.0, "longitude": 2.0, "gps_accuracy": 5}});
        link.redact_state_json("person.sam", &mut st);
        assert_eq!(st["attributes"], json!({"friendly_name": "Sam"}));
        let mut on_map = json!({"a": {"latitude": 1.0}});
        link.redact_state_json("person.alex", &mut on_map);
        assert_eq!(on_map["a"]["latitude"], 1.0, "a map card shows where Alex is");
        assert!(!set(&["states:read:person.sam"]).hides_position("person.sam"), "only share links lose positions");
        assert!(set(&["dashboard:home"]).hides_position("person.sam"), "an unexpanded link hides everything");
    }

    #[test]
    fn share_grant_verdicts() {
        let mut g = ShareGrant { dashboards: vec![("home".into(), true)], has_pin: true, ..Default::default() };
        g.allow("light.turn_on", "light.kitchen", false);
        let mut other = ShareGrant {
            dashboards: vec![("porch".into(), false), ("home".into(), true)],
            has_pin: true,
            ..Default::default()
        };
        other.allow("lock.unlock", "lock.front_door", true);
        other.allow("light.turn_on", "light.kitchen", false);
        g.merge(other);
        assert_eq!(g.dashboards, vec![("home".into(), true), ("porch".into(), false)]);
        assert!(g.control());
        let s = ScopeSet::new(vec![]).with_share(g.clone());
        assert!(s.can_call("light", "turn_on") && !s.can_call("light", "turn_off"));
        assert_eq!(g.verdict("light.turn_on", &["light.kitchen".into()]), ShareVerdict::Allowed);
        assert_eq!(g.verdict("light.turn_on", &["light.kitchen".into(), "light.hall".into()]), ShareVerdict::Refused);
        assert_eq!(g.verdict("light.turn_on", &[]), ShareVerdict::Refused, "a link always names its targets");
        assert_eq!(g.verdict("lock.unlock", &["lock.front_door".into()]), ShareVerdict::NeedsPin);
        assert_eq!(g.verdict("lock.lock", &["lock.front_door".into()]), ShareVerdict::Refused);
    }

    #[test]
    fn risks() {
        assert_eq!(Scope::parse("services:call:lock").unwrap().risk(), Risk::High);
        assert_eq!(Scope::parse("states:read:light.*").unwrap().risk(), Risk::Low);
        assert_eq!(Scope::parse("states:read:*").unwrap().risk(), Risk::Review);
        assert_eq!(Scope::parse("events:subscribe:state_changed").unwrap().risk(), Risk::Low);
        assert_eq!(Scope::parse("events:subscribe:call_service").unwrap().risk(), Risk::Low);
        assert_eq!(Scope::parse("events:subscribe:zha_event").unwrap().risk(), Risk::Review);
        assert_eq!(Scope::parse("events:subscribe:*").unwrap().risk(), Risk::Review);
    }
}
