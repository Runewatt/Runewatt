//! The Nuki Bridge HTTP API (version 1.13): signing requests with the hashed token, and
//! reading what the bridge answers. Nothing here sends anything.
use runewatt_plugin_sdk::prelude::*;
use sha2::{Digest, Sha256};

/// `hash` for a request: SHA-256 of `ts,rnr,token`, as lowercase hex.
pub fn hash(ts: &str, rnr: u16, token: &str) -> String {
    let d = Sha256::digest(format!("{ts},{rnr},{token}").as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Gives each request a time and a random number the bridge hasn't seen together before.
#[derive(Default)]
pub struct Signer {
    last_ts: String,
    last_rnr: u16,
}

impl Signer {
    /// The `ts`, `rnr` and `hash` parameters for a request sent at `ts` (UTC, whole seconds).
    pub fn sign(&mut self, ts: String, token: &str, random: u16) -> [(&'static str, String); 3] {
        // Within one second, count on from the last number rather than risk a repeat.
        let rnr = if ts == self.last_ts { self.last_rnr.wrapping_add(1) } else { random };
        self.last_ts = ts.clone();
        self.last_rnr = rnr;
        let h = hash(&ts, rnr, token);
        [("ts", ts), ("rnr", rnr.to_string()), ("hash", h)]
    }
}

/// A Smart Lock (all generations and the Smart Door) or an Opener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Lock,
    Opener,
}

impl Kind {
    pub fn of(device_type: u8) -> Option<Self> {
        match device_type {
            0 | 3 | 4 => Some(Self::Lock),
            2 => Some(Self::Opener),
            _ => None,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Lock => "lock",
            Self::Opener => "opener",
        }
    }
}

pub fn model(device_type: u8) -> &'static str {
    match device_type {
        0 => "Smart Lock 1.0/2.0",
        2 => "Opener",
        3 => "Smart Door",
        4 => "Smart Lock 3.0 or later",
        _ => "Nuki device",
    }
}

/// The lock entity's state for a Nuki state number (and mode, for the Opener's continuous
/// mode). Smart Lock: 1 locked, 2 unlocking, 3 unlocked, 4 locking, 5 unlatched, 6 unlocked
/// by lock 'n' go, 7 unlatching, 254 motor blocked. Opener: 1 online (ring to open off),
/// 3 ring to open on, 5 open, 7 opening.
pub fn lock_state(kind: Kind, state: u8, mode: u8) -> &'static str {
    match (kind, state) {
        (Kind::Lock, 1) => "locked",
        (Kind::Lock, 2) => "unlocking",
        (Kind::Lock, 3 | 6) => "unlocked",
        (Kind::Lock, 4) => "locking",
        (Kind::Lock, 5) => "open",
        (Kind::Lock, 7) => "opening",
        (Kind::Lock, 254) => "jammed",
        // Continuous mode: anyone who rings is let in.
        (Kind::Opener, 1 | 3) if mode == 3 => "unlocked",
        (Kind::Opener, 1) => "locked",
        (Kind::Opener, 3) => "unlocked",
        (Kind::Opener, 5) => "open",
        (Kind::Opener, 7) => "opening",
        _ => "unknown",
    }
}

/// The Nuki action number for a lock service. Smart Lock: 1 unlock, 2 lock, 3 unlatch.
/// Opener: 1 ring to open on, 2 ring to open off, 3 electric strike.
pub fn action(service: &str) -> Option<u8> {
    match service {
        "unlock" => Some(1),
        "lock" => Some(2),
        "open" => Some(3),
        _ => None,
    }
}

/// The state shown while an action runs, until the bridge reports the result.
pub fn moving(service: &str) -> &'static str {
    match service {
        "lock" => "locking",
        "unlock" => "unlocking",
        _ => "opening",
    }
}

/// What a device last reported: from `/list` (`lastKnownState`) or a callback.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub mode: u8,
    pub state: u8,
    pub state_name: String,
    pub battery_critical: Option<bool>,
    pub battery_charging: Option<bool>,
    pub battery_percent: Option<u8>,
    pub keypad_critical: Option<bool>,
    pub door: Option<u8>,
    pub ring_at: Option<String>,
    pub ring: Option<bool>,
}

