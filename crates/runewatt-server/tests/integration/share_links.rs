//! Share links (`kind: share`, `dashboard:<id>[:control]` scopes) end to end: what a link
//! reads and controls follows its dashboard, sensitive controls need the PIN, the maker's
//! access caps the link, and nothing about the home or its owner leaks.

use futures::{SinkExt, StreamExt};
use runewatt_core::registry::{DeviceInfo, EntityRegistration};
use runewatt_core::{Attributes, SetStateOptions};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const LAMP: &str = "light.living_room_lamp";
const COFFEE: &str = "switch.coffee_maker";
const LOCK: &str = "lock.front_door";

async fn start(dir: &tempfile::TempDir) -> Server {
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let h = &server.runewatt;
    let dev = h
        .registries
        .devices
        .get_or_create(DeviceInfo {
            config_entry_id: Some("test".into()),
            identifiers: vec![("test".into(), "lock-1".into())],
            name: Some("Front door".into()),
            ..Default::default()
        })
        .unwrap();
    let e = h
        .register_entity(EntityRegistration {
            domain: "lock".into(),
            platform: "test".into(),
            unique_id: "front-door-lock".into(),
            original_name: Some("Front Door".into()),
            device_id: Some(dev.id),
            suggested_object_id: Some("front_door".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(e.entity_id.as_str(), LOCK);
    let mut a = Attributes::new();
    a.insert("friendly_name".into(), json!("Front Door"));
    h.states.set(runewatt_core::EntityId::new(LOCK).unwrap(), "locked", a, SetStateOptions::default()).unwrap();
    for svc in ["lock", "unlock", "open"] {
        h.services
            .register_fn("lock", svc, runewatt_core::service::ServiceDescription::default(), |_| async { Ok(None) })
            .unwrap();
    }
    server
}

async fn recv(ws: &mut Ws) -> Value {
    recv_timeout(ws, Duration::from_secs(5)).await.expect("timeout waiting for a message")
}

async fn recv_timeout(ws: &mut Ws, d: Duration) -> Option<Value> {
    loop {
        match tokio::time::timeout(d, ws.next()).await {
            Err(_) => return None,
            Ok(None | Some(Err(_))) => return Some(json!({"type": "__closed"})),
            Ok(Some(Ok(Message::Text(t)))) => return Some(serde_json::from_str(&t).unwrap()),
            Ok(Some(Ok(Message::Close(_)))) => return Some(json!({"type": "__closed"})),
            Ok(Some(Ok(_))) => continue,
        }
    }
}

async fn connect(server: &Server, token: &str) -> Ws {
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_required");
    ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
    let m = recv(&mut ws).await;
    assert_eq!(m["type"], "auth_ok", "{m}");
    ws
}

async fn call(ws: &mut Ws, id: u64, mut msg: Value) -> Value {
    msg["id"] = json!(id);
    ws.send(Message::Text(msg.to_string().into())).await.unwrap();
    loop {
        let m = recv(ws).await;
        if m["type"] == "__closed" {
            return m;
        }
        if m["id"] == id && m["type"] == "result" {
            return m;
        }
    }
}

async fn rest(server: &Server, token: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let url = format!("http://{}{path}", server.local_addr);
    let c = reqwest::Client::new();
    let mut rb = match method {
        "GET" => c.get(&url),
        "POST" => c.post(&url),
        _ => unreachable!(),
    }
    .bearer_auth(token);
    if let Some(b) = body {
        rb = rb.json(&b);
    }
    let resp = rb.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn guest_dashboard(with_lamp: bool) -> Value {
    let mut cards = vec![json!({"id": "door", "type": "tile", "entity": LOCK})];
    if with_lamp {
        cards.insert(0, json!({"id": "lamp", "type": "tile", "entity": LAMP}));
    }
    json!({"format": 1, "id": "guest", "title": "Guest", "sections": [{"id": "s", "cards": cards}]})
}

async fn save(ws: &mut Ws, id: u64, d: Value) {
    let r = call(ws, id, json!({"type": "runewatt/dashboards/save", "dashboard": d})).await;
    assert_eq!(r["success"], true, "{r}");
}

/// Mint a share link from `ws` (whose token is the link's maker).
async fn share(ws: &mut Ws, id: u64, scope: &str, pin: Option<&str>) -> (String, String) {
    let mut req = json!({"type": "runewatt/tokens/create", "name": "Guests", "kind": "share", "scopes": [scope]});
    if let Some(p) = pin {
        req["pin"] = json!(p);
    }
    let r = call(ws, id, req).await;
    assert_eq!(r["success"], true, "{r}");
    (r["result"]["token"].as_str().unwrap().to_owned(), r["result"]["record"]["id"].as_str().unwrap().to_owned())
}

fn ids(states: &Value) -> Vec<String> {
    let mut v: Vec<String> =
        states.as_array().unwrap().iter().map(|s| s["entity_id"].as_str().unwrap().to_owned()).collect();
    v.sort();
    v
}

fn service(domain: &str, svc: &str, entity: Option<&str>) -> Value {
    let mut m = json!({"type": "call_service", "domain": domain, "service": svc});
    if let Some(e) = entity {
        m["target"] = json!({"entity_id": e});
    }
    m
}

#[tokio::test]
async fn view_only_link_sees_only_its_dashboard_and_nothing_about_the_home() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    save(&mut admin, 1, guest_dashboard(true)).await;
    save(&mut admin, 2, json!({"format": 1, "id": "kitchen", "title": "Kitchen", "sections": [{"id": "s", "cards": [{"id": "c", "type": "tile", "entity": COFFEE}]}]})).await;
    let (link, _) = share(&mut admin, 3, "dashboard:guest", None).await;

    let mut g = connect(&server, &link).await;
    let r = call(&mut g, 1, json!({"type": "get_states"})).await;
    assert_eq!(ids(&r["result"]), vec![LAMP.to_owned(), LOCK.to_owned()], "{r}");
    let r = call(&mut g, 2, service("light", "turn_on", Some(LAMP))).await;
    assert_eq!(r["success"], false, "view-only can't control: {r}");

    let r = call(&mut g, 3, json!({"type": "runewatt/dashboards/list"})).await;
    let listed: Vec<&str> =
        r["result"].as_array().unwrap().iter().map(|d| d["dashboard_id"].as_str().unwrap()).collect();
    assert_eq!(listed, vec!["guest"], "{r}");
    let r = call(&mut g, 4, json!({"type": "runewatt/dashboards/get", "dashboard_id": "kitchen"})).await;
    assert_eq!(r["success"], false);
    let r = call(&mut g, 5, json!({"type": "runewatt/dashboards/get", "dashboard_id": "guest"})).await;
    assert_eq!(r["result"]["sections"][0]["cards"].as_array().unwrap().len(), 2, "{r}");
    let r = call(&mut g, 6, json!({"type": "runewatt/dashboards/export", "dashboard_id": "guest"})).await;
    assert_eq!(r["success"], false);

    // No location, no owner, no activity, no services.
    let r = call(&mut g, 7, json!({"type": "get_config"})).await;
    assert!(r["result"].get("latitude").is_none() && r["result"].get("config_dir").is_none(), "{r}");
    assert!(r["result"]["unit_system"].is_object(), "{r}");
    let r = call(&mut g, 8, json!({"type": "auth/current_user"})).await;
    assert_eq!(r["result"]["name"], "Guests", "{r}");
    assert_eq!(r["result"]["is_admin"], false);
    let r = call(&mut g, 9, json!({"type": "get_services"})).await;
    assert_eq!(r["result"], json!({}), "{r}");
    let r = call(&mut g, 10, json!({"type": "runewatt/activity/list"})).await;
    assert_eq!(r["result"].as_array().map_or(0, Vec::len), 0, "{r}");
    let r = call(&mut g, 11, json!({"type": "runewatt/share/info"})).await;
    assert_eq!(r["result"]["dashboards"], json!([{"id": "guest", "control": false}]), "{r}");
    assert_eq!(r["result"]["control"], false);
    let r = call(&mut g, 12, json!({"type": "runewatt/tokens/create", "name": "x", "scopes": ["states:read:*"]})).await;
    assert_eq!(r["success"], false, "a link can't mint: {r}");
    let r = call(&mut g, 13, json!({"type": "render_template", "template": "{{ states.light | count }}"})).await;
    assert_eq!(r["error"]["code"], "unauthorized", "a link can't render templates: {r}");
    let r = call(&mut g, 14, json!({"type": "execute_script", "sequence": [{"delay": 0}]})).await;
    assert_eq!(r["error"]["code"], "unauthorized", "a link can't run actions: {r}");
    let r = call(&mut g, 15, json!({"type": "subscribe_trigger", "trigger": {"trigger": "state", "entity_id": LAMP}}))
        .await;
    assert_eq!(r["error"]["code"], "unauthorized", "a link can't follow triggers: {r}");

    // Same over REST.
    let (st, cfg) = rest(&server, &link, "GET", "/api/config", None).await;
    assert_eq!(st, 200);
    assert!(cfg.get("latitude").is_none() && cfg.get("allowlist_external_dirs").is_none(), "{cfg}");
    let (_, svcs) = rest(&server, &link, "GET", "/api/services", None).await;
    assert_eq!(svcs, json!([]));
    let (_, evs) = rest(&server, &link, "GET", "/api/events", None).await;
    assert_eq!(evs, json!([]));
    let (_, states) = rest(&server, &link, "GET", "/api/states", None).await;
    assert_eq!(ids(&states), vec![LAMP.to_owned(), LOCK.to_owned()]);
    let (st, _) = rest(&server, &link, "GET", &format!("/api/states/{COFFEE}"), None).await;
    assert_ne!(st, 200);
    let (st, _) = rest(&server, &link, "POST", "/api/template", Some(json!({"template": "{{ 1 }}"}))).await;
    assert_eq!(st, 401);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn control_link_does_what_its_cards_do_and_locks_need_the_pin() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    save(&mut admin, 1, guest_dashboard(true)).await;
    let (link, _) = share(&mut admin, 2, "dashboard:guest:control", Some("2468")).await;
    let (nopin, _) = share(&mut admin, 3, "dashboard:guest:control", None).await;

    let mut g = connect(&server, &link).await;
    let r = call(&mut g, 1, service("light", "turn_on", Some(LAMP))).await;
    assert_eq!(r["success"], true, "{r}");
    // Off the dashboard, untargeted, or by area: refused.
    let r = call(&mut g, 2, service("switch", "turn_on", Some(COFFEE))).await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut g, 3, service("light", "turn_on", None)).await;
    assert_eq!(r["success"], false, "untargeted: {r}");
    let r = call(
        &mut g,
        4,
        json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"area_id": "living_room"}}),
    )
    .await;
    assert_eq!(r["success"], false, "by area: {r}");
    let r = call(
        &mut g,
        5,
        json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"entity_id": "all"}}),
    )
    .await;
    assert_eq!(r["success"], false, "all: {r}");
    // Only the services it may call are listed.
    let r = call(&mut g, 6, json!({"type": "get_services"})).await;
    assert!(r["result"]["light"]["turn_on"].is_object() && r["result"].get("switch").is_none(), "{r}");

    // Locking is safe; unlocking needs the PIN.
    let r = call(&mut g, 7, service("lock", "lock", Some(LOCK))).await;
    assert_eq!(r["success"], true, "{r}");
    let r = call(&mut g, 8, service("lock", "unlock", Some(LOCK))).await;
    assert_eq!(r["error"]["code"], "pin_required", "{r}");
    let pin_call = |pin: &str| json!({"type": "runewatt/share/call", "domain": "lock", "service": "unlock", "target": {"entity_id": LOCK}, "pin": pin});
    let r = call(&mut g, 9, pin_call("1111")).await;
    assert_eq!(r["error"]["code"], "pin_wrong", "{r}");
    let r = call(&mut g, 10, pin_call("2468")).await;
    assert_eq!(r["success"], true, "{r}");
    // The PIN unlocks only what the dashboard offers.
    let r = call(&mut g, 11, json!({"type": "runewatt/share/call", "domain": "switch", "service": "turn_on", "target": {"entity_id": COFFEE}, "pin": "2468"})).await;
    assert_eq!(r["success"], false, "{r}");
    // Over REST the PIN can't be given at all.
    let (st, _) = rest(&server, &link, "POST", "/api/services/lock/unlock", Some(json!({"entity_id": LOCK}))).await;
    assert_ne!(st, 200);
    let (st, _) = rest(&server, &link, "POST", "/api/services/light/turn_off", Some(json!({"entity_id": LAMP}))).await;
    assert_eq!(st, 200);

    // Five wrong tries lock it, even for the right PIN.
    for i in 0..5 {
        let r = call(&mut g, 20 + i, pin_call("0000")).await;
        assert!(r["error"]["code"] == "pin_wrong" || r["error"]["code"] == "pin_locked", "{r}");
    }
    let r = call(&mut g, 30, pin_call("2468")).await;
    assert_eq!(r["error"]["code"], "pin_locked", "{r}");

    // Without a PIN the lock is view-only.
    let mut n = connect(&server, &nopin).await;
    let r = call(&mut n, 1, service("lock", "unlock", Some(LOCK))).await;
    assert_eq!(r["error"]["code"], "unauthorized", "{r}");
    let r = call(&mut n, 2, service("light", "toggle", Some(LAMP))).await;
    assert_eq!(r["success"], true, "{r}");

    // A PIN is only for share links, and must be 4-8 digits.
    let r = call(&mut admin, 40, json!({"type": "runewatt/tokens/create", "name": "x", "kind": "share", "scopes": ["dashboard:guest"], "pin": "12"})).await;
    assert_eq!(r["success"], false);
    let r = call(
        &mut admin,
        41,
        json!({"type": "runewatt/tokens/create", "name": "x", "scopes": ["states:read:*"], "pin": "1234"}),
    )
    .await;
    assert_eq!(r["success"], false);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn link_follows_dashboard_edits() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    save(&mut admin, 1, guest_dashboard(true)).await;
    let (link, _) = share(&mut admin, 2, "dashboard:guest:control", None).await;
    let mut g = connect(&server, &link).await;
    let r = call(&mut g, 1, json!({"type": "get_states"})).await;
    assert!(ids(&r["result"]).contains(&LAMP.to_owned()));

    // The lamp comes off the dashboard: REST stops at once, the live session closes.
    save(&mut admin, 3, guest_dashboard(false)).await;
    let (_, states) = rest(&server, &link, "GET", "/api/states", None).await;
    assert_eq!(ids(&states), vec![LOCK.to_owned()]);
    let (st, _) = rest(&server, &link, "POST", "/api/services/light/turn_on", Some(json!({"entity_id": LAMP}))).await;
    assert_ne!(st, 200);
    let m = recv_timeout(&mut g, Duration::from_secs(12)).await;
    assert_eq!(m, Some(json!({"type": "__closed"})), "the session should close when the dashboard changes");
    let mut g = connect(&server, &link).await;
    let r = call(&mut g, 1, json!({"type": "get_states"})).await;
    assert_eq!(ids(&r["result"]), vec![LOCK.to_owned()]);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_makers_access_caps_the_link_and_revoking_the_maker_revokes_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    save(&mut admin, 1, guest_dashboard(true)).await;
    // A token that sees and switches lights only.
    let r = call(
        &mut admin,
        2,
        json!({"type": "runewatt/tokens/create", "name": "lights", "scopes":
        ["states:read:light.*", "services:call:light", "dashboards:read", "history:read", "tokens:manage"]}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let maker = r["result"]["token"].as_str().unwrap().to_owned();
    let maker_id = r["result"]["record"]["id"].as_str().unwrap().to_owned();
    let mut m = connect(&server, &maker).await;
    let (link, _) = share(&mut m, 1, "dashboard:guest:control", Some("1357")).await;

    let (_, states) = rest(&server, &link, "GET", "/api/states", None).await;
    assert_eq!(ids(&states), vec![LAMP.to_owned()], "the lock's card is beyond the maker");
    let mut g = connect(&server, &link).await;
    let r = call(&mut g, 1, json!({"type": "runewatt/share/call", "domain": "lock", "service": "unlock", "target": {"entity_id": LOCK}, "pin": "1357"})).await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut g, 2, service("light", "turn_on", Some(LAMP))).await;
    assert_eq!(r["success"], true, "{r}");

    let r = call(&mut admin, 3, json!({"type": "runewatt/tokens/revoke", "token_id": maker_id})).await;
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(rest(&server, &link, "GET", "/api/states", None).await.0, 401);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn dashboard_buttons_on_a_link_ask_for_the_pin() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    save(&mut admin, 1, json!({"format": 1, "id": "guest", "title": "Guest", "sections": [{"id": "s", "cards": [
        {"id": "b", "type": "button", "actions": [{"label": "Unlock", "service": "lock.unlock", "confirm": true, "target": {"entity_id": [LOCK]}}]},
        {"id": "l", "type": "button", "actions": [{"label": "Lamp", "service": "light.toggle", "target": {"entity_id": [LAMP]}}]},
    ]}]}))
    .await;
    let (link, _) = share(&mut admin, 2, "dashboard:guest:control", Some("2468")).await;
    let mut g = connect(&server, &link).await;
    let run = |card: &str, pin: Option<&str>| {
        let mut m = json!({"type": "runewatt/dashboards/run_action", "dashboard_id": "guest", "card_id": card, "action_index": 0});
        if let Some(p) = pin {
            m["pin"] = json!(p);
        }
        m
    };
    let r = call(&mut g, 1, run("l", None)).await;
    assert_eq!(r["result"]["status"], "done", "no confirmation for an ordinary button: {r}");
    let r = call(&mut g, 2, run("b", None)).await;
    assert_eq!(r["result"]["status"], "pin_required", "{r}");
    let r = call(&mut g, 3, run("b", Some("9999"))).await;
    assert_eq!(r["error"]["code"], "pin_wrong", "{r}");
    let r = call(&mut g, 4, run("b", Some("2468"))).await;
    assert_eq!(r["result"]["status"], "done", "{r}");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn one_link_opens_several_dashboards_each_with_its_own_controls() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    save(&mut admin, 1, guest_dashboard(true)).await;
    save(&mut admin, 2, json!({"format": 1, "id": "kitchen", "title": "Kitchen", "sections": [{"id": "s", "cards": [
        {"id": "c", "type": "tile", "entity": COFFEE},
        {"id": "b", "type": "button", "actions": [{"label": "Lamp", "service": "light.toggle", "target": {"entity_id": [LAMP]}}]},
    ]}]}))
    .await;
    save(
        &mut admin,
        3,
        json!({"format": 1, "id": "garden", "title": "Garden", "sections": [{"id": "s", "cards": []}]}),
    )
    .await;
    let r = call(
        &mut admin,
        4,
        json!({"type": "runewatt/tokens/create", "name": "Guests", "kind": "share",
        "scopes": ["dashboard:guest", "dashboard:kitchen:control"]}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let link = r["result"]["token"].as_str().unwrap().to_owned();

    let mut g = connect(&server, &link).await;
    let r = call(&mut g, 1, json!({"type": "runewatt/share/info"})).await;
    assert_eq!(
        r["result"]["dashboards"],
        json!([{"id": "guest", "control": false}, {"id": "kitchen", "control": true}]),
        "{r}"
    );
    let r = call(&mut g, 2, json!({"type": "runewatt/dashboards/list"})).await;
    let mut listed: Vec<&str> =
        r["result"].as_array().unwrap().iter().map(|d| d["dashboard_id"].as_str().unwrap()).collect();
    listed.sort_unstable();
    assert_eq!(listed, vec!["guest", "kitchen"], "{r}");
    let r = call(&mut g, 3, json!({"type": "runewatt/dashboards/get", "dashboard_id": "garden"})).await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut g, 4, json!({"type": "get_states"})).await;
    assert_eq!(ids(&r["result"]), vec![LAMP.to_owned(), LOCK.to_owned(), COFFEE.to_owned()], "{r}");

    // The kitchen's controls work; the guest room is view only.
    let r = call(&mut g, 5, service("switch", "turn_on", Some(COFFEE))).await;
    assert_eq!(r["success"], true, "{r}");
    let r = call(&mut g, 6, service("lock", "lock", Some(LOCK))).await;
    assert_eq!(r["success"], false, "the guest room is view only: {r}");
    // The kitchen's button toggles the lamp (which the guest room only shows)...
    let run = |dash: &str, card: &str| json!({"type": "runewatt/dashboards/run_action", "dashboard_id": dash, "card_id": card, "action_index": 0});
    let r = call(&mut g, 7, run("kitchen", "b")).await;
    assert_eq!(r["result"]["status"], "done", "{r}");
    let r = call(&mut g, 8, run("guest", "b")).await;
    assert_eq!(r["success"], false, "{r}");

    // Each dashboard once, and nothing but dashboards.
    for scopes in
        [json!(["dashboard:guest", "dashboard:guest:control"]), json!(["dashboard:guest", "states:read:*"]), json!([])]
    {
        let r = call(
            &mut admin,
            10,
            json!({"type": "runewatt/tokens/create", "name": "x", "kind": "share", "scopes": scopes}),
        )
        .await;
        assert_eq!(r["success"], false, "{scopes}: {r}");
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_link_can_last_until_turned_off_but_not_past_its_maker() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    save(&mut admin, 1, guest_dashboard(true)).await;
    // A non-admin maker whose own token runs out in about three seconds.
    let r = call(
        &mut admin,
        2,
        json!({"type": "runewatt/tokens/create", "name": "short", "expires_in_days": 0.000035,
        "scopes": ["states:read:*", "dashboards:read", "tokens:manage"]}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let maker = r["result"]["token"].as_str().unwrap().to_owned();
    let mut m = connect(&server, &maker).await;

    // "never" is fine for a share link, not for an ordinary token from a non-admin.
    let r = call(
        &mut m,
        1,
        json!({"type": "runewatt/tokens/create", "name": "x", "scopes": ["states:read:*"], "expires_in_days": "never"}),
    )
    .await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut m, 2, json!({"type": "runewatt/tokens/create", "name": "Guests", "kind": "share", "scopes": ["dashboard:guest"], "expires_in_days": "never"})).await;
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(r["result"]["record"]["expires_at"], Value::Null, "{r}");
    let link = r["result"]["token"].as_str().unwrap().to_owned();
    assert_eq!(rest(&server, &link, "GET", "/api/states", None).await.0, 200);

    // The maker's token runs out: so does the link.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert_eq!(rest(&server, &link, "GET", "/api/states", None).await.0, 401);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn account_settings_follow_the_account_but_a_link_cant_touch_them() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    let set = json!({"type": "frontend/set_user_data", "key": "runewatt.news", "value": {"seen": {"scenes": "2026-11-28T00:00:00Z"}}});
    let r = call(&mut admin, 1, set).await;
    assert_eq!(r["success"], true, "{r}");

    // Another token of the same account (another browser, a phone) sees the same.
    let r =
        call(&mut admin, 2, json!({"type": "runewatt/tokens/create", "name": "Phone", "scopes": ["states:read:*"]}))
            .await;
    let phone = r["result"]["token"].as_str().unwrap().to_owned();
    let mut p = connect(&server, &phone).await;
    let r = call(&mut p, 1, json!({"type": "frontend/get_user_data", "key": "runewatt.news"})).await;
    assert_eq!(r["result"]["value"]["seen"]["scenes"], "2026-11-28T00:00:00Z", "{r}");

    // A link belongs to the account that made it, but stands in for no one.
    save(&mut admin, 3, guest_dashboard(true)).await;
    let (link, _) = share(&mut admin, 4, "dashboard:guest", None).await;
    let mut g = connect(&server, &link).await;
    let r = call(&mut g, 1, json!({"type": "frontend/get_user_data"})).await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut g, 2, json!({"type": "frontend/set_user_data", "key": "runewatt.news", "value": null})).await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut admin, 5, json!({"type": "frontend/get_user_data", "key": "runewatt.news"})).await;
    assert!(r["result"]["value"]["seen"].is_object(), "untouched: {r}");
    server.shutdown().await.unwrap();

    // And it's still there after a restart.
    let server = start(&dir).await;
    let mut p = connect(&server, &phone).await;
    let r = call(&mut p, 1, json!({"type": "frontend/get_user_data"})).await;
    assert!(r["result"]["value"]["runewatt.news"].is_object(), "{r}");
    server.shutdown().await.unwrap();
}

/// Notifications in the app (persistent_notification) reach an account's apps as they change,
/// but a share link sees none of them (docs/notifications.md).
#[tokio::test]
async fn notifications_in_the_app_reach_accounts_but_not_links() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    let r = call(&mut admin, 1, json!({"type": "persistent_notification/subscribe"})).await;
    assert_eq!(r["success"], true, "{r}");
    let m = recv(&mut admin).await;
    assert_eq!(m["event"], json!({"type": "current", "notifications": {}}), "{m}");

    let create = json!({"id": 2, "type": "call_service", "domain": "persistent_notification", "service": "create",
        "service_data": {"message": "Freezer open", "title": "Kitchen", "notification_id": "freezer"}});
    admin.send(Message::Text(create.to_string().into())).await.unwrap();
    let (mut done, mut event) = (false, Value::Null);
    while !done || event.is_null() {
        let m = recv(&mut admin).await;
        if m["id"] == 2 && m["type"] == "result" {
            assert_eq!(m["success"], true, "{m}");
            done = true;
        } else if m["id"] == 1 && m["type"] == "event" {
            event = m["event"].clone();
        }
    }
    assert_eq!(event["type"], "added", "{event}");
    assert_eq!(event["notifications"]["freezer"]["message"], "Freezer open", "{event}");
    assert_eq!(event["notifications"]["freezer"]["title"], "Kitchen", "{event}");

    let r = call(&mut admin, 3, json!({"type": "persistent_notification/get"})).await;
    assert_eq!(r["result"][0]["notification_id"], "freezer", "{r}");

    save(&mut admin, 4, guest_dashboard(true)).await;
    let (link, _) = share(&mut admin, 5, "dashboard:guest", None).await;
    let mut g = connect(&server, &link).await;
    let r = call(&mut g, 1, json!({"type": "persistent_notification/subscribe"})).await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut g, 2, json!({"type": "persistent_notification/get"})).await;
    assert_eq!(r["success"], false, "{r}");
    server.shutdown().await.unwrap();
}

