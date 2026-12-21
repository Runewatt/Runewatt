//! What a device asks of Runewatt as it would of Home Assistant: states to follow
//! (SubscribeHomeAssistantStateResponse 39, answered with HomeAssistantStateResponse 40) and actions
//! to run or events to fire (HomeassistantActionRequest 35, answered with 130 when it asks).
//!
//! As in Home Assistant, a device runs actions only once allowed to (`allow_actions`), and fires
//! events only under `esphome.`. Data goes as the device sent it; a data template is taken only when
//! it's a plain value (`{{ false }}`, `{{ 42 }}`), which is how TECHO5 sends typed values. A real
//! template is refused, saying so.

use crate::EspHome;
use crate::pb::{Msg, Out};
use runewatt_plugin_sdk::entity;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;

/// A device asked to follow an entity's state, or one of its attributes.
pub fn want(p: &mut EspHome, host: &str, m: &Msg) {
    let (id, attr, once) = (m.str(1), m.str(2), m.bool(3));
    let Some(d) = p.devs.get_mut(host) else { return };
    if id.is_empty() {
        return;
    }
    d.wants.insert((id.clone(), attr.clone()), once);
    follow(p);
    match entity::get_state(&id) {
        Ok(Some(s)) => {
            let attributes = serde_json::from_str::<Value>(&s.attributes).unwrap_or_else(|_| json!({}));
            send(p, host, &id, &attr, &json!({ "state": s.state, "attributes": attributes }));
        }
        Ok(None) => {}
        Err(e) => {
            if !p.warned_states {
                warn!(
                    "a device asked for the state of {id}, which this plugin may not read ({e}): allow it to read your entities"
                );
            }
            p.warned_states = true;
        }
    }
}

/// Keeps the state_changed subscription to what connected devices follow.
fn follow(p: &mut EspHome) {
    let mut ids: Vec<String> =
        p.devs.values().filter(|d| d.conn.is_some()).flat_map(|d| d.wants.keys().map(|(e, _)| e.clone())).collect();
    ids.sort();
    ids.dedup();
    if ids == p.following {
        return;
    }
    let r = if ids.is_empty() {
        events::unsubscribe("state_changed")
    } else {
        events::subscribe_entities("state_changed", &ids.iter().map(String::as_str).collect::<Vec<_>>())
    };
    match r {
        Ok(()) => p.following = ids,
        Err(e) => {
            if !p.warned_states {
                warn!("devices follow Runewatt states, but this plugin can't hear when they change ({e})");
            }
            p.warned_states = true;
        }
    }
}

/// A followed entity changed.
pub fn changed(p: &mut EspHome, ev: &Event) {
    let Some(id) = ev.entity_id() else { return };
    let new = &ev.data["new_state"];
    if !new.is_object() {
        return;
    }
    let to: Vec<(String, String)> = p
        .devs
        .iter()
        .flat_map(|(h, d)| d.wants.keys().filter(|(e, _)| e == id).map(|(_, a)| (h.clone(), a.clone())))
        .collect();
    for (host, attr) in to {
        send(p, &host, id, &attr, new);
    }
}

/// Sends a followed value if it changed since it was last sent.
fn send(p: &mut EspHome, host: &str, id: &str, attr: &str, state: &Value) {
    let Some(v) = value(state, attr) else { return };
    let Some(d) = p.devs.get_mut(host) else { return };
    let k = (id.to_string(), attr.to_string());
    let Some(once) = d.wants.get(&k).copied() else { return };
    if d.sent.get(&k) == Some(&v) {
        return;
    }
    let Some(c) = d.conn.as_mut() else { return };
    // A failed send shows up as a dead connection on the next tick.
    if c.send(40, &Out::default().str(1, id).str(2, &v).str(3, attr).0).is_err() {
        return;
    }
    d.sent.insert(k.clone(), v);
    if once {
        d.wants.remove(&k);
        follow(p);
    }
}

/// The text Home Assistant sends for a state or attribute: the state itself, on/off for a true or
/// false attribute, Python's spelling of anything else (`['a', 'b']`). Nothing for a missing one.
pub fn value(state: &Value, attr: &str) -> Option<String> {
    if attr.is_empty() {
        return state["state"].as_str().map(str::to_string);
    }
    match state["attributes"].get(attr)? {
        Value::Null => None,
        Value::Bool(b) => Some(if *b { "on" } else { "off" }.into()),
        Value::String(s) => Some(s.clone()),
        other => Some(python(other)),
    }
}

fn python(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => python_str(s),
        Value::Array(a) => format!("[{}]", a.iter().map(python).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => {
            format!(
                "{{{}}}",
                o.iter().map(|(k, v)| format!("{}: {}", python_str(k), python(v))).collect::<Vec<_>>().join(", ")
            )
        }
    }
}

