//! Official Miele response shapes, OAuth handoff and outage/recovery contracts.
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const REDIRECT: &str = "https://runewatt.example/miele";
#[derive(Clone)]
struct Cloud(Arc<Mutex<State>>);
struct State {
    inventory: Value,
    generation: u32,
    refreshes: u32,
    requests: u32,
    expire: bool,
    reject_refresh: bool,
    fail: u16,
    retry_after: u64,
    invalid_json: bool,
}
impl Cloud {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            inventory: json!({"000123": {
                "ident":{"deviceName":"Kitchen dishwasher","type":{"value_raw":7,"value_localized":"Dishwasher"},"deviceIdentLabel":{"fabNumber":"000123","techType":"G 7000"}},
                "state":{"status":{"value_raw":5,"value_localized":"In use"},"ProgramID":{"value_raw":31,"value_localized":"ECO"},"programPhase":{"value_raw":1794,"value_localized":"Main wash"},"remainingTime":[1,12],"signalDoor":false,"signalFailure":false,"signalInfo":null}
            }, "000456": {
                "ident":{"deviceName":"Laundry","type":{"value_raw":1,"value_localized":"Washing machine"}},
                "state":{"status":{"value_raw":1,"value_localized":"Off"},"remainingTime":null,"signalDoor":null}
            }}),
            generation: 0,
            refreshes: 0,
            requests: 0,
            expire: false,
            reject_refresh: false,
            fail: 0,
            retry_after: 300,
            invalid_json: false,
        })))
    }
}
impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        assert_eq!(r.header("user-agent"), Some("Runewatt-Miele/0.1"));
        if r.method == "POST" && r.path.ends_with("/token") {
            assert_eq!(r.form("client_id").as_deref(), Some("miele-client"));
            assert_eq!(r.form("client_secret").as_deref(), Some("secret-never-log"));
            assert_eq!(r.form("redirect_uri").as_deref(), Some(REDIRECT));
            if r.form("grant_type").as_deref() == Some("refresh_token") {
                if s.reject_refresh {
                    return Resp::json(400, &json!({"error":"invalid_grant","private":"secret-never-log"}));
                }
                assert_eq!(r.form("refresh_token"), Some(format!("refresh-{}", s.generation)));
                s.refreshes += 1;
            } else {
                assert_eq!(r.form("grant_type").as_deref(), Some("authorization_code"));
                if r.form("code").as_deref() != Some("test-code") {
                    return Resp::json(400, &json!({"error":"invalid_grant"}));
                }
            }
            s.generation += 1;
            s.expire = false;
            return Resp::json(
                200,
                &json!({"access_token":format!("access-{}",s.generation),"refresh_token":format!("refresh-{}",s.generation),"expires_in":3600}),
            );
        }
        assert!(r.is("GET", "/v1/devices"), "monitoring must never send appliance commands");
        s.requests += 1;
        assert_eq!(r.q("language"), Some("en"));
        if s.expire || r.header("authorization") != Some(format!("Bearer access-{}", s.generation).as_str()) {
            return Resp::json(401, &json!({}));
        }
        if s.fail != 0 {
            let mut resp = Resp::json(s.fail, &json!({"private":"secret-never-log"}));
            resp.headers.push(("Retry-After".into(), s.retry_after.to_string()));
            return resp;
        }
        if s.invalid_json {
            return Resp::text(200, "secret-never-log {malformed");
        }
        Resp::json(200, &s.inventory)
    }
}
fn cfg(provider: &str) -> Value {
    json!({"client_id":"miele-client", "client_secret":"secret-never-log", "redirect_uri":REDIRECT, "provider":provider})
}
fn start(c: &Cloud, config: Value) -> Harness {
    let mut h = Harness::new("miele")
        .config(config)
        .net(FakeNet::new().http("api.mcs3.miele.com", c.clone()).http("auth.domestic.miele-iot.com", c.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}
fn callback(h: &mut Harness, provider: &str) -> String {
    let value = h.call("miele.authorize", &[], json!({})).unwrap().unwrap();
    let url = value["url"].as_str().unwrap();
    assert!(!url.contains("secret-never-log"));
    assert_eq!(url.contains("mcs_thirdparty_read"), provider != "legacy");
    assert!(!url.contains("mcs_thirdparty_write"));
    let pending: Value = serde_json::from_slice(&h.host().storage["pending"]).unwrap();
    let state = pending["state"].as_str().unwrap();
    assert_eq!(state.len(), 64);
    format!("{REDIRECT}?code=test-code&state={state}")
}
fn authorized(c: &Cloud, provider: &str, ids: &[&str]) -> Harness {
    let mut config = cfg(provider);
    config["device_ids"] = json!(ids);
    let mut h = start(c, config.clone());
    config["callback_url"] = json!(callback(&mut h, provider));
    h.reconfigure(config).unwrap();
    h.call("miele.finish", &[], json!({})).unwrap();
    h
}
fn value(h: &Harness, key: &str) -> String {
    let domain = if key.contains("signal") { "binary_sensor" } else { "sensor" };
    h.state(&h.find(domain, key)).state.clone()
}

#[test]
fn official_oauth_setup_and_reported_only_grouped_monitoring() {
    for provider in ["modern", "legacy"] {
        let c = Cloud::new();
        let h = authorized(&c, provider, &["000123"]);
        assert_eq!(value(&h, "connection"), "connected");
        assert_eq!(value(&h, "000123_status"), "In use");
        assert_eq!(value(&h, "000123_ProgramID"), "ECO");
        assert_eq!(value(&h, "000123_programPhase"), "Main wash");
        assert_eq!(value(&h, "000123_remainingTime"), "72");
        assert_eq!(value(&h, "000123_signalDoor"), "off");
        assert_eq!(h.host().entities.values().filter(|e| e.device.is_some()).count(), 6);
        for e in h.host().entities.values().filter(|e| e.device.is_some()) {
            assert_eq!(e.device_identifiers, vec!["miele:000123"]);
        }
        assert!(
            !h.host()
                .entities
                .values()
                .any(|e| e.unique_id.contains("signalInfo") || e.unique_id.starts_with("000456"))
        );
        assert!(!h.host().storage.contains_key("pending"));
    }
}

#[test]
fn oauth_rejects_wrong_state_redirect_duplicate_code_expiry_and_replay() {
    let c = Cloud::new();
    let mut h = start(&c, cfg("modern"));
    let cb = callback(&mut h, "modern");
    for bad in [
        cb.replace("state=", "state=wrong"),
        cb.replace("runewatt.example", "attacker.example"),
        format!("{cb}&code=other"),
    ] {
        let mut config = cfg("modern");
        config["callback_url"] = json!(bad);
        h.reconfigure(config).unwrap();
        assert!(h.call("miele.finish", &[], json!({})).is_err());
        assert_eq!(c.0.lock().unwrap().generation, 0);
    }
    h.advance(Duration::from_secs(601)).unwrap();
    let mut config = cfg("modern");
    config["callback_url"] = json!(cb);
    h.reconfigure(config).unwrap();
    assert!(h.call("miele.finish", &[], json!({})).is_err());
    assert_eq!(value(&h, "connection"), "needs_setup");
    assert!(!h.host().storage.contains_key("pending"));
    config = cfg("modern");
    config["callback_url"] = json!(callback(&mut h, "modern"));
    h.reconfigure(config).unwrap();
    h.call("miele.finish", &[], json!({})).unwrap();
    assert!(h.call("miele.finish", &[], json!({})).is_err());
    assert_eq!(c.0.lock().unwrap().generation, 1);
}

#[test]
fn refresh_rotates_persists_and_invalid_grant_requires_reauthentication() {
    let c = Cloud::new();
    let mut h = authorized(&c, "modern", &[]);
    c.0.lock().unwrap().expire = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(c.0.lock().unwrap().refreshes, 1);
    let tokens: Value = serde_json::from_slice(&h.host().storage["tokens"]).unwrap();
    assert_eq!(tokens["refresh"], "refresh-2");
    h.restart().unwrap();
    assert_eq!(value(&h, "000123_status"), "In use");
    h.advance(Duration::from_secs(3600)).unwrap();
    assert!(c.0.lock().unwrap().refreshes >= 2);
    {
        let mut s = c.0.lock().unwrap();
        s.expire = true;
        s.reject_refresh = true;
    }
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "connection"), "needs_setup");
    assert_eq!(value(&h, "000123_status"), "unavailable");
    assert!(!h.host().storage.contains_key("tokens"));
    let requests = c.0.lock().unwrap().requests;
    h.advance(Duration::from_secs(600)).unwrap();
    assert_eq!(requests, c.0.lock().unwrap().requests);
    assert!(!format!("{:?}", h.host().logs).contains("secret-never-log"));
}

