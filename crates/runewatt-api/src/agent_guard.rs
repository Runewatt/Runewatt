//! The bulk-change guard for AI agents (docs/api.md, "MCP"). A `run_api` call that would change
//! many entities, or any lock, alarm panel or cover, or that makes or revokes a token, or deletes
//! an automation, scene or script, doesn't run at first: it answers with a preview of what it
//! would do and a one-time `confirm` code. The same call again, with that code, runs it.
//!
//! The point is a pause where the person can see it. An MCP client that asks before each
//! `run_api` shows the second call with the preview in view; one that doesn't still gets an
//! answer saying what to show the person first. The code is bound to the token and to the exact
//! arguments, is used once and lasts [`CONFIRM_FOR`]; if what the call would touch changes in the
//! meantime, a new preview comes back instead.
//!
//! Only calls the token may make are previewed: one it can't make is refused as before, so a
//! preview never names what the token couldn't change, and it names only entities it can read.

use crate::scope::ScopeSet;
use parking_lot::Mutex;
use runewatt_core::{EntityId, Runewatt};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// More entities than this in one call asks first.
pub const MAX_QUIET_TARGETS: usize = 10;
/// What a code stays good for.
pub const CONFIRM_FOR: Duration = Duration::from_secs(300);
/// Codes waiting, per token and in all; a token's oldest goes first.
const MAX_PER_TOKEN: usize = 16;
const MAX_WAITING: usize = 1024;
/// Entities a preview names; the rest are counted.
const MAX_NAMED: usize = 50;

/// Domains whose every change asks first: what opens the house, turns off its alarm, or moves
/// a door, gate or blind.
const SENSITIVE_DOMAINS: &[&str] = &["lock", "alarm_control_panel", "cover"];

/// Operations that always ask first.
const ALWAYS: &[(&str, &str)] = &[
    ("create_token", "makes an access token"),
    ("revoke_token", "revokes an access token, closing whatever uses it"),
    ("delete_automation", "deletes an automation"),
    ("delete_scene", "deletes a scene"),
    ("delete_script", "deletes a script"),
    ("import_ha", "imports a Home Assistant configuration"),
];

/// What a call would do, if it needs asking: the reasons, and what it touches.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub reasons: Vec<String>,
    pub detail: Value,
}

/// Whether `run_api` should ask before running this operation with these arguments, for a token
/// with these scopes; `may_call` is whether it has the operation's scope at all.
pub fn check(rw: &Runewatt, scopes: &ScopeSet, may_call: bool, op_id: &str, args: &Value) -> Option<Preview> {
    if !may_call {
        return None;
    }
    if let Some((_, what)) = ALWAYS.iter().find(|(op, _)| *op == op_id) {
        let mut detail = json!({"operation_id": op_id});
        for k in ["path_params", "body"] {
            if let Some(v) = args.get(k).filter(|v| !v.is_null()) {
                detail[k] = v.clone();
            }
        }
        return Some(Preview { reasons: vec![format!("it {what}")], detail });
    }
    if op_id != "call_service" {
        return None;
    }
    let pp = args.get("path_params");
    let domain = pp.and_then(|p| p.get("domain")).and_then(Value::as_str).unwrap_or("");
    let service = pp.and_then(|p| p.get("service")).and_then(Value::as_str).unwrap_or("");
    let data = args.get("body").and_then(Value::as_object).cloned().unwrap_or_default();
    if crate::rest::check_service_call(rw, scopes, domain, service, &data, None).is_err() {
        return None;
    }
    service_preview(rw, scopes, domain, service, &data)
}

