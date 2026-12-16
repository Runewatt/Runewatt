//! What the Schlage cloud (`api.allegion.yonomi.cloud/v1`) sends, read into plain values. Field
//! names and codes follow the open `pyschlage` library; nothing here has been checked against
//! a real account.
use lock_common::{Activity, clip, parse_iso};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

/// The id fields a log uses for "nobody".
const NOBODY: &str = "ffffffff-ffff-ffff-ffff-ffffffffffff";
/// Model prefixes (`devicetypeId`) of locks on Wi-Fi themselves; others go through a bridge.
const WIFI_TYPES: [&str; 9] = ["be459", "be489", "be499", "fe789", "be889", "gselent", "gselsec", "sselent", "sselsec"];
/// Locks per account, at most.
const MAX_LOCKS: usize = 32;

/// An id that is safe to put in a URL path.
pub fn safe_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(|s| clip(s, 120))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub model: Option<String>,
    pub type_id: String,
    pub connected: bool,
    pub state: &'static str,
    pub battery: Option<u8>,
    pub firmware: Option<String>,
    pub serial: Option<String>,
    /// The key a bridged lock's commands carry.
    pub cat: Option<String>,
    /// People with access to the lock: identity id to name.
    pub users: BTreeMap<String, String>,
    /// How many access codes the lock holds, at most.
    pub max_codes: u64,
}

impl Device {
    /// The lock is on Wi-Fi itself (its state is written directly) rather than behind a bridge.
    pub fn wifi(&self) -> bool {
        WIFI_TYPES.iter().any(|p| self.type_id.starts_with(p))
    }
}

/// `attributes.lockState`: 0 unlocked, 1 locked, 2 jammed, 4 motor jammed, 5 passage mode
/// (unlocked), 6 deadlocked.
pub fn lock_state(v: Option<i64>) -> &'static str {
    match v {
        Some(0 | 5) => "unlocked",
        Some(1 | 6) => "locked",
        Some(2 | 4) => "jammed",
        _ => "unknown",
    }
}

pub fn device(v: &Value) -> Option<Device> {
    let id = text(v, "deviceId").filter(|s| safe_id(s))?;
    let a = v.get("attributes").cloned().unwrap_or(Value::Null);
    let users = v
        .get("users")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter().filter_map(|u| Some((text(u, "identityId")?, text(u, "friendlyName")?))).take(100).collect()
        })
        .unwrap_or_default();
    Some(Device {
        name: text(v, "name").unwrap_or_else(|| "Schlage lock".into()),
        model: text(v, "modelName"),
        type_id: text(v, "devicetypeId").unwrap_or_default().to_ascii_lowercase(),
        connected: v.get("connected").and_then(Value::as_bool).unwrap_or(false),
        state: lock_state(a.get("lockState").and_then(Value::as_i64)),
        battery: a.get("batteryLevel").and_then(Value::as_u64).filter(|b| *b <= 100).map(|b| b as u8),
        firmware: text(v, "mainFirmwareVersion"),
        serial: text(v, "serialNumber"),
        cat: text(v, "CAT"),
        users,
        max_codes: a.get("maxUserCodes").and_then(Value::as_u64).filter(|n| (1..=250).contains(n)).unwrap_or(30),
        id,
    })
}

/// `GET devices?archetype=lock`.
pub fn devices(v: &Value) -> Vec<Device> {
    v.as_array().map(|l| l.iter().filter_map(device).take(MAX_LOCKS).collect()).unwrap_or_default()
}

/// Access code names by id, from `GET devices/{id}/storage/accesscode`. The codes themselves
/// are in the same reply and are never read.
pub fn code_names(v: &Value) -> BTreeMap<String, String> {
    v.as_array()
        .map(|l| {
            l.iter().filter_map(|c| Some((text(c, "accesscodeId")?, text(c, "friendlyName")?))).take(250).collect()
        })
        .unwrap_or_default()
}

/// What a log event code means: (action, words, how).
fn event(code: i64) -> Option<(&'static str, &'static str, Option<&'static str>)> {
    let locked = |m| Some(("locked", "Locked", Some(m)));
    let unlocked = |m| Some(("unlocked", "Unlocked", Some(m)));
    match code {
        1 | 64 => locked("keypad"),
        2 => unlocked("keypad"),
        3 => locked("thumbturn"),
        4 => unlocked("thumbturn"),
        5 => locked("one-touch"),
        6 | 65 => locked("app"),
        7 => unlocked("app"),
        8 | 47 => locked("schedule"),
        9 => unlocked("schedule"),
        25 => locked("remote"),
        26 => unlocked("remote"),
        52 => unlocked("Apple key"),
        53 => locked("Apple key"),
        59 => locked("ultra-wideband"),
        60 => unlocked("ultra-wideband"),
        66 | 74 => locked("key fob"),
        67 => locked("NFC"),
        68 => unlocked("inside button"),
        69 => locked("inside button"),
        70 => unlocked("inside lever"),
        75 => unlocked("key fob"),
        76 => unlocked("key"),
        81 | 83 => locked("linked lock"),
        82 => unlocked("linked lock"),
        10 | 54..=56 => Some(("jammed", "Jammed", None)),
        11 => Some(("keypad_disabled", "Keypad disabled after wrong codes", None)),
        12 => Some(("forced_entry", "Forced entry detected", None)),
        _ => None,
    }
}