#[test]
fn rate_limit_stale_offline_removed_devices_and_recovery() {
    for code in [429, 503] {
        let c = Cloud::new();
        let mut h = authorized(&c, "modern", &[]);
        c.0.lock().unwrap().fail = code;
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(value(&h, "000123_status"), "unavailable");
        let requests = c.0.lock().unwrap().requests;
        h.advance(Duration::from_secs(240)).unwrap();
        assert_eq!(requests, c.0.lock().unwrap().requests);
        assert!(h.call("miele.test_connection", &[], json!({})).is_err());
        c.0.lock().unwrap().fail = 0;
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(value(&h, "000123_status"), "In use");
        c.0.lock().unwrap().inventory["000123"]["state"] =
            json!({"status":{"value_raw":255,"value_localized":"Not connected"}});
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(value(&h, "000123_status"), "unavailable");
        assert_eq!(value(&h, "000123_signalDoor"), "unavailable");
        c.0.lock().unwrap().inventory.as_object_mut().unwrap().remove("000123");
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(value(&h, "000123_status"), "unavailable");
    }
}

#[test]
fn unavailable_values_are_never_fabricated_and_cycle_completion_is_a_reported_transition() {
    let c = Cloud::new();
    let mut h = authorized(&c, "modern", &[]);
    let before = h.state(&h.find("sensor", "000123_status")).last_changed_ms;
    {
        let mut s = c.0.lock().unwrap();
        let state = &mut s.inventory["000123"]["state"];
        state["ProgramID"] = json!({"value_raw":-32768,"value_localized":"Bogus"});
        state["remainingTime"] = json!([-32768, 0]);
        state["signalDoor"] = Value::Null;
        state["signalFailure"] = json!(true);
        state["status"] = json!({"value_raw":7,"value_localized":"Program finished"});
    }
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "000123_ProgramID"), "unknown");
    assert_eq!(value(&h, "000123_remainingTime"), "unknown");
    assert_eq!(value(&h, "000123_signalDoor"), "unknown");
    assert_eq!(value(&h, "000123_signalFailure"), "on");
    assert_eq!(value(&h, "000123_status"), "Program finished");
    let completed = h.state(&h.find("sensor", "000123_status")).last_changed_ms;
    assert!(completed > before);
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&h.find("sensor", "000123_status")).last_changed_ms, completed);
    c.0.lock().unwrap().invalid_json = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable");
    assert!(!format!("{:?}", h.host().logs).contains("secret-never-log"));
    c.0.lock().unwrap().invalid_json = false;
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(value(&h, "000123_status"), "Program finished");
}