/// A service call asks first when it touches more than [`MAX_QUIET_TARGETS`] entities (a
/// scene counts its members), or any lock, alarm panel or cover.
fn service_preview(
    rw: &Runewatt,
    scopes: &ScopeSet,
    domain: &str,
    service: &str,
    data: &Map<String, Value>,
) -> Option<Preview> {
    // A call the server would refuse is left to refuse.
    let targets: BTreeSet<EntityId> = rw.services.resolve_targets(domain, data).ok()??.into_iter().collect();
    let mut touched = targets.clone();
    if domain == "scene" && service == "turn_on" {
        for t in &targets {
            let members = rw.states.get(t).and_then(|s| s.attributes.get("entity_id").cloned());
            let ids = members.as_ref().and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
            touched.extend(ids.filter_map(|id| EntityId::new(id).ok()));
        }
    }
    let sensitive: Vec<&EntityId> = touched.iter().filter(|e| SENSITIVE_DOMAINS.contains(&e.domain())).collect();
    let mut reasons = Vec::new();
    if SENSITIVE_DOMAINS.contains(&domain) || !sensitive.is_empty() {
        let kinds: BTreeSet<&str> = sensitive.iter().map(|e| e.domain()).chain([domain]).collect();
        let kinds: Vec<&str> = kinds.into_iter().filter(|d| SENSITIVE_DOMAINS.contains(d)).map(kind_name).collect();
        reasons.push(format!("it changes {}", kinds.join(" and ")));
    }
    if touched.len() > MAX_QUIET_TARGETS {
        reasons.push(format!("it changes {} entities (more than {MAX_QUIET_TARGETS} at once)", touched.len()));
    }
    if reasons.is_empty() {
        return None;
    }
    let named: Vec<Value> = touched
        .iter()
        .filter(|e| scopes.can_read_entity(e.as_str()))
        .take(MAX_NAMED)
        .map(|e| {
            let st = rw.states.get(e);
            let name = st.as_ref().and_then(|s| s.attributes.get("friendly_name").cloned()).unwrap_or(Value::Null);
            json!({"entity_id": e.as_str(), "name": name, "state": st.map(|s| s.state.clone())})
        })
        .collect();
    let mut detail = json!({
        "operation_id": "call_service", "service": format!("{domain}.{service}"),
        "data": data, "entity_count": touched.len(), "entities": named,
    });
    if touched.len() > named.len() {
        detail["more_entities"] = json!(touched.len() - named.len());
    }
    Some(Preview { reasons, detail })
}

fn kind_name(domain: &str) -> &'static str {
    match domain {
        "lock" => "a lock",
        "alarm_control_panel" => "an alarm panel",
        _ => "a cover (a door, gate, garage door or blind)",
    }
}

struct Waiting {
    token_id: String,
    args: Value,
    preview: Preview,
    at: Instant,
}

/// Codes waiting for their second call.
#[derive(Default)]
pub struct Confirms {
    inner: Mutex<HashMap<String, Waiting>>,
}

/// What [`Confirms::take`] decided.
#[derive(Debug, PartialEq)]
pub enum Confirmed {
    /// The code matches this token, these arguments and what the call would still do: run it.
    Yes,
    /// Unknown, expired, another token's, or for other arguments.
    Unknown,
    /// What the call would do has changed since the preview.
    Changed,
}

impl Confirms {
    /// Remember a preview; returns its code.
    pub fn ask(&self, token_id: &str, args: &Value, preview: Preview) -> String {
        let code = hex::encode(rand::random::<[u8; 16]>());
        let mut m = self.inner.lock();
        let now = Instant::now();
        m.retain(|_, w| now.duration_since(w.at) < CONFIRM_FOR);
        let mut mine: Vec<(String, Instant)> =
            m.iter().filter(|(_, w)| w.token_id == token_id).map(|(k, w)| (k.clone(), w.at)).collect();
        mine.sort_by_key(|(_, at)| *at);
        while mine.len() >= MAX_PER_TOKEN {
            m.remove(&mine.remove(0).0);
        }
        if m.len() >= MAX_WAITING
            && let Some(old) = m.iter().min_by_key(|(_, w)| w.at).map(|(k, _)| k.clone())
        {
            m.remove(&old);
        }
        m.insert(code.clone(), Waiting { token_id: token_id.into(), args: without_confirm(args), preview, at: now });
        code
    }

