//! Expand device discovery envelopes before applying any entity changes.
use super::{DEV_ABBREV, expand, normalize, s, triggers, valid_control};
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
    if triggers::device_identifier(root).is_none() {
        bail!("device discovery needs device identifiers");
    }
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
        let mut devices = BTreeSet::from([triggers::device_identifier(root).unwrap()]);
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
            let id = triggers::device_identifier(&json!({"device":child})).ok_or("child device needs identifiers")?;
            if !devices.insert(id) {
                bail!("duplicate device identifier in device discovery");
            }
            child["via_device"] = json!(triggers::device_identifier(root).unwrap());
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
            "binary_sensor",
            "switch",
            "light",
            "cover",
            "lock",
            "fan",
            "climate",
            "button",
            "number",
            "select",
            "text",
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
        let merged = normalize(&merged);
        if merged.get("qos").is_some_and(|q| q.as_u64() != Some(0)) {
            bail!("device discovery currently supports QoS 0 subscriptions only");
        }
        if s(&merged, "encoding").is_some_and(|e| !e.eq_ignore_ascii_case("utf-8")) {
            bail!("device discovery currently supports UTF-8 only");
        }
        if platform == "device_automation" {
            if !triggers::valid_device(&merged) {
                bail!("invalid device trigger in discovery");
            }
        } else if s(&merged, "unique_id").is_none_or(|v| v.is_empty()) || !valid_control(platform, &merged) {
            bail!("component needs a unique ID and valid control settings");
        }
        out.push(Component { id: id.clone(), platform: platform.into(), config: Some(merged) });
    }
    Ok(())
}
