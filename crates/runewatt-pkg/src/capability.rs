//! Capability strings.
//!
//! Every plugin gets a small baseline for free: logging, clock/timers, its own
//! storage namespace, its config, registering/updating/removing *its own*
//! entities, registering services under *its own* declared domains, and firing
//! events prefixed with its own domain. Everything else must be requested in the
//! manifest (with a human-readable reason) and approved by the user:
//!
//! | capability                         | grants |
//! |------------------------------------|--------|
//! | `entities:read:<glob>`             | read state of matching non-owned entities (`entities:read:*` = all) |
//! | `services:call:<domain>`           | call any service in `<domain>` (`*` = any domain) |
//! | `services:call:<domain>.<service>` | call one service |
//! | `events:subscribe:<glob>`          | receive matching events (`state_changed`, `*`, ...) |
//! | `events:fire:<glob>`               | fire matching event types outside the plugin's own domains |
//! | `network:http`                     | outbound HTTP to hosts in `network.allow` |
//! | `lan:...`                          | LAN access through the `runewatt:lan` extension (see [`crate::lan`]) |
//! | `ble:...`                          | Bluetooth LE through the `runewatt:ble` extension (see [`crate::ble`]) |
//! | `dev:serial:...`                   | serial ports through the `runewatt:serial` extension (see [`crate::serial`]) |
//! | `backups:store`                    | keep off-site backup copies through the `runewatt:backup` extension |
//!
//! There is deliberately no capability to write another plugin's entities: to
//! change something you don't own, call a service, as HA automations do.

use crate::ble::BleCapability;
use crate::lan::LanCapability;
use crate::serial::SerialCapability;
use crate::util::glob_match;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Capability {
    EntitiesRead(String),
    ServicesCall {
        domain: String,
        service: Option<String>,
    },
    EventsSubscribe(String),
    EventsFire(String),
    NetworkHttp,
    /// `lan:*`, usable only with the `runewatt:lan@0.1.0` extension (`lan:udp*` with `runewatt:udp@0.1.0`).
    Lan(LanCapability),
    /// `ble:*`, usable only with the `runewatt:ble@0.1.0` extension.
    Ble(BleCapability),
    /// `dev:serial:*`, usable only with the `runewatt:serial@0.1.0` extension.
    Serial(SerialCapability),
    /// `backups:store`, usable only with the `runewatt:backup@0.1.0` extension: Runewatt may
    /// keep its off-site backup copies with this plugin.
    BackupsStore,
}

/// The extension that keeps off-site backup copies (`wit/backup/v0.1.0`).
pub const BACKUP_EXTENSION: &str = "runewatt:backup@0.1.0";
/// The capability a backup storage plugin requests.
pub const BACKUPS_STORE: &str = "backups:store";
/// The domain the host's backup storage calls use; no plugin may register services there.
pub const BACKUP_DOMAIN: &str = "runewatt_backup";

/// Consent risk tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Low,
    Review,
    High,
}

/// Event types owned by the core (or by core integrations). A plugin may never
/// fire these as "own-domain" events; doing so would let it spoof service
/// calls, registry changes or state changes to automations and audit logs.
pub fn is_core_event(event_type: &str) -> bool {
    const EXACT: &[&str] = &[
        "call_service",
        "state_changed",
        "state_reported",
        "service_registered",
        "service_removed",
        "component_loaded",
        "core_config_updated",
        "homeassistant_start",
        "homeassistant_started",
        "homeassistant_stop",
        "homeassistant_final_write",
        "homeassistant_close",
        "logbook_entry",
        "automation_triggered",
        "automation_reloaded",
        "script_started",
        "themes_updated",
        "panels_updated",
        "user_added",
        "user_updated",
        "user_removed",
        "lovelace_updated",
        "persistent_notifications_updated",
        "data_entry_flow_progressed",
        "config_entry_discovered",
        "labs_updated",
        "repairs_issue_registry_updated",
    ];
    const PREFIXES: &[&str] = &[
        "homeassistant_",
        "runewatt_",
        "state_",
        "service_",
        "call_",
        "component_",
        "core_",
        "user_",
        "automation_",
        "script_",
        "config_entry_",
        "data_entry_flow_",
        "device_registry_",
        "entity_registry_",
        "area_registry_",
        "floor_registry_",
        "label_registry_",
    ];
    EXACT.contains(&event_type)
        || PREFIXES.iter().any(|p| event_type.starts_with(p))
        || event_type.ends_with("_registry_updated")
}

