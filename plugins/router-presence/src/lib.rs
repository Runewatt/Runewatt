//! Presence from a router's list of connected devices, shared by the router plugins.
//!
//! A plugin reads the complete list of devices its router sees right now and hands it to
//! [`Trackers::update`]. Each chosen device (by MAC address, or every new one with "track new
//! devices") gets a `device_tracker` that says `home` while the router sees it and `not_home`
//! once it has been gone for the consider-home delay, so a phone dozing off the Wi-Fi for a
//! minute doesn't make its person leave. A list that couldn't be read completely is never taken
//! as "gone": [`Trackers::failed`] keeps the last states for the same delay, then shows the
//! trackers as unavailable, which a person doesn't count.
//!
//! The pure parts ([`Memory`], [`choices`]) have no host calls, so they're tested natively.

use runewatt_plugin_sdk::entity::{DeviceInfo, Entity, EntityDescription};
use runewatt_plugin_sdk::{Error, Result, Value, json, storage};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Trackers one plugin keeps at most (the tracked list plus devices it added by itself).
pub const MAX_TRACKED: usize = 500;
/// Suggestions offered for the tracked-devices setting (the setup panel's limit).
pub const MAX_CHOICES: usize = 64;
/// Longest consider-home delay, in seconds (a day).
pub const MAX_CONSIDER_HOME: u64 = 86_400;

/// `aa:bb:cc:dd:ee:ff` from any common spelling (`AA-BB-…`, `aabb.ccdd.eeff`, `AABBCCDDEEFF`).
pub fn normalize_mac(s: &str) -> Option<String> {
    let hex: String = s.trim().chars().filter(|c| !matches!(c, ':' | '-' | '.')).collect();
    if hex.len() != 12 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let pairs: Vec<String> =
        hex.as_bytes().chunks(2).map(|p| String::from_utf8_lossy(p).to_ascii_lowercase()).collect();
    Some(pairs.join(":"))
}

/// A device the router sees connected right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Client {
    /// Normalized with [`normalize_mac`].
    pub mac: String,
    /// Its host name, from DHCP or the router's own device list.
    pub name: Option<String>,
    pub ip: Option<String>,
    /// How it's connected, as the router says it ("5 GHz", "Ethernet", "phy1-ap0").
    pub connection: Option<String>,
    /// Which router or access point sees it, when there are several.
    pub via: Option<String>,
}

impl Client {
    pub fn new(mac: String) -> Self {
        Client { mac, ..Default::default() }
    }
}

/// The tracking settings, validated.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub consider_home_ms: u64,
    pub track_new: bool,
    pub tracked: BTreeSet<String>,
}

impl Settings {
    /// `tracked` may spell MAC addresses any common way; a bad one is refused by name.
    pub fn new(consider_home_seconds: u64, track_new: bool, tracked: &[String]) -> Result<Self> {
        if consider_home_seconds > MAX_CONSIDER_HOME {
            return Err(Error::invalid("Consider home must be at most 86400 seconds (a day)"));
        }
        let mut set = BTreeSet::new();
        for t in tracked {
            if t.trim().is_empty() {
                continue;
            }
            let mac = normalize_mac(t).ok_or_else(|| Error::invalid(format!("{} is not a MAC address", t.trim())))?;
            set.insert(mac);
        }
        if set.len() > MAX_TRACKED {
            return Err(Error::invalid(format!("Track at most {MAX_TRACKED} devices")));
        }
        Ok(Settings { consider_home_ms: consider_home_seconds * 1000, track_new, tracked: set })
    }
}

/// What's remembered about a tracked device, across restarts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Known {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default)]
    pub via: Option<String>,
    /// Unix milliseconds of the last complete list that had it; 0 when not seen yet.
    #[serde(default)]
    pub last_seen: u64,
    /// Added by "track new devices" rather than the tracked list.
    #[serde(default)]
    pub auto: bool,
}

/// The tracked devices, kept in storage. `scope` names the router they were seen by, so
/// pointing the plugin at another router starts over.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub known: BTreeMap<String, Known>,
}

impl Memory {
    /// Drop devices the settings no longer track and add the ones they name.
    pub fn prune(&mut self, s: &Settings) {
        self.known.retain(|mac, k| s.tracked.contains(mac) || (s.track_new && k.auto));
        for mac in &s.tracked {
            self.known.entry(mac.clone()).or_default().auto = false;
        }
    }

