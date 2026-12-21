//! A device's own actions (ESPHome's user-defined actions, such as TECHO5's alarm_set): listed as
//! ListEntitiesServicesResponse (41), offered as `esphome_native.<node>_<action>`, run with
//! ExecuteServiceRequest (42) and, when the action answers, ExecuteServiceResponse (131).

use crate::EspHome;
use crate::pb::{Msg, Out};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use std::collections::BTreeMap;

/// How long an action that answers has to answer.
const WAIT_MS: u64 = 30_000;
const POLL: Duration = Duration::from_millis(250);

/// Lower case, with runs of anything but letters and digits as one `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// ESPHome's argument types: bool, int, float, string, then an array of each.
fn arg_schema(t: u64) -> Value {
    let one = |t: u64| match t {
        0 => "boolean",
        1 => "integer",
        2 => "number",
        _ => "string",
    };
    if (4..=7).contains(&t) {
        json!({ "type": "array", "items": { "type": one(t - 4) } })
    } else {
        json!({ "type": one(t) })
    }
}

/// The service name for an action of the device `node`.
pub fn service_name(node: &str, action: &str) -> String {
    let node = slug(node);
    if node.is_empty() { slug(action) } else { format!("{node}_{}", slug(action)) }
}

/// Offers each listed action as a service; returns them by service name.
pub fn register(node: &str, device: &str, listed: Vec<Msg>) -> BTreeMap<String, (u32, Msg)> {
    let mut out = BTreeMap::new();
    for m in listed {
        let name = m.str(1);
        let svc = service_name(node, &name);
        if svc.is_empty() {
            continue;
        }
        let mut props = serde_json::Map::new();
        let mut required = vec![];
        for a in m.messages(3) {
            let mut p = arg_schema(a.u64(2));
            if !a.str(3).is_empty() {
                p["description"] = json!(a.str(3));
            }
            if !a.bool(5) {
                required.push(a.str(1));
            }
            props.insert(a.str(1), p);
        }
        let schema = json!({ "type": "object", "properties": props, "required": required });
        // 100 is "status only": it says whether it worked, which every answering action does.
        let response = match m.u64(4) {
            1 => ResponseSupport::Optional,
            2 => ResponseSupport::Only,
            _ => ResponseSupport::None,
        };
        let description = if m.str(5).is_empty() { format!("Runs {name} on {device}.") } else { m.str(5) };
        let r = ServiceDef::new("esphome_native", &svc)
            .name(&format!("{device}: {name}"))
            .description(&description)
            .schema(schema)
            .response(response)
            .register();
        match r {
            Ok(()) => {
                out.insert(svc, (m.u32(2), m));
            }
            Err(e) => warn!("{device}: couldn't offer its action {name}: {e}"),
        }
    }
    out
}

fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|n| n != 0.0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "on" | "yes" | "1" => Some(true),
            "false" | "off" | "no" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|f: &f64| f.is_finite())
}

fn as_int(v: &Value) -> Option<i64> {
    as_f64(v).map(|f| f.round().clamp(i32::MIN as f64, i32::MAX as f64) as i64)
}

fn as_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn zigzag(i: i64) -> u64 {
    ((i << 1) ^ (i >> 63)) as u64
}

