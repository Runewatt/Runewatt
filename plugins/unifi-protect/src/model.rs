//! What each Protect device becomes: a device entry and its entities, worked out from the
//! Integration API's JSON for it (or Protect's own, brought to that shape by [`normalize`]) plus
//! what the event stream has said lately.
use runewatt_plugin_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const DOMAIN: &str = "unifi_protect";
/// Smart detections that get a sensor and a trigger each, when the camera does them.
pub const SMART: [&str; 4] = ["person", "vehicle", "animal", "package"];
const SUPPORT_STREAM: u32 = 2;

/// A Protect id: the API's are 24 hex digits.
pub fn ident(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `aa:bb:cc:dd:ee:ff` from Protect's `AABBCCDDEEFF` (or any separators).
pub fn mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-')).collect();
    (hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| {
        hex.as_bytes().chunks(2).map(|p| String::from_utf8_lossy(p).to_lowercase()).collect::<Vec<_>>().join(":")
    })
}

/// RFC 3339 time for an event entity's state.
pub fn stamp(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms.min(i64::MAX as u64) as i64).unwrap_or_default().to_rfc3339()
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Dev {
    pub id: String,
    pub name: String,
    pub model: String,
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(default)]
    pub via: Option<String>,
    /// The console's own IPv4 address, so its device joins the one UniFi Network made.
    #[serde(default)]
    pub address: Option<String>,
}