    /// Take in a complete list of connected devices, seen at `now`.
    pub fn observe(&mut self, connected: &BTreeMap<String, Client>, s: &Settings, now: u64) {
        self.prune(s);
        for (mac, c) in connected {
            if !self.known.contains_key(mac) {
                if !s.track_new || self.known.len() >= MAX_TRACKED {
                    continue;
                }
                self.known.insert(mac.clone(), Known { auto: true, ..Default::default() });
            }
            let Some(k) = self.known.get_mut(mac) else { continue };
            if c.name.is_some() {
                k.name.clone_from(&c.name);
            }
            if c.ip.is_some() {
                k.ip.clone_from(&c.ip);
            }
            k.connection.clone_from(&c.connection);
            k.via.clone_from(&c.via);
            k.last_seen = now;
        }
    }

    /// `home` while seen within the consider-home delay, `not_home` after (and before it was
    /// ever seen).
    pub fn state(&self, mac: &str, s: &Settings, now: u64) -> &'static str {
        match self.known.get(mac) {
            Some(k) if k.last_seen > 0 && now.saturating_sub(k.last_seen) <= s.consider_home_ms => "home",
            _ => "not_home",
        }
    }
}

/// A tracker's attributes: where the router last saw it.
pub fn attributes(mac: &str, k: &Known) -> Value {
    let mut a = json!({"source_type": "router", "mac": mac});
    for (key, v) in [("ip", &k.ip), ("host_name", &k.name), ("connection", &k.connection), ("access_point", &k.via)] {
        if let Some(v) = v {
            a[key] = json!(v);
        }
    }
    a
}

/// Suggestions for the tracked-devices setting: the connected devices, named ones first by
/// name, then the rest by MAC address, at most [`MAX_CHOICES`].
pub fn choices(connected: &BTreeMap<String, Client>) -> Vec<Value> {
    let mut list: Vec<&Client> = connected.values().collect();
    list.sort_by_key(|c| (c.name.is_none(), c.name.as_deref().map(str::to_lowercase), c.mac.clone()));
    list.into_iter()
        .take(MAX_CHOICES)
        .map(|c| {
            let label = c.name.clone().unwrap_or_else(|| c.mac.to_uppercase());
            let mut about = Vec::new();
            if c.name.is_some() {
                about.push(c.mac.to_uppercase());
            }
            about.extend(c.ip.clone());
            about.extend(c.connection.clone());
            about.extend(c.via.as_ref().map(|v| format!("via {v}")));
            json!({"value": c.mac, "label": label, "description": about.join(", ")})
        })
        .collect()
}

/// The trackers a plugin publishes, with their memory in storage under one key.
pub struct Trackers {
    key: String,
    pub memory: Memory,
    entities: BTreeMap<String, Entity>,
    last_ok: Option<u64>,
}

impl Trackers {
    /// Register the trackers from the last run as `unknown` until the first complete list.
    pub fn restore(key: &str, scope: &str, s: &Settings) -> Result<Self> {
        let mut memory = storage::get_json::<Memory>(key).ok().flatten().unwrap_or_default();
        if memory.scope != scope {
            memory = Memory { scope: scope.to_owned(), known: BTreeMap::new() };
        }
        memory.prune(s);
        let mut entities = BTreeMap::new();
        for (mac, k) in &memory.known {
            entities.insert(mac.clone(), register(mac, k, "unknown")?);
        }
        Ok(Trackers { key: key.to_owned(), memory, entities, last_ok: None })
    }

    /// Publish a complete list of connected devices, seen at `now`.
    pub fn update(&mut self, connected: &BTreeMap<String, Client>, s: &Settings, now: u64) -> Result<()> {
        self.memory.observe(connected, s, now);
        let gone: Vec<String> = self.entities.keys().filter(|m| !self.memory.known.contains_key(*m)).cloned().collect();
        for mac in gone {
            if let Some(e) = self.entities.remove(&mac) {
                runewatt_plugin_sdk::entity::remove(&e.id)?;
            }
        }
        for (mac, k) in &self.memory.known {
            let state = self.memory.state(mac, s, now);
            match self.entities.get_mut(mac) {
                Some(e) => {
                    e.set(state, attributes(mac, k))?;
                }
                None => {
                    self.entities.insert(mac.clone(), register(mac, k, state)?);
                }
            }
        }
        storage::set_json(&self.key, &self.memory)?;
        self.last_ok = Some(now);
        Ok(())
    }