#[test]
fn credentials_change_invalidates_tokens_and_device_selection_is_live() {
    let c = Cloud::new();
    let mut h = authorized(&c, "modern", &[]);
    let mut config = cfg("modern");
    config["device_ids"] = json!(["000456"]);
    h.reconfigure(config.clone()).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable");
    assert_eq!(value(&h, "000456_status"), "Off");
    config["client_secret"] = json!("changed-secret");
    h.reconfigure(config).unwrap();
    assert!(!h.host().storage.contains_key("tokens"));
    assert_eq!(value(&h, "connection"), "needs_setup");
    let requests = c.0.lock().unwrap().requests;
    h.restart().unwrap();
    assert_eq!(requests, c.0.lock().unwrap().requests);
}

#[test]
fn cycle_completion_automation_uses_reported_transition_and_ignores_recovery_snapshots() {
    use runewatt_core::{Context, EntityId, Runewatt, ServiceDescription, SetStateOptions};
    let c = Cloud::new();
    let mut h = authorized(&c, "modern", &[]);
    let id = h.find("sensor", "000123_status");
    let mut steps = vec![(h.state(&id).clone(), false)];
    c.0.lock().unwrap().inventory["000123"]["state"]["remainingTime"] = json!([0, 0]);
    h.advance(Duration::from_secs(60)).unwrap();
    steps.push((h.state(&id).clone(), false));
    c.0.lock().unwrap().inventory["000123"]["state"]["status"] =
        json!({"value_raw":7,"value_localized":"Program finished"});
    h.advance(Duration::from_secs(60)).unwrap();
    steps.push((h.state(&id).clone(), true));
    h.advance(Duration::from_secs(60)).unwrap();
    steps.push((h.state(&id).clone(), false));
    c.0.lock().unwrap().fail = 500;
    h.advance(Duration::from_secs(60)).unwrap();
    steps.push((h.state(&id).clone(), false));
    c.0.lock().unwrap().fail = 0;
    h.advance(Duration::from_secs(120)).unwrap();
    steps.push((h.state(&id).clone(), false));
    let home = Runewatt::new_in_memory();
    let bus = home.bus.clone();
    home.services
        .register_fn("notify", "miele_fixture", ServiceDescription::default(), move |_| {
            let bus = bus.clone();
            async move {
                bus.fire("dishwasher_notice", json!({}), Context::new());
                Ok(None)
            }
        })
        .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let engine = runewatt_automation::Engine::new(home.clone(), Arc::new(runewatt_automation::AllowAll));
        engine.start_manual_clock(chrono::Utc::now());
        let (automation, problems) = runewatt_automation::parse(&json!({
            "id":"dishwasher_done", "triggers":[{"trigger":"state","entity_id":id,"from":"In use","to":"Program finished"}],
            "actions":[{"action":"notify.miele_fixture"}]
        }));
        assert!(problems.iter().all(|p| p.severity != runewatt_automation::Severity::Error), "{problems:?}");
        engine.set(automation.unwrap(), true);
        let mut notices = home.bus.subscribe(Some("dishwasher_notice"));
        for (state, expected) in steps {
            home.states.set(EntityId::new(&id).unwrap(), &state.state,
                state.attributes.as_object().unwrap().clone(), SetStateOptions::default()).unwrap();
            if expected { tokio::time::timeout(Duration::from_secs(5), notices.recv()).await.unwrap().unwrap(); }
            assert!(tokio::time::timeout(Duration::from_millis(30), notices.recv()).await.is_err());
        }
    });
}
