//! Home Assistant's phone apps end to end (docs/mobile-app.md): a person signs in the way the
//! Android app does, registers the phone, sends sensors and where it is, and the phone stops
//! working when they sign out or remove it. Survives a restart with its last values.

use futures::{SinkExt, StreamExt};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const ANDROID: &str = "https://home-assistant.io/android";

async fn start(dir: &tempfile::TempDir) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

async fn recv(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("timeout waiting for a message") {
            None | Some(Err(_) | Ok(Message::Close(_))) => return json!({"type": "__closed"}),
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(_)) => continue,
        }
    }
}

async fn connect(server: &Server, token: &str) -> Ws {
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_required");
    ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_ok");
    ws
}

async fn ok(ws: &mut Ws, id: u64, mut msg: Value) -> Value {
    msg["id"] = json!(id);
    ws.send(Message::Text(msg.to_string().into())).await.unwrap();
    loop {
        let m = recv(ws).await;
        if m["id"] == id && m["type"] == "result" {
            assert_eq!(m["success"], true, "{m}");
            return m["result"].clone();
        }
    }
}

fn url(server: &Server, path: &str) -> String {
    format!("http://{}{path}", server.local_addr)
}

async fn post(server: &Server, path: &str, token: Option<&str>, body: Value) -> (u16, Value) {
    let mut req = reqwest::Client::new().post(url(server, path)).json(&body);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

async fn post_form(server: &Server, fields: &[(&str, &str)]) -> (u16, Value) {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    let body = fields.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&");
    let resp = reqwest::Client::new()
        .post(url(server, "/auth/token"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or(Value::Null))
}

async fn state(server: &Server, token: &str, id: &str) -> Value {
    let r =
        reqwest::Client::new().get(url(server, &format!("/api/states/{id}"))).bearer_auth(token).send().await.unwrap();
    if r.status() == 404 { Value::Null } else { r.json().await.unwrap() }
}

/// Sign in as the Android app does: (access token, refresh token).
async fn sign_in(server: &Server, username: &str, password: &str) -> (String, String) {
    let redirect = "homeassistant://auth-callback";
    let (s, flow) = post(
        server,
        "/auth/login_flow",
        None,
        json!({"client_id": ANDROID, "redirect_uri": redirect, "handler": ["homeassistant", null]}),
    )
    .await;
    assert_eq!(s, 200, "{flow}");
    let flow = flow["flow_id"].as_str().unwrap();
    let (_, done) = post(
        server,
        &format!("/auth/login_flow/{flow}"),
        None,
        json!({"client_id": ANDROID, "username": username, "password": password}),
    )
    .await;
    let code = done["result"].as_str().expect("a code");
    let (s, t) =
        post_form(server, &[("grant_type", "authorization_code"), ("code", code), ("client_id", ANDROID)]).await;
    assert_eq!(s, 200, "{t}");
    (t["access_token"].as_str().unwrap().to_owned(), t["refresh_token"].as_str().unwrap().to_owned())
}

fn registration(name: &str, device_id: &str) -> Value {
    json!({
        "app_id": "io.homeassistant.companion.android", "app_name": "Home Assistant", "app_version": "2026.11.1",
        "device_name": name, "manufacturer": "Google", "model": "Pixel 8", "os_name": "Android",
        "os_version": "16", "device_id": device_id, "supports_encryption": true,
        "app_data": {"push_token": "abc", "push_url": "https://mobile-apps.home-assistant.io/api/sendPush/android/v1"},
    })
}

async fn hook(server: &Server, webhook: &str, ty: &str, data: Value) -> (u16, Value) {
    post(server, &format!("/api/webhook/{webhook}"), None, json!({"type": ty, "data": data})).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_registers_reports_and_stops_when_signed_out() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner_token = server.initial_token.clone().unwrap();
    let mut owner = connect(&server, &owner_token).await;

    // The apps look for mobile_app before offering to register.
    let config: Value = reqwest::Client::new()
        .get(url(&server, "/api/config"))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(config["components"].as_array().unwrap().contains(&json!("mobile_app")), "{config}");
    let (home_lat, home_lon) = (config["latitude"].as_f64().unwrap(), config["longitude"].as_f64().unwrap());

    let sam =
        ok(&mut owner, 1, json!({"type": "config/auth/create", "name": "Sam", "group_ids": ["system-users"]})).await;
    let sam_id = sam["user"]["id"].as_str().unwrap().to_owned();
    ok(
        &mut owner,
        2,
        json!({"type": "config/auth_provider/homeassistant/create", "user_id": sam_id, "username": "sam", "password": "correct horse"}),
    )
    .await;
    let (access, refresh) = sign_in(&server, "sam", "correct horse").await;

    // Registering needs a signed-in account.
    assert_eq!(post(&server, "/api/mobile_app/registrations", None, registration("Pixel 8", "d1")).await.0, 401);
    let (s, bad) = post(&server, "/api/mobile_app/registrations", Some(&access), json!({"app_id": "x"})).await;
    assert_eq!(s, 400, "{bad}");
    let (s, reg) = post(&server, "/api/mobile_app/registrations", Some(&access), registration("Pixel 8", "d1")).await;
    assert_eq!(s, 201, "{reg}");
    let webhook = reg["webhook_id"].as_str().unwrap().to_owned();
    assert_eq!(webhook.len(), 64);
    assert_eq!(reg["secret"], Value::Null, "no encryption: the app sends plain JSON");
    assert_eq!(state(&server, &owner_token, "device_tracker.pixel_8").await["state"], "unknown");

    // Sensors.
    let battery = json!({"type": "sensor", "unique_id": "battery_level", "name": "Battery Level", "state": 87,
        "device_class": "battery", "unit_of_measurement": "%", "icon": "mdi:battery", "state_class": "measurement",
        "attributes": {"charging": false}});
    let (s, r) = hook(&server, &webhook, "register_sensor", battery).await;
    assert_eq!((s, &r), (201, &json!({"success": true})));
    let (s, _) = hook(
        &server,
        &webhook,
        "register_sensor",
        json!({"type": "binary_sensor", "unique_id": "is_charging",
        "name": "Pixel 8 Is Charging", "state": false, "device_class": "battery_charging"}),
    )
    .await;
    assert_eq!(s, 201);
    let b = state(&server, &owner_token, "sensor.pixel_8_battery_level").await;
    assert_eq!((b["state"].as_str(), b["attributes"]["unit_of_measurement"].as_str()), (Some("87"), Some("%")), "{b}");
    assert_eq!(b["attributes"]["friendly_name"], "Pixel 8 Battery Level");
    assert_eq!(b["attributes"]["charging"], false);
    assert_eq!(state(&server, &owner_token, "binary_sensor.pixel_8_is_charging").await["state"], "off");

    let (s, r) = hook(&server, &webhook, "update_sensor_states", json!([
        {"type": "sensor", "unique_id": "battery_level", "state": 86, "attributes": {"charging": true}, "icon": "mdi:battery-charging"},
        {"type": "sensor", "unique_id": "steps", "state": 1200},
    ]))
    .await;
    assert_eq!(s, 200);
    assert_eq!(r["battery_level"], json!({"success": true}));
    assert_eq!(r["steps"]["error"]["code"], "not_registered");
    let b = state(&server, &owner_token, "sensor.pixel_8_battery_level").await;
    assert_eq!((b["state"].as_str(), b["attributes"]["icon"].as_str()), (Some("86"), Some("mdi:battery-charging")));

    // Where it is.
    let (s, _) = hook(
        &server,
        &webhook,
        "update_location",
        json!({"gps": [home_lat, home_lon], "gps_accuracy": 12, "battery": 86}),
    )
    .await;
    assert_eq!(s, 200);
    let t = state(&server, &owner_token, "device_tracker.pixel_8").await;
    assert_eq!(t["state"], "home", "{t}");
    assert_eq!(
        (t["attributes"]["battery_level"].as_f64(), t["attributes"]["source_type"].as_str()),
        (Some(86.0), Some("gps"))
    );
    hook(&server, &webhook, "update_location", json!({"gps": [home_lat + 1.0, home_lon], "gps_accuracy": 12})).await;
    assert_eq!(state(&server, &owner_token, "device_tracker.pixel_8").await["state"], "not_home");
    let (_, zones) = hook(&server, &webhook, "get_zones", json!(null)).await;
    assert!(zones.as_array().unwrap().iter().any(|z| z["entity_id"] == "zone.home"), "{zones}");

    // What the app reads back.
    let (_, c) = hook(&server, &webhook, "get_config", json!(null)).await;
    assert_eq!(c["entities"]["battery_level"], json!({"disabled": false}));
    assert!(c["components"].as_array().unwrap().contains(&json!("mobile_app")));
    let (_, u) =
        hook(&server, &webhook, "update_registration", json!({"app_version": "2026.12.0", "device_name": "Pixel 8"}))
            .await;
    assert_eq!(u["app_version"], "2026.12.0");
    let (_, t) =
        hook(&server, &webhook, "render_template", json!({"sum": {"template": "{{ 1 + n }}", "variables": {"n": 2}}}))
            .await;
    assert_eq!(t["sum"], 3);
    let (s, e) = hook(&server, &webhook, "explode", json!({})).await;
    assert_eq!((s, e["success"].as_bool()), (400, Some(false)));

    // The owner's phone can switch things, as the owner can.
    let (s, reg2) =
        post(&server, "/api/mobile_app/registrations", Some(&owner_token), registration("Owner Phone", "d2")).await;
    assert_eq!(s, 201);
    let owner_hook = reg2["webhook_id"].as_str().unwrap().to_owned();
    let (s, r) = hook(
        &server,
        &owner_hook,
        "call_service",
        json!({"domain": "light", "service": "turn_on", "service_data": {"entity_id": "light.living_room_lamp"}}),
    )
    .await;
    assert_eq!(s, 200, "{r}");
    assert_eq!(state(&server, &owner_token, "light.living_room_lamp").await["state"], "on");
    let (s, _) =
        hook(&server, &owner_hook, "fire_event", json!({"event_type": "state_changed", "event_data": {}})).await;
    assert_eq!(s, 401, "nobody fakes state changes");

    let phones = ok(&mut owner, 3, json!({"type": "runewatt/mobile_app/list"})).await;
    assert_eq!(phones.as_array().unwrap().len(), 2, "an admin sees everyone's");

    // Registering the same phone again replaces it and keeps its entities.
    let (_, again) = post(&server, "/api/mobile_app/registrations", Some(&access), registration("Pixel 8", "d1")).await;
    let webhook2 = again["webhook_id"].as_str().unwrap().to_owned();
    assert_ne!(webhook2, webhook);
    assert_eq!(hook(&server, &webhook, "get_config", json!(null)).await.0, 410, "the old webhook is gone");
    let (_, r) = hook(
        &server,
        &webhook2,
        "update_sensor_states",
        json!([{"type": "sensor", "unique_id": "battery_level", "state": 85}]),
    )
    .await;
    assert_eq!(r["battery_level"]["success"], true, "{r}");
    assert_eq!(state(&server, &owner_token, "sensor.pixel_8_battery_level").await["state"], "85");

    // Signed out: the phone has to sign in and register again.
    assert_eq!(post_form(&server, &[("action", "revoke"), ("token", &refresh)]).await.0, 200);
    assert_eq!(hook(&server, &webhook2, "get_config", json!(null)).await.0, 410);

    // Restarted: the owner's phone keeps working, with its last values.
    hook(
        &server,
        &owner_hook,
        "register_sensor",
        json!({"type": "sensor", "unique_id": "steps", "name": "Steps", "state": 4321}),
    )
    .await;
    drop(owner);
    server.shutdown().await.unwrap();
    let server = start(&dir).await;
    assert_eq!(state(&server, &owner_token, "sensor.owner_phone_steps").await["state"], "4321");
    let (s, _) = hook(&server, &owner_hook, "get_config", json!(null)).await;
    assert_eq!(s, 200);

    // Removed: its entities and device go, and its webhook answers 410.
    let mut owner = connect(&server, &owner_token).await;
    ok(&mut owner, 1, json!({"type": "runewatt/mobile_app/remove", "webhook_id": owner_hook})).await;
    assert_eq!(state(&server, &owner_token, "sensor.owner_phone_steps").await, Value::Null);
    assert_eq!(hook(&server, &owner_hook, "get_config", json!(null)).await.0, 410);
}