fn who(v: &Value, key: &str) -> Option<String> {
    text(v, key).filter(|s| !s.eq_ignore_ascii_case(NOBODY))
}

/// Whether a log reply names an access code that `known` doesn't.
pub fn unknown_codes(v: &Value, known: &BTreeMap<String, String>) -> bool {
    v.as_array().is_some_and(|l| {
        l.iter().filter_map(|e| who(e.get("message")?, "keypadUuid")).any(|id| !known.contains_key(&id))
    })
}

/// `GET devices/{id}/logs`: lock operations, jams, forced entry and a disabled keypad, with the
/// person's name when the lock's users or access codes give one.
pub fn logs(v: &Value, users: &BTreeMap<String, String>, codes: &BTreeMap<String, String>) -> Vec<Activity> {
    let Some(list) = v.as_array() else { return vec![] };
    list.iter()
        .take(100)
        .filter_map(|e| {
            let created = text(e, "createdAt")?;
            let time_ms = parse_iso(&created)?;
            let m = e.get("message").filter(|m| m.is_object())?;
            let code = m.get("eventCode").and_then(Value::as_i64)?;
            let (action, label, method) = event(code)?;
            let person = who(m, "keypadUuid")
                .and_then(|id| codes.get(&id).cloned())
                .or_else(|| who(m, "accessorUuid").and_then(|id| users.get(&id).cloned()));
            Some(Activity {
                id: format!("{created}#{code}"),
                time_ms,
                action: action.into(),
                label: label.into(),
                person,
                method: method.map(str::to_owned),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock() -> Value {
        json!({
            "deviceId": "dev-1", "name": "Front door", "modelName": "Encode Plus", "devicetypeId": "be499wb",
            "connected": true, "CAT": "cat-1", "serialNumber": "SN1", "mainFirmwareVersion": "10.0.1",
            "attributes": { "lockState": 1, "batteryLevel": 87, "maxUserCodes": 100 },
            "users": [ { "identityId": "u-1", "friendlyName": "Anna", "email": "anna@example.com" }, { "identityId": "u-2" } ],
        })
    }

    #[test]
    fn reads_a_lock() {
        let d = device(&lock()).unwrap();
        assert_eq!((d.state, d.battery, d.connected, d.max_codes), ("locked", Some(87), true, 100));
        assert!(d.wifi());
        assert_eq!(d.users.len(), 1, "a user without a name isn't kept, and emails never are");
        let mut bridged = lock();
        bridged["devicetypeId"] = json!("be479");
        bridged["deviceId"] = json!("../x");
        assert!(device(&bridged).is_none(), "ids go into URLs");
        bridged["deviceId"] = json!("dev-2");
        assert!(!device(&bridged).unwrap().wifi());
        assert_eq!(devices(&json!([lock(), {"name": "no id"}])).len(), 1);
    }

    #[test]
    fn lock_states() {
        let states: Vec<_> = [0, 1, 2, 3, 4, 5, 6].into_iter().map(|s| lock_state(Some(s))).collect();
        assert_eq!(states, ["unlocked", "locked", "jammed", "unknown", "jammed", "unlocked", "locked"]);
        assert_eq!(lock_state(None), "unknown");
    }

    #[test]
    fn logs_name_people_from_users_and_codes() {
        let users = BTreeMap::from([("u-1".to_string(), "Anna".to_string())]);
        let codes = BTreeMap::from([("c-1".to_string(), "Dog walker".to_string())]);
        let v = json!([
            { "createdAt": "2026-01-01T10:00:00.000Z", "message": { "eventCode": 2, "keypadUuid": "c-1", "accessorUuid": NOBODY } },
            { "createdAt": "2026-01-01T09:00:00.000Z", "message": { "eventCode": 7, "accessorUuid": "u-1", "keypadUuid": NOBODY } },
            { "createdAt": "2026-01-01T08:00:00.000Z", "message": { "eventCode": 3 } },
            { "createdAt": "2026-01-01T07:00:00.000Z", "message": { "eventCode": 21 } },
            { "createdAt": "2026-01-01T06:00:00.000Z", "message": "RESET_LOGS" },
            { "createdAt": "2026-01-01T05:00:00.000Z", "message": { "eventCode": 54 } },
        ]);
        let a = logs(&v, &users, &codes);
        let texts: Vec<_> = a.iter().map(Activity::text).collect();
        assert_eq!(
            texts,
            ["Unlocked by Dog walker (keypad)", "Unlocked by Anna (app)", "Locked (thumbturn)", "Jammed"],
            "battery and cleared-log entries aren't activity"
        );
        assert_eq!(a[0].id, "2026-01-01T10:00:00.000Z#2");
        assert!(!unknown_codes(&v, &codes));
        assert!(unknown_codes(&v, &BTreeMap::new()));
    }

    #[test]
    fn code_names_never_keep_the_code() {
        let names = code_names(&json!([{ "accesscodeId": "c-1", "friendlyName": "Dog walker", "accessCode": 1234 }]));
        assert_eq!(names, BTreeMap::from([("c-1".to_string(), "Dog walker".to_string())]));
    }
}
