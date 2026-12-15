//! Helpers end to end: made over HA's WebSocket commands, changed through their services,
//! kept across restarts, renamed and deleted; and HA's own helpers brought over by the importer.

use futures::{SinkExt, StreamExt};
use runewatt_api::auth::TokenKind;
use runewatt_api::scope::ScopeSet;
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

async fn start(dir: &Path) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    ws: Ws,
    next: u64,
}

impl Client {
    async fn connect(server: &Server, token: &str) -> Self {
        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        ws.next().await;
        let mut c = Client { ws, next: 1 };
        c.ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
        assert_eq!(c.recv().await["type"], "auth_ok");
        c
    }
    async fn recv(&mut self) -> Value {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(30), self.ws.next()).await.expect("ws timeout");
            if let Message::Text(t) = m.unwrap().unwrap() {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }
    async fn cmd(&mut self, mut v: Value) -> Value {
        let id = self.next;
        self.next += 1;
        v["id"] = json!(id);
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
        loop {
            let m = self.recv().await;
            if m["id"] == id && m["type"] == "result" {
                return m;
            }
        }
    }
    async fn ok(&mut self, v: Value) -> Value {
        let r = self.cmd(v.clone()).await;
        assert_eq!(r["success"], true, "{v} -> {r}");
        r["result"].clone()
    }
}

async fn call(s: &Server, token: &str, service: &str, data: Value) -> u16 {
    let (domain, service) = service.split_once('.').unwrap();
    let r = reqwest::Client::new()
        .post(format!("http://{}/api/services/{domain}/{service}", s.local_addr))
        .bearer_auth(token)
        .json(&data)
        .send()
        .await
        .unwrap();
    r.status().as_u16()
}

