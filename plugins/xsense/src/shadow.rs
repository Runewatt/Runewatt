//! Reading the base station's device shadow and the account's device list.

use runewatt_plugin_sdk::Value;
use serde::{Deserialize, Serialize};

/// A leak sensor paired with a base station.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Sensor {
    pub sn: String,
    pub name: String,
    pub model: String,
}

/// A base station (SBS50) and the leak sensors paired with it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Station {
    pub sn: String,
    pub name: String,
    pub model: String,
    pub house: String,
    /// The AWS region of the house's device service, such as `us-east-1`.
    pub region: String,
    /// Online according to the account's device list.
    pub online: Option<bool>,
    /// The house's MQTT server for live updates (see `push::mqtt_host`).
    #[serde(default)]
    pub mqtt: String,
    pub sensors: Vec<Sensor>,
}

impl Station {
    /// The station's AWS IoT thing name.
    pub fn thing(&self) -> String {
        format!("{}{}", self.model, self.sn)
    }
}

/// A value as text: strings as they are, numbers without quotes.
pub fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A numeric field that may arrive as a number or as a string.
pub fn num(v: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|k| match v.get(*k)? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<f64>().ok().map(|f| f as i64),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    })
}

/// A yes/no field: `"1"`, `1`, `true` or `"online"` is yes.
pub fn flag(v: &Value, keys: &[&str]) -> Option<bool> {
    keys.iter().find_map(|k| match v.get(*k)? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|f| f != 0.0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "online" | "on" => Some(true),
            "0" | "false" | "offline" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    })
}

/// True for the device types this plugin shows: X-Sense water leak sensors.
pub fn is_leak_sensor(model: &str) -> bool {
    model.to_ascii_uppercase().starts_with("SWS")
}

/// The stations in one house, from the station list request.
pub fn stations(house: &str, region: &str, data: &Value) -> Vec<Station> {
    let list = data.get("stations").or(Some(data)).and_then(Value::as_array).cloned().unwrap_or_default();
    list.iter()
        .filter_map(|s| {
            let sn = text(s, "stationSn").filter(|v| !v.is_empty())?;
            let model = text(s, "category").filter(|v| !v.is_empty()).unwrap_or_else(|| "SBS50".into());
            let sensors = s
                .get("devices")
                .and_then(Value::as_array)
                .map(|devs| {
                    devs.iter()
                        .filter_map(|d| {
                            let sn = text(d, "deviceSn").filter(|v| !v.is_empty())?;
                            let model = text(d, "deviceType").unwrap_or_default();
                            is_leak_sensor(&model).then(|| Sensor {
                                name: text(d, "deviceName").filter(|v| !v.is_empty()).unwrap_or_else(|| sn.clone()),
                                sn,
                                model,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(Station {
                name: text(s, "stationName").filter(|v| !v.is_empty()).unwrap_or_else(|| sn.clone()),
                sn,
                model,
                house: house.to_string(),
                region: region.to_string(),
                online: flag(s, &["onLine", "online"]),
                mqtt: String::new(),
                sensors,
            })
        })
        .collect()
}

/// One child's reported state from a station shadow's `devs`, which comes either as an
/// object keyed by serial number or as a list of objects that carry the serial.
pub fn child(reported: &Value, sn: &str) -> Option<Value> {
    let devs = reported.get("devs")?;
    let entry = match devs {
        Value::Object(map) => map.get(sn).cloned(),
        Value::Array(list) => list
            .iter()
            .find(|d| {
                ["deviceSn", "devSerialNumber", "serialNumber", "sn", "_deviceSN"]
                    .iter()
                    .any(|k| text(d, k).as_deref() == Some(sn))
            })
            .cloned(),
        _ => None,
    }?;
    // Some firmware nests the readings in a `status` object.
    let mut merged = entry.clone();
    if let (Some(obj), Some(Value::Object(status))) = (merged.as_object_mut(), entry.get("status")) {
        for (k, v) in status {
            obj.insert(k.clone(), v.clone());
        }
    }
    Some(merged)
}

/// What a leak sensor reports.
#[derive(Debug, PartialEq)]
pub struct Reading {
    pub wet: bool,
    pub silenced: bool,
    pub online: Option<bool>,
    pub battery: Option<u8>,
    pub signal: Option<&'static str>,
    pub end_of_life: bool,
}

pub fn reading(v: &Value) -> Reading {
    let alarm = num(v, &["alarmStatus", "isAlarm"]).unwrap_or(0);
    let mute = num(v, &["muteStatus"]);
    Reading {
        wet: alarm > 0,
        silenced: alarm == 1 && mute == Some(0),
        online: flag(v, &["online", "onLine"]),
        battery: num(v, &["batInfo"]).map(|n| ((n.clamp(0, 3) * 100 + 1) / 3) as u8),
        signal: num(v, &["rfLevel"]).map(|n| match n {
            i64::MIN..=0 => "no_signal",
            1 => "weak",
            2 => "moderate",
            _ => "good",
        }),
        end_of_life: flag(v, &["isLifeEnd"]).unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::json;

    #[test]
    fn devs_as_map_or_list() {
        let map = json!({"devs": {"A1": {"alarmStatus": "1", "batInfo": "3", "rfLevel": "2", "online": "1"}}});
        let list = json!({"devs": [{"deviceSn": "A1", "status": {"alarmStatus": 0, "batInfo": 1, "online": "0"}}]});
        let r = reading(&child(&map, "A1").unwrap());
        assert!(r.wet);
        assert_eq!(r.battery, Some(100));
        assert_eq!(r.signal, Some("moderate"));
        assert_eq!(r.online, Some(true));
        let r = reading(&child(&list, "A1").unwrap());
        assert!(!r.wet);
        assert_eq!(r.battery, Some(33));
        assert_eq!(r.online, Some(false));
        assert!(child(&list, "B2").is_none());
    }

    #[test]
    fn battery_steps() {
        let pct: Vec<_> = (0..4).map(|n| reading(&json!({"batInfo": n})).battery.unwrap()).collect();
        assert_eq!(pct, [0, 33, 67, 100]);
    }

    #[test]
    fn silenced_only_while_alarming() {
        assert!(reading(&json!({"alarmStatus": "1", "muteStatus": "0"})).silenced);
        assert!(!reading(&json!({"alarmStatus": "1", "muteStatus": "1"})).silenced);
        assert!(!reading(&json!({"alarmStatus": "0", "muteStatus": "0"})).silenced);
    }

    #[test]
    fn station_list_keeps_leak_sensors() {
        let data = json!({"stations": [{"stationSn": "S1", "stationName": "Hub", "category": "SBS50", "onLine": 1,
            "devices": [{"deviceSn": "A1", "deviceName": "Sink", "deviceType": "SWS51"},
                        {"deviceSn": "Z9", "deviceName": "Hall", "deviceType": "XS01-WX"}]}]});
        let s = stations("h1", "us-east-1", &data);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].thing(), "SBS50S1");
        assert_eq!(s[0].online, Some(true));
        assert_eq!(s[0].sensors, vec![Sensor { sn: "A1".into(), name: "Sink".into(), model: "SWS51".into() }]);
    }
}