impl Dev {
    pub fn info(&self) -> DeviceInfo {
        let mut i =
            DeviceInfo::new(format!("{DOMAIN}:{}", self.id), &self.name).manufacturer("Ubiquiti").model(&self.model);
        if let Some(m) = &self.mac {
            i = i.mac(m);
        }
        if let Some(v) = &self.via {
            i = i.via(format!("{DOMAIN}:{v}"));
        }
        if let Some(a) = &self.address {
            i = i.address(a);
        }
        i
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Spec {
    pub uid: String,
    pub domain: String,
    pub name: String,
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub diagnostic: bool,
}

impl Spec {
    fn new(uid: String, domain: &str, name: String, device: &str) -> Self {
        Spec {
            uid,
            domain: domain.into(),
            name,
            device: device.into(),
            class: None,
            unit: None,
            icon: None,
            diagnostic: false,
        }
    }
    fn class(mut self, c: &str) -> Self {
        self.class = Some(c.into());
        self
    }
    fn unit(mut self, u: &str) -> Self {
        self.unit = Some(u.into());
        self
    }
    fn icon(mut self, i: &str) -> Self {
        self.icon = Some(i.into());
        self
    }
    fn diagnostic(mut self) -> Self {
        self.diagnostic = true;
        self
    }
    pub fn description(&self, dev: &Dev) -> EntityDescription {
        let mut d = EntityDescription::new(&self.domain, &self.uid).name(&self.name).device(&dev.info());
        if let Some(c) = &self.class {
            d = d.device_class(c);
        }
        if let Some(u) = &self.unit {
            d = d.unit(u).state_class("measurement");
        }
        if let Some(i) = &self.icon {
            d = d.icon(i);
        }
        if self.diagnostic { d.diagnostic() } else { d }
    }
}

pub struct Item {
    pub spec: Spec,
    pub state: String,
    pub attrs: Value,
}

fn item(spec: Spec, state: &str, attrs: Value) -> Item {
    Item { spec, state: state.into(), attrs }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn binary(v: Option<bool>) -> &'static str {
    v.map_or("unknown", on_off)
}

/// What the event stream adds to the device objects.
#[derive(Default)]
pub struct Live {
    /// Entity uid → the events keeping it on, with when each lapses (ms).
    pub holds: BTreeMap<String, BTreeMap<String, u64>>,
    /// Event entity uid → (RFC 3339 time, event type) of its last event.
    pub last: BTreeMap<String, (String, String)>,
    /// Cameras a ring came from, though their model doesn't say doorbell.
    pub rang: BTreeSet<String>,
}

impl Live {
    pub fn on(&self, uid: &str) -> bool {
        self.holds.get(uid).is_some_and(|h| !h.is_empty())
    }
    fn event(&self, uid: &str, types: &[String], triggers: Vec<Value>) -> (String, Value) {
        let (state, kind) = self.last.get(uid).cloned().unwrap_or_else(|| ("unknown".into(), String::new()));
        let mut a = json!({ "event_types": types, "device_triggers": triggers });
        if !kind.is_empty() {
            a["event_type"] = json!(kind);
        }
        (state, a)
    }
}

/// The device entry for one API object, or None for one this plugin doesn't follow.
pub fn device(obj: &Value, nvr: Option<&str>, address: Option<&str>) -> Option<Dev> {
    let id = obj["id"].as_str().filter(|s| ident(s))?;
    let kind = obj["modelKey"].as_str()?;
    let fallback = match kind {
        "camera" => "Camera",
        "light" => "Floodlight",
        "sensor" => "Sensor",
        "chime" => "Chime",
        "nvr" => "UniFi Protect",
        _ => return None,
    };
    let text = |k: &str| obj[k].as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 128);
    let model = text("type").unwrap_or(fallback).to_owned();
    let is_nvr = kind == "nvr";
    Some(Dev {
        id: id.into(),
        name: text("name").map(str::to_owned).unwrap_or_else(|| model.clone()),
        model,
        mac: obj["mac"].as_str().and_then(mac),
        via: if is_nvr { None } else { nvr.filter(|n| *n != id).map(str::to_owned) },
        address: if is_nvr { address.map(str::to_owned) } else { None },
    })
}

/// Bring an object from Protect's own API to the Integration API's shape where they differ:
/// the package camera flag sits in `featureFlags` there.
pub fn normalize(obj: &mut Value) {
    if obj["modelKey"] == "camera"
        && obj.get("hasPackageCamera").is_none()
        && let Some(has) = obj["featureFlags"]["hasPackageCamera"].as_bool()
    {
        obj["hasPackageCamera"] = json!(has);
    }
}

pub fn connected(obj: &Value) -> bool {
    obj["modelKey"] == "nvr" || obj["state"] == "CONNECTED"
}

/// Whether a camera rings: Protect's doorbells all say so in their model name.
pub fn doorbell(obj: &Value, live: &Live, id: &str) -> bool {
    live.rang.contains(id)
        || ["type", "name"].iter().any(|k| obj[*k].as_str().is_some_and(|s| s.to_lowercase().contains("doorbell")))
}

/// The smart detections a camera does, of those this plugin follows.
pub fn smart_types(obj: &Value) -> Vec<&'static str> {
    let has = obj["featureFlags"]["smartDetectTypes"].as_array();
    SMART.into_iter().filter(|t| has.is_some_and(|a| a.iter().any(|v| v == t))).collect()
}

pub fn items(obj: &Value, dev: &Dev, live: &Live) -> Vec<Item> {
    let mut v = match obj["modelKey"].as_str() {
        Some("camera") => camera(obj, dev, live),
        Some("light") => light(obj, dev),
        Some("sensor") => sensor(obj, dev),
        Some("nvr") => nvr(obj, dev),
        _ => vec![],
    };
    if obj["modelKey"] != "nvr" {
        let up = connected(obj);
        if !up {
            for i in &mut v {
                i.state = "unavailable".into();
                i.attrs = json!({});
            }
        }
        let spec =
            Spec::new(format!("{}:connected", dev.id), "binary_sensor", format!("{} connected", dev.name), &dev.id)
                .class("connectivity")
                .diagnostic();
        v.push(item(spec, on_off(up), json!({ "state": obj["state"] })));
    }
    v
}

