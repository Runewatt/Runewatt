//! Expand device discovery envelopes before applying any entity changes.
use super::{DEV_ABBREV, devices, expand, normalize, s, triggers, valid_control};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeSet;

pub struct Component {
    pub id: String,
    pub platform: String,
    /// A platform-only entry removes that component.
    pub config: Option<Value>,
}

const SHARED: &[&str] = &[
    "availability",
    "availability_topic",
    "availability_mode",
    "availability_template",
    "payload_available",
    "payload_not_available",
    "command_topic",
    "state_topic",
    "qos",
    "encoding",
    "~",
];

pub fn components(root: &Value) -> Result<Vec<Component>> {
    let device = &root["device"];
    let parent = devices::parse(device).ok_or("device discovery needs valid device metadata")?;
    if s(&root["origin"], "name").is_none_or(|v| v.trim().is_empty()) {
        bail!("device discovery needs an origin name");
    }
    if root.get("components").is_none() && root.get("child_devices").is_none() {
        bail!("device discovery needs components or child_devices");
    }
    let mut out = vec![];
    if let Some(cmps) = root.get("components") {
        add_components(root, device, cmps, &mut out)?;
    }
    if let Some(children) = root.get("child_devices") {
        let children = children.as_array().ok_or("child_devices must be a list")?;
        if children.len() > 256 {
            bail!("too many child devices (maximum 256)");
        }
        let parent_id = parent.identifiers.first().cloned();
        let mut known_devices = vec![parent];
        for child in children {
            let mut child = expand(child, DEV_ABBREV);
            let cmps = child
                .get("components")
                .or_else(|| child.get("cmps"))
                .cloned()
                .ok_or("child device needs components")?;
            if !child.is_object() {
                bail!("child device must be an object");
            }
            child.as_object_mut().unwrap().remove("components");
            child.as_object_mut().unwrap().remove("cmps");
            let parsed = devices::parse(&child).ok_or("child device needs valid metadata")?;
            if parsed.identifiers.is_empty() {
                bail!("child device needs identifiers");
            }
            if known_devices.iter().any(|old| old.overlaps(&parsed)) {
                bail!("duplicate device identifier or connection in device discovery");
            }
            known_devices.push(parsed);
            child["via_device"] = json!(parent_id.as_ref().ok_or("a parent with child devices needs an identifier")?);
            add_components(root, &child, &cmps, &mut out)?;
        }
    }
    let mut ids = BTreeSet::new();
    let mut unique_ids = BTreeSet::new();
    for component in &out {
        if !ids.insert(&component.id) {
            bail!("component IDs must be unique across the device and its children");
        }
        if let Some(config) = &component.config
            && let Some(uid) = s(config, "unique_id")
            && !unique_ids.insert((&component.platform, uid))
        {
            bail!("duplicate entity unique ID in device discovery");
        }
    }
    Ok(out)
}

fn add_components(root: &Value, device: &Value, cmps: &Value, out: &mut Vec<Component>) -> Result<()> {
    let cmps = cmps.as_object().ok_or("components must be an object")?;
    if out.len() + cmps.len() > 256 {
        bail!("too many discovery components (maximum 256)");
    }
    for (id, raw) in cmps {
        if id.is_empty() || id.len() > 255 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) {
            bail!("invalid device component ID");
        }
        let config = super::expand(raw, super::ABBREV);
        let fields = config.as_object().ok_or("component must be an object")?;
        let platform = s(&config, "platform").ok_or("component needs a platform")?;
        if ![
            "sensor",
            "alarm_control_panel",
            "device_tracker",
            "event",
            "binary_sensor",
            "switch",
            "light",
            "cover",
            "valve",
            "lock",
            "fan",
            "humidifier",
            "water_heater",
            "siren",
            "lawn_mower",
            "update",
            "infrared",
            "image",
            "camera",
            "tag",
            "vacuum",
            "climate",
            "button",
            "number",
            "select",
            "text",
            "date",
            "time",
            "datetime",
            "scene",
            "notify",
            "device_automation",
        ]
        .contains(&platform)
        {
            bail!("unsupported MQTT device component: {platform}");
        }
        if fields.len() == 1 {
            out.push(Component { id: id.clone(), platform: platform.into(), config: None });
            continue;
        }
        if fields.contains_key("device") || fields.contains_key("origin") {
            bail!("device and origin cannot be overridden by a component");
        }
        let mut merged = json!({"device":device,"origin":root["origin"]});
        for key in SHARED {
            if let Some(value) = root.get(*key) {
                merged[*key] = value.clone();
            }
        }
        merged.as_object_mut().unwrap().extend(fields.clone());
        let mut merged = normalize(&merged);
        if platform == "valve" {
            super::valve::normalize(&mut merged);
        }
        if platform == "vacuum" {
            super::vacuum::normalize(&mut merged);
        }
        if platform == "siren" {
            super::siren::normalize(&mut merged);
        }
        if platform == "water_heater" {
            super::water_heater::normalize(&mut merged);
        }
        if platform == "humidifier" {
            super::humidifier::normalize(&mut merged);
        }
        super::qos(&merged)?;
        if s(&merged, "encoding").is_some_and(|e| !e.eq_ignore_ascii_case("utf-8")) {
            bail!("device discovery currently supports UTF-8 only");
        }
        if platform == "device_automation" {
            if !triggers::valid_device(&merged) {
                bail!("invalid device trigger in discovery");
            }
        } else if platform == "tag" {
            if !super::tag::valid(&merged) {
                bail!("invalid tag reader in discovery");
            }
        } else if s(&merged, "unique_id").is_none_or(|v| v.is_empty()) || !valid_control(platform, &merged) {
            bail!("component needs a unique ID and valid control settings");
        }
        out.push(Component { id: id.clone(), platform: platform.into(), config: Some(merged) });
    }
    Ok(())
}