fn small(v: &Value) -> Option<u8> {
    v.as_u64().and_then(|n| u8::try_from(n).ok())
}

impl State {
    pub fn parse(v: &Value) -> Option<Self> {
        let state = small(&v["state"])?;
        Some(Self {
            mode: small(&v["mode"]).unwrap_or(0),
            state,
            state_name: v["stateName"].as_str().unwrap_or_default().chars().take(64).collect(),
            battery_critical: v["batteryCritical"].as_bool(),
            battery_charging: v["batteryCharging"].as_bool(),
            battery_percent: small(&v["batteryChargeState"]).filter(|p| *p <= 100),
            keypad_critical: v["keypadBatteryCritical"].as_bool(),
            door: small(&v["doorsensorState"]),
            ring_at: v["ringactionTimestamp"].as_str().map(|s| s.chars().take(40).collect()),
            ring: v["ringactionState"].as_bool(),
        })
    }
}

/// The door sensor: `None` when the lock has none (or it is turned off or removed),
/// `Some(None)` when its reading is unknown, else whether the door is open.
pub fn door(code: Option<u8>) -> Option<Option<bool>> {
    match code? {
        2 => Some(Some(false)),
        3 => Some(Some(true)),
        4 | 5 | 16 | 255 => Some(None),
        _ => None,
    }
}

/// One device from `/list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub nuki_id: u64,
    pub device_type: u8,
    pub kind: Kind,
    pub name: String,
    pub firmware: Option<String>,
    pub state: Option<State>,
}

pub fn devices(v: &Value) -> Vec<Device> {
    let Some(list) = v.as_array() else { return vec![] };
    list.iter()
        .take(64)
        .filter_map(|d| {
            let nuki_id = d["nukiId"].as_u64()?;
            let device_type = small(&d["deviceType"])?;
            let kind = Kind::of(device_type)?;
            let name = d["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
            Some(Device {
                nuki_id,
                device_type,
                kind,
                name: name
                    .unwrap_or(if kind == Kind::Opener { "Nuki Opener" } else { "Nuki Smart Lock" })
                    .chars()
                    .take(64)
                    .collect(),
                firmware: d["firmwareVersion"].as_str().map(|s| s.chars().take(32).collect()),
                state: State::parse(&d["lastKnownState"]),
            })
        })
        .collect()
}

/// A callback's body: which device, and its state.
pub fn pushed(v: &Value) -> Option<(u64, u8, State)> {
    Some((v["nukiId"].as_u64()?, small(&v["deviceType"])?, State::parse(v)?))
}

/// Bridges from `https://api.nuki.io/discover/bridges`: (bridge id, address, port). Bridges
/// with discovery turned off report 0.0.0.0 and are left out.
pub fn discovered(v: &Value) -> Vec<(u64, String, u16)> {
    let Some(list) = v["bridges"].as_array() else { return vec![] };
    list.iter()
        .take(16)
        .filter_map(|b| {
            let ip = b["ip"].as_str()?;
            let port = b["port"].as_u64().and_then(|p| u16::try_from(p).ok())?;
            let ok = ip.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.is_private() || a.is_link_local());
            (ok && port != 0).then(|| (b["bridgeId"].as_u64().unwrap_or(0), ip.to_owned(), port))
        })
        .collect()
}

