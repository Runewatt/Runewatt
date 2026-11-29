//! Bridge mode end to end. Runewatt speaks Home Assistant's WebSocket API, so one Runewatt server
//! (with the demo house) stands in for Home Assistant and a second one bridges to it.

use parking_lot::Mutex;
use runewatt_core::{Context, EntityId};
use runewatt_server::ha_bridge::{HaOptions, PLATFORM};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;

const LAMP: &str = "light.living_room_lamp";
const COFFEE: &str = "switch.coffee_maker";

async fn start(dir: &tempfile::TempDir, demo: bool, ha: HaOptions) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ha,
        ..Default::default()
    })
    .await
    .unwrap()
}

/// A server on a runtime of its own, so dropping the runtime takes it away the way a stopped
/// Home Assistant goes (its connections close). `Server::shutdown` leaves open WebSocket
/// sessions running inside this test process.
fn start_elsewhere(dir: &tempfile::TempDir, bind: &str) -> (tokio::runtime::Runtime, Server) {
    let path = dir.path().to_path_buf();
    let bind = bind.parse().unwrap();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(async move {
            runewatt_server::start(ServerOptions {
                config_dir: path,
                bind,
                demo: true,
                plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
                ..Default::default()
            })
            .await
            .unwrap()
        });
        (rt, server)
    })
    .join()
    .unwrap()
}

/// Wait up to 10 s for `f` to hold.
async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

fn state(s: &Server, id: &str) -> Option<String> {
    s.runewatt.states.get_str(id).map(|st| st.state.clone())
}

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