/// Only an admin writes code cards; a narrower token that can write dashboards can't, and a
/// share link can't read them (docs/code-cards.md).
#[tokio::test]
async fn only_an_admin_writes_code_cards_and_a_link_cant_read_them() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_deref().unwrap()).await;
    let card = json!({"id": "plan", "name": "Floor plan", "source": "function card(rw) {}", "reads": ["light.*"], "calls": ["light.toggle"]});
    let r = call(&mut admin, 1, json!({"type": "runewatt/code_cards/save", "card": card})).await;
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(r["result"]["height"], 2);
    let r = call(&mut admin, 2, json!({"type": "runewatt/code_cards/save", "card": {"id": "x", "name": "X", "source": "x", "calls": ["lock.unlock"]}})).await;
    assert_eq!(r["success"], false, "an unlock refused: {r}");

    let r = call(
        &mut admin,
        3,
        json!({"type": "runewatt/tokens/create", "name": "editor", "scopes": ["dashboards:read", "dashboards:write", "states:read:*"]}),
    )
    .await;
    let mut editor = connect(&server, r["result"]["token"].as_str().unwrap()).await;
    let r = call(&mut editor, 1, json!({"type": "runewatt/code_cards/list"})).await;
    assert_eq!(r["result"].as_array().map(Vec::len), Some(1), "{r}");
    let r = call(
        &mut editor,
        2,
        json!({"type": "runewatt/code_cards/save", "card": {"id": "mine", "name": "M", "source": "x"}}),
    )
    .await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut editor, 3, json!({"type": "runewatt/code_cards/delete", "card_id": "plan"})).await;
    assert_eq!(r["success"], false, "{r}");

    // A token that reads none of what a card reads doesn't see the card; one that reads some does.
    for (id, read, want) in [(4, "states:read:switch.*", 0), (5, "states:read:light.kitchen*", 1)] {
        let r = call(
            &mut admin,
            id,
            json!({"type": "runewatt/tokens/create", "name": "narrow", "scopes": ["dashboards:read", read]}),
        )
        .await;
        let mut narrow = connect(&server, r["result"]["token"].as_str().unwrap()).await;
        let r = call(&mut narrow, 1, json!({"type": "runewatt/code_cards/list"})).await;
        assert_eq!(r["result"].as_array().map(Vec::len), Some(want), "{read}: {r}");
        let r = call(&mut narrow, 2, json!({"type": "runewatt/code_cards/get", "card_id": "plan"})).await;
        assert_eq!(r["success"], want == 1, "{read}: {r}");
    }

    save(&mut admin, 8, guest_dashboard(true)).await;
    let (link, _) = share(&mut admin, 9, "dashboard:guest", None).await;
    let mut g = connect(&server, &link).await;
    for (id, msg) in [
        (1, json!({"type": "runewatt/code_cards/list"})),
        (2, json!({"type": "runewatt/code_cards/get", "card_id": "plan"})),
    ] {
        let r = call(&mut g, id, msg).await;
        assert_eq!(r["success"], false, "{r}");
    }
    server.shutdown().await.unwrap();
}

