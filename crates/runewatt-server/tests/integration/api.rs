//! End-to-end tests: real server on an ephemeral port, driven over REST and WebSocket.

use futures::{SinkExt, StreamExt};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

async fn start(dir: &tempfile::TempDir) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dir: None,
        cors_origins: vec![],
        demo: true,
        ..Default::default()
    })
    .await
    .unwrap()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn recv(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timeout").unwrap().unwrap();
        if let Message::Text(t) = msg {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string().into())).await.unwrap();
}

/// Receive until a message with the given id and type arrives (other messages are returned too).
async fn recv_until(ws: &mut Ws, id: u64, ty: &str) -> (Value, Vec<Value>) {
    let mut others = vec![];
    loop {
        let m = recv(ws).await;
        if m["id"] == id && m["type"] == ty {
            return (m, others);
        }
        others.push(m);
    }
}

async fn connect(server: &Server, token: &str) -> Ws {
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    let m = recv(&mut ws).await;
    assert_eq!(m["type"], "auth_required");
    send(&mut ws, json!({"type": "auth", "access_token": token})).await;
    let m = recv(&mut ws).await;
    assert_eq!(m["type"], "auth_ok", "{m}");
    ws
}

#[tokio::test]
async fn websocket_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let token = server.initial_token.clone().unwrap();

    // Bad token is rejected.
    let (mut bad, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    recv(&mut bad).await;
    send(&mut bad, json!({"type": "auth", "access_token": "hth_wrong"})).await;
    assert_eq!(recv(&mut bad).await["type"], "auth_invalid");

    let mut ws = connect(&server, &token).await;

    send(&mut ws, json!({"id": 1, "type": "ping"})).await;
    assert_eq!(recv(&mut ws).await, json!({"id": 1, "type": "pong"}));

    // id reuse
    send(&mut ws, json!({"id": 1, "type": "ping"})).await;
    let m = recv(&mut ws).await;
    assert_eq!(m["error"]["code"], "id_reuse");

    send(&mut ws, json!({"id": 2, "type": "get_states"})).await;
    let m = recv(&mut ws).await;
    assert_eq!(m["success"], true);
    let states = m["result"].as_array().unwrap();
    let lamp = states.iter().find(|s| s["entity_id"] == "light.living_room_lamp").expect("demo light");
    assert_eq!(lamp["state"], "off");
    for k in ["last_changed", "last_reported", "last_updated", "context", "attributes"] {
        assert!(lamp.get(k).is_some(), "missing {k}");
    }

    send(&mut ws, json!({"id": 3, "type": "subscribe_events", "event_type": "state_changed"})).await;
    assert_eq!(recv(&mut ws).await, json!({"id": 3, "type": "result", "success": true, "result": null}));

    send(&mut ws, json!({"id": 4, "type": "subscribe_entities", "entity_ids": ["light.living_room_lamp"]})).await;
    assert_eq!(recv(&mut ws).await["success"], true);
    let initial = recv(&mut ws).await;
    assert_eq!(initial["id"], 4);
    assert_eq!(initial["event"]["a"]["light.living_room_lamp"]["s"], "off");
    assert!(initial["event"]["a"]["light.living_room_lamp"]["lc"].is_f64());

    send(
        &mut ws,
        json!({"id": 5, "type": "call_service", "domain": "light", "service": "turn_on",
               "service_data": {"brightness_pct": 50}, "target": {"area_id": "living_room"}}),
    )
    .await;
    let mut got_result = None;
    let mut got_event = None;
    let mut got_diff = None;
    while got_result.is_none() || got_event.is_none() || got_diff.is_none() {
        let m = recv(&mut ws).await;
        match (m["id"].as_u64(), m["type"].as_str()) {
            (Some(5), Some("result")) => got_result = Some(m),
            (Some(3), Some("event")) if m["event"]["data"]["entity_id"] == "light.living_room_lamp" => {
                got_event = Some(m);
            }
            (Some(4), Some("event")) => got_diff = Some(m),
            _ => {}
        }
    }
    let r = got_result.unwrap();
    assert_eq!(r["success"], true, "{r}");
    let ctx_id = r["result"]["context"]["id"].as_str().unwrap().to_owned();
    let ev = got_event.unwrap();
    assert_eq!(ev["event"]["event_type"], "state_changed");
    assert_eq!(ev["event"]["data"]["new_state"]["state"], "on");
    assert_eq!(ev["event"]["data"]["new_state"]["attributes"]["brightness"], 128);
    assert_eq!(ev["event"]["context"]["id"], ctx_id);
    assert_eq!(ev["event"]["origin"], "LOCAL");
    let diff = &got_diff.unwrap()["event"]["c"]["light.living_room_lamp"];
    assert_eq!(diff["+"]["s"], "on");
    assert_eq!(diff["+"]["a"]["brightness"], 128);
    assert!(diff["+"]["lc"].is_f64());
    // context: id changed but user_id also changed (user from token) -> dict
    assert!(diff["+"]["c"].is_object(), "{diff}");

    // unknown service
    send(&mut ws, json!({"id": 6, "type": "call_service", "domain": "light", "service": "explode"})).await;
    let (m, _) = recv_until(&mut ws, 6, "result").await;
    assert_eq!(m["error"]["code"], "not_found");

    // return_response on a service without responses
    send(
        &mut ws,
        json!({"id": 7, "type": "call_service", "domain": "switch", "service": "toggle", "return_response": true}),
    )
    .await;
    let (m, _) = recv_until(&mut ws, 7, "result").await;
    assert_eq!(m["error"]["code"], "service_validation_error");

    // unsubscribe
    send(&mut ws, json!({"id": 8, "type": "unsubscribe_events", "subscription": 3})).await;
    let (m, _) = recv_until(&mut ws, 8, "result").await;
    assert_eq!(m["success"], true);
    send(&mut ws, json!({"id": 9, "type": "unsubscribe_events", "subscription": 3})).await;
    let (m, _) = recv_until(&mut ws, 9, "result").await;
    assert_eq!(m["error"]["code"], "not_found");

    // registries + config + services
    send(&mut ws, json!({"id": 10, "type": "config/entity_registry/list"})).await;
    let (m, _) = recv_until(&mut ws, 10, "result").await;
    assert!(m["result"].as_array().unwrap().iter().any(|e| e["platform"] == "demo"));
    send(&mut ws, json!({"id": 11, "type": "config/area_registry/list"})).await;
    let (m, _) = recv_until(&mut ws, 11, "result").await;
    assert_eq!(m["result"][0]["area_id"], "living_room");
    send(&mut ws, json!({"id": 12, "type": "config/device_registry/list"})).await;
    let (m, _) = recv_until(&mut ws, 12, "result").await;
    assert_eq!(m["result"].as_array().unwrap().len(), 2);
    send(&mut ws, json!({"id": 13, "type": "get_services"})).await;
    let (m, _) = recv_until(&mut ws, 13, "result").await;
    assert!(m["result"]["light"]["turn_on"]["fields"]["brightness"].is_object());
    send(&mut ws, json!({"id": 14, "type": "get_config"})).await;
    let (m, _) = recv_until(&mut ws, 14, "result").await;
    assert!(m["result"]["components"].as_array().unwrap().contains(&json!("demo")));
    send(&mut ws, json!({"id": 15, "type": "no_such_command"})).await;
    let (m, _) = recv_until(&mut ws, 15, "result").await;
    assert_eq!(m["error"]["code"], "unknown_command");

    // fire_event (admin) reaches a catch-all subscription
    send(&mut ws, json!({"id": 16, "type": "subscribe_events"})).await;
    recv_until(&mut ws, 16, "result").await;
    send(
        &mut ws,
        json!({"id": 17, "type": "fire_event", "event_type": "doorbell_pressed", "event_data": {"door": "front"}}),
    )
    .await;
    let (ev, _) = recv_until(&mut ws, 16, "event").await;
    assert_eq!(ev["event"]["event_type"], "doorbell_pressed");
    assert_eq!(ev["event"]["data"]["door"], "front");

    // batched (coalesced) client messages
    send(&mut ws, json!([{"id": 18, "type": "ping"}, {"id": 19, "type": "ping"}])).await;
    recv_until(&mut ws, 18, "pong").await;
    recv_until(&mut ws, 19, "pong").await;
    send(&mut ws, json!({"id":20,"type":"fire_event","event_type":"runewatt_device_trigger","event_data":{}})).await;
    let (m, _) = recv_until(&mut ws, 20, "result").await;
    assert_eq!(m["success"], false);
    assert_eq!(m["error"]["code"], "not_allowed");

    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn rest_api() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let token = server.initial_token.clone().unwrap();
    let base = format!("http://{}", server.local_addr);
    let c = reqwest::Client::new();
    let auth = format!("Bearer {token}");

    // Onboarding token file exists with 0600
    let tf = dir.path().join(runewatt_server::INITIAL_TOKEN_FILE);
    assert_eq!(std::fs::read_to_string(&tf).unwrap().trim(), token);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&tf).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // Unauthenticated -> 401, and security headers present
    let r = c.get(format!("{base}/api/")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    assert!(r.headers().get("content-security-policy").is_some());
    assert_eq!(r.headers()["x-dns-prefetch-control"], "off");
    assert!(r.headers().get("access-control-allow-origin").is_none());

    let r: Value =
        c.get(format!("{base}/api/")).header("authorization", &auth).send().await.unwrap().json().await.unwrap();
    assert_eq!(r, json!({"message": "API running."}));

    let cfg: Value =
        c.get(format!("{base}/api/config")).header("authorization", &auth).send().await.unwrap().json().await.unwrap();
    assert_eq!(cfg["unit_system"]["temperature"], "°C");
    assert!(cfg["version"].is_string());

    let st: Value = c
        .get(format!("{base}/api/core/state"))
        .header("authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["state"], "RUNNING");

    // create, update, read, delete a state
    let r = c
        .post(format!("{base}/api/states/sensor.outside_temp"))
        .header("authorization", &auth)
        .json(&json!({"state": "21.5", "attributes": {"unit_of_measurement": "°C"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    assert_eq!(r.headers()["location"], "/api/states/sensor.outside_temp");
    let s1: Value = r.json().await.unwrap();
    let r = c
        .post(format!("{base}/api/states/sensor.outside_temp"))
        .header("authorization", &auth)
        .json(&json!({"state": "21.5", "attributes": {"unit_of_measurement": "°C", "x": 1}}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s2: Value = r.json().await.unwrap();
    assert_eq!(s1["last_changed"], s2["last_changed"]);
    assert_ne!(s1["last_updated"], s2["last_updated"]);

    let r = c
        .post(format!("{base}/api/states/Not-Valid"))
        .header("authorization", &auth)
        .json(&json!({"state": "1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let r = c
        .post(format!("{base}/api/states/sensor.x"))
        .header("authorization", &auth)
        .json(&json!({"attributes": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);

    let r =
        c.get(format!("{base}/api/states/sensor.outside_temp")).header("authorization", &auth).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let all: Value =
        c.get(format!("{base}/api/states")).header("authorization", &auth).send().await.unwrap().json().await.unwrap();
    assert!(all.as_array().unwrap().len() >= 4);
    let r =
        c.delete(format!("{base}/api/states/sensor.outside_temp")).header("authorization", &auth).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let r =
        c.get(format!("{base}/api/states/sensor.outside_temp")).header("authorization", &auth).send().await.unwrap();
    assert_eq!(r.status(), 404);

    // services
    let svcs: Value = c
        .get(format!("{base}/api/services"))
        .header("authorization", &auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(svcs.as_array().unwrap().iter().any(|d| d["domain"] == "switch"));

    let changed: Value = c
        .post(format!("{base}/api/services/switch/turn_on"))
        .header("authorization", &auth)
        .json(&json!({"entity_id": "switch.coffee_maker"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(changed[0]["entity_id"], "switch.coffee_maker");
    assert_eq!(changed[0]["state"], "on");

    let r = c
        .post(format!("{base}/api/services/switch/turn_on?return_response"))
        .header("authorization", &auth)
        .json(&json!({"entity_id": "switch.coffee_maker"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let r = c.post(format!("{base}/api/services/nope/nope")).header("authorization", &auth).send().await.unwrap();
    assert_eq!(r.status(), 400);

    // events
    let r = c
        .post(format!("{base}/api/events/my_event"))
        .header("authorization", &auth)
        .json(&json!({"k": "v"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let msg: Value = r.json().await.unwrap();
    assert_eq!(msg["message"], "Event my_event fired.");
    let r = c
        .post(format!("{base}/api/events/runewatt_device_trigger"))
        .header("authorization", &auth)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400, "device actions can only be emitted by their registered integration");
    let r = c.post(format!("{base}/api/events/state_changed")).header("authorization", &auth).send().await.unwrap();
    assert_eq!(r.status(), 400);
    let r = c.get(format!("{base}/api/events")).header("authorization", &auth).send().await.unwrap();
    assert_eq!(r.status(), 200);

    // body limit
    let big = "x".repeat(2 * 1024 * 1024);
    // The server answers 413 and closes the connection without reading the rest of the body;
    // a client still uploading can see that close (on Windows, often) before the response.
    match c.post(format!("{base}/api/events/big")).header("authorization", &auth).body(big).send().await {
        Ok(r) => {
            assert_eq!(r.status(), 413);
            assert_eq!(r.headers()["connection"], "close", "so the client doesn't reuse the connection");
        }
        Err(e) => assert!(e.is_request(), "{e}"),
    }

    // unknown api path is 404 not SPA
    let r = c.get(format!("{base}/api/nope")).header("authorization", &auth).send().await.unwrap();
    assert_eq!(r.status(), 404);

    server.shutdown().await.unwrap();

    // Restart: no new onboarding token, old token still works, registry persisted.
    let server = start(&dir).await;
    assert!(server.initial_token.is_none());
    let r = c.get(format!("http://{}/api/", server.local_addr)).header("authorization", &auth).send().await.unwrap();
    assert_eq!(r.status(), 200);
    // The test's three entities, plus the ones Runewatt owns (home mode, the sun, home zone, the
    // owner's person).
    let mut ids: Vec<String> =
        server.runewatt.registries.entities.list().into_iter().map(|e| e.entity_id.to_string()).collect();
    ids.sort();
    assert_eq!(
        ids,
        [
            "light.living_room_lamp",
            "person.owner",
            "select.home_mode",
            "sensor.sun_elevation",
            "sun.sun",
            "switch.coffee_maker",
            "zone.home"
        ]
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn failed_logins_get_banned() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let token = server.initial_token.clone().unwrap();
    let base = format!("http://{}", server.local_addr);
    let c = reqwest::Client::new();
    for _ in 0..10 {
        let r = c.get(format!("{base}/api/")).header("authorization", "Bearer hth_bad").send().await.unwrap();
        assert_eq!(r.status(), 401);
    }
    // Even a valid token is refused while banned.
    let r = c.get(format!("{base}/api/")).header("authorization", format!("Bearer {token}")).send().await.unwrap();
    assert_eq!(r.status(), 403);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn serves_spa_with_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let web = tempfile::tempdir().unwrap();
    std::fs::write(web.path().join("index.html"), "<!doctype html><title>runewatt</title>").unwrap();
    std::fs::write(web.path().join("app.js"), "console.log(1)").unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dir: Some(web.path().to_path_buf()),
        cors_origins: vec![],
        demo: false,
        ..Default::default()
    })
    .await
    .unwrap();
    let base = format!("http://{}", server.local_addr);
    let c = reqwest::Client::new();
    let r = c.get(format!("{base}/app.js")).send().await.unwrap();
    assert_eq!(r.text().await.unwrap(), "console.log(1)");
    let r = c.get(format!("{base}/dashboard/living-room")).send().await.unwrap();
    assert!(r.text().await.unwrap().contains("<title>runewatt</title>"));
    let r = c.get(format!("{base}/api/states")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    server.shutdown().await.unwrap();
}

/// A home lab reaches the same Runewatt at several addresses (a LAN name, an IP, a tailnet name).
/// A page on any of them may use the API; a page anywhere else may not.
#[tokio::test]
async fn pages_on_the_homes_other_addresses_may_use_the_api() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let token = server.initial_token.clone().unwrap();
    let base = format!("http://{}", server.local_addr);
    let c = reqwest::Client::new();
    let allowed = |origin: &'static str| {
        let c = c.clone();
        let url = format!("{base}/api/");
        let auth = format!("Bearer {token}");
        async move {
            let r = c.get(url).header("authorization", auth).header("origin", origin).send().await.unwrap();
            r.headers().get("access-control-allow-origin").map(|v| v.to_str().unwrap().to_owned())
        }
    };
    assert_eq!(allowed("http://runewatt.lan:9288").await, None);

    let mut ws = connect(&server, &token).await;
    let change = json!({"other_urls": "http://runewatt.lan:9288/\nhttps://Home.example.ts.net", "internal_url": "http://192.168.1.20:9288"});
    send(&mut ws, json!({"id": 1, "type": "runewatt/settings/update", "changes": change})).await;
    let (r, _) = recv_until(&mut ws, 1, "result").await;
    assert_eq!(r["success"], true, "{r}");

    assert_eq!(allowed("http://runewatt.lan:9288").await.as_deref(), Some("http://runewatt.lan:9288"));
    assert_eq!(allowed("https://home.example.ts.net").await.as_deref(), Some("https://home.example.ts.net"));
    assert_eq!(allowed("http://192.168.1.20:9288").await.as_deref(), Some("http://192.168.1.20:9288"));
    // Another port, scheme or name is another site.
    assert_eq!(allowed("http://runewatt.lan").await, None);
    assert_eq!(allowed("http://home.example.ts.net").await, None);
    assert_eq!(allowed("https://evil.example").await, None);

    // Saved as typed, without the trailing slash; anything that isn't an address is refused.
    send(&mut ws, json!({"id": 2, "type": "runewatt/settings/get"})).await;
    let (r, _) = recv_until(&mut ws, 2, "result").await;
    let saved = r["result"]["settings"].as_array().and_then(|a| a.iter().find(|s| s["key"] == "other_urls")).cloned();
    assert_eq!(
        saved.map(|s| s["value"].clone()),
        Some(json!(["http://runewatt.lan:9288", "https://Home.example.ts.net"]))
    );
    send(&mut ws, json!({"id": 3, "type": "runewatt/settings/update", "changes": {"other_urls": ["runewatt.lan"]}}))
        .await;
    let (r, _) = recv_until(&mut ws, 3, "result").await;
    assert_eq!(r["success"], false, "{r}");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn radio_pages_require_a_browser_bound_admin_session() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let token = server.initial_token.clone().unwrap();
    let c = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let base = format!("http://{}/api/radios/zwave/ui", server.local_addr);

    // Without the slash it moves to the same path with one, so the page's relative paths work.
    let r = c.get(format!("{base}/abc")).send().await.unwrap();
    assert_eq!(r.status(), 302);
    assert_eq!(r.headers()["location"], "/api/radios/zwave/ui/abc/");
    // A URL alone grants no access, whatever the method.
    for (m, path) in [("GET", "abc/"), ("GET", "abc/socket.io/"), ("POST", "abc/api/x"), ("DELETE", "abc/x")] {
        let r = c.request(m.parse().unwrap(), format!("{base}/{path}")).send().await.unwrap();
        assert_eq!(r.status(), 401, "{m} {path}");
        assert!(r.text().await.unwrap().contains("Settings > Radios"));
    }

    // Zigbee2MQTT's page the same way; a radio Runewatt doesn't run has none.
    for path in ["zigbee/ui/abc/", "zigbee/ui/abc/api", "other/ui/abc/"] {
        let r = c.get(format!("http://{}/api/radios/{path}", server.local_addr)).send().await.unwrap();
        assert_eq!(r.status(), 401, "{path}");
    }

    // Old WebSocket links direct admins to the HTTPS session bootstrap.
    let mut ws = connect(&server, &token).await;
    for (id, radio) in [(1, "zwave"), (2, "zigbee")] {
        send(&mut ws, json!({"id": id, "type": format!("runewatt/radios/{radio}/ui")})).await;
        let m = recv(&mut ws).await;
        assert_eq!(m["success"], false, "{m}");
        assert!(m["error"]["message"].as_str().unwrap().contains("/session over HTTPS"), "{m}");
    }
}

#[tokio::test]
async fn performance_history_uses_a_cursor_and_bounds_samples() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut ws = connect(&server, server.initial_token.as_deref().unwrap()).await;
    let mut samples = Vec::new();
    for id in 1..=20 {
        send(&mut ws, json!({"id": id, "type": "runewatt/performance"})).await;
        let (r, _) = recv_until(&mut ws, id, "result").await;
        assert_eq!(r["success"], true, "{r}");
        samples = r["result"]["samples"].as_array().unwrap().clone();
        if !samples.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!samples.is_empty());
    assert!(samples.len() <= 300);
    let last = samples.last().unwrap()["seq"].as_u64().unwrap();
    assert!(samples.last().unwrap()["host_memory_total"].as_u64().unwrap() > 0);
    send(&mut ws, json!({"id": 21, "type": "runewatt/performance", "after": last})).await;
    let (r, _) = recv_until(&mut ws, 21, "result").await;
    assert!(r["result"]["samples"].as_array().unwrap().iter().all(|s| s["seq"].as_u64().unwrap() > last));
    send(&mut ws, json!({"id": 22, "type": "runewatt/performance", "after": u64::MAX})).await;
    let (r, _) = recv_until(&mut ws, 22, "result").await;
    assert_eq!(r["result"]["reset"], true);
    assert!(!r["result"]["samples"].as_array().unwrap().is_empty());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn plugin_ui_pins_signed_files_and_rejects_stale_foreign_and_disabled_requests() {
    use runewatt_pkg::{Manifest, Package, SecretKeyFile};
    use runewatt_server::plugins::{self, Grants};
    use std::collections::BTreeMap;
    let dir = tempfile::tempdir().unwrap();
    let key = SecretKeyFile::generate();
    let public = dir.path().join("test.pub.json");
    std::fs::write(&public, serde_json::to_vec(&key.trusted_key("UI test", vec!["dev.test.*".into()])).unwrap())
        .unwrap();
    plugins::cli_trust_add(dir.path(), &public).unwrap();
    let manifest: Manifest = serde_json::from_value(json!({
        "manifest_version":1,"id":"dev.test.ui","name":"UI test","version":"0.1.0","api":"0.2.0",
        "entry":"plugin.wasm","domains":["uitest"],
        "ui_pages":[{"id":"main","title":"Test page","icon":"rune:grid","components":[{"type":"text","text":"Signed page"}],"placements":["page"],"services":["uitest.run"]}]
    })).unwrap();
    let mut files = BTreeMap::new();
    files.insert("plugin.wasm".into(), vec![0, 97, 115, 109, 13, 0, 1, 0]);
    let mut pkg = Package::build(manifest, files).unwrap();
    pkg.add_signature(key.sign(&pkg).unwrap());
    let path = dir.path().join("test.rwp");
    pkg.write_file(&path).unwrap();
    plugins::cli_install(dir.path(), &path, Grants::All, false, None).unwrap();
    let server = start(&dir).await;
    let mut ws = connect(&server, server.initial_token.as_deref().unwrap()).await;
    let shell = reqwest::get(format!("http://{}/api/plugin_ui/frame", server.local_addr)).await.unwrap();
    assert_eq!(shell.status(), 410);
    let base =
        json!({"plugin_id":"dev.test.ui","page_id":"main","placement":"page","digest":pkg.digest(),"confirmed":true});
    for (id, op, extra, success) in [
        (1, "open", json!({}), true),
        (2, "entities", json!({"digest":"old"}), false),
        (3, "call", json!({"service":"system.restart"}), false),
        (4, "call", json!({"service":"uitest.run","data":{"entity_id":"light.kitchen"}}), false),
        (5, "open", json!({"entity_id":"light.kitchen"}), false),
        (6, "call", json!({"service":"uitest.run","confirmed":false}), false),
    ] {
        let mut msg = base.clone();
        msg["id"] = json!(id);
        msg["type"] = json!(format!("runewatt/plugin_ui/{op}"));
        for (k, v) in extra.as_object().unwrap() {
            msg[k] = v.clone();
        }
        send(&mut ws, msg).await;
        let (result, _) = recv_until(&mut ws, id, "result").await;
        assert_eq!(result["success"], success, "{result}");
        if id == 1 {
            assert_eq!(result["result"]["page"]["components"][0]["text"], "Signed page");
            assert!(result["result"].get("script").is_none());
        }
    }
    for (index, data) in [json!(null), json!([]), json!("not an object"), json!({"payload":"x".repeat(49 * 1024)})]
        .into_iter()
        .enumerate()
    {
        let mut msg = base.clone();
        msg["id"] = json!(20 + index);
        msg["type"] = json!("runewatt/plugin_ui/call");
        msg["service"] = json!("uitest.run");
        msg["data"] = data;
        send(&mut ws, msg).await;
        let (result, _) = recv_until(&mut ws, 20 + index as u64, "result").await;
        assert_eq!(result["error"]["code"], "invalid_format", "{result}");
    }
    for (index, key) in ["entity_id", "placement", "digest", "page_id", "plugin_id"].into_iter().enumerate() {
        let mut msg = base.clone();
        msg["id"] = json!(24 + index);
        msg["type"] = json!("runewatt/plugin_ui/open");
        msg[key] = json!([]);
        send(&mut ws, msg).await;
        let (result, _) = recv_until(&mut ws, 24 + index as u64, "result").await;
        assert_eq!(result["error"]["code"], "invalid_format", "{result}");
    }
    let owner_id = server.auth.users().into_iter().find(|u| u.is_owner).unwrap().id;
    let scopes = runewatt_api::scope::ScopeSet::parse_all(&["states:read:light.*"]).unwrap();
    let (_, token) = server
        .auth
        .create_token_with(&owner_id, "Limited UI viewer", &scopes, runewatt_api::auth::TokenKind::User, None)
        .unwrap();
    let mut limited = connect(&server, &token).await;
    let mut msg = base.clone();
    msg["id"] = json!(21);
    msg["type"] = json!("runewatt/plugin_ui/open");
    send(&mut limited, msg).await;
    let (result, _) = recv_until(&mut limited, 21, "result").await;
    assert_eq!(result["success"], false, "{result}");
    send(&mut limited, json!({"id":22,"type":"runewatt/plugin_ui/list"})).await;
    let (result, _) = recv_until(&mut limited, 22, "result").await;
    assert_eq!(result["result"], json!([]), "{result}");
    send(&mut ws, json!({"id":30,"type":"runewatt/plugins/set_enabled","plugin_id":"dev.test.ui","enabled":false}))
        .await;
    let (disabled, _) = recv_until(&mut ws, 30, "result").await;
    assert_eq!(disabled["success"], true, "{disabled}");
    let mut msg = base;
    msg["id"] = json!(31);
    msg["type"] = json!("runewatt/plugin_ui/open");
    send(&mut ws, msg).await;
    let (result, _) = recv_until(&mut ws, 31, "result").await;
    assert_eq!(result["success"], false, "{result}");
    server.shutdown().await.unwrap();
}
