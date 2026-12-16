//! The August / Yale Access cloud API's answers, read without side effects. The API is
//! unofficial: field names follow what the apps send and what the open `yalexs` library reads.
use lock_common::{Activity, clip, parse_iso};
use runewatt_plugin_sdk::Value;
use runewatt_plugin_sdk::util::base64_decode;

/// What `POST /session` said about a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// Signed in, and this install is already trusted.
    Ready,
    /// The password is right, but August wants a code sent by email or text first.
    NeedsCode,
    /// The password is wrong.
    BadPassword,
}

pub fn sign_in(body: &Value) -> SignIn {
    if body["vPassword"] == false {
        SignIn::BadPassword
    } else if body["vInstallId"] == true {
        SignIn::Ready
    } else {
        SignIn::NeedsCode
    }
}

/// When an access token runs out, in Unix milliseconds: from its payload's `expiresAt`
/// (a time) or `exp` (seconds). The token isn't checked: the server does that.
pub fn token_expiry(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let v: Value = runewatt_plugin_sdk::serde_json::from_slice(&base64_decode(payload)?).ok()?;
    if let Some(at) = v["expiresAt"].as_str() {
        return parse_iso(at);
    }
    v["exp"].as_u64().map(|s| s * 1000)
}

/// A lock from `GET /users/locks/mine`.
#[derive(Debug, Clone, PartialEq)]
pub struct Lock {
    pub id: String,
    pub name: String,
    pub house: Option<String>,
}

/// Ids go into request paths: letters, digits, `-` and `_` only.
pub fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn locks(v: &Value) -> Vec<Lock> {
    let Some(map) = v.as_object() else { return vec![] };
    map.iter()
        .filter(|(id, _)| safe_id(id))
        .take(32)
        .map(|(id, l)| Lock {
            id: id.clone(),
            name: l["LockName"]
                .as_str()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map_or("Lock".into(), |n| clip(n, 64)),
            house: l["HouseID"].as_str().filter(|h| safe_id(h)).map(str::to_owned),
        })
        .collect()
}

/// A lock's details from `GET /locks/{id}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detail {
    /// The raw status, like `kAugLockState_Locked`.
    pub status: String,
    pub door: Option<String>,
    pub battery: Option<u8>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    /// Whether the lock's Wi-Fi bridge (August Connect) is online, when it has one.
    pub bridge_online: Option<bool>,
}

pub fn detail(v: &Value) -> Detail {
    let s = |x: &Value| x.as_str().map(|t| clip(t, 64));
    Detail {
        status: s(&v["LockStatus"]["status"]).unwrap_or_default(),
        door: s(&v["LockStatus"]["doorState"]),
        battery: v["battery"].as_f64().filter(|b| (0.0..=1.0).contains(b)).map(|b| (b * 100.0).round() as u8),
        serial: s(&v["SerialNumber"]),
        firmware: s(&v["currentFirmwareVersion"]),
        bridge_online: v["Bridge"]["status"]["current"].as_str().map(|c| c == "online"),
    }
}

/// The lock entity's state for an August status.
pub fn lock_state(status: &str) -> &'static str {
    match status {
        "locked" | "kAugLockState_Locked" | "kAugLockState_SecureMode" => "locked",
        "unlocked" | "kAugLockState_Unlocked" | "kAugLockState_Unlocked_Ext" => "unlocked",
        "unlatched" | "kAugLockState_Unlatched" => "open",
        "kAugLockState_Locking" | "locking" => "locking",
        "kAugLockState_Unlocking" | "unlocking" => "unlocking",
        "kAugLockState_Unlatching" | "unlatching" => "opening",
        "kAugLockState_Jammed" | "kAugLockState_UnknownStaticPosition" | "jammed" => "jammed",
        _ => "unknown",
    }
}

/// The door: `None` when the lock has no DoorSense (or it isn't set up), `Some(None)` when
/// its reading is unknown, else whether the door is open.
pub fn door(state: Option<&str>) -> Option<Option<bool>> {
    match state? {
        "closed" | "kAugDoorState_Closed" => Some(Some(false)),
        "open" | "kAugDoorState_Open" | "kAugDoorState_Ajar" => Some(Some(true)),
        "init" | "kAugDoorState_Init" | "" => None,
        _ => Some(None),
    }
}