/// A code card's token: what the card declares and the viewer may do, both; the card's
/// WebSocket commands only; calls named, in their own domain, and never at a lock but to lock
/// it; and revoked with the viewer's token (docs/code-cards.md).
#[tokio::test]
async fn a_code_cards_token_does_what_the_card_and_the_viewer_both_may() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut admin = connect(&server, server.initial_token.as_deref().unwrap()).await;
    let card = json!({
        "id": "plan", "name": "Floor plan", "source": "function card(rw) {}",
        "reads": ["light.*", "switch.*", "lock.*"],
        "calls": ["light.turn_on", "light.turn_off", "switch.turn_on", "lock.lock"],
    });
    let r = call(&mut admin, 1, json!({"type": "runewatt/code_cards/save", "card": card})).await;
    assert_eq!(r["success"], true, "{r}");
    let r = call(
        &mut admin,
        2,
        json!({"type": "runewatt/tokens/create", "name": "wall", "scopes": [
            "dashboards:read", "states:read:light.*", "states:read:lock.*", "services:call:light", "services:call:lock"
        ]}),
    )
    .await;
    let viewer_token = r["result"]["token"].as_str().unwrap().to_owned();
    let viewer_id = r["result"]["record"]["id"].as_str().unwrap().to_owned();
    let mut viewer = connect(&server, &viewer_token).await;
    // Off until it's turned on in Settings.
    let r = call(&mut viewer, 1, json!({"type": "runewatt/code_cards/token", "card_id": "plan"})).await;
    assert_eq!(r["success"], false, "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("Code cards are off"), "{r}");
    let r = call(&mut admin, 3, json!({"type": "runewatt/settings/update", "changes": {"code_cards": true}})).await;
    assert_eq!(r["success"], true, "{r}");
    let r = call(&mut viewer, 2, json!({"type": "runewatt/code_cards/token", "card_id": "plan"})).await;
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(
        r["result"]["scopes"],
        json!([
            "states:read:light.*",
            "states:read:lock.*",
            "services:call:light.turn_on",
            "services:call:light.turn_off",
            "services:call:lock.lock"
        ]),
        "no switches: the viewer can't read them"
    );
    let card_token = r["result"]["token"].as_str().unwrap().to_owned();
    let r = call(&mut viewer, 3, json!({"type": "runewatt/code_cards/token", "card_id": "nope"})).await;
    assert_eq!(r["success"], false, "{r}");

    let mut c = connect(&server, &card_token).await;
    let r = call(&mut c, 1, json!({"type": "get_states"})).await;
    let seen = ids(&r["result"]);
    assert!(!seen.is_empty() && seen.iter().all(|e| e.starts_with("light.") || e.starts_with("lock.")), "{seen:?}");
    // Nothing but its card's commands.
    for (id, msg) in [
        (2, json!({"type": "frontend/get_user_data"})),
        (3, json!({"type": "runewatt/tokens/create", "name": "x", "scopes": ["states:read:light.*"]})),
        (4, json!({"type": "get_config"})),
        (5, json!({"type": "runewatt/code_cards/token", "card_id": "plan"})),
        (6, json!({"type": "auth/current_user"})),
    ] {
        let r = call(&mut c, id, msg.clone()).await;
        assert_eq!(r["success"], false, "{msg}: {r}");
    }
    assert_eq!(rest(&server, &card_token, "GET", "/api/states", None).await.0, 401, "no REST");
    // Calls: named targets in their own domain; a lock only to lock it.
    let r = call(&mut c, 10, service("light", "turn_on", Some(LAMP))).await;
    assert_eq!(r["success"], true, "{r}");
    let r = call(&mut c, 11, service("lock", "lock", Some(LOCK))).await;
    assert_eq!(r["success"], true, "{r}");
    for (id, msg) in [
        (12, service("light", "turn_on", Some(LOCK))),
        (13, service("light", "turn_on", None)),
        (
            14,
            json!({"type": "call_service", "domain": "light", "service": "turn_on", "target": {"area_id": "living_room"}}),
        ),
        (15, service("lock", "unlock", Some(LOCK))),
    ] {
        let r = call(&mut c, id, msg.clone()).await;
        assert_eq!(r["success"], false, "{msg}: {r}");
    }
    // Saving the card unchanged keeps its tokens; changing what it runs or may do revokes them.
    let r = call(&mut admin, 4, json!({"type": "runewatt/code_cards/save", "card": card})).await;
    assert_eq!(r["success"], true, "{r}");
    assert!(server.auth.verify(&card_token).is_some());
    let mut narrower = card.clone();
    narrower["calls"] = json!(["light.turn_on"]);
    let r = call(&mut admin, 5, json!({"type": "runewatt/code_cards/save", "card": narrower})).await;
    assert_eq!(r["success"], true, "{r}");
    assert!(server.auth.verify(&card_token).is_none(), "narrowing the card revokes its tokens");
    // Turning code cards off revokes every card's tokens.
    let r = call(&mut viewer, 4, json!({"type": "runewatt/code_cards/token", "card_id": "plan"})).await;
    let card_token = r["result"]["token"].as_str().unwrap().to_owned();
    let r = call(&mut admin, 6, json!({"type": "runewatt/settings/update", "changes": {"code_cards": false}})).await;
    assert_eq!(r["success"], true, "{r}");
    assert!(server.auth.verify(&card_token).is_none(), "turning code cards off revokes their tokens");
    // Deleting a card revokes its tokens.
    let r = call(&mut admin, 7, json!({"type": "runewatt/settings/update", "changes": {"code_cards": true}})).await;
    assert_eq!(r["success"], true, "{r}");
    let r = call(&mut viewer, 5, json!({"type": "runewatt/code_cards/token", "card_id": "plan"})).await;
    let card_token = r["result"]["token"].as_str().unwrap().to_owned();
    let r = call(&mut admin, 8, json!({"type": "runewatt/code_cards/delete", "card_id": "plan"})).await;
    assert_eq!(r["success"], true, "{r}");
    assert!(server.auth.verify(&card_token).is_none(), "deleting the card revokes its tokens");
    // Revoking the viewer's token revokes the card's.
    let r = call(&mut admin, 9, json!({"type": "runewatt/code_cards/save", "card": card})).await;
    assert_eq!(r["success"], true, "{r}");
    let r = call(&mut viewer, 6, json!({"type": "runewatt/code_cards/token", "card_id": "plan"})).await;
    let card_token = r["result"]["token"].as_str().unwrap().to_owned();
    assert!(server.auth.verify(&card_token).is_some());
    assert!(server.auth.revoke(&viewer_id).unwrap());
    assert!(server.auth.verify(&card_token).is_none());
    server.shutdown().await.unwrap();
}

