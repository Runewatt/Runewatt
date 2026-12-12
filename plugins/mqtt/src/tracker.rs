//! Presence reports retain location across unrelated attribute snapshots.
use super::{Readings, p, s, triggers};
use runewatt_plugin_sdk::{prelude::*, serde_json};

pub fn valid(c: &Value) -> bool {
    ["state_topic", "json_attributes_topic"].iter().any(|k| s(c, k).is_some())
        && ["state_topic", "json_attributes_topic"]
            .iter()
            .all(|k| c.get(*k).is_none_or(|v| v.as_str().is_some_and(triggers::valid_filter)))
        && c.get("source_type")
            .is_none_or(|v| matches!(v.as_str(), Some("gps" | "router" | "bluetooth" | "bluetooth_le")))
        && ["payload_home", "payload_not_home", "payload_reset"]
            .iter()
            .all(|k| c.get(*k).is_none_or(|v| v.as_str().is_some_and(|s| !s.is_empty() && s.chars().count() <= 255)))
}

pub fn receive(c: &Value, values: &mut Readings, text: &str) -> bool {
    if text.trim().is_empty() || text.chars().count() > 255 {
        return false;
    }
    if values.remove("inferred_home").is_some() {
        values.remove("in_zones");
    }
    if text == p(c, "payload_reset", "None") {
        values.remove("state");
    } else {
        let state = if text == p(c, "payload_home", "home") {
            "home"
        } else if text == p(c, "payload_not_home", "not_home") {
            "not_home"
        } else {
            text
        };
        values.insert("state".into(), state.into());
        if state == "home" && !values.contains_key("latitude") && !values.contains_key("in_zones") {
            values.insert("in_zones".into(), r#"["zone.home"]"#.into());
            values.insert("inferred_home".into(), "true".into());
        }
    }
    true
}

pub fn attributes(values: &mut Readings, attrs: &mut Value) {
    let coords = attrs.get("latitude").is_some() || attrs.get("longitude").is_some();
    if coords || attrs.get("in_zones").is_some() {
        for key in ["latitude", "longitude", "gps_accuracy", "in_zones", "inferred_home"] {
            values.remove(key);
        }
        if coords {
            if let (Some(lat), Some(lon)) = (attrs["latitude"].as_f64(), attrs["longitude"].as_f64())
                && (-90.0..=90.0).contains(&lat)
                && (-180.0..=180.0).contains(&lon)
            {
                values.insert("latitude".into(), lat.to_string());
                values.insert("longitude".into(), lon.to_string());
                let accuracy = attrs["gps_accuracy"].as_f64().filter(|n| n.is_finite()).unwrap_or(0.0).max(0.0);
                values.insert("gps_accuracy".into(), accuracy.to_string());
            }
        } else if let Some(zones) = attrs["in_zones"].as_array()
            && zones.len() <= 64
            && attrs["in_zones"].to_string().len() <= 2048
            && zones.iter().all(|v| {
                v.as_str().is_some_and(|s| {
                    s.strip_prefix("zone.").is_some_and(|id| {
                        !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                    })
                })
            })
        {
            let ids: std::collections::BTreeSet<_> = zones.iter().filter_map(Value::as_str).collect();
            values.insert("in_zones".into(), json!(ids).to_string());
        }
    }
    if let Some(attrs) = attrs.as_object_mut() {
        for key in [
            "latitude",
            "longitude",
            "gps_accuracy",
            "in_zones",
            "location_name",
            "location_error",
            "source_type",
            "tracking_type",
        ] {
            attrs.remove(key);
        }
    }
}

pub fn render(c: &Value, values: &Readings) -> (String, Value) {
    let name = values.get("state");
    let mut attrs =
        json!({"source_type":s(c,"source_type").unwrap_or("gps"),"tracking_type":"position","location_name":name});
    for key in ["latitude", "longitude", "gps_accuracy", "in_zones"] {
        if let Some(value) = values.get(key) {
            attrs[key] = serde_json::from_str(value).unwrap_or(Value::Null);
        }
    }
    let state = name.cloned().unwrap_or_else(|| "unknown".into());
    if !runewatt_plugin_sdk::host_info::has_feature("tracker-location") {
        attrs.as_object_mut().unwrap().remove("location_name");
        if name.is_none() && (values.contains_key("latitude") || values.contains_key("in_zones")) {
            attrs["location_error"] = json!("Update Runewatt to resolve tracker locations.");
        }
    }
    (state, attrs)
}
