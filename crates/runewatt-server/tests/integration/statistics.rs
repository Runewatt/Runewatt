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
        let m = self.cmd(v.clone()).await;
        assert_eq!(m["success"], true, "{v} -> {m}");
        m["result"].clone()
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

/// The energy dashboard's meters: none until saved, kept in Home Assistant's shape across a
/// restart, saved only by admins, and checked (`energy/validate`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn energy_meters_are_chosen_kept_and_checked() {
    use runewatt_core::SetStateOptions;
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let set = |id: &str, v: &str, class: &str, unit: &str| {
        let mut a = Attributes::new();
        a.insert("state_class".into(), json!(class));
        a.insert("unit_of_measurement".into(), json!(unit));
        s.runewatt.states.set(EntityId::new(id).unwrap(), v, a, SetStateOptions::default()).unwrap();
    };
    set("sensor.grid_in", "1200.5", "total_increasing", "kWh");
    set("sensor.solar", "unavailable", "total_increasing", "kWh");
    set("sensor.gas", "310", "total_increasing", "W");
    set("sensor.power", "640", "measurement", "W");
    // The grid meter has statistics already; the others don't.
    s.statistics.observe_at(&sensor("sensor.grid_in", 1200.0, "total_increasing", "kWh"), at("2026-11-01T10:00:00Z"));
    s.statistics.close_at(at("2026-11-01T10:05:00Z")).unwrap();

    let mut ws = Client::connect(&s, &owner).await;
    let none = ws.cmd(json!({"type": "energy/get_prefs"})).await;
    assert_eq!(none["error"]["code"], "not_found", "{none}");
    let prefs = json!({"energy_sources": [
        {"type": "grid", "flow_from": [{"stat_energy_from": "sensor.grid_in", "number_energy_price": 0.31}], "flow_to": []},
        {"type": "solar", "stat_energy_from": "sensor.solar"},
        {"type": "gas", "stat_energy_from": "sensor.gas"},
    ], "device_consumption": [{"stat_consumption": "sensor.power"}, {"stat_consumption": "sensor.gone"}]});
    let saved = ws.ok(json!({"type": "energy/save_prefs", "energy_sources": prefs["energy_sources"], "device_consumption": prefs["device_consumption"]})).await;
    assert_eq!(saved["energy_sources"][0]["flow_from"][0]["number_energy_price"], 0.31);
    // Only the parts given change.
    let saved = ws.ok(json!({"type": "energy/save_prefs", "device_consumption": []})).await;
    assert_eq!(saved["energy_sources"].as_array().unwrap().len(), 3);
    let bad = ws.cmd(json!({"type": "energy/save_prefs", "energy_sources": [{"type": "wind"}]})).await;
    assert_eq!(bad["error"]["code"], "invalid_format", "{bad}");

    ws.ok(json!({"type": "energy/save_prefs", "device_consumption": prefs["device_consumption"]})).await;
    let v = ws.ok(json!({"type": "energy/validate"})).await;
    let types = |issues: &Value| -> Vec<String> {
        issues.as_array().unwrap().iter().map(|i| i["type"].as_str().unwrap().to_owned()).collect()
    };
    assert!(v["energy_sources"][0].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(types(&v["energy_sources"][1]), ["entity_unavailable"]);
    assert_eq!(types(&v["energy_sources"][2]), ["entity_unexpected_unit_gas"]);
    assert_eq!(v["energy_sources"][2][0]["affected_entities"], json!([["sensor.gas", "W"]]));
    assert_eq!(types(&v["device_consumption"][0]), ["entity_unexpected_state_class", "entity_unexpected_unit_energy"]);
    assert_eq!(types(&v["device_consumption"][1]), ["entity_not_defined"]);
    assert_eq!(ws.ok(json!({"type": "energy/info"})).await["solar_forecast_domains"], json!([]));
    // Rate plans sit beside Home Assistant's settings, and saving only those keeps them.
    let all = json!(["mon", "tue", "wed", "thu", "fri", "sat", "sun"]);
    let plan = json!([{"name": "Night", "days": all, "start": "23:00", "end": "07:00", "price": 0.12}]);
    let saved = ws.ok(json!({"type": "energy/save_prefs", "rate_plans": {"import": plan}})).await;
    assert_eq!(saved["rate_plans"]["import"][0]["name"], "Night");
    let saved = ws.ok(json!({"type": "energy/save_prefs", "energy_sources": prefs["energy_sources"]})).await;
    assert_eq!(saved["rate_plans"]["import"][0]["price"], 0.12);
    let rates = ws.ok(json!({"type": "runewatt/energy/rates"})).await;
    assert_eq!(rates["import"]["source"], "plan", "{rates}");
    assert!(rates["import"]["next"]["at"].is_string(), "{rates}");
    let cost = ws.ok(json!({"type": "runewatt/energy/cost", "bounds": [0, 3_600_000]})).await;
    assert_eq!(cost["slots"], json!([null]), "{cost}");
    let bad = ws.cmd(json!({"type": "runewatt/energy/cost", "bounds": [10, 5]})).await;
    assert_eq!(bad["error"]["code"], "invalid_format", "{bad}");

    // Saving takes an admin; reading takes history.
    let owner_id = s.auth.users()[0].id.clone();
    let set = ScopeSet::parse_all(&["history:read".to_owned(), "states:read:*".to_owned()]).unwrap();
    let (_, reader) = s.auth.create_token_with(&owner_id, "reader", &set, TokenKind::User, None).unwrap();
    let mut rws = Client::connect(&s, &reader).await;
    assert_eq!(rws.ok(json!({"type": "energy/get_prefs"})).await["energy_sources"].as_array().unwrap().len(), 3);
    let refused = rws.cmd(json!({"type": "energy/save_prefs", "device_consumption": []})).await;
    assert_eq!(refused["success"], false, "{refused}");
    // A token that reads only some meters sees, and has checked, only those.
    let set = ["history:read", "states:read:sensor.grid_in", "states:read:sensor.gas"].map(str::to_owned);
    let set = ScopeSet::parse_all(&set).unwrap();
    let (_, narrow) = s.auth.create_token_with(&owner_id, "narrow", &set, TokenKind::User, None).unwrap();
    let mut nws = Client::connect(&s, &narrow).await;
    let seen = nws.ok(json!({"type": "energy/get_prefs"})).await;
    let types_of = |v: &Value| -> Vec<String> {
        v["energy_sources"].as_array().unwrap().iter().map(|s| s["type"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(types_of(&seen), ["grid", "gas"], "{seen}");
    assert_eq!(seen["device_consumption"], json!([]));
    let v = nws.ok(json!({"type": "energy/validate"})).await;
    assert_eq!(v["energy_sources"].as_array().unwrap().len(), 2, "{v}");
    assert_eq!(v["energy_sources"][1][0]["affected_entities"], json!([["sensor.gas", "W"]]));
    assert_eq!(v["device_consumption"], json!([]));
    drop((ws, rws, nws));
    s.shutdown().await.unwrap();

    let s = start(tmp.path()).await;
    let mut ws = Client::connect(&s, &owner).await;
    let kept = ws.ok(json!({"type": "energy/get_prefs"})).await;
    assert_eq!(kept["device_consumption"].as_array().unwrap().len(), 2);
    assert!(tmp.path().join(".storage/energy").is_file());
    s.shutdown().await.unwrap();
}