/// A capability as requested in a manifest: the capability plus why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityRequest {
    pub capability: String,
    pub reason: String,
    /// Whether this permission can be declined without disabling the integration.
    #[serde(default = "optional_by_default", skip_serializing_if = "is_optional")]
    pub optional: bool,
}

fn is_optional(value: &bool) -> bool {
    *value
}

fn optional_by_default() -> bool {
    true
}

fn valid_pattern(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '*' | '-'))
}

fn valid_ident(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl FromStr for Capability {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || format!("unknown or malformed capability {s:?}");
        if s == "network:http" {
            return Ok(Capability::NetworkHttp);
        }
        if s == BACKUPS_STORE {
            return Ok(Capability::BackupsStore);
        }
        if let Some(rest) = s.strip_prefix("lan:") {
            return LanCapability::parse(rest).map(Capability::Lan);
        }
        if let Some(rest) = s.strip_prefix("ble:") {
            return BleCapability::parse(rest).map(Capability::Ble);
        }
        if let Some(rest) = s.strip_prefix(crate::serial::PREFIX) {
            return SerialCapability::parse(rest).map(Capability::Serial);
        }
        let (kind, arg) = s.rsplit_once(':').ok_or_else(bad)?;
        match kind {
            "entities:read" if valid_pattern(arg) => Ok(Capability::EntitiesRead(arg.into())),
            "events:subscribe" if valid_pattern(arg) => Ok(Capability::EventsSubscribe(arg.into())),
            "events:fire" if valid_pattern(arg) => Ok(Capability::EventsFire(arg.into())),
            "services:call" => {
                if arg == "*" {
                    return Ok(Capability::ServicesCall { domain: "*".into(), service: None });
                }
                match arg.split_once('.') {
                    Some((d, svc)) if valid_ident(d) && valid_ident(svc) => {
                        Ok(Capability::ServicesCall { domain: d.into(), service: Some(svc.into()) })
                    }
                    None if valid_ident(arg) => Ok(Capability::ServicesCall { domain: arg.into(), service: None }),
                    _ => Err(bad()),
                }
            }
            _ => Err(bad()),
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Capability::EntitiesRead(p) => write!(f, "entities:read:{p}"),
            Capability::ServicesCall { domain, service: None } => write!(f, "services:call:{domain}"),
            Capability::ServicesCall { domain, service: Some(s) } => write!(f, "services:call:{domain}.{s}"),
            Capability::EventsSubscribe(p) => write!(f, "events:subscribe:{p}"),
            Capability::EventsFire(p) => write!(f, "events:fire:{p}"),
            Capability::NetworkHttp => write!(f, "network:http"),
            Capability::Lan(l) => l.fmt(f),
            Capability::Ble(b) => b.fmt(f),
            Capability::Serial(c) => c.fmt(f),
            Capability::BackupsStore => f.write_str(BACKUPS_STORE),
        }
    }
}