/// A callback request's head: method, path and body length.
pub fn request_head(head: &[u8]) -> Option<(String, String, usize)> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let path = first.next()?.to_owned();
    let mut length = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().ok()?;
        }
    }
    Some((method, path, length))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_the_api_documents_example() {
        assert_eq!(
            hash("2019-03-05T01:06:53Z", 4711, "123456"),
            "f52eb5ce382e356c4239f8fb4d0a87402bb95b7b3124f0762b806ad7d0d01cb6"
        );
    }

    #[test]
    fn a_time_and_number_are_never_used_twice() {
        let mut s = Signer::default();
        let a = s.sign("2026-01-01T00:00:00Z".into(), "t", 7);
        let b = s.sign("2026-01-01T00:00:00Z".into(), "t", 7);
        assert_eq!(a[1].1, "7");
        assert_eq!(b[1].1, "8");
        assert_ne!(a[2].1, b[2].1);
        let c = s.sign("2026-01-01T00:00:01Z".into(), "t", 7);
        assert_eq!(c[1].1, "7");
        let d = s.sign("2026-01-01T00:00:01Z".into(), "t", 0);
        assert_eq!(d[1].1, "8");
        let mut w = Signer { last_ts: "x".into(), last_rnr: u16::MAX };
        assert_eq!(w.sign("x".into(), "t", 0)[1].1, "0");
    }

    #[test]
    fn states_map_to_lock_states() {
        assert_eq!(lock_state(Kind::Lock, 1, 2), "locked");
        assert_eq!(lock_state(Kind::Lock, 6, 2), "unlocked");
        assert_eq!(lock_state(Kind::Lock, 5, 2), "open");
        assert_eq!(lock_state(Kind::Lock, 254, 2), "jammed");
        assert_eq!(lock_state(Kind::Lock, 0, 2), "unknown");
        assert_eq!(lock_state(Kind::Lock, 255, 2), "unknown");
        assert_eq!(lock_state(Kind::Opener, 1, 2), "locked");
        assert_eq!(lock_state(Kind::Opener, 3, 2), "unlocked");
        assert_eq!(lock_state(Kind::Opener, 1, 3), "unlocked", "continuous mode lets anyone in");
        assert_eq!(lock_state(Kind::Opener, 7, 2), "opening");
        assert_eq!(lock_state(Kind::Opener, 253, 2), "unknown");
        assert_eq!(Kind::of(4), Some(Kind::Lock));
        assert_eq!(Kind::of(1), None);
        assert_eq!(action("open"), Some(3));
        assert_eq!(action("toggle"), None);
    }

    #[test]
    fn list_is_read() {
        let v = json!([
            {"nukiId": 11, "deviceType": 4, "name": "Front door", "firmwareVersion": "3.4.1",
             "lastKnownState": {"mode": 2, "state": 1, "stateName": "locked", "batteryCritical": false,
                "batteryCharging": true, "batteryChargeState": 85, "keypadBatteryCritical": false,
                "doorsensorState": 2, "doorsensorStateName": "door closed", "timestamp": "2026-01-01T00:00:00+00:00"}},
            {"nukiId": 12, "deviceType": 2, "name": "", "lastKnownState": {"mode": 3, "state": 1,
                "ringactionTimestamp": "2026-01-01T00:00:00+00:00", "ringactionState": false}},
            {"nukiId": 13, "deviceType": 9},
            {"deviceType": 0}
        ]);
        let d = devices(&v);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].kind, Kind::Lock);
        let s = d[0].state.as_ref().unwrap();
        assert_eq!((s.battery_percent, s.battery_charging, s.door), (Some(85), Some(true), Some(2)));
        assert_eq!(d[1].name, "Nuki Opener");
        assert_eq!(d[1].state.as_ref().unwrap().ring, Some(false));
        assert_eq!(door(Some(3)), Some(Some(true)));
        assert_eq!(door(Some(1)), None);
        assert_eq!(door(Some(240)), None);
        assert_eq!(door(Some(4)), Some(None));
        assert_eq!(door(None), None);
    }

    #[test]
    fn discovery_skips_bridges_without_an_address() {
        let v = json!({"bridges": [
            {"bridgeId": 1, "ip": "192.168.1.50", "port": 8080},
            {"bridgeId": 2, "ip": "0.0.0.0", "port": 0},
            {"bridgeId": 3, "ip": "8.8.8.8", "port": 8080}
        ], "errorCode": 0});
        assert_eq!(discovered(&v), vec![(1, "192.168.1.50".to_owned(), 8080)]);
    }

    #[test]
    fn callback_heads_are_read() {
        let h = b"POST /nuki/abc HTTP/1.1\r\nHost: x\r\nContent-Length: 42\r\n\r\n";
        assert_eq!(request_head(h), Some(("POST".into(), "/nuki/abc".into(), 42)));
        assert_eq!(request_head(b"GET / HTTP/1.1\r\n\r\n"), Some(("GET".into(), "/".into(), 0)));
        assert_eq!(request_head(b"POST / HTTP/1.1\r\nContent-Length: x\r\n\r\n"), None);
    }
}