/// One ExecuteServiceArgument; an absent value is the type's zero.
fn encode_arg(name: &str, t: u64, v: Option<&Value>) -> Result<Vec<u8>> {
    let bad = |want: &str| Error::invalid(format!("{name} must be {want}"));
    let o = Out::default();
    let items = |v: Option<&Value>| -> Vec<Value> {
        match v {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::Null) | None => vec![],
            Some(one) => vec![one.clone()],
        }
    };
    let o = match (t, v) {
        (_, Some(Value::Null)) | (0..=3, None) => o,
        (0, Some(v)) => o.bool(1, as_bool(v).ok_or_else(|| bad("true or false"))?),
        (1, Some(v)) => {
            let i = as_int(v).ok_or_else(|| bad("a whole number"))?;
            // legacy_int (int32) for older firmware, int (sint32) for the rest.
            o.varint(2, i as u64).sint(5, i)
        }
        (2, Some(v)) => o.f32(3, as_f64(v).ok_or_else(|| bad("a number"))? as f32),
        (3, Some(v)) => o.str(4, &as_string(v)),
        (4, v) => items(v).iter().try_fold(o, |o, x| {
            Ok::<_, Error>(o.each_varint(6, as_bool(x).ok_or_else(|| bad("a list of true or false"))? as u64))
        })?,
        (5, v) => items(v).iter().try_fold(o, |o, x| {
            Ok::<_, Error>(o.each_varint(7, zigzag(as_int(x).ok_or_else(|| bad("a list of whole numbers"))?)))
        })?,
        (6, v) => items(v).iter().try_fold(o, |o, x| {
            Ok::<_, Error>(o.fixed32(8, (as_f64(x).ok_or_else(|| bad("a list of numbers"))? as f32).to_bits()))
        })?,
        (_, v) => items(v).iter().fold(o, |o, x| o.bytes(9, as_string(x).as_bytes())),
    };
    Ok(o.0)
}

/// Runs one of a device's actions for a call to its service.
pub fn execute(p: &mut EspHome, host: &str, call: &ServiceCall) -> Result<Option<Value>> {
    let (key, info) = p.devs[host].actions[&call.service].clone();
    let mut o = Out::default().fixed32(1, key);
    for a in info.messages(3) {
        let name = a.str(1);
        let v = call.data.get(&name);
        if v.is_none_or(Value::is_null) && !a.bool(5) {
            return Err(Error::invalid(format!("{} needs {name}", call.service)));
        }
        // Arguments go in the order the device listed them.
        o = o.bytes(2, &encode_arg(&name, a.u64(2), v)?);
    }
    let mode = info.u64(4);
    let want_data = match mode {
        1 => call.return_response,
        2 => true,
        _ => false,
    };
    let call_id = if mode == 0 {
        0
    } else {
        p.next_call = p.next_call.wrapping_add(1).max(1);
        p.next_call
    };
    p.send(host, 42, o.varint(3, call_id as u64).bool(4, want_data).0)?;
    if call_id == 0 {
        if let Err(e) = p.pump(host) {
            p.drop_conn(host, &e.to_string());
        }
        return Ok(None);
    }
    let reply = wait_reply(p, host, call_id);
    // Whatever else came in while it ran.
    if let Err(e) = p.pump(host) {
        p.drop_conn(host, &e.to_string());
    }
    let reply = reply?;
    if !reply.bool(2) {
        let why = reply.str(3);
        bail!("{}", if why.is_empty() { "the device says the action failed".to_string() } else { why });
    }
    if !want_data {
        return Ok(None);
    }
    let data = reply.bytes(4);
    Ok(Some(if data.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(data).unwrap_or_else(|_| json!({ "response": String::from_utf8_lossy(data) }))
    }))
}

fn wait_reply(p: &mut EspHome, host: &str, call_id: u32) -> Result<Msg> {
    // A clock that stands still (as in tests) still ends the wait: quiet time counts too.
    let (start, mut quiet_ms) = (timers::now_ms(), 0);
    loop {
        let c = p.devs.get_mut(host).and_then(|d| d.conn.as_mut()).ok_or("device is offline")?;
        for (ty, pl) in c.parse()? {
            if c.housekeeping(ty, &pl)? {
                c.pending.push((ty, pl));
            }
        }
        let mine = |(t, pl): &(u16, Vec<u8>)| *t == 131 && Msg::parse(pl).is_some_and(|m| m.u32(1) == call_id);
        if let Some(i) = c.pending.iter().position(mine) {
            let (_, pl) = c.pending.remove(i);
            return Msg::parse(&pl).ok_or_else(|| Error::msg("bad answer from device"));
        }
        if quiet_ms >= WAIT_MS || timers::now_ms().saturating_sub(start) >= WAIT_MS {
            bail!("the device didn't answer within {} s", WAIT_MS / 1000);
        }
        if c.fill(POLL)? {
            quiet_ms = 0;
        } else {
            quiet_ms += POLL.as_millis() as u64;
        }
    }
}