impl Capability {
    /// Human-readable explanation for consent screens.
    pub fn describe(&self) -> String {
        match self {
            Capability::EntitiesRead(p) if p == "*" => "Read the state of every entity in your home".into(),
            Capability::EntitiesRead(p) => format!("Read the state of entities matching `{p}`"),
            Capability::ServicesCall { domain, .. } if domain == "*" => "Call ANY service (control any device)".into(),
            Capability::ServicesCall { domain, service: None } => format!("Call any `{domain}` service"),
            Capability::ServicesCall { domain, service: Some(s) } => format!("Call the `{domain}.{s}` service"),
            Capability::EventsSubscribe(p) if p == "*" => "Receive every event on the event bus".into(),
            Capability::EventsSubscribe(p) => format!("Receive `{p}` events"),
            Capability::EventsFire(p) => format!("Fire `{p}` events"),
            Capability::NetworkHttp => {
                "Make HTTPS requests to the listed hosts, send email through them, and keep connections open".into()
            }
            Capability::Lan(l) => l.describe(),
            Capability::Ble(b) => b.describe(),
            Capability::Serial(c) => c.describe(),
            Capability::BackupsStore => "Keep copies of your backups, encrypted so it can't open them".into(),
        }
    }

    /// Whether this capability is considered high-risk for UI warnings.
    pub fn is_sensitive(&self) -> bool {
        self.risk() == Risk::High
    }

    /// Risk tier shown at consent time.
    ///
    /// * `High`: reads everything / can act on security devices / sees secrets.
    /// * `Review`: meaningful but scoped.
    /// * `Low`: everything else.
    ///
    /// Hearing `state_changed`, `state_reported` and `call_service` is `Low`: the host filters
    /// them to entities the plugin owns or may read, and removes codes and PINs from actions
    /// (`runewatt_api::event_filter`), so they reveal nothing its `entities:read` grants don't,
    /// and those are rated on their own. Other events go out as whoever fired them wrote them,
    /// so a named one, or `*` (which only adds other events for a plugin that reads
    /// everything), is `Review`.
    pub fn risk(&self) -> Risk {
        // Security devices, the whole house, and what runs whatever the user set up: a scene,
        // script or automation may unlock a door the plugin was never granted.
        const SENSITIVE_SERVICE_DOMAINS: &[&str] = &[
            "*",
            "lock",
            "alarm_control_panel",
            "cover",
            "camera",
            "valve",
            "siren",
            "homeassistant",
            "runewatt",
            "scene",
            "script",
            "automation",
            "shell_command",
            "python_script",
            "pyscript",
        ];
        const FILTERED_EVENTS: &[&str] = &["state_changed", "call_service", "state_reported"];
        match self {
            Capability::EntitiesRead(p) if p == "*" || p.starts_with('*') => Risk::High,
            Capability::EntitiesRead(p)
                if crate::manifest::SENSITIVE_ENTITY_DOMAINS.iter().any(|d| glob_match(p, &format!("{d}.x"))) =>
            {
                Risk::High
            }
            Capability::EntitiesRead(_) => Risk::Review,
            Capability::ServicesCall { domain, .. } if SENSITIVE_SERVICE_DOMAINS.contains(&domain.as_str()) => {
                Risk::High
            }
            Capability::ServicesCall { .. } => Risk::Review,
            Capability::EventsSubscribe(p) if FILTERED_EVENTS.contains(&p.as_str()) => Risk::Low,
            Capability::EventsSubscribe(_) => Risk::Review,
            Capability::EventsFire(p) if p.contains('*') || is_core_event(p) => Risk::High,
            Capability::EventsFire(_) => Risk::Review,
            Capability::NetworkHttp => Risk::Review,
            Capability::Lan(l) => l.risk(),
            Capability::Ble(b) => b.risk(),
            Capability::Serial(c) => c.risk(),
            Capability::BackupsStore => Risk::Review,
        }
    }

    pub fn allows_read(&self, entity_id: &str) -> bool {
        matches!(self, Capability::EntitiesRead(p) if glob_match(p, entity_id))
    }

    pub fn allows_call(&self, domain: &str, service: &str) -> bool {
        match self {
            Capability::ServicesCall { domain: d, service: s } => {
                (d == "*" || d == domain) && s.as_deref().is_none_or(|s| s == service)
            }
            _ => false,
        }
    }