/// The page a code card runs in: served to anyone (it holds nothing), sandboxed, and with its
/// shim and styles beside it (docs/code-cards.md).
#[tokio::test]
async fn a_code_cards_frame_is_served_sandboxed() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let c = reqwest::Client::new();
    let base = format!("http://{}/api/code_cards/frame", server.local_addr);
    let r = c.get(&base).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let csp = r.headers()["content-security-policy"].to_str().unwrap().to_owned();
    assert!(csp.contains("sandbox allow-scripts") && !csp.contains("allow-same-origin"), "{csp}");
    assert_eq!(r.headers()["x-frame-options"], "SAMEORIGIN");
    let page = r.text().await.unwrap();
    assert!(page.contains("frame/frame.css") && page.contains("<script>"), "{page}");
    // The shim is inline, allowed by its hash: no address is a script source.
    assert!(csp.contains("script-src 'sha256-") && !csp.contains("script-src 'self'"), "{csp}");
    assert_ne!(c.get(format!("{base}/shim.js")).send().await.unwrap().status(), 200);
    for (path, kind) in [("frame.css", "text/css")] {
        let r = c.get(format!("{base}/{path}")).send().await.unwrap();
        assert_eq!(r.status(), 200, "{path}");
        assert!(r.headers()["content-type"].to_str().unwrap().starts_with(kind), "{path}");
        assert!(!r.headers().contains_key("access-control-allow-origin"), "{path}");
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_link_sees_where_someone_is_only_on_a_map_card() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    const PHONE: &str = "device_tracker.test_phone";
    let mut a = Attributes::new();
    a.insert("friendly_name".into(), json!("Phone"));
    a.insert("latitude".into(), json!(45.5));
    a.insert("longitude".into(), json!(-73.57));
    a.insert("gps_accuracy".into(), json!(12));
    server
        .runewatt
        .states
        .set(runewatt_core::EntityId::new(PHONE).unwrap(), "home", a, SetStateOptions::default())
        .unwrap();
    let mut admin = connect(&server, server.initial_token.as_ref().unwrap()).await;
    let board = |id: &str, ty: &str| json!({"format": 1, "id": id, "title": id, "sections": [{"id": "s", "cards": [{"id": "c", "type": ty, "entities": [PHONE]}]}]});
    save(&mut admin, 1, board("who", "glance")).await;
    save(&mut admin, 2, board("where", "map")).await;
    let (who, _) = share(&mut admin, 3, "dashboard:who", None).await;
    let (wher, _) = share(&mut admin, 4, "dashboard:where", None).await;

    // Only "home": no coordinates, by any road.
    let mut g = connect(&server, &who).await;
    let r = call(&mut g, 1, json!({"type": "get_states"})).await;
    let st = r["result"].as_array().unwrap().iter().find(|s| s["entity_id"] == PHONE).cloned().expect("readable");
    assert_eq!(st["state"], "home");
    assert_eq!(st["attributes"], json!({"friendly_name": "Phone"}), "{st}");
    let (code, st) = rest(&server, &who, "GET", &format!("/api/states/{PHONE}"), None).await;
    assert_eq!(code, 200);
    assert!(st["attributes"].get("latitude").is_none(), "{st}");
    let r = call(&mut g, 2, json!({"type": "subscribe_entities", "entity_ids": [PHONE]})).await;
    assert_eq!(r["success"], true, "{r}");
    let first = recv(&mut g).await;
    assert!(first["event"]["a"][PHONE]["a"].get("latitude").is_none(), "{first}");
    let mut a = Attributes::new();
    a.insert("friendly_name".into(), json!("Phone"));
    a.insert("latitude".into(), json!(45.51));
    a.insert("longitude".into(), json!(-73.58));
    server
        .runewatt
        .states
        .set(runewatt_core::EntityId::new(PHONE).unwrap(), "not_home", a, SetStateOptions::default())
        .unwrap();
    let change = recv(&mut g).await;
    assert_eq!(change["event"]["c"][PHONE]["+"]["s"], "not_home", "{change}");
    assert!(!change.to_string().contains("45.51"), "{change}");

    // A map card is there to show where things are.
    let mut m = connect(&server, &wher).await;
    let r = call(&mut m, 1, json!({"type": "get_states"})).await;
    let st = r["result"].as_array().unwrap().iter().find(|s| s["entity_id"] == PHONE).cloned().expect("readable");
    assert_eq!(st["attributes"]["latitude"], 45.51, "{st}");
}