fn opts(ha: &Server, token: &str) -> HaOptions {
    HaOptions {
        enabled: true,
        url: format!("http://{}", ha.local_addr),
        token: token.to_owned(),
        exclude: vec!["zone.*".into(), "sensor.*".into(), "select.*".into()],
        actions: vec!["notify.*".into(), "*".into()],
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mirrors_entities_forwards_calls_and_follows_the_connection() {
    let (ha_dir, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (ha_rt, ha) = start_elsewhere(&ha_dir, "127.0.0.1:0");
    let ha_addr = ha.local_addr.to_string();
    let token = ha.initial_token.clone().unwrap();
    // A notify action and a risky one on "Home Assistant".
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let s2 = sent.clone();
    ha.runewatt
        .services
        .register_fn("notify", "phone", Default::default(), move |call| {
            let s2 = s2.clone();
            async move {
                s2.lock().push(Value::Object(call.data));
                Ok(None)
            }
        })
        .unwrap();
    ha.runewatt.services.register_fn("homeassistant", "restart", Default::default(), |_| async { Ok(None) }).unwrap();

    let runewatt = start(&dir, false, opts(&ha, &token)).await;
    until("the lamp to be mirrored", || state(&runewatt, LAMP).as_deref() == Some("off")).await;
    // The status says connected once the first states are in, a moment after they're mirrored.
    until("the bridge to say it's connected", || runewatt.bridge.status_json()["state"] == "connected").await;

    // Same entity id, the bridge's platform, the device and its room.
    let lamp = EntityId::new(LAMP).unwrap();
    let entry = runewatt.runewatt.registries.entities.get(&lamp).unwrap();
    assert_eq!((entry.platform.as_str(), entry.unique_id.as_str()), (PLATFORM, LAMP));
    let dev = runewatt.runewatt.registries.devices.get(entry.device_id.as_deref().unwrap()).unwrap();
    assert_eq!(dev.name.as_deref(), Some("Demo Lamp"));
    let area = runewatt.runewatt.registries.areas.get(dev.area_id.as_deref().unwrap()).unwrap();
    assert_eq!(area.name, "Living Room");
    assert_eq!(runewatt.runewatt.states.get(&lamp).unwrap().attributes["friendly_name"], "Living Room Lamp");
    // Left out by the exclude list.
    assert!(state(&runewatt, "sensor.sun_elevation").is_none());

    // Controlling a mirrored entity here asks Home Assistant to do it.
    runewatt
        .runewatt
        .services
        .call("light", "turn_on", obj(json!({"entity_id": LAMP, "brightness": 128})), None, Context::new(), false)
        .await
        .unwrap();
    assert_eq!(state(&ha, LAMP).as_deref(), Some("on"));
    assert_eq!(ha.runewatt.states.get_str(LAMP).unwrap().attributes["brightness"], 128);
    until("the lamp's new state to come back", || state(&runewatt, LAMP).as_deref() == Some("on")).await;

    // Changes made on Home Assistant flow in.
    ha.runewatt
        .services
        .call("switch", "turn_on", obj(json!({"entity_id": COFFEE})), None, Context::new(), false)
        .await
        .unwrap();
    until("the coffee maker to turn on", || state(&runewatt, COFFEE).as_deref() == Some("on")).await;

    // Actions Runewatt doesn't have are offered, but `*` never offers a risky one.
    assert!(runewatt.runewatt.services.has_service("notify", "phone"));
    assert!(!runewatt.runewatt.services.has_service("homeassistant", "restart"));
    runewatt
        .runewatt
        .services
        .call("notify", "phone", obj(json!({"message": "Dryer's done"})), None, Context::new(), false)
        .await
        .unwrap();
    assert_eq!(sent.lock().as_slice(), [json!({"message": "Dryer's done"})]);

    // Leaving entities out removes them from Runewatt.
    let mut o = opts(&ha, &token);
    o.exclude.push("switch.*".into());
    runewatt.bridge.configure(o.clone());
    until("the coffee maker to be removed", || {
        state(&runewatt, COFFEE).is_none() && runewatt.bridge.status_json()["state"] == "connected"
    })
    .await;
    assert!(runewatt.runewatt.registries.entities.get(&EntityId::new(COFFEE).unwrap()).is_none());
    assert_eq!(state(&runewatt, LAMP).as_deref(), Some("on"));

    // Home Assistant goes away: its entities become unavailable and calls fail clearly.
    drop(ha);
    ha_rt.shutdown_background();
    until("the lamp to become unavailable", || state(&runewatt, LAMP).as_deref() == Some("unavailable")).await;
    until("the status to say so", || runewatt.bridge.status_json()["state"] == "error").await;
    let err = runewatt
        .runewatt
        .services
        .call("light", "turn_off", obj(json!({"entity_id": LAMP})), None, Context::new(), false)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Home Assistant"), "{err}");

    // It comes back (same address and token): the bridge reconnects and catches up.
    let (ha_rt, ha) = start_elsewhere(&ha_dir, &ha_addr);
    ha.runewatt
        .services
        .call("light", "turn_on", obj(json!({"entity_id": LAMP})), None, Context::new(), false)
        .await
        .unwrap();
    runewatt.bridge.reconnect();
    until("the bridge to reconnect", || state(&runewatt, LAMP).as_deref() == Some("on")).await;
    assert_eq!(runewatt.bridge.status_json()["state"], "connected");
    drop(ha);
    ha_rt.shutdown_background();

    // Turned off: the entities stay (unavailable) and the actions go.
    runewatt.bridge.configure(HaOptions { enabled: false, ..o });
    assert_eq!(runewatt.bridge.status_json()["state"], "off");
    assert!(!runewatt.runewatt.services.has_service("notify", "phone"));
    assert_eq!(state(&runewatt, LAMP).as_deref(), Some("unavailable"));
    runewatt.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_token_or_this_servers_own_address_is_reported() {
    let (ha_dir, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let ha = start(&ha_dir, true, HaOptions::default()).await;
    let runewatt = start(&dir, false, opts(&ha, "not-a-token")).await;
    until("the refusal", || runewatt.bridge.status_json()["state"] == "error").await;
    let st = runewatt.bridge.status_json();
    assert!(st["error"].as_str().unwrap().contains("refused the access token"), "{st}");
    assert!(state(&runewatt, LAMP).is_none());

    // Pointed at itself, it would mirror its own entities forever.
    let own = runewatt.initial_token.clone().unwrap();
    runewatt.bridge.configure(opts(&runewatt, &own));
    until("the self check", || {
        runewatt.bridge.status_json()["error"].as_str().is_some_and(|e| e.contains("this Runewatt server"))
    })
    .await;

    // Turned on without a token: says what's missing.
    runewatt.bridge.configure(HaOptions { token: String::new(), ..opts(&ha, "") });
    let st = runewatt.bridge.status_json();
    assert_eq!((st["state"].as_str(), st["error"].as_str()), (Some("error"), Some("Add an access token.")));
    runewatt.shutdown().await.unwrap();
    ha.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_token_is_saved_but_never_shown() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let dir = tempfile::tempdir().unwrap();
    let runewatt = start(&dir, false, HaOptions::default()).await;
    let token = runewatt.initial_token.clone().unwrap();
    type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
    async fn next(ws: &mut Ws) -> Value {
        loop {
            if let Some(Ok(Message::Text(t))) = ws.next().await {
                let v: Value = serde_json::from_str(&t).unwrap();
                if matches!(v["type"].as_str(), Some("result" | "auth_ok" | "auth_required")) {
                    return v;
                }
            }
        }
    }
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", runewatt.local_addr)).await.unwrap();
    assert_eq!(next(&mut ws).await["type"], "auth_required");
    ws.send(Message::text(json!({"type": "auth", "access_token": token}).to_string())).await.unwrap();
    assert_eq!(next(&mut ws).await["type"], "auth_ok");
    let secret = "eyJhbGciOiJIUzI1NiJ9.secret-token-value";
    ws.send(Message::text(json!({"id": 1, "type": "runewatt/settings/update", "changes": {"ha_token": secret, "ha_url": "http://127.0.0.1:9"}}).to_string()))
        .await
        .unwrap();
    let r = next(&mut ws).await;
    assert_eq!(r["success"], true, "{r}");
    let text = r.to_string();
    assert!(!text.contains("secret-token-value"));
    let tok = r["result"]["settings"].as_array().unwrap().iter().find(|s| s["key"] == "ha_token").unwrap().clone();
    assert_eq!(
        (tok["value"].clone(), tok["saved"].clone(), tok["kind"]["type"].clone()),
        (json!(""), json!(true), json!("secret"))
    );
    // Saved for the next start.
    let stored = std::fs::read_to_string(dir.path().join(".storage/runewatt.settings")).unwrap();
    assert!(stored.contains("secret-token-value"));
    // An empty one removes it.
    ws.send(Message::text(
        json!({"id": 2, "type": "runewatt/settings/update", "changes": {"ha_token": ""}}).to_string(),
    ))
    .await
    .unwrap();
    let r = next(&mut ws).await;
    let tok = r["result"]["settings"].as_array().unwrap().iter().find(|s| s["key"] == "ha_token").unwrap().clone();
    assert_eq!(tok["saved"], false);
    // The status command answers.
    ws.send(Message::text(json!({"id": 3, "type": "runewatt/ha_bridge/status"}).to_string())).await.unwrap();
    let r = next(&mut ws).await;
    assert_eq!(r["result"]["state"], "off", "{r}");
    runewatt.shutdown().await.unwrap();
}

/// Home Assistant in °C, bridged into a home set to °F: its thermostat and weather read in °F
/// here, switching back redoes them, and a temperature set here reaches it in °C.
#[tokio::test(flavor = "multi_thread")]
async fn mirrored_temperatures_follow_the_home_units() {
    let (ha_dir, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (ha_rt, ha) = start_elsewhere(&ha_dir, "127.0.0.1:0");
    let token = ha.initial_token.clone().unwrap();
    // Home Assistant's thermostats don't say their unit: it's Home Assistant's own.
    ha.runewatt
        .states
        .set(
            EntityId::new("climate.hall").unwrap(),
            "heat",
            obj(json!({"temperature": 20, "current_temperature": 19.5, "friendly_name": "Hall"})),
            Default::default(),
        )
        .unwrap();
    let set: Arc<Mutex<Vec<Value>>> = Arc::default();
    let s2 = set.clone();
    ha.runewatt
        .services
        .register_fn("climate", "set_temperature", Default::default(), move |call| {
            let s2 = s2.clone();
            async move {
                s2.lock().push(Value::Object(call.data));
                Ok(None)
            }
        })
        .unwrap();

    let runewatt = start(&dir, false, opts(&ha, &token)).await;
    let attr = |k: &str| runewatt.runewatt.states.get_str("climate.hall").map(|s| s.attributes[k].clone());
    until("the thermostat to be mirrored", || attr("temperature") == Some(json!(20))).await;

    runewatt.runewatt.config.write().unit_system = "us_customary".into();
    runewatt.bridge.units_changed();
    assert_eq!(attr("temperature"), Some(json!(68)));
    assert_eq!(attr("current_temperature"), Some(json!(67.1)));
    assert_eq!(attr("temperature_unit"), Some(json!("°F")));

    runewatt
        .runewatt
        .services
        .call(
            "climate",
            "set_temperature",
            obj(json!({"entity_id": "climate.hall", "temperature": 72})),
            None,
            Context::new(),
            false,
        )
        .await
        .unwrap();
    let sent = set.lock().last().cloned().unwrap();
    assert_eq!(sent["temperature"], json!(22.2), "{sent}");

    // Back to °C.
    runewatt.runewatt.config.write().unit_system = "metric".into();
    runewatt.bridge.units_changed();
    assert_eq!(attr("temperature"), Some(json!(20)));
    assert_eq!(attr("temperature_unit"), Some(json!("°C")));

    drop(ha);
    ha_rt.shutdown_background();
    runewatt.shutdown().await.unwrap();
}
