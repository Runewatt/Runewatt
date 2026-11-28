//! Long-term statistics (docs/statistics.md), over Home Assistant's `recorder/*` commands.

use chrono::{DateTime, Duration as Cd, Utc};
use futures::{SinkExt, StreamExt};
use runewatt_api::auth::TokenKind;
use runewatt_api::scope::ScopeSet;
use runewatt_core::{Attributes, EntityId, State};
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
    async fn ok(&mut self, mut v: Value) -> Value {
        let id = self.next;
        self.next += 1;
        v["id"] = json!(id);
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
        loop {
            let m = self.recv().await;
            if m["id"] == id && m["type"] == "result" {
                assert_eq!(m["success"], true, "{v} -> {m}");
                return m["result"].clone();
            }
        }
    }
}

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn sensor(id: &str, v: f64, class: &str, unit: &str) -> State {
    let mut a = Attributes::new();
    a.insert("state_class".into(), json!(class));
    a.insert("unit_of_measurement".into(), json!(unit));
    let t = Utc::now();
    State {
        entity_id: EntityId::new(id).unwrap(),
        state: v.to_string(),
        attributes: a,
        last_changed: t,
        last_reported: t,
        last_updated: t,
        context: Default::default(),
    }
}

/// An hour of a thermometer and an energy meter becomes five-minute, hourly and daily rows; the
/// meter's sum carries on after a restart; and a token sees only the sensors it may read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sensors_become_long_term_statistics() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let st = s.statistics.clone();
    let t0 = at("2026-11-01T10:00:00Z");
    // The thermometer reads 10 + the minute / 5 at the start of each five minutes; the meter
    // grows 0.5 kWh each five minutes.
    for i in 0..12 {
        let t = t0 + Cd::minutes(5 * i);
        st.observe_at(&sensor("sensor.temp", 10.0 + i as f64, "measurement", "°C"), t);
        st.observe_at(&sensor("sensor.meter", 100.0 + 0.5 * i as f64, "total_increasing", "kWh"), t);
        st.close_at(t + Cd::minutes(5)).unwrap();
    }

    let mut ws = Client::connect(&s, &owner).await;
    let ids = ws.ok(json!({"type": "recorder/list_statistic_ids"})).await;
    let names: Vec<&str> = ids.as_array().unwrap().iter().map(|m| m["statistic_id"].as_str().unwrap()).collect();
    assert_eq!(names, ["sensor.meter", "sensor.temp"]);
    let sums = ws.ok(json!({"type": "recorder/list_statistic_ids", "statistic_type": "sum"})).await;
    assert_eq!(sums.as_array().unwrap().len(), 1);
    assert_eq!(sums[0]["statistics_unit_of_measurement"], "kWh");
    assert_eq!(sums[0]["unit_class"], "energy");
    assert_eq!(sums[0]["has_sum"], true);
    let meta = ws.ok(json!({"type": "recorder/get_statistics_metadata", "statistic_ids": ["sensor.temp"]})).await;
    assert_eq!(meta[0]["has_mean"], true);
    assert_eq!(meta[0]["unit_class"], "temperature");

    let during = |period: &str| {
        json!({"type": "recorder/statistics_during_period", "start_time": "2026-11-01T00:00:00Z",
            "end_time": "2026-11-02T00:00:00Z", "statistic_ids": ["sensor.temp", "sensor.meter"], "period": period})
    };
    let five = ws.ok(during("5minute")).await;
    assert_eq!(five["sensor.temp"].as_array().unwrap().len(), 12);
    assert_eq!(five["sensor.temp"][3]["mean"], 13.0);
    assert_eq!(five["sensor.temp"][3]["start"], json!(at("2026-11-01T10:15:00Z").timestamp_millis() as f64));
    assert_eq!(five["sensor.meter"][11]["sum"], 5.5);
    assert_eq!(five["sensor.meter"][11]["change"], 0.5);
    assert_eq!(five["sensor.meter"][0]["change"], 0.0, "the first row has nothing before it");

    let hour = ws.ok(during("hour")).await;
    let temp = &hour["sensor.temp"][0];
    assert_eq!(temp["start"], json!(t0.timestamp_millis() as f64));
    assert_eq!(temp["end"], json!((t0 + Cd::hours(1)).timestamp_millis() as f64));
    assert!((temp["mean"].as_f64().unwrap() - 15.5).abs() < 1e-9, "{temp}");
    assert_eq!((temp["min"].clone(), temp["max"].clone()), (json!(10.0), json!(21.0)));
    assert_eq!(hour["sensor.meter"][0]["state"], 105.5);
    assert_eq!(hour["sensor.meter"][0]["sum"], 5.5);

    // Only some figures.
    let only = ws
        .ok(json!({"type": "recorder/statistics_during_period", "start_time": "2026-11-01T00:00:00Z",
            "statistic_ids": ["sensor.meter"], "period": "day", "types": ["change"]}))
        .await;
    let day = only["sensor.meter"][0].as_object().unwrap();
    assert_eq!(day.keys().collect::<Vec<_>>(), ["start", "end", "change"]);
    assert_eq!(day["change"], 0.0, "nothing before the first hour");

    // A token that may read only the thermometer sees only it.
    let owner_id = s.auth.users()[0].id.clone();
    let set = ScopeSet::parse_all(&["history:read".to_owned(), "states:read:sensor.temp".to_owned()]).unwrap();
    let (_, reader) = s.auth.create_token_with(&owner_id, "reader", &set, TokenKind::User, None).unwrap();
    let mut rws = Client::connect(&s, &reader).await;
    let seen = rws.ok(during("hour")).await;
    assert_eq!(seen.as_object().unwrap().keys().collect::<Vec<_>>(), ["sensor.temp"]);
    let listed = rws.ok(json!({"type": "recorder/list_statistic_ids"})).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    drop((ws, rws));
    s.shutdown().await.unwrap();

    // After a restart the meter's sum carries on, counting what it grew while off.
    let s = start(tmp.path()).await;
    let st = s.statistics.clone();
    let t1 = at("2026-11-01T12:00:00Z");
    st.observe_at(&sensor("sensor.meter", 108.0, "total_increasing", "kWh"), t1);
    st.close_at(t1 + Cd::minutes(5)).unwrap();
    let mut ws = Client::connect(&s, &owner).await;
    let five = ws.ok(during("5minute")).await;
    let last = five["sensor.meter"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["sum"], 8.0, "{last}");
    assert_eq!(last["change"], 2.5);
    s.shutdown().await.unwrap();
}