fn camera(obj: &Value, dev: &Dev, live: &Live) -> Vec<Item> {
    let (id, n) = (&dev.id, &dev.name);
    let attrs = json!({"brand": "Ubiquiti", "model": dev.model,
        "supported_features": SUPPORT_STREAM, "frontend_stream_type": "web_rtc"});
    let mut v = vec![item(Spec::new(id.clone(), "camera", n.clone(), id), "idle", attrs.clone())];
    if obj["hasPackageCamera"] == true {
        let spec = Spec::new(format!("{id}:package_camera"), "camera", format!("{n} package camera"), id);
        v.push(item(spec, "idle", attrs));
    }
    let motion = format!("{id}:motion");
    let on = live.on(&motion);
    v.push(item(Spec::new(motion, "binary_sensor", format!("{n} motion"), id).class("motion"), on_off(on), json!({})));
    let smart = smart_types(obj);
    for t in &smart {
        let uid = format!("{id}:{t}");
        let icon = match *t {
            "person" => "mdi:walk",
            "vehicle" => "mdi:car",
            "animal" => "mdi:paw",
            _ => "mdi:package-variant-closed",
        };
        let spec = Spec::new(uid.clone(), "binary_sensor", format!("{n} {t}"), id).class("occupancy").icon(icon);
        v.push(item(spec, on_off(live.on(&uid)), json!({})));
    }
    let kinds: Vec<String> = std::iter::once("motion").chain(smart).map(str::to_owned).collect();
    let triggers = kinds.iter().map(|k| json!({"domain": DOMAIN, "type": "detected", "subtype": k})).collect();
    let uid = format!("{id}:detection");
    let (state, attrs) = live.event(&uid, &kinds, triggers);
    v.push(item(Spec::new(uid, "event", format!("{n} detection"), id).class("motion"), &state, attrs));
    if doorbell(obj, live, id) {
        let ring = format!("{id}:ring");
        let spec = Spec::new(ring.clone(), "binary_sensor", format!("{n} ring"), id).icon("mdi:doorbell");
        v.push(item(spec, on_off(live.on(&ring)), json!({})));
        let uid = format!("{id}:doorbell");
        let triggers = vec![json!({"domain": DOMAIN, "type": "pressed", "subtype": "doorbell"})];
        let (state, attrs) = live.event(&uid, &["ring".into()], triggers);
        v.push(item(Spec::new(uid, "event", format!("{n} doorbell"), id).class("doorbell"), &state, attrs));
    }
    v
}

fn light(obj: &Value, dev: &Dev) -> Vec<Item> {
    let (id, n) = (&dev.id, &dev.name);
    let mode = json!({ "mode": obj["lightModeSettings"]["mode"], "dark": obj["isDark"] });
    vec![
        item(
            Spec::new(format!("{id}:light"), "binary_sensor", format!("{n} light"), id).class("light"),
            binary(obj["isLightOn"].as_bool()),
            mode,
        ),
        item(
            Spec::new(format!("{id}:motion"), "binary_sensor", format!("{n} motion"), id).class("motion"),
            binary(obj["isPirMotionDetected"].as_bool()),
            json!({}),
        ),
    ]
}

