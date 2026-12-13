//! Bounded discovery device metadata, shared by readings and remote actions.
use super::s;
use runewatt_plugin_sdk::prelude::*;
use sha2::{Digest, Sha256};

pub struct Device {
    pub identifiers: Vec<String>,
    pub connections: Vec<(String, String)>,
}

fn text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

pub fn parse(value: &Value) -> Option<Device> {
    value.as_object()?;
    let mut identifiers = Vec::new();
    let ids = match value.get("identifiers") {
        None => vec![],
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(a)) if a.len() <= 16 => a.iter().map(Value::as_str).collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    for id in ids {
        if !text(id, 240) {
            return None;
        }
        if !identifiers.iter().any(|s| s == id) {
            identifiers.push(id.to_string());
        }
    }
    let mut connections = Vec::new();
    if let Some(raw) = value.get("connections") {
        let raw = raw.as_array()?;
        if raw.len() > 16 {
            return None;
        }
        for pair in raw {
            let pair = pair.as_array()?;
            if pair.len() != 2 {
                return None;
            }
            let kind = pair[0].as_str()?;
            let address = pair[1].as_str()?;
            if !text(kind, 32) || !text(address, 128) {
                return None;
            }
            let kind = kind.to_ascii_lowercase();
            let mut address = address.to_ascii_lowercase();
            if kind == "mac" {
                let hex = address.replace([':', '-', '.'], "");
                if hex.len() != 12 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                address = (0..6).map(|i| &hex[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":");
            }
            let pair = (kind, address);
            if !connections.contains(&pair) {
                connections.push(pair);
            }
        }
    }
    for key in
        ["name", "manufacturer", "model", "model_id", "serial_number", "sw_version", "hw_version", "suggested_area"]
    {
        if value
            .get(key)
            .is_some_and(|v| v.as_str().is_none_or(|s| s.chars().count() > 255 || s.chars().any(char::is_control)))
        {
            return None;
        }
    }
    if value.get("via_device").is_some_and(|v| v.as_str().is_none_or(|s| !text(s, 240))) {
        return None;
    }
    if identifiers.is_empty() && connections.is_empty() {
        return None;
    }
    // A stable fallback independent of connection order, owned by this plugin even
    // when a connection is already claimed by another integration.
    connections.sort();
    Some(Device { identifiers, connections })
}

impl Device {
    pub fn key(&self) -> String {
        match self.identifiers.first() {
            Some(id) => format!("id:{id}"),
            None => format!("connection:{:x}", Sha256::digest(json!(self.connections[0]).to_string().as_bytes())),
        }
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.identifiers.iter().any(|id| other.identifiers.contains(id))
            || self.connections.iter().any(|c| other.connections.contains(c))
    }
}

/// The name to show for a device: its own, unless that's a placeholder such as Z-Wave JS's
/// `nodeID_8` for a node nobody named, when its model reads better ("Range Extender 6").
pub fn name(value: &Value) -> Option<String> {
    let own = s(value, "name");
    let placeholder = own.is_some_and(|n| {
        n.strip_prefix("nodeID_").is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
    });
    let model = || {
        let m = s(value, "model")?;
        // "Range Extender 6 (ZW117)": the product code adds nothing to a name.
        let m = match m.rfind(" (") {
            Some(i) if m.ends_with(')') && i > 0 => &m[..i],
            _ => m,
        };
        Some(m.trim().to_string()).filter(|m| !m.is_empty())
    };
    if placeholder && let Some(m) = model() {
        return Some(m);
    }
    own.map(str::to_string)
}

pub fn info(value: &Value) -> Option<DeviceInfo> {
    let device = parse(value)?;
    let key = device.key();
    let identity = match device.identifiers.first() {
        Some(id) => format!("mqtt:{id}"),
        None => format!("mqtt-{key}"),
    };
    let fallback = device.identifiers.first().or_else(|| device.connections.first().map(|c| &c.1))?;
    let mut d = DeviceInfo::new(identity, name(value).as_deref().unwrap_or(fallback));
    for id in device.identifiers.iter().skip(1) {
        d = d.identifier(format!("mqtt:{id}"));
    }
    for (kind, address) in &device.connections {
        d = d.connection(kind, address);
    }
    if let Some(v) = s(value, "manufacturer") {
        d = d.manufacturer(v);
    }
    if let Some(v) = s(value, "model") {
        d = d.model(v);
    }
    if let Some(v) = s(value, "model_id") {
        d = d.model_id(v);
    }
    if let Some(v) = s(value, "serial_number") {
        d = d.serial_number(v);
    }
    if let Some(v) = s(value, "sw_version") {
        d = d.sw_version(v);
    }
    if let Some(v) = s(value, "hw_version") {
        d = d.hw_version(v);
    }
    if let Some(v) = s(value, "suggested_area") {
        d = d.area(v);
    }
    if let Some(v) = s(value, "via_device").filter(|v| !device.identifiers.iter().any(|id| id == v)) {
        d = d.via(format!("mqtt:{v}"));
    }
    Some(d)
}

pub fn trigger_id(key: &str) -> String {
    match key.strip_prefix("id:") {
        Some(id) => format!("mqtt-trigger:{id}"),
        None => format!("mqtt-{key}-trigger"),
    }
}

pub fn merge(old: &Value, new: &Value) -> Option<Value> {
    let mut result = old.as_object()?.clone();
    result.extend(new.as_object()?.clone());
    if let Some(old) = parse(old) {
        let new = parse(new)?;
        let mut ids = old.identifiers;
        for id in new.identifiers {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let mut connections = old.connections;
        for c in new.connections {
            if !connections.contains(&c) {
                connections.push(c);
            }
        }
        result.insert("identifiers".into(), json!(ids));
        result.insert("connections".into(), json!(connections));
    }
    let result = Value::Object(result);
    parse(&result)?;
    Some(result)
}

pub fn groups<'a>(devices: impl IntoIterator<Item = &'a Value>) -> Option<Vec<Value>> {
    let mut groups: Vec<Value> = Vec::new();
    for device in devices {
        let mut parsed = parse(device)?;
        let mut merged = device.clone();
        let mut i = 0;
        while i < groups.len() {
            if parsed.overlaps(&parse(&groups[i]).unwrap()) {
                let next = merge(&groups.remove(i), &merged)?;
                merged = next;
                parsed = parse(&merged).unwrap();
                i = 0;
            } else {
                i += 1;
            }
        }
        groups.push(merged);
    }
    Some(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unnamed_z_wave_nodes_go_by_their_model() {
        let n = |v: Value| name(&v);
        assert_eq!(
            n(json!({"name": "nodeID_8", "model": "Range Extender 6 (ZW117)"})).as_deref(),
            Some("Range Extender 6")
        );
        assert_eq!(n(json!({"name": "nodeID_8"})).as_deref(), Some("nodeID_8"), "no model: keep it");
        assert_eq!(n(json!({"name": "Hall sensor", "model": "ZSE40"})).as_deref(), Some("Hall sensor"));
        assert_eq!(n(json!({"name": "nodeID_", "model": "X"})).as_deref(), Some("nodeID_"));
        assert_eq!(n(json!({"model": "X"})), None);
    }
}
