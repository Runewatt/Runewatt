//! What the bridge mirrors and offers, and how Home Assistant's records become Runewatt's.
//! Pure functions, tested without a server.

use runewatt_core::registry::EntityRegistration;
use serde::Deserialize;
use serde_json::{Map, Value};

/// The platform (and device identifier domain) of everything the bridge mirrors.
pub const PLATFORM: &str = "ha_bridge";

/// Domains whose actions restart, update or reach outside Home Assistant itself. A pattern
/// with a wildcard in its domain (`*`, `*.restart`) never offers them; naming the domain
/// (`homeassistant.restart`, `shell_command.*`) does.
pub const RISKY_DOMAINS: &[&str] = &[
    "homeassistant",
    "hassio",
    "backup",
    "recorder",
    "logger",
    "system_log",
    "shell_command",
    "python_script",
    "pyscript",
    "rest_command",
    "command_line",
    "update",
    "frontend",
    "cloud",
];

/// `*` matches any run of characters (including none). Case-insensitive.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.trim().to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// One entry of Home Assistant's `config/entity_registry/list`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HaEntity {
    pub entity_id: String,
    pub platform: String,
    pub device_id: Option<String>,
    pub area_id: Option<String>,
    pub entity_category: Option<String>,
    pub hidden_by: Option<String>,
}

/// One entry of Home Assistant's `config/device_registry/list`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HaDevice {
    pub id: String,
    pub area_id: Option<String>,
    pub name: Option<String>,
    pub name_by_user: Option<String>,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub model_id: Option<String>,
    pub sw_version: Option<String>,
    pub hw_version: Option<String>,
    pub serial_number: Option<String>,
}

/// One entry of Home Assistant's `config/area_registry/list`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HaArea {
    pub area_id: String,
    pub name: String,
}

/// Whether the bridge mirrors `entity_id`. `reg` is its Home Assistant registry entry, when
/// the token may read the registry.
pub fn mirrors(
    include: &[String],
    exclude: &[String],
    diagnostic: bool,
    entity_id: &str,
    reg: Option<&HaEntity>,
) -> bool {
    if !include.iter().any(|p| glob(p, entity_id)) || exclude.iter().any(|p| glob(p, entity_id)) {
        return false;
    }
    match reg {
        // A Runewatt on the other side that mirrors this one: mirroring back would echo forever.
        Some(r) if r.platform == PLATFORM => false,
        Some(r) if !diagnostic && r.entity_category.is_some() => false,
        _ => true,
    }
}

/// Whether the bridge offers Home Assistant's `domain.service` as a Runewatt action.
pub fn offers_action(patterns: &[String], domain: &str, service: &str) -> bool {
    let name = format!("{domain}.{service}");
    let risky = RISKY_DOMAINS.contains(&domain);
    patterns.iter().any(|p| glob(p, &name) && !(risky && p.split('.').next().unwrap_or_default().contains('*')))
}

/// The WebSocket address for an address typed in Settings (`http://homeassistant.local:8123`,
/// a reverse-proxied `https://example.com/ha`, or the WebSocket address itself).
pub fn websocket_url(input: &str) -> Result<String, String> {
    let input = input.trim();
    let mut u = url::Url::parse(input)
        .map_err(|_| format!("{input:?} isn't an address such as http://homeassistant.local:8123"))?;
    let scheme = match u.scheme() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        other => return Err(format!("{other}:// isn't supported; use http:// or https://")),
    };
    u.set_scheme(scheme).map_err(|_| "can't use that address".to_string())?;
    if u.host_str().is_none_or(str::is_empty) {
        return Err("the address needs a host name".into());
    }
    u.set_query(None);
    u.set_fragment(None);
    let path = u.path().trim_end_matches('/').to_owned();
    if !path.ends_with("/api/websocket") {
        u.set_path(&format!("{path}/api/websocket"));
    }
    Ok(u.to_string())
}