fn sensor(obj: &Value, dev: &Dev) -> Vec<Item> {
    let (id, n) = (&dev.id, &dev.name);
    let mut v = vec![];
    let opening = match obj["mountType"].as_str() {
        Some("door") => Some("door"),
        Some("window") => Some("window"),
        Some("garage") => Some("garage_door"),
        _ => None,
    };
    if let Some(class) = opening {
        let spec = Spec::new(format!("{id}:opening"), "binary_sensor", n.clone(), id).class(class);
        v.push(item(spec, binary(obj["isOpened"].as_bool()), json!({})));
    }
    if obj["mountType"] == "leak" {
        let wet = ["leakDetectedAt", "externalLeakDetectedAt"].iter().any(|k| obj[*k].is_number());
        let spec = Spec::new(format!("{id}:leak"), "binary_sensor", format!("{n} leak"), id).class("moisture");
        v.push(item(spec, on_off(wet), json!({})));
    }
    if obj["motionSettings"]["isEnabled"] != false && obj.get("isMotionDetected").is_some() {
        let spec = Spec::new(format!("{id}:motion"), "binary_sensor", format!("{n} motion"), id).class("motion");
        v.push(item(spec, binary(obj["isMotionDetected"].as_bool()), json!({})));
    }
    for (key, class, unit, label) in [
        ("temperature", "temperature", "°C", "temperature"),
        ("humidity", "humidity", "%", "humidity"),
        ("light", "illuminance", "lx", "light level"),
    ] {
        let stat = &obj["stats"][key];
        if stat.is_object() && obj[format!("{key}Settings")]["isEnabled"] != false {
            let state =
                stat["value"].as_f64().map_or("unknown".to_owned(), |x| format!("{}", (x * 10.0).round() / 10.0));
            let spec = Spec::new(format!("{id}:{key}"), "sensor", format!("{n} {label}"), id).class(class).unit(unit);
            v.push(item(spec, &state, json!({ "status": stat["status"] })));
        }
    }
    let battery = Some(&obj["wirelessConnectionState"]["batteryStatus"])
        .filter(|b| b.is_object())
        .unwrap_or(&obj["batteryStatus"]);
    if battery.is_object() {
        let state = battery["percentage"].as_f64().map_or("unknown".to_owned(), |p| format!("{}", p.round()));
        let spec = Spec::new(format!("{id}:battery"), "sensor", format!("{n} battery"), id)
            .class("battery")
            .unit("%")
            .diagnostic();
        v.push(item(spec, &state, json!({ "low": battery["isLow"] })));
    }
    v
}

fn nvr(obj: &Value, dev: &Dev) -> Vec<Item> {
    let arm = &obj["armMode"];
    let Some(status) = arm["status"].as_str() else { return vec![] };
    let spec = Spec::new(format!("{}:arm_mode", dev.id), "sensor", format!("{} alarm", dev.name), &dev.id)
        .class("enum")
        .icon("mdi:shield-home");
    let attrs = json!({ "options": ["disabled", "arming", "armed", "breach"], "profile_id": arm["armProfileId"] });
    vec![item(spec, status, attrs)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macs_and_ids() {
        assert_eq!(mac("F4E2C6719D54").as_deref(), Some("f4:e2:c6:71:9d:54"));
        assert_eq!(mac("f4-e2-c6-71-9d-54").as_deref(), Some("f4:e2:c6:71:9d:54"));
        assert_eq!(mac("nope"), None);
        assert!(ident("66b2f1a8004c5e03e4000424"));
        assert!(!ident("../x"));
        assert_eq!(stamp(1_700_000_000_000), "2023-11-14T22:13:20+00:00");
    }

    #[test]
    fn doorbells_get_a_ring_trigger_and_every_camera_its_detections() {
        let obj = json!({"id": "c1", "modelKey": "camera", "state": "CONNECTED", "name": "Front door",
            "type": "UVC G4 Doorbell Pro", "mac": "F4E2C6719D54", "hasPackageCamera": true,
            "featureFlags": {"smartDetectTypes": ["person", "face", "package"]}});
        let dev = device(&obj, Some("n1"), Some("192.168.0.8")).unwrap();
        assert_eq!(dev.via.as_deref(), Some("n1"));
        assert_eq!(dev.address, None, "only the console joins by address");
        let live = Live::default();
        let v = items(&obj, &dev, &live);
        let uids: Vec<_> = v.iter().map(|i| i.spec.uid.as_str()).collect();
        assert_eq!(
            uids,
            [
                "c1",
                "c1:package_camera",
                "c1:motion",
                "c1:person",
                "c1:package",
                "c1:detection",
                "c1:ring",
                "c1:doorbell",
                "c1:connected"
            ]
        );
        let detection = v.iter().find(|i| i.spec.uid == "c1:detection").unwrap();
        assert_eq!(detection.attrs["event_types"], json!(["motion", "person", "package"]));
        let doorbell = v.iter().find(|i| i.spec.uid == "c1:doorbell").unwrap();
        assert_eq!(doorbell.attrs["device_triggers"][0]["subtype"], "doorbell");
    }
}