    /// The second call: is `code` this token's, for these arguments, and would the call still
    /// do what the preview said? A code is used once, whatever the answer.
    pub fn take(&self, token_id: &str, code: &str, args: &Value, now: &Preview) -> Confirmed {
        let mut m = self.inner.lock();
        let Some(w) = m.remove(code) else { return Confirmed::Unknown };
        if w.token_id != token_id || w.at.elapsed() >= CONFIRM_FOR || w.args != without_confirm(args) {
            if w.token_id != token_id {
                // Someone else's code isn't spent by a guess.
                m.insert(code.into(), w);
            }
            return Confirmed::Unknown;
        }
        if *now != w.preview { Confirmed::Changed } else { Confirmed::Yes }
    }
}

/// The arguments the code is bound to: everything but the code itself.
fn without_confirm(args: &Value) -> Value {
    let mut a = args.clone();
    if let Some(m) = a.as_object_mut() {
        m.remove("confirm");
    }
    a
}

/// What `run_api` answers instead of running the call.
pub fn answer(preview: &Preview, code: &str, again: bool) -> Value {
    let said = if again { "What this call would do changed since the last preview. " } else { "" };
    json!({
        "confirm_required": true,
        "done": false,
        "why": preview.reasons,
        "preview": preview.detail,
        "confirm": code,
        "expires_in_seconds": CONFIRM_FOR.as_secs(),
        "next": format!("{said}Nothing was changed. Show the person what this would do and why it asks, and only if they agree, \
    call run_api again with exactly the same arguments plus \"confirm\": \"{code}\"."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::ServiceDescription;

    fn house() -> Runewatt {
        let rw = Runewatt::new_in_memory();
        let set = |id: &str, state: &str, attrs: Value| {
            rw.states
                .set(EntityId::new(id).unwrap(), state, attrs.as_object().cloned().unwrap(), Default::default())
                .unwrap();
        };
        for i in 0..12 {
            set(&format!("light.l{i}"), "off", json!({"friendly_name": format!("Lamp {i}")}));
        }
        set("lock.front", "locked", json!({"friendly_name": "Front door"}));
        set("cover.blind", "closed", json!({}));
        set("scene.party", "scening", json!({"entity_id": ["light.l0", "lock.front"]}));
        for (d, s) in [("light", "turn_on"), ("lock", "unlock"), ("homeassistant", "turn_off"), ("scene", "turn_on")] {
            rw.services.register_fn(d, s, ServiceDescription::default(), |_| async { Ok(None) }).unwrap();
        }
        rw
    }
    fn call(domain: &str, service: &str, body: Value) -> Value {
        json!({"operation_id": "call_service", "path_params": {"domain": domain, "service": service}, "body": body})
    }

    #[test]
    fn many_entities_locks_covers_and_tokens_ask_first() {
        let rw = house();
        let all = ScopeSet::admin();
        let check = |a: &Value| check(&rw, &all, true, a["operation_id"].as_str().unwrap(), a);
        // A few lights don't.
        assert_eq!(check(&call("light", "turn_on", json!({"entity_id": ["light.l0", "light.l1"]}))), None);
        assert_eq!(check(&json!({"operation_id": "set_state"})), None);
        // All twelve do.
        let p = check(&call("light", "turn_on", json!({"entity_id": "all"}))).unwrap();
        assert_eq!(p.reasons, ["it changes 12 entities (more than 10 at once)"]);
        assert_eq!(p.detail["entity_count"], 12);
        assert_eq!(p.detail["entities"][0], json!({"entity_id": "light.l0", "name": "Lamp 0", "state": "off"}));
        // Any lock does, even by another domain's service, or as a scene's member.
        let p = check(&call("lock", "unlock", json!({"entity_id": "lock.front"}))).unwrap();
        assert_eq!(p.reasons, ["it changes a lock"]);
        let p = check(&call("homeassistant", "turn_off", json!({"entity_id": ["cover.blind"]}))).unwrap();
        assert_eq!(p.reasons, ["it changes a cover (a door, gate, garage door or blind)"]);
        let p = check(&call("scene", "turn_on", json!({"entity_id": "scene.party"}))).unwrap();
        assert_eq!(p.reasons, ["it changes a lock"]);
        assert_eq!(p.detail["entity_count"], 3);
        // Turning everything off names both reasons.
        let p = check(&call("homeassistant", "turn_off", json!({"entity_id": "all"}))).unwrap();
        assert_eq!(p.reasons.len(), 2, "{:?}", p.reasons);
        // Tokens always do.
        let p = check(&json!({"operation_id": "create_token", "body": {"name": "x", "scopes": ["admin"]}})).unwrap();
        assert_eq!(p.reasons, ["it makes an access token"]);
        assert_eq!(p.detail["body"]["scopes"], json!(["admin"]));
        assert!(check(&json!({"operation_id": "revoke_token", "path_params": {"token_id": "tok_1"}})).is_some());

        // A call the token can't make isn't previewed (the server refuses it, naming nothing),
        // and a preview names only what the token can read.
        let lights = ScopeSet::parse_all(&[
            "services:call:light",
            "services:call:scene",
            "states:read:light.*",
            "states:read:scene.*",
        ])
        .unwrap();
        let unlock = call("lock", "unlock", json!({"entity_id": "lock.front"}));
        assert_eq!(super::check(&rw, &lights, true, "call_service", &unlock), None);
        let token = json!({"operation_id": "create_token", "body": {"name": "x", "scopes": ["admin"]}});
        assert_eq!(super::check(&rw, &lights, false, "create_token", &token), None);
        let party = call("scene", "turn_on", json!({"entity_id": "scene.party"}));
        let p = super::check(&rw, &lights, true, "call_service", &party).unwrap();
        let named: Vec<&str> =
            p.detail["entities"].as_array().unwrap().iter().map(|e| e["entity_id"].as_str().unwrap()).collect();
        assert_eq!((named, &p.detail["more_entities"]), (vec!["light.l0", "scene.party"], &json!(1)));
    }

    #[test]
    fn a_code_is_the_tokens_for_those_arguments_once() {
        let c = Confirms::default();
        let args = call("lock", "unlock", json!({"entity_id": "lock.front"}));
        let p = Preview { reasons: vec!["it changes a lock".into()], detail: json!({}) };
        let code = c.ask("tok_a", &args, p.clone());
        let mut with = args.clone();
        with["confirm"] = json!(code);
        // Another token's guess doesn't spend it.
        assert_eq!(c.take("tok_b", &code, &with, &p), Confirmed::Unknown);
        assert_eq!(c.take("tok_a", &code, &with, &p), Confirmed::Yes);
        assert_eq!(c.take("tok_a", &code, &with, &p), Confirmed::Unknown, "used once");
        // Other arguments, or a changed preview, don't run.
        let code = c.ask("tok_a", &args, p.clone());
        let other = call("lock", "unlock", json!({"entity_id": "lock.back", "confirm": code}));
        assert_eq!(c.take("tok_a", &code, &other, &p), Confirmed::Unknown);
        let code = c.ask("tok_a", &args, p.clone());
        let changed = Preview { reasons: vec!["it changes 11 entities".into()], detail: json!({}) };
        assert_eq!(c.take("tok_a", &code, &args, &changed), Confirmed::Changed);
        // A token can't crowd out another's codes.
        let theirs = c.ask("tok_b", &args, p.clone());
        for _ in 0..(MAX_WAITING * 2) {
            c.ask("tok_a", &args, p.clone());
        }
        assert_eq!(c.take("tok_b", &theirs, &args, &p), Confirmed::Yes);
    }
}