fn python_str(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// A data template's value, when it's plain: text with no template in it, or `{{ <literal> }}`.
pub fn template(t: &str) -> Option<Value> {
    let s = t.trim();
    if !s.contains("{{") && !s.contains("{%") && !s.contains("{#") {
        return Some(json!(t));
    }
    let inner = s.strip_prefix("{{")?.strip_suffix("}}")?.trim();
    if inner.contains("{{") || inner.contains("}}") || inner.contains("{%") {
        return None;
    }
    match inner {
        "true" | "True" => return Some(json!(true)),
        "false" | "False" => return Some(json!(false)),
        "none" | "None" => return Some(Value::Null),
        _ => {}
    }
    if let Ok(v) = serde_json::from_str::<Value>(inner) {
        return Some(v);
    }
    let quoted = inner.len() >= 2 && inner.starts_with('\'') && inner.ends_with('\'');
    if quoted && !inner[1..inner.len() - 1].contains(['\'', '\\']) {
        return Some(json!(inner[1..inner.len() - 1]));
    }
    None
}

/// A device asked to run an action or fire an event.
pub fn action(p: &mut EspHome, host: &str, m: &Msg) {
    let Some(d) = p.devs.get(host) else { return };
    let label = if d.name.is_empty() { host.to_string() } else { d.name.clone() };
    let (service, call_id, wants_response) = (m.str(1), m.u32(6), m.bool(7));
    let mut data = serde_json::Map::new();
    for kv in m.messages(2) {
        data.insert(kv.str(1), json!(kv.str(2)));
    }
    let mut templated = None;
    for kv in m.messages(3) {
        match template(&kv.str(2)) {
            Some(v) => {
                data.insert(kv.str(1), v);
            }
            None => templated = Some(kv.str(1)),
        }
    }
    let result = (|| -> Result<Option<Value>> {
        if let Some(field) = templated {
            bail!("{field} is a template, and Runewatt takes only plain values from devices");
        }
        if m.bool(5) {
            fire(p, host, &service, data)?;
            return Ok(None);
        }
        if !p.may_act(&p.devs[host]) {
            let d = p.devs.get_mut(host).unwrap();
            if !d.warned_actions {
                warn!(
                    "{label} asked to run {service}; to let it, add {} under Devices that may run Runewatt actions",
                    d.mdns_name.as_deref().unwrap_or(host)
                );
            }
            d.warned_actions = true;
            bail!("this device isn't allowed to run Runewatt actions");
        }
        call(p, &service, data, wants_response)
    })();
    match &result {
        Ok(_) => debug!("{label}: ran {service}"),
        Err(e) if e.to_string().contains("isn't allowed to run") => {}
        Err(e) => warn!("{label}: {service}: {e}"),
    }
    if call_id == 0 {
        return;
    }
    let mut o = Out::default().varint(1, call_id as u64);
    match result {
        Ok(r) => {
            o = o.bool(2, true);
            if let (true, Some(r)) = (wants_response, r) {
                o = o.bytes(4, r.to_string().as_bytes());
            }
        }
        Err(e) => o = o.str(3, &e.to_string()),
    }
    if let Some(c) = p.devs.get_mut(host).and_then(|d| d.conn.as_mut()) {
        let _ = c.send(130, &o.0);
    }
}

/// Fires a device's event: only `esphome.*`, as Home Assistant does, with the device's id added.
fn fire(p: &mut EspHome, host: &str, name: &str, mut data: serde_json::Map<String, Value>) -> Result<()> {
    if !name.starts_with("esphome.") {
        bail!("devices can fire only events named esphome.<something>");
    }
    data.insert("device_id".into(), json!(format!("esphome:{}", p.devs[host].mac)));
    let data = Value::Object(data);
    match events::fire(name, &data) {
        Err(e) if e.is_denied() => {
            // Without the grant, under this plugin's own name, with the event's name inside.
            let mut d = data;
            d["event_type"] = json!(name);
            events::fire("esphome_native_event", &d)
        }
        r => r,
    }
}

/// Runs an action for a device: here when it's for this plugin's own entities or devices (the
/// host refuses those as a call back into the plugin), through Runewatt otherwise.
fn call(
    p: &mut EspHome,
    service: &str,
    mut data: serde_json::Map<String, Value>,
    wants_response: bool,
) -> Result<Option<Value>> {
    let (domain, svc) = service
        .split_once('.')
        .filter(|(d, s)| !d.is_empty() && !s.is_empty())
        .ok_or_else(|| Error::invalid(format!("{service:?} isn't an action (domain.action)")))?;
    let targets: Vec<String> = match data.remove("entity_id") {
        Some(Value::String(s)) => s.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|x| x.trim().to_lowercase()).collect(),
        _ => vec![],
    };
    let own = |id: &String| p.devs.values().any(|d| d.ents.values().any(|e| &e.entity.id == id));
    let (mine, theirs): (Vec<String>, Vec<String>) = targets.into_iter().partition(own);
    let data = Value::Object(data);
    let mut answer = None;
    if domain == "esphome_native" || !mine.is_empty() {
        let local = ServiceCall {
            domain: domain.into(),
            service: svc.into(),
            entity_ids: mine,
            data: data.clone(),
            context_id: String::new(),
            user_id: None,
            return_response: wants_response,
        };
        answer = p.on_service_call(local)?;
        if theirs.is_empty() {
            return Ok(answer);
        }
    }
    let refs: Vec<&str> = theirs.iter().map(String::as_str).collect();
    let r = services::call(domain, svc, &refs, &data, wants_response)?;
    Ok(r.or(answer))
}