fn state(s: &Server, id: &str) -> Option<String> {
    s.runewatt.states.get_str(id).map(|st| st.state.clone())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helpers_are_made_used_kept_renamed_and_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;

    let made = ws.ok(json!({"type": "input_boolean/create", "name": "Guest mode", "icon": "mdi:account"})).await;
    assert_eq!(made["id"], "guest_mode");
    ws.ok(json!({"type": "counter/create", "name": "Visitors", "maximum": 100})).await;
    ws.ok(json!({"type": "input_select/create", "name": "Scene", "options": ["Relax", "Movie", "Bright"]})).await;
    let bad = ws.cmd(json!({"type": "input_number/create", "name": "Target", "min": 30, "max": 10})).await;
    assert_eq!(bad["success"], false, "{bad}");
    assert_eq!(ws.ok(json!({"type": "counter/list"})).await.as_array().unwrap().len(), 1);

    assert_eq!(state(&s, "input_boolean.guest_mode").as_deref(), Some("off"));
    let g = s.runewatt.states.get_str("input_boolean.guest_mode").unwrap();
    assert_eq!(g.attributes["friendly_name"], "Guest mode");
    assert_eq!(g.attributes["icon"], "mdi:account");
    assert_eq!(state(&s, "input_select.scene").as_deref(), Some("Relax"));

    assert_eq!(call(&s, &owner, "input_boolean.toggle", json!({"entity_id": "input_boolean.guest_mode"})).await, 200);
    assert_eq!(state(&s, "input_boolean.guest_mode").as_deref(), Some("on"));
    let st =
        call(&s, &owner, "input_select.select_option", json!({"entity_id": "input_select.scene", "option": "Disco"}));
    assert_eq!(st.await, 400);
    assert_eq!(state(&s, "input_select.scene").as_deref(), Some("Relax"));
    call(&s, &owner, "input_select.select_previous", json!({"entity_id": "input_select.scene"})).await;
    assert_eq!(state(&s, "input_select.scene").as_deref(), Some("Bright"));

    // Fifty increments at once: none is lost.
    let incs = (0..50).map(|_| call(&s, &owner, "counter.increment", json!({"entity_id": "counter.visitors"})));
    assert!(futures::future::join_all(incs).await.iter().all(|c| *c == 200));
    assert_eq!(state(&s, "counter.visitors").as_deref(), Some("50"));
    // A lower maximum brings the count down to it.
    ws.ok(json!({"type": "counter/update", "counter_id": "visitors", "maximum": 10})).await;
    assert_eq!(state(&s, "counter.visitors").as_deref(), Some("10"));
    // Editing a number keeps its entity id, and a value out of the new range is clamped to it.
    ws.ok(json!({"type": "input_number/create", "name": "Target", "min": 0, "max": 30})).await;
    let set_value = json!({"entity_id": "input_number.target", "value": 25});
    assert_eq!(call(&s, &owner, "input_number.set_value", set_value).await, 200);
    ws.ok(json!({"type": "input_number/update", "input_number_id": "target", "name": "Goal", "max": 20})).await;
    assert_eq!(state(&s, "input_number.target").as_deref(), Some("20.0"));
    let t = s.runewatt.states.get_str("input_number.target").unwrap();
    assert_eq!(t.attributes["friendly_name"], "Goal");
    let bad = ws.cmd(json!({"type": "input_number/update", "input_number_id": "target", "min": 40})).await;
    assert_eq!(bad["success"], false, "checked as when it was made: {bad}");

    // Only the owner manages helpers.
    let owner_id = s.auth.users().into_iter().find(|u| u.is_owner).unwrap().id;
    let set = ScopeSet::parse_all(&["states:read:*".to_owned()]).unwrap();
    let (_, reader) = s.auth.create_token_with(&owner_id, "reader", &set, TokenKind::User, None).unwrap();
    let mut rws = Client::connect(&s, &reader).await;
    assert_eq!(rws.cmd(json!({"type": "input_boolean/list"})).await["success"], false);
    assert_eq!(
        rws.cmd(json!({"type": "input_boolean/delete", "input_boolean_id": "guest_mode"})).await["success"],
        false
    );
    assert_eq!(
        rws.cmd(json!({"type": "input_boolean/update", "input_boolean_id": "guest_mode", "name": "X"})).await["success"],
        false
    );
    s.shutdown().await.unwrap();

    // Values survive a restart.
    let s = start(tmp.path()).await;
    assert_eq!(state(&s, "input_boolean.guest_mode").as_deref(), Some("on"));
    assert_eq!(state(&s, "counter.visitors").as_deref(), Some("10"));
    assert_eq!(state(&s, "input_select.scene").as_deref(), Some("Bright"));

    // A renamed entity keeps working under its new id.
    let mut ws = Client::connect(&s, &owner).await;
    s.runewatt
        .registries
        .entities
        .update(
            &"input_boolean.guest_mode".parse().unwrap(),
            runewatt_core::registry::EntityUpdate {
                new_entity_id: Some("input_boolean.visitors_staying".parse().unwrap()),
                name: Some(Some("Visitors staying".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while state(&s, "input_boolean.visitors_staying").is_none() {
        assert!(std::time::Instant::now() < deadline, "the renamed helper never showed up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(state(&s, "input_boolean.guest_mode"), None);
    let v = s.runewatt.states.get_str("input_boolean.visitors_staying").unwrap();
    assert_eq!((v.state.as_str(), &v.attributes["friendly_name"]), ("on", &json!("Visitors staying")));
    call(&s, &owner, "input_boolean.turn_off", json!({"entity_id": "input_boolean.visitors_staying"})).await;
    assert_eq!(state(&s, "input_boolean.visitors_staying").as_deref(), Some("off"));

    ws.ok(json!({"type": "input_boolean/delete", "input_boolean_id": "guest_mode"})).await;
    assert_eq!(state(&s, "input_boolean.visitors_staying"), None);
    assert!(s.runewatt.registries.entities.get(&"input_boolean.visitors_staying".parse().unwrap()).is_none());
    s.shutdown().await.unwrap();
    let s = start(tmp.path()).await;
    assert_eq!(state(&s, "input_boolean.visitors_staying"), None, "deleted for good");
    assert_eq!(state(&s, "input_boolean.guest_mode"), None);
    s.shutdown().await.unwrap();
}

fn write(dir: &Path, key: &str, data: Value) {
    let s = dir.join(".storage");
    std::fs::create_dir_all(&s).unwrap();
    let body = json!({"version": 1, "minor_version": 1, "key": key, "data": data});
    std::fs::write(s.join(key), serde_json::to_vec(&body).unwrap()).unwrap();
}

/// HA's helpers come over with their entities and last values, and work at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helpers_from_home_assistant_come_back_to_life() {
    let tmp = tempfile::tempdir().unwrap();
    let (ha, config) = (tmp.path().join("ha"), tmp.path().join("config"));
    write(&ha, "input_boolean", json!({"items": [{"id": "guest_mode", "name": "Guest mode", "icon": "mdi:account"}]}));
    write(
        &ha,
        "counter",
        json!({"items": [{"id": "coffees", "name": "Coffees", "initial": 0, "step": 1,
                                            "restore": true, "minimum": null, "maximum": null}]}),
    );
    write(&ha, "input_number", json!({"items": [{"id": "bad", "name": "Bad", "min": 5, "max": 1}]}));
    write(
        &ha,
        "core.entity_registry",
        json!({"entities": [
            {"id": "e1", "entity_id": "input_boolean.guests", "platform": "input_boolean", "unique_id": "guest_mode",
             "name": "Guests here"},
            {"id": "e2", "entity_id": "counter.coffees", "platform": "counter", "unique_id": "coffees"}
        ]}),
    );
    write(
        &ha,
        "core.restore_state",
        json!([
            {"state": {"entity_id": "input_boolean.guests", "state": "on", "attributes": {},
                       "last_changed": "2026-11-01T10:00:00+00:00", "last_updated": "2026-11-01T10:00:00+00:00"}},
            {"state": {"entity_id": "counter.coffees", "state": "4", "attributes": {},
                       "last_changed": "2026-11-01T10:00:00+00:00", "last_updated": "2026-11-01T10:00:00+00:00"}}
        ]),
    );
    let r = runewatt_server::ha_import::apply(&ha, &config).unwrap();
    assert_eq!(r.found_helpers, 3);
    assert_eq!(r.helpers, ["input_boolean.guest_mode", "counter.coffees"]);
    assert!(r.skipped.iter().any(|s| s.kind == "helper" && s.what == "input_number Bad"), "{:?}", r.skipped);

    let s = start(&config).await;
    let owner = s.initial_token.clone().unwrap();
    // HA's entity id and name are kept, and the value is HA's last one.
    let g = s.runewatt.states.get_str("input_boolean.guests").unwrap();
    assert_eq!((g.state.as_str(), &g.attributes["friendly_name"]), ("on", &json!("Guests here")));
    assert_eq!(state(&s, "counter.coffees").as_deref(), Some("4"));
    call(&s, &owner, "counter.increment", json!({"entity_id": "counter.coffees"})).await;
    assert_eq!(state(&s, "counter.coffees").as_deref(), Some("5"));
    s.shutdown().await.unwrap();

    let again = runewatt_server::ha_import::apply(&ha, &config).unwrap();
    assert!(again.helpers.is_empty());
}

fn attr(s: &Server, id: &str, k: &str) -> Value {
    s.runewatt.states.get_str(id).and_then(|st| st.attributes.get(k).cloned()).unwrap_or(Value::Null)
}

/// Timers run out by themselves, pause, change and pick up again after a restart; dates and
/// times are set part by part and kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn timers_run_out_and_dates_are_set() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;
    const TEA: &str = "timer.tea";

    ws.ok(json!({"type": "timer/create", "name": "Tea", "duration": "0:00:01", "restore": true})).await;
    assert_eq!(state(&s, TEA).as_deref(), Some("idle"));
    assert_eq!(attr(&s, TEA, "duration"), "0:00:01");

    // It finishes by itself, and says so.
    let mut finished = s.runewatt.bus.subscribe(Some("timer.finished"));
    assert_eq!(call(&s, &owner, "timer.start", json!({"entity_id": TEA})).await, 200);
    assert_eq!(state(&s, TEA).as_deref(), Some("active"));
    assert!(attr(&s, TEA, "finishes_at").is_string());
    let ev = tokio::time::timeout(Duration::from_secs(10), finished.recv()).await.expect("timer.finished").unwrap();
    assert_eq!(ev.data["entity_id"], TEA);
    assert_eq!(state(&s, TEA).as_deref(), Some("idle"));

    // Paused, it keeps what's left; it can't be given more than its duration.
    call(&s, &owner, "timer.start", json!({"entity_id": TEA, "duration": "0:10:00"})).await;
    call(&s, &owner, "timer.pause", json!({"entity_id": TEA})).await;
    assert_eq!(state(&s, TEA).as_deref(), Some("paused"));
    assert!(attr(&s, TEA, "remaining").as_str().unwrap().starts_with("0:09:5"), "{}", attr(&s, TEA, "remaining"));
    assert_eq!(call(&s, &owner, "timer.change", json!({"entity_id": TEA, "duration": "0:01:00"})).await, 400);
    assert_eq!(call(&s, &owner, "timer.change", json!({"entity_id": TEA, "duration": "-0:05:00"})).await, 200);
    assert!(attr(&s, TEA, "remaining").as_str().unwrap().starts_with("0:04:5"));
    call(&s, &owner, "timer.start", json!({"entity_id": TEA})).await;
    assert_eq!(state(&s, TEA).as_deref(), Some("active"));
    assert_eq!(attr(&s, TEA, "duration"), "0:10:00");

    // Dates and times.
    ws.ok(json!({"type": "input_datetime/create", "name": "Alarm", "has_date": true, "has_time": true})).await;
    ws.ok(json!({"type": "input_datetime/create", "name": "Wake up", "has_time": true, "initial": "06:30"})).await;
    assert_eq!(state(&s, "input_datetime.wake_up").as_deref(), Some("06:30:00"));
    assert_eq!(attr(&s, "input_datetime.wake_up", "timestamp"), json!(6 * 3600 + 30 * 60));
    let set = |data: Value| call(&s, &owner, "input_datetime.set_datetime", data);
    assert_eq!(set(json!({"entity_id": "input_datetime.alarm", "datetime": "2026-12-24 07:30:00"})).await, 200);
    assert_eq!(set(json!({"entity_id": "input_datetime.alarm", "time": "08:15"})).await, 200);
    assert_eq!(state(&s, "input_datetime.alarm").as_deref(), Some("2026-12-24 08:15:00"));
    assert_eq!(
        (attr(&s, "input_datetime.alarm", "day"), attr(&s, "input_datetime.alarm", "hour")),
        (json!(24), json!(8))
    );
    assert!(attr(&s, "input_datetime.alarm", "timestamp").is_f64());
    assert_eq!(set(json!({"entity_id": "input_datetime.wake_up", "date": "2026-12-24"})).await, 400);
    s.shutdown().await.unwrap();

    // After a restart the timer is still running, and the alarm keeps its time.
    let s = start(tmp.path()).await;
    assert_eq!(state(&s, TEA).as_deref(), Some("active"));
    assert_eq!(attr(&s, TEA, "duration"), "0:10:00");
    assert_eq!(state(&s, "input_datetime.alarm").as_deref(), Some("2026-12-24 08:15:00"));
    // The initial time wins over the last one, as in HA.
    assert_eq!(state(&s, "input_datetime.wake_up").as_deref(), Some("06:30:00"));
    let mut canceled = s.runewatt.bus.subscribe(Some("timer.cancelled"));
    call(&s, &owner, "timer.cancel", json!({"entity_id": TEA})).await;
    assert_eq!(state(&s, TEA).as_deref(), Some("idle"));
    tokio::time::timeout(Duration::from_secs(5), canceled.recv()).await.expect("timer.cancelled");

    // One whose time ran out while Runewatt was down is finished when it comes back.
    call(&s, &owner, "timer.start", json!({"entity_id": TEA, "duration": 1})).await;
    s.shutdown().await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let s = start(tmp.path()).await;
    assert_eq!(state(&s, TEA).as_deref(), Some("idle"));
    s.shutdown().await.unwrap();
}

/// A helpers file that can't be read (here, a folder where the file should be: a disk or
/// permissions error) isn't saved over: making one of that kind is refused, other kinds work,
/// and once the file is back the helpers in it are too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreadable_helpers_file_is_never_saved_over() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut c = Client::connect(&s, &owner).await;
    for name in ["Away", "Guests"] {
        c.ok(json!({"type": "input_boolean/create", "name": name})).await;
    }
    drop(c);
    s.shutdown().await.unwrap();

    let file = tmp.path().join(".storage").join("input_boolean");
    let kept = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let s = start(tmp.path()).await;
    let mut c = Client::connect(&s, &owner).await;
    let r = c.cmd(json!({"type": "input_boolean/create", "name": "Party"})).await;
    assert_eq!(r["success"], false, "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("couldn't be read"), "{r}");
    c.ok(json!({"type": "counter/create", "name": "Cups"})).await;
    assert!(file.is_dir(), "nothing was saved in its place");
    drop(c);
    s.shutdown().await.unwrap();

    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, kept).unwrap();
    let s = start(tmp.path()).await;
    let mut c = Client::connect(&s, &owner).await;
    let list = c.ok(json!({"type": "input_boolean/list"})).await;
    assert_eq!(list.as_array().unwrap().len(), 2, "{list}");
    drop(c);
    s.shutdown().await.unwrap();
}

/// Helpers made at the same moment from different connections are all kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helpers_made_at_once_are_all_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut clients = Vec::new();
    for _ in 0..12 {
        clients.push(Client::connect(&s, &owner).await);
    }
    let made = futures::future::join_all(
        clients
            .iter_mut()
            .enumerate()
            .map(|(i, c)| c.ok(json!({"type": "counter/create", "name": format!("Count {i}")}))),
    )
    .await;
    assert_eq!(made.len(), 12);
    let list = clients[0].ok(json!({"type": "counter/list"})).await;
    assert_eq!(list.as_array().unwrap().len(), 12, "{list}");
    drop(clients);
    s.shutdown().await.unwrap();
    let s = start(tmp.path()).await;
    let mut c = Client::connect(&s, &owner).await;
    assert_eq!(c.ok(json!({"type": "counter/list"})).await.as_array().unwrap().len(), 12);
    drop(c);
    s.shutdown().await.unwrap();
}

/// A schedule turns on and off by itself at its blocks' starts and ends, shows the block's data
/// while on, says when it next changes, and answers `schedule.get_schedule`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn schedules_turn_on_and_off_by_themselves() {
    use chrono::{Datelike, Timelike};
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;
    const HEAT: &str = "schedule.heating";

    // Not across midnight (in the home's time zone, UTC here).
    let mut now = chrono::Utc::now();
    if now.num_seconds_from_midnight() > 86_380 {
        tokio::time::sleep(Duration::from_secs(25)).await;
        now = chrono::Utc::now();
    }
    let days = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let today = days[now.weekday().num_days_from_monday() as usize];
    let hms = |t: chrono::DateTime<chrono::Utc>| t.format("%H:%M:%S").to_string();
    let (from, to) = (now + chrono::TimeDelta::seconds(2), now + chrono::TimeDelta::seconds(4));
    let made = ws
        .ok(json!({"type": "schedule/create", "name": "Heating",
            today: [{"from": hms(from), "to": hms(to), "data": {"temperature": 21}}]}))
        .await;
    assert_eq!(made["id"], "heating");
    assert_eq!(made["sunday"].as_array().map(Vec::len), Some(if today == "sunday" { 1 } else { 0 }));
    assert_eq!(state(&s, HEAT).as_deref(), Some("off"));
    let next = attr(&s, HEAT, "next_event");
    assert!(next.as_str().unwrap().contains(&hms(from)), "{next}");

    let until = |want: &'static str| {
        let s = &s;
        async move {
            for _ in 0..200 {
                if state(s, HEAT).as_deref() == Some(want) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("{HEAT} never turned {want}");
        }
    };
    until("on").await;
    assert_eq!(attr(&s, HEAT, "temperature"), 21);
    assert!(attr(&s, HEAT, "next_event").as_str().unwrap().contains(&hms(to)));
    until("off").await;
    assert_eq!(attr(&s, HEAT, "temperature"), Value::Null);

    let r = ws
        .ok(json!({"type": "call_service", "domain": "schedule", "service": "get_schedule",
            "target": {"entity_id": HEAT}, "return_response": true}))
        .await;
    assert_eq!(r["response"][HEAT][today][0]["data"]["temperature"], 21, "{r}");

    // Overlapping times are refused.
    let bad = ws
        .cmd(json!({"type": "schedule/update", "schedule_id": "heating",
            "monday": [{"from": "07:00", "to": "09:00"}, {"from": "08:00", "to": "10:00"}]}))
        .await;
    assert_eq!(bad["success"], false, "{bad}");
    s.shutdown().await.unwrap();
}

/// Template sensors work their state out from other entities and follow them as they change; a
/// binary one is on or off; one that reads itself doesn't run away.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn template_sensors_follow_what_they_read() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;
    let until = |id: &'static str, want: &'static str| {
        let s = &s;
        async move {
            for _ in 0..100 {
                if state(s, id).as_deref() == Some(want) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("{id} is {:?}, not {want}", state(s, id));
        }
    };

    ws.ok(json!({"type": "input_number/create", "name": "Outside", "min": -40, "max": 50})).await;
    ws.ok(json!({"type": "input_boolean/create", "name": "Guests"})).await;
    let made = ws
        .ok(json!({"type": "template/create", "name": "Feels like", "unit_of_measurement": "°C",
            "device_class": "temperature", "state_class": "measurement",
            "state": "{{ states('input_number.outside') | float(0) + 1 }}"}))
        .await;
    assert_eq!(made["template_type"], "sensor");
    ws.ok(json!({"type": "template/create", "name": "Guests here", "template_type": "binary_sensor",
        "state": "{{ is_state('input_boolean.guests', 'on') }}"}))
        .await;
    assert_eq!(state(&s, "sensor.feels_like").as_deref(), Some("-39.0"));
    assert_eq!(attr(&s, "sensor.feels_like", "unit_of_measurement"), "°C");
    assert_eq!(attr(&s, "sensor.feels_like", "device_class"), "temperature");
    assert_eq!(state(&s, "binary_sensor.guests_here").as_deref(), Some("off"));
    // Its entity is the template platform's, with no services of its own.
    let entry = s.runewatt.registries.entities.get(&"sensor.feels_like".parse().unwrap()).unwrap();
    assert_eq!(entry.platform, "template");

    assert_eq!(
        call(&s, &owner, "input_number.set_value", json!({"entity_id": "input_number.outside", "value": 20})).await,
        200
    );
    until("sensor.feels_like", "21.0").await;
    // A change within a second of the last one is held back, then worked out a second later.
    assert_eq!(
        call(&s, &owner, "input_number.set_value", json!({"entity_id": "input_number.outside", "value": 25})).await,
        200
    );
    until("sensor.feels_like", "26.0").await;
    assert_eq!(call(&s, &owner, "input_boolean.turn_on", json!({"entity_id": "input_boolean.guests"})).await, 200);
    until("binary_sensor.guests_here", "on").await;

    // One that reads itself is worked out once, not over and over.
    ws.ok(json!({"type": "template/create", "name": "Loop", "state": "{{ states('sensor.loop') | int(0) + 1 }}"}))
        .await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(state(&s, "sensor.loop").as_deref(), Some("1"));

    // A broken result is unavailable; changing the template fixes it; the type stays.
    ws.ok(json!({"type": "template/update", "template_id": "loop", "state": "{{ states('input_number.outside') | float }}x{{ 1 / 0 }}"}))
        .await;
    assert_eq!(state(&s, "sensor.loop").as_deref(), Some("unavailable"));
    let bad = ws.cmd(json!({"type": "template/update", "template_id": "loop", "template_type": "binary_sensor"})).await;
    assert_eq!(bad["success"], false, "{bad}");
    ws.ok(json!({"type": "template/delete", "template_id": "loop"})).await;
    assert!(state(&s, "sensor.loop").is_none());

    // Kept across a restart.
    s.shutdown().await.unwrap();
    let s = start(tmp.path()).await;
    assert_eq!(state(&s, "sensor.feels_like").as_deref(), Some("26.0"));
    s.shutdown().await.unwrap();
}

/// A light that turns on and off when told to. (The router asks an owner once for all its
/// entities, so the handler sets each one it's given.)
fn add_light(s: &Server, entity_id: &str) {
    use runewatt_core::{EntityId, ServiceCall, ServiceError, ServiceHandler, SetStateOptions};
    let id = EntityId::new(entity_id).unwrap();
    s.runewatt.states.set(id.clone(), "off", Default::default(), SetStateOptions::default()).unwrap();
    let states = s.runewatt.states.clone();
    let handler: ServiceHandler = std::sync::Arc::new(move |call: ServiceCall| {
        let states = states.clone();
        Box::pin(async move {
            let to = if call.service == "turn_on" { "on" } else { "off" };
            for e in call.targets() {
                states
                    .set(e.clone(), to, Default::default(), SetStateOptions::default())
                    .map_err(|e| ServiceError::Failed(e.to_string()))?;
            }
            Ok::<_, ServiceError>(None)
        })
    });
    s.entity_router().claim(id, "test", handler);
}

/// Groups show their members together, follow them, pass a light group's services on, and never
/// hold themselves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn groups_follow_their_members() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;
    let until = |id: &'static str, want: &'static str| {
        let s = &s;
        async move {
            for _ in 0..100 {
                if state(s, id).as_deref() == Some(want) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("{id} is {:?}, not {want}", state(s, id));
        }
    };

    add_light(&s, "light.kitchen");
    add_light(&s, "light.hall");
    let made = ws
        .ok(json!({"type": "group/create", "name": "Downstairs", "group_type": "light",
            "entities": ["light.kitchen", "light.hall"]}))
        .await;
    assert_eq!(made["all"], false);
    assert_eq!(state(&s, "light.downstairs").as_deref(), Some("off"));
    assert_eq!(attr(&s, "light.downstairs", "entity_id"), json!(["light.kitchen", "light.hall"]));

    // Turning the group on turns its members on; one member on is enough to show it on.
    assert_eq!(call(&s, &owner, "light.turn_on", json!({"entity_id": "light.downstairs"})).await, 200);
    until("light.hall", "on").await;
    until("light.downstairs", "on").await;
    assert_eq!(call(&s, &owner, "light.turn_off", json!({"entity_id": "light.kitchen"})).await, 200);
    until("light.kitchen", "off").await;
    assert_eq!(state(&s, "light.downstairs").as_deref(), Some("on"));
    ws.ok(json!({"type": "group/update", "group_id": "downstairs", "all": true})).await;
    until("light.downstairs", "off").await;
    // A toggle of a group that's off turns every member on.
    assert_eq!(call(&s, &owner, "light.toggle", json!({"entity_id": "light.downstairs"})).await, 200);
    until("light.kitchen", "on").await;
    until("light.downstairs", "on").await;

    // A group of groups follows through; one can't hold itself.
    ws.ok(json!({"type": "group/create", "name": "House", "group_type": "light", "entities": ["light.downstairs"]}))
        .await;
    assert_eq!(state(&s, "light.house").as_deref(), Some("on"));
    let bad = ws.cmd(json!({"type": "group/update", "group_id": "downstairs", "entities": ["light.house"]})).await;
    assert_eq!(bad["success"], false, "{bad}");
    let bad = ws
        .cmd(json!({"type": "group/update", "group_id": "house", "group_type": "switch", "entities": ["switch.a"]}))
        .await;
    assert_eq!(bad["success"], false, "{bad}");

    // A sensor group of template sensors.
    ws.ok(json!({"type": "input_number/create", "name": "Lounge", "min": 0, "max": 40})).await;
    ws.ok(json!({"type": "template/create", "name": "Lounge temp", "unit_of_measurement": "°C",
        "state": "{{ states('input_number.lounge') | float(0) }}"}))
        .await;
    ws.ok(json!({"type": "template/create", "name": "Bed temp", "unit_of_measurement": "°C", "state": "21.5"})).await;
    ws.ok(json!({"type": "group/create", "name": "Warmest", "group_type": "sensor", "aggregate": "max",
        "entities": ["sensor.lounge_temp", "sensor.bed_temp"]}))
        .await;
    assert_eq!(state(&s, "sensor.warmest").as_deref(), Some("21.5"));
    assert_eq!(attr(&s, "sensor.warmest", "max_entity_id"), "sensor.bed_temp");
    assert_eq!(attr(&s, "sensor.warmest", "unit_of_measurement"), "°C");
    assert_eq!(
        call(&s, &owner, "input_number.set_value", json!({"entity_id": "input_number.lounge", "value": 25})).await,
        200
    );
    until("sensor.warmest", "25").await;

    // Kept across a restart.
    s.shutdown().await.unwrap();
    let s = start(tmp.path()).await;
    assert_eq!(state(&s, "sensor.warmest").as_deref(), Some("25"));
    assert_eq!(attr(&s, "light.house", "entity_id"), json!(["light.downstairs"]));
    s.shutdown().await.unwrap();
}

/// A list's items, as `todo/item/list` gives them.
async fn list_items(ws: &mut Client, id: &str) -> Vec<Value> {
    ws.ok(json!({"type": "todo/item/list", "entity_id": id})).await["items"].as_array().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_list_is_changed_from_anywhere_kept_and_deleted_with_its_items() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;

    let made = ws.ok(json!({"type": "todo/create", "name": "Groceries", "icon": "mdi:cart"})).await;
    assert_eq!(made["id"], "groceries");
    let bad = ws.cmd(json!({"type": "todo/create", "name": "Chores", "options": ["a"]})).await;
    assert_eq!(bad["success"], false, "a list has only a name and an icon: {bad}");
    assert_eq!(state(&s, "todo.groceries").as_deref(), Some("0"));
    assert_eq!(attr(&s, "todo.groceries", "supported_features"), json!(127));

    // A second screen follows the list while the first adds to it.
    let mut other = Client::connect(&s, &owner).await;
    let sub = other.ok(json!({"type": "todo/item/subscribe", "entity_id": "todo.groceries"})).await;
    assert_eq!(sub, Value::Null);
    let first = other.recv().await;
    assert_eq!(first["event"]["items"], json!([]));

    let add = |item: &str| json!({"entity_id": "todo.groceries", "item": item});
    assert_eq!(call(&s, &owner, "todo.add_item", add("Milk")).await, 200);
    assert_eq!(call(&s, &owner, "todo.add_item", add("Eggs")).await, 200);
    let seen = loop {
        let m = other.recv().await;
        if m["event"]["items"].as_array().is_some_and(|a| a.len() == 2) {
            break m["event"]["items"].clone();
        }
    };
    assert_eq!(seen[0]["summary"], "Milk");
    assert_eq!(state(&s, "todo.groceries").as_deref(), Some("2"));

    // Checked off from a stale copy: refused; from the current one: done.
    let milk = seen[0]["uid"].as_str().unwrap().to_owned();
    let stale = json!({"entity_id": "todo.groceries", "item": milk, "status": "completed", "expected_revision": "0"});
    assert_eq!(call(&s, &owner, "todo.update_item", stale).await, 400);
    let rev = seen[0]["revision"].clone();
    let done = json!({"entity_id": "todo.groceries", "item": milk, "status": "completed", "expected_revision": rev});
    assert_eq!(call(&s, &owner, "todo.update_item", done).await, 200);
    assert_eq!(state(&s, "todo.groceries").as_deref(), Some("1"));
    assert_eq!(list_items(&mut ws, "todo.groceries").await.len(), 2);
    s.shutdown().await.unwrap();

    // The items survive a restart; clearing the done ones leaves the rest.
    let s = start(tmp.path()).await;
    let mut ws = Client::connect(&s, &owner).await;
    assert_eq!(state(&s, "todo.groceries").as_deref(), Some("1"));
    let items = list_items(&mut ws, "todo.groceries").await;
    assert_eq!(items.iter().map(|i| i["status"].as_str().unwrap()).collect::<Vec<_>>(), ["completed", "needs_action"]);

    // Put in order, as HA's frontend does it: Eggs to the top, then Milk after it.
    let (milk, eggs) = (items[0]["uid"].clone(), items[1]["uid"].clone());
    ws.ok(json!({"type": "todo/item/move", "entity_id": "todo.groceries", "uid": eggs})).await;
    let order = |items: &[Value]| items.iter().map(|i| i["summary"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(order(&list_items(&mut ws, "todo.groceries").await), ["Eggs", "Milk"]);
    let back = json!({"entity_id": "todo.groceries", "item": eggs, "previous_uid": milk});
    assert_eq!(call(&s, &owner, "todo.move_item", back).await, 200);
    assert_eq!(order(&list_items(&mut ws, "todo.groceries").await), ["Milk", "Eggs"]);
    let gone = ws.cmd(json!({"type": "todo/item/move", "entity_id": "todo.groceries", "uid": "nope"})).await;
    assert_eq!(gone["success"], false, "{gone}");
    let clear = json!({"entity_id": "todo.groceries"});
    assert_eq!(call(&s, &owner, "todo.remove_completed_items", clear).await, 200);
    let items = list_items(&mut ws, "todo.groceries").await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["summary"], "Eggs");

    // Deleted, its items go too: a new list of the same name starts empty.
    ws.ok(json!({"type": "todo/delete", "todo_id": "groceries"})).await;
    assert_eq!(state(&s, "todo.groceries"), None);
    assert!(!tmp.path().join(".storage").join("todo_list.groceries").exists());
    ws.ok(json!({"type": "todo/create", "name": "Groceries"})).await;
    assert_eq!(state(&s, "todo.groceries").as_deref(), Some("0"));
    assert!(list_items(&mut ws, "todo.groceries").await.is_empty());
    s.shutdown().await.unwrap();
}