fn str_attr(attrs: &Map<String, Value>, k: &str) -> Option<String> {
    attrs.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The Runewatt registration for a mirrored entity. Its unique id is Home Assistant's entity id,
/// and it asks for the same entity id in Runewatt, so automations and dashboards written for
/// Home Assistant keep working.
pub fn registration(
    ha_id: &str,
    attrs: &Map<String, Value>,
    reg: Option<&HaEntity>,
    device_id: Option<String>,
) -> Option<EntityRegistration> {
    let (domain, object_id) = ha_id.split_once('.')?;
    Some(EntityRegistration {
        domain: domain.to_owned(),
        platform: PLATFORM.to_owned(),
        unique_id: ha_id.to_owned(),
        suggested_object_id: Some(object_id.to_owned()),
        original_name: str_attr(attrs, "friendly_name"),
        original_icon: str_attr(attrs, "icon"),
        original_device_class: str_attr(attrs, "device_class"),
        unit_of_measurement: str_attr(attrs, "unit_of_measurement"),
        supported_features: attrs.get("supported_features").and_then(Value::as_u64).unwrap_or(0),
        entity_category: reg.and_then(|r| r.entity_category.clone()),
        device_id,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn globs() {
        assert!(glob("*", "light.kitchen"));
        assert!(glob("light.*", "light.kitchen"));
        assert!(!glob("light.*", "switch.kitchen"));
        assert!(glob("sensor.*_temperature", "sensor.living_room_temperature"));
        assert!(!glob("sensor.*_temperature", "sensor.living_room_humidity"));
        assert!(glob("input_*.*", "input_boolean.guest_mode"));
        assert!(glob("Light.Kitchen", "light.kitchen"));
        assert!(glob("light.kitchen", "light.kitchen"));
        assert!(!glob("light.kitchen", "light.kitchen_2"));
        assert!(glob("*kitchen*", "light.kitchen_2"));
        assert!(!glob("", "light.kitchen"));
    }

    #[test]
    fn what_is_mirrored() {
        let all = v(&["*"]);
        let none: Vec<String> = vec![];
        let zones = v(&["zone.*"]);
        assert!(mirrors(&all, &zones, false, "light.kitchen", None));
        assert!(!mirrors(&all, &zones, false, "zone.home", None));
        assert!(!mirrors(&none, &none, false, "light.kitchen", None));
        assert!(!mirrors(&v(&["light.*"]), &none, false, "switch.fan", None));
        let diag = HaEntity {
            entity_id: "sensor.rssi".into(),
            platform: "zha".into(),
            entity_category: Some("diagnostic".into()),
            ..Default::default()
        };
        assert!(!mirrors(&all, &none, false, "sensor.rssi", Some(&diag)));
        assert!(mirrors(&all, &none, true, "sensor.rssi", Some(&diag)));
        let echo = HaEntity { entity_id: "light.x".into(), platform: PLATFORM.into(), ..Default::default() };
        assert!(!mirrors(&all, &none, true, "light.x", Some(&echo)));
    }

    #[test]
    fn risky_actions_need_their_exact_name() {
        let defaults = v(&["notify.*", "script.*"]);
        assert!(offers_action(&defaults, "notify", "mobile_app_phone"));
        assert!(!offers_action(&defaults, "light", "turn_on"));
        let everything = v(&["*"]);
        assert!(offers_action(&everything, "tts", "speak"));
        assert!(!offers_action(&everything, "homeassistant", "restart"));
        assert!(!offers_action(&v(&["*.restart"]), "homeassistant", "restart"));
        assert!(!offers_action(&v(&["*_command.*"]), "shell_command", "x"));
        assert!(offers_action(&v(&["shell_command.*"]), "shell_command", "x"));
        assert!(offers_action(&v(&["homeassistant.restart"]), "homeassistant", "restart"));
        assert!(offers_action(&v(&["homeassistant.*"]), "homeassistant", "restart"));
    }

    #[test]
    fn addresses() {
        assert_eq!(
            websocket_url("http://homeassistant.local:8123").unwrap(),
            "ws://homeassistant.local:8123/api/websocket"
        );
        assert_eq!(
            websocket_url("http://homeassistant.local:8123/").unwrap(),
            "ws://homeassistant.local:8123/api/websocket"
        );
        assert_eq!(websocket_url(" https://example.com/ha/ ").unwrap(), "wss://example.com/ha/api/websocket");
        assert_eq!(websocket_url("wss://example.com/api/websocket").unwrap(), "wss://example.com/api/websocket");
        assert_eq!(
            websocket_url("http://10.0.0.5:8123/lovelace?x=1").unwrap(),
            "ws://10.0.0.5:8123/lovelace/api/websocket"
        );
        assert!(websocket_url("homeassistant.local").is_err());
        assert!(websocket_url("ftp://x").is_err());
    }

    #[test]
    fn registrations_keep_the_entity_id() {
        let attrs =
            json!({"friendly_name": "Kitchen", "icon": "mdi:lamp", "supported_features": 44, "device_class": ""});
        let r = registration("light.kitchen", attrs.as_object().unwrap(), None, Some("dev".into())).unwrap();
        assert_eq!(
            (r.domain.as_str(), r.platform.as_str(), r.unique_id.as_str()),
            ("light", PLATFORM, "light.kitchen")
        );
        assert_eq!(r.suggested_object_id.as_deref(), Some("kitchen"));
        assert_eq!(r.original_name.as_deref(), Some("Kitchen"));
        assert_eq!(r.original_icon.as_deref(), Some("mdi:lamp"));
        assert_eq!(r.original_device_class, None);
        assert_eq!(r.supported_features, 44);
        assert_eq!(r.device_id.as_deref(), Some("dev"));
        assert!(registration("nodot", attrs.as_object().unwrap(), None, None).is_none());
    }
}