/// Lock operations from `GET /houses/{id}/activities` (Accept-Version 4.0.0), with the lock
/// each belongs to. Door openings and doorbell events are left out.
pub fn activities(v: &Value) -> Vec<(String, Activity)> {
    let Some(list) = v.as_array() else { return vec![] };
    list.iter()
        .take(50)
        .filter_map(|a| {
            let device = a["deviceID"].as_str()?.to_owned();
            let raw = a["action"].as_str()?.to_ascii_lowercase();
            let (action, label) = if raw.contains("jam") {
                ("jammed", "Jammed")
            } else if raw.contains("unlatch") {
                ("unlatched", "Unlatched")
            } else if raw.contains("unlock") {
                ("unlocked", "Unlocked")
            } else if raw.contains("lock") {
                ("locked", "Locked")
            } else {
                return None;
            };
            let time_ms = a["dateTime"].as_u64().or_else(|| a["timestamp"].as_u64())?;
            let user = &a["callingUser"];
            let user_id = user["UserID"].as_str().unwrap_or_default();
            let machine = user_id.starts_with("manual") || user_id == "automaticrelock";
            let name = [user["FirstName"].as_str(), user["LastName"].as_str()]
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let person = (!machine && !name.is_empty()).then(|| clip(&name, 64));
            let info = &a["info"];
            let method = if user_id == "automaticrelock" || raw.contains("autolock") || raw.contains("auto_lock") {
                Some("auto-lock")
            } else if info["keypad"] == true || raw.contains("keypad") {
                Some("keypad")
            } else if info["remote"] == true || raw.contains("remote") {
                Some("remote")
            } else if info["manual"] == true || user_id.starts_with("manual") || raw.contains("manual") {
                Some("manual")
            } else if info["tag"] == true {
                Some("tag")
            } else if raw.contains("onetouch") {
                Some("one-touch")
            } else {
                None
            };
            let id = a["entities"]["activity"]
                .as_str()
                .or_else(|| a["id"].as_str())
                .map_or_else(|| format!("{time_ms}-{raw}-{device}"), |s| clip(s, 64));
            Some((
                device,
                Activity {
                    id,
                    time_ms,
                    action: action.into(),
                    label: label.into(),
                    person,
                    method: method.map(str::to_owned),
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::json;
    use runewatt_plugin_sdk::util::base64url_encode;

    #[test]
    fn sign_in_outcomes() {
        assert_eq!(sign_in(&json!({"vPassword": true, "vInstallId": true})), SignIn::Ready);
        assert_eq!(sign_in(&json!({"vPassword": true, "vInstallId": false})), SignIn::NeedsCode);
        assert_eq!(sign_in(&json!({"vPassword": false, "vInstallId": false})), SignIn::BadPassword);
    }

    #[test]
    fn token_expiry_from_its_payload() {
        let t = |p: Value| format!("x.{}.y", base64url_encode(p.to_string().as_bytes()));
        assert_eq!(token_expiry(&t(json!({"expiresAt": "2027-01-01T00:00:00.000Z"}))), Some(1_798_761_600_000));
        assert_eq!(token_expiry(&t(json!({"exp": 1_798_761_600u64}))), Some(1_798_761_600_000));
        assert_eq!(token_expiry("not-a-token"), None);
    }

    #[test]
    fn statuses_and_doors() {
        assert_eq!(lock_state("kAugLockState_Locked"), "locked");
        assert_eq!(lock_state("kAugLockState_UnknownStaticPosition"), "jammed");
        assert_eq!(lock_state("kAugLockState_Unlatched"), "open");
        assert_eq!(lock_state("something new"), "unknown");
        assert_eq!(door(Some("kAugDoorState_Open")), Some(Some(true)));
        assert_eq!(door(Some("kAugDoorState_Init")), None);
        assert_eq!(door(Some("weird")), Some(None));
        assert_eq!(door(None), None);
    }

    #[test]
    fn locks_with_unsafe_ids_are_skipped() {
        let l = locks(&json!({"ABC123": {"LockName": "Front", "HouseID": "h1"}, "../x": {"LockName": "Bad"}}));
        assert_eq!(l, vec![Lock { id: "ABC123".into(), name: "Front".into(), house: Some("h1".into()) }]);
    }

    #[test]
    fn detail_battery_and_bridge() {
        let d = detail(
            &json!({"battery": 0.876, "LockStatus": {"status": "kAugLockState_Locked", "doorState": "kAugDoorState_Closed"},
            "Bridge": {"status": {"current": "offline"}}}),
        );
        assert_eq!(d.battery, Some(88));
        assert_eq!(d.bridge_online, Some(false));
        assert_eq!(d.status, "kAugLockState_Locked");
    }

    #[test]
    fn activities_name_the_person_and_how() {
        let v = json!([
            {"action": "unlock", "dateTime": 2000u64, "deviceID": "L1", "entities": {"activity": "a2"},
             "callingUser": {"FirstName": "Anna", "LastName": "Smith", "UserID": "u1"}, "info": {"keypad": true}},
            {"action": "lock", "dateTime": 1000u64, "deviceID": "L1",
             "callingUser": {"FirstName": "Manual", "LastName": "Lock", "UserID": "manuallock"}, "info": {}},
            {"action": "lock", "dateTime": 3000u64, "deviceID": "L1",
             "callingUser": {"FirstName": "Auto", "LastName": "Relock", "UserID": "automaticrelock"}},
            {"action": "doorclosed", "dateTime": 4000u64, "deviceID": "L1"}
        ]);
        let a = activities(&v);
        assert_eq!(a.len(), 3);
        assert_eq!(a[0].1.text(), "Unlocked by Anna Smith (keypad)");
        assert_eq!(a[0].1.id, "a2");
        assert_eq!(a[1].1.text(), "Locked (manual)");
        assert_eq!(a[2].1.text(), "Locked (auto-lock)");
    }
}
