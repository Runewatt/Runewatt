//! Only model-reported fields from the pinned owner-app protocol are exposed.
use runewatt_plugin_sdk::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)]
pub struct Reading {
    pub key: String,
    pub label: String,
    pub value: String,
    pub class: Option<String>,
    pub unit: Option<String>,
    pub binary: bool,
}
fn number(v: &Value) -> Option<i64> {
    v.as_i64()
}
fn flag(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| match v.as_i64() {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    })
}
pub fn readings(v: &Value) -> Vec<Reading> {
    let mut out = Vec::new();
    let mut add = |key: &str, label: &str, value: String, class: Option<&str>, unit: Option<&str>, binary: bool| {
        out.push(Reading {
            key: key.into(),
            label: label.into(),
            value,
            class: class.map(str::to_owned),
            unit: unit.map(str::to_owned),
            binary,
        })
    };
    let series = v["appliance_type"].as_str().and_then(|s| {
        let p: Vec<_> = s.split('.').collect();
        match p.len() {
            4 => p[1].parse::<u32>().ok(),
            3 => p[0].parse::<u32>().ok(),
            _ => None,
        }
    });
    for (key, label, class) in [("service_required", "Service required", "problem"), ("door_ajar", "Door", "door")] {
        if let Some(b) = flag(&v[key]) {
            add(key, label, if b { "on" } else { "off" }.into(), Some(class), None, true);
        }
    }
    if let Some(n) = number(&v["ap_rssi"]).filter(|n| (-127..=0).contains(n)) {
        add("ap_rssi", "Wi-Fi signal", n.to_string(), Some("signal_strength"), Some("dBm"), false);
    }
    if matches!(series, Some(3 | 4 | 8 | 15)) {
        let kind = v["appliance_type"].as_str().unwrap_or("");
        let no_second_probe =
            ["3.2.1", "15.2.4", "15.2.5"].iter().any(|suffix| kind == *suffix || kind.ends_with(&format!(".{suffix}")));
        for (prefix, label) in [("cav_", "Oven"), ("cav2_", "Second oven")] {
            for (suffix, title, class) in [
                ("unit_on", "Power", "power"),
                ("door_ajar", "Door", "door"),
                ("at_set_temp", "At temperature", "heat"),
                ("cook_timer_active", "Cook timer active", "running"),
                ("cook_timer_complete", "Cook timer complete", ""),
                ("probe_on", "Probe active", ""),
            ] {
                if prefix == "cav2_" && suffix == "probe_on" && no_second_probe {
                    continue;
                }
                let key = format!("{prefix}{suffix}");
                if let Some(b) = flag(&v[&key]) {
                    add(
                        &key,
                        &format!("{label} {title}"),
                        if b { "on" } else { "off" }.into(),
                        (!class.is_empty()).then_some(class),
                        None,
                        true,
                    );
                }
            }
            for (suffix, title) in
                [("temp", "Temperature"), ("set_temp", "Target temperature"), ("probe_temp", "Probe temperature")]
            {
                if prefix == "cav2_" && suffix == "probe_temp" && no_second_probe {
                    continue;
                }
                let key = format!("{prefix}{suffix}");
                let enabled = suffix == "set_temp"
                    || (flag(&v[format!("{prefix}unit_on")]) == Some(true)
                        && (suffix != "probe_temp" || flag(&v[format!("{prefix}probe_on")]) == Some(true)));
                if let Some(n) = number(&v[&key]).filter(|n| enabled && (2..=1200).contains(n)) {
                    add(&key, &format!("{label} {title}"), n.to_string(), Some("temperature"), Some("°F"), false);
                }
            }
            let key = format!("{prefix}cook_mode");
            let modes = [
                "off",
                "bake",
                "roast",
                "broil",
                "stone",
                "convectionBake",
                "convectionRoast",
                "convectionBroil",
                "convection",
                "proof",
                "dehydrate",
                "selfClean",
                "warm",
            ];
            if let Some(n) = v[&key].as_u64().and_then(|n| modes.get(n as usize)) {
                add(&key, &format!("{label} mode"), (*n).into(), None, None, false);
            }
        }
    } else if matches!(series, Some(6 | 20)) {
        for (key, label, values) in [
            (
                "wash_status",
                "Status",
                &[
                    "idle",
                    "startPending",
                    "running",
                    "restartPending",
                    "cancelPending",
                    "drying",
                    "complete",
                    "delayed",
                    "error",
                ][..],
            ),
            (
                "wash_cycle",
                "Cycle",
                &[
                    "idle",
                    "auto",
                    "normal",
                    "heavy",
                    "quick",
                    "potsAndPans",
                    "soakAndScrub",
                    "light",
                    "crystalChina",
                    "rinseAndHold",
                    "plastics",
                    "energy",
                    "extraQuiet",
                ][..],
            ),
        ] {
            if let Some(s) = v[key].as_u64().and_then(|n| values.get(n as usize)) {
                add(key, label, (*s).into(), None, None, false);
            }
        }
    } else if series.is_some() && !matches!(series, Some(21 | 23)) {
        for (prefix, label) in [
            ("ref_", "Refrigerator"),
            ("ref2_", "Second refrigerator"),
            ("frz_", "Freezer"),
            ("frz2_", "Second freezer"),
            ("wine_", "Wine"),
            ("wine2_", "Second wine"),
        ] {
            for (suffix, title) in [("display_temp", "Temperature"), ("set_temp", "Target temperature")] {
                let key = format!("{prefix}{suffix}");
                if let Some(n) = number(&v[&key]).filter(|n| (-40..=150).contains(n)) {
                    add(&key, &format!("{label} {title}"), n.to_string(), Some("temperature"), Some("°F"), false);
                }
            }
            let key = format!("{prefix}door_ajar");
            if let Some(b) = flag(&v[&key]) {
                add(&key, &format!("{label} door"), if b { "on" } else { "off" }.into(), Some("door"), None, true);
            }
        }
    }
    out
}