    pub fn allows_subscribe(&self, event_type: &str) -> bool {
        matches!(self, Capability::EventsSubscribe(p) if glob_match(p, event_type))
    }

    pub fn allows_fire(&self, event_type: &str) -> bool {
        matches!(self, Capability::EventsFire(p) if glob_match(p, event_type))
    }

    pub fn as_lan(&self) -> Option<&LanCapability> {
        match self {
            Capability::Lan(l) => Some(l),
            _ => None,
        }
    }

    pub fn as_ble(&self) -> Option<&BleCapability> {
        match self {
            Capability::Ble(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_serial(&self) -> Option<&SerialCapability> {
        match self {
            Capability::Serial(c) => Some(c),
            _ => None,
        }
    }

    /// The extension a manifest must declare to use this capability, if any.
    pub fn extension(&self) -> Option<&'static str> {
        match self {
            Capability::Lan(l) => Some(l.extension()),
            Capability::Ble(_) => Some(crate::ble::EXTENSION),
            Capability::Serial(_) => Some(crate::serial::EXTENSION),
            Capability::BackupsStore => Some(BACKUP_EXTENSION),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_roundtrip() {
        for s in [
            "entities:read:*",
            "entities:read:sensor.*",
            "services:call:light",
            "services:call:light.turn_on",
            "services:call:*",
            "events:subscribe:state_changed",
            "events:fire:my_event",
            "network:http",
            "lan:tcp:{config.host}:20554",
            "lan:discover:ssdp:urn:schemas-upnp-org:device:ZonePlayer:1",
            "backups:store",
        ] {
            let c: Capability = s.parse().unwrap();
            assert_eq!(c.to_string(), s);
        }
        let store: Capability = "backups:store".parse().unwrap();
        assert_eq!((store.extension(), store.risk()), (Some(BACKUP_EXTENSION), Risk::Review));
        assert!("backups:read".parse::<Capability>().is_err());
        assert!("services:call:Light".parse::<Capability>().is_err());
        assert!("filesystem:read:/".parse::<Capability>().is_err());
        assert!("entities:write:*".parse::<Capability>().is_err());
    }

    #[test]
    fn risk_tiers_and_core_events() {
        let r = |s: &str| s.parse::<Capability>().unwrap().risk();
        // Filtered to what it may read, codes removed: no more than its entities:read grants.
        assert_eq!(r("events:subscribe:state_changed"), Risk::Low);
        assert_eq!(r("events:subscribe:state_reported"), Risk::Low);
        assert_eq!(r("events:subscribe:call_service"), Risk::Low);
        assert_eq!(r("events:subscribe:my_plugin_event"), Risk::Review);
        assert_eq!(r("events:subscribe:*"), Risk::Review);
        assert_eq!(r("services:call:lock"), Risk::High);
        assert_eq!(r("services:call:cover.open_cover"), Risk::High);
        assert_eq!(r("services:call:light"), Risk::Review);
        for indirect in ["services:call:scene", "services:call:script.turn_on", "services:call:automation.trigger"] {
            assert_eq!(r(indirect), Risk::High, "{indirect}");
        }
        assert_eq!(r("entities:read:*"), Risk::High);
        assert_eq!(r("entities:read:lock.*"), Risk::High);
        assert_eq!(r("entities:read:sensor.*"), Risk::Review);
        assert_eq!(r("events:fire:call_service"), Risk::High);
        for e in
            ["call_service", "entity_registry_updated", "service_registered", "homeassistant_stop", "state_changed"]
        {
            assert!(is_core_event(e), "{e}");
        }
        assert!(!is_core_event("virtual_thermostat_mode_changed"));
    }

    #[test]
    fn matching() {
        let c: Capability = "services:call:light".parse().unwrap();
        assert!(c.allows_call("light", "turn_on"));
        assert!(!c.allows_call("lock", "unlock"));
        let c: Capability = "services:call:light.turn_on".parse().unwrap();
        assert!(!c.allows_call("light", "turn_off"));
    }
}