    /// The list couldn't be read: keep the last states for the consider-home delay after the
    /// last complete list, then show the trackers as unavailable.
    pub fn failed(&mut self, s: &Settings, now: u64) -> Result<()> {
        if self.last_ok.is_some_and(|t| now.saturating_sub(t) <= s.consider_home_ms) {
            return Ok(());
        }
        for e in self.entities.values_mut() {
            e.unavailable()?;
        }
        Ok(())
    }

    /// The registered tracker entity ids (for an inventory reconcile).
    pub fn entity_ids(&self) -> impl Iterator<Item = &String> {
        self.entities.values().map(|e| &e.id)
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }
}

fn register(mac: &str, k: &Known, state: &str) -> Result<Entity> {
    let name = k.name.clone().unwrap_or_else(|| format!("Device {}", mac.to_uppercase()));
    let unique = format!("client:{mac}");
    let info = DeviceInfo::new(&unique, &name).mac(mac);
    Entity::register(
        EntityDescription::new("device_tracker", unique).name(&name).device(&info),
        state,
        attributes(mac, k),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::serde_json;

    fn client(mac: &str, name: Option<&str>) -> Client {
        Client { mac: mac.into(), name: name.map(Into::into), ip: Some("192.168.1.20".into()), ..Default::default() }
    }

    fn list(clients: &[Client]) -> BTreeMap<String, Client> {
        clients.iter().map(|c| (c.mac.clone(), c.clone())).collect()
    }

    #[test]
    fn macs_in_any_spelling() {
        assert_eq!(normalize_mac("AA-BB-CC-DD-EE-0F").as_deref(), Some("aa:bb:cc:dd:ee:0f"));
        assert_eq!(normalize_mac(" aabb.ccdd.ee0f ").as_deref(), Some("aa:bb:cc:dd:ee:0f"));
        assert_eq!(normalize_mac("AABBCCDDEE0F").as_deref(), Some("aa:bb:cc:dd:ee:0f"));
        assert_eq!(normalize_mac("aa:bb:cc:dd:ee"), None);
        assert_eq!(normalize_mac("gg:bb:cc:dd:ee:ff"), None);
    }

    #[test]
    fn settings_refuse_bad_macs_and_skip_blanks() {
        let s = Settings::new(180, false, &["AA:BB:CC:DD:EE:FF".into(), " ".into()]).unwrap();
        assert_eq!(s.tracked.iter().collect::<Vec<_>>(), ["aa:bb:cc:dd:ee:ff"]);
        assert_eq!(s.consider_home_ms, 180_000);
        let e = Settings::new(180, false, &["phone".into()]).unwrap_err();
        assert!(e.to_string().contains("phone is not a MAC address"), "{e}");
        assert!(Settings::new(MAX_CONSIDER_HOME + 1, false, &[]).is_err());
    }

    #[test]
    fn home_until_the_consider_home_delay_passes() {
        let s = Settings::new(180, false, &["aa:bb:cc:dd:ee:01".into()]).unwrap();
        let mut m = Memory::default();
        m.observe(&list(&[]), &s, 1_000);
        assert_eq!(m.state("aa:bb:cc:dd:ee:01", &s, 1_000), "not_home", "never seen yet");
        m.observe(&list(&[client("aa:bb:cc:dd:ee:01", Some("Phone"))]), &s, 10_000);
        assert_eq!(m.state("aa:bb:cc:dd:ee:01", &s, 10_000), "home");
        m.observe(&list(&[]), &s, 100_000);
        assert_eq!(m.state("aa:bb:cc:dd:ee:01", &s, 100_000), "home", "gone 90 s: still home");
        assert_eq!(m.state("aa:bb:cc:dd:ee:01", &s, 190_000), "home", "exactly 180 s");
        assert_eq!(m.state("aa:bb:cc:dd:ee:01", &s, 190_001), "not_home");
        assert_eq!(m.known["aa:bb:cc:dd:ee:01"].name.as_deref(), Some("Phone"), "the name is kept");
    }

    #[test]
    fn zero_delay_leaves_at_once() {
        let s = Settings::new(0, false, &["aa:bb:cc:dd:ee:01".into()]).unwrap();
        let mut m = Memory::default();
        m.observe(&list(&[client("aa:bb:cc:dd:ee:01", None)]), &s, 5);
        assert_eq!(m.state("aa:bb:cc:dd:ee:01", &s, 5), "home");
        m.observe(&list(&[]), &s, 6);
        assert_eq!(m.state("aa:bb:cc:dd:ee:01", &s, 6), "not_home");
    }

    #[test]
    fn only_chosen_devices_unless_tracking_new_ones() {
        let seen = list(&[client("aa:bb:cc:dd:ee:01", Some("Phone")), client("aa:bb:cc:dd:ee:02", Some("TV"))]);
        let chosen = Settings::new(180, false, &["aa:bb:cc:dd:ee:01".into()]).unwrap();
        let mut m = Memory::default();
        m.observe(&seen, &chosen, 1);
        assert_eq!(m.known.keys().collect::<Vec<_>>(), ["aa:bb:cc:dd:ee:01"]);

        let all = Settings { track_new: true, ..chosen.clone() };
        m.observe(&seen, &all, 2);
        assert_eq!(m.known.len(), 2);
        assert!(m.known["aa:bb:cc:dd:ee:02"].auto && !m.known["aa:bb:cc:dd:ee:01"].auto);

        // Turning "track new devices" off again drops the ones it added, not the chosen one.
        m.observe(&list(&[]), &chosen, 3);
        assert_eq!(m.known.keys().collect::<Vec<_>>(), ["aa:bb:cc:dd:ee:01"]);
        // Taking a device off the list drops it.
        m.observe(&list(&[]), &Settings::new(180, false, &[]).unwrap(), 4);
        assert!(m.known.is_empty());
    }

    #[test]
    fn new_devices_stop_at_the_limit() {
        let s = Settings::new(180, true, &[]).unwrap();
        let many: Vec<Client> = (0..MAX_TRACKED + 5)
            .map(|i| client(&format!("02:00:00:00:{:02x}:{:02x}", i / 256, i % 256), None))
            .collect();
        let mut m = Memory::default();
        m.observe(&list(&many), &s, 1);
        assert_eq!(m.known.len(), MAX_TRACKED);
    }

    #[test]
    fn attributes_leave_out_what_is_unknown() {
        let k = Known { name: Some("Phone".into()), connection: Some("5 GHz".into()), ..Default::default() };
        assert_eq!(
            attributes("aa:bb:cc:dd:ee:01", &k),
            json!({"source_type": "router", "mac": "aa:bb:cc:dd:ee:01", "host_name": "Phone", "connection": "5 GHz"})
        );
    }

    #[test]
    fn choices_put_named_devices_first() {
        let mut tv = client("aa:bb:cc:dd:ee:03", Some("tv"));
        tv.connection = Some("Ethernet".into());
        tv.via = Some("192.168.1.2".into());
        let seen = list(&[client("aa:bb:cc:dd:ee:01", None), client("aa:bb:cc:dd:ee:02", Some("Phone")), tv]);
        let c = choices(&seen);
        let labels: Vec<&str> = c.iter().map(|v| v["label"].as_str().unwrap()).collect();
        assert_eq!(labels, ["Phone", "tv", "AA:BB:CC:DD:EE:01"]);
        assert_eq!(c[1]["value"], "aa:bb:cc:dd:ee:03");
        assert_eq!(c[1]["description"], "AA:BB:CC:DD:EE:03, 192.168.1.20, Ethernet, via 192.168.1.2");
        assert_eq!(c[2]["description"], "192.168.1.20");
    }

    #[test]
    fn memory_survives_a_round_trip_and_old_fields() {
        let m: Memory =
            serde_json::from_str(r#"{"scope":"https://r","known":{"aa:bb:cc:dd:ee:01":{"last_seen":5}}}"#).unwrap();
        assert_eq!(m.known["aa:bb:cc:dd:ee:01"].last_seen, 5);
        let back: Memory = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
    }
}
