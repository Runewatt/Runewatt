//! ThinQ Connect protocol and monitoring integration tests.
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone)]
struct Cloud(Arc<Mutex<Server>>);
struct Server {
    list: Value,
    profiles: BTreeMap<String, Value>,
    states: BTreeMap<String, Value>,
    requests: Vec<(String, String)>,
    clients: BTreeSet<String>,
    messages: BTreeSet<String>,
    fail: u16,
    code: String,
    plain: bool,
    retry: u64,
    offline: Option<String>,
    malformed: bool,
}
fn property() -> Value {
    json!({
        "runState":{"currentState":{"mode":["r"],"type":"enum","value":{"r":["POWER_OFF","RUNNING","PAUSE","RINSING","SPINNING","END","ERROR"]}}},
        "operation":{"washerOperationMode":{"mode":["r","w"],"type":"enum","value":{"r":["POWER_OFF","START","PAUSE"],"w":["START","PAUSE"]}}},
        "timer":{"remainHour":{"mode":["r"],"type":"number"},"remainMinute":{"mode":["r"],"type":"number"},
            "totalHour":{"mode":["r"],"type":"number"},"totalMinute":{"mode":["r"],"type":"number"}},
        "cycle":{"cycleCount":{"mode":["r"],"type":"number"}}
    })
}
fn report(state: &str) -> Value {
    json!({"runState":{"currentState":state},"operation":{"washerOperationMode":"START"},
    "timer":{"remainHour":0,"remainMinute":59,"totalHour":1,"totalMinute":30},"cycle":{"cycleCount":0},"error":"DOOR_OPEN_ERROR"})
}
impl Cloud {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Server {
            list: json!([{"deviceId":"washer-1","deviceInfo":{"alias":"Laundry washer","deviceType":"DEVICE_WASHER","modelName":"WM-fixture","reportable":true}},
                {"deviceId":"dryer-1","deviceInfo":{"alias":"Laundry dryer","deviceType":"DEVICE_DRYER","modelName":"DR-fixture","reportable":false}},
                {"deviceId":"fridge-1","deviceInfo":{"alias":"Kitchen","deviceType":"DEVICE_REFRIGERATOR","modelName":"not-laundry","reportable":true}}]),
            profiles: BTreeMap::from([
                (
                    "washer-1".into(),
                    json!({"property":[{"location":{"locationName":"MAIN"},"runState":property()["runState"],"operation":property()["operation"],"timer":property()["timer"],"cycle":property()["cycle"]}],"error":["DOOR_OPEN_ERROR","DRAIN_ERROR"]}),
                ),
                ("dryer-1".into(), json!({"property":property(),"error":["DOOR_OPEN_ERROR","DRAIN_ERROR"]})),
            ]),
            states: BTreeMap::from([
                (
                    "washer-1".into(),
                    json!([{"location":{"locationName":"MAIN"},"runState":report("RUNNING")["runState"],"operation":report("RUNNING")["operation"],"timer":report("RUNNING")["timer"],"cycle":report("RUNNING")["cycle"],"error":"DOOR_OPEN_ERROR"}]),
                ),
                ("dryer-1".into(), report("POWER_OFF")),
            ]),
            requests: vec![],
            clients: BTreeSet::new(),
            messages: BTreeSet::new(),
            fail: 0,
            code: String::new(),
            plain: false,
            retry: 300,
            offline: None,
            malformed: false,
        })))
    }
    fn net(&self) -> FakeNet {
        FakeNet::new()
            .http("api-aic.lgthinq.com", self.clone())
            .http("api-eic.lgthinq.com", self.clone())
            .http("api-kic.lgthinq.com", self.clone())
    }
    fn state(&self, mode: &str) {
        self.0.lock().unwrap().states.get_mut("washer-1").unwrap()[0]["runState"]["currentState"] = json!(mode);
    }
}
impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        assert_eq!(r.method, "GET", "Monitor must never control appliances or create push subscriptions");
        assert!(matches!(r.header("authorization"), Some("Bearer private-pat" | "Bearer replacement-pat")));
        assert_eq!(r.header("x-service-phase"), Some("OP"));
        assert_eq!(r.header("x-api-key"), Some("v6GFvkweNo7DK7yD3ylIZ9w52aKBU0eJ7wLXkSR3"));
        let country = r.header("x-country").unwrap();
        assert_eq!(
            r.host,
            match country {
                "GB" => "api-eic.lgthinq.com",
                "KR" => "api-kic.lgthinq.com",
                _ => "api-aic.lgthinq.com",
            }
        );
        let message = r.header("x-message-id").unwrap();
        assert_eq!(message.len(), 22);
        assert!(s.messages.insert(message.into()));
        let client = r.header("x-client-id").unwrap();
        assert!(client.starts_with("thinq-open-"));
        assert_eq!(client.len(), 47);
        s.clients.insert(client.into());
        s.requests.push((r.host.clone(), r.path.clone()));
        if s.fail != 0 {
            let mut response = if s.plain {
                Resp::text(s.fail, "private-pat gateway message")
            } else {
                Resp::json(s.fail, &json!({"error":{"code":s.code,"message":"private-pat"}}))
            };
            response.headers.push(("Retry-After".into(), s.retry.to_string()));
            return response;
        }
        if s.malformed {
            return Resp::text(200, "private-pat {bad");
        }
        if r.path == "/devices" {
            return Resp::json(200, &json!({"response":s.list}));
        }
        let fields: Vec<_> = r.path.split('/').collect();
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[1], "devices");
        if s.offline.as_deref() == Some(fields[2]) {
            return Resp::json(400, &json!({"error":{"code":"1222"}}));
        }
        let data = match fields[3] {
            "profile" => s.profiles.get(fields[2]),
            "state" => s.states.get(fields[2]),
            other => panic!("unexpected route {other}"),
        };
        Resp::json(200, &json!({"response":data.unwrap(),"error":null}))
    }
}
fn cfg() -> Value {
    json!({"token":"private-pat","country":"US","poll_seconds":60})
}
fn start(c: &Cloud, config: Value) -> Harness {
    let mut h = Harness::new("lg-thinq").config(config).net(c.net()).build().unwrap();
    h.init().unwrap();
    h
}
fn ready(c: &Cloud) -> Harness {
    let mut h = start(c, cfg());
    h.advance(Duration::from_secs(5)).unwrap();
    h
}
fn uid(device: &str, part: &str, key: &str) -> String {
    format!("{}_{}_{}", device.bytes().map(|b| format!("{b:02x}")).collect::<String>(), part, key)
}
fn value(h: &Harness, device: &str, key: &str) -> String {
    h.state(&h.find("sensor", &uid(device, "main", key))).state.clone()
}
fn connection(h: &Harness) -> String {
    h.state(&h.find("sensor", "connection")).state.clone()
}
fn advance(h: &mut Harness) {
    h.advance(Duration::from_secs(65)).unwrap();
}

#[test]
fn setup_regional_headers_discovery_profile_grouping_and_zero_minutes() {
    for country in ["US", "GB", "KR"] {
        let c = Cloud::new();
        let mut config = cfg();
        config["country"] = json!(country);
        let mut h = start(&c, config);
        assert_eq!(c.0.lock().unwrap().requests.len(), 1);
        h.advance(Duration::from_secs(1)).unwrap();
        assert_eq!(c.0.lock().unwrap().requests.len(), 2);
        h.advance(Duration::from_secs(4)).unwrap();
        assert_eq!(connection(&h), "connected");
        assert_eq!(value(&h, "washer-1", "currentState"), "running");
        assert_eq!(value(&h, "washer-1", "remaining_time"), "59");
        assert_eq!(value(&h, "washer-1", "total_time"), "90");
        assert_eq!(value(&h, "washer-1", "cycle_count"), "0");
        assert_eq!(value(&h, "dryer-1", "currentState"), "power_off");
        let id = h.find("sensor", &uid("washer-1", "main", "remaining_time"));
        assert_eq!(h.host().entities[&id].unit.as_deref(), Some("min"));
        let groups: BTreeSet<_> = h.host().entities.values().flat_map(|e| e.device_identifiers.clone()).collect();
        assert_eq!(groups, BTreeSet::from(["lg_thinq:washer-1".into(), "lg_thinq:dryer-1".into()]));
        assert!(h.host().fired.is_empty());
        h.restart().unwrap();
        h.advance(Duration::from_secs(5)).unwrap();
        assert_eq!(c.0.lock().unwrap().clients.len(), 1);
        assert_eq!(value(&h, "washer-1", "remaining_time"), "59");
    }
}

#[test]
fn incomplete_setup_and_denied_permission_do_not_crash_or_retry() {
    let c = Cloud::new();
    let mut h = start(&c, json!({}));
    assert_eq!(connection(&h), "needs_setup");
    advance(&mut h);
    assert!(c.0.lock().unwrap().requests.is_empty());
    let mut h = Harness::new("lg-thinq").config(cfg()).net(c.net()).revoke("network:http").build().unwrap();
    h.init().unwrap();
    assert_eq!(connection(&h), "needs_setup");
    advance(&mut h);
    assert!(c.0.lock().unwrap().requests.is_empty());
    let mut invalid = cfg();
    invalid["country"] = json!("ZZ");
    let h = start(&c, invalid);
    assert_eq!(connection(&h), "needs_setup");
    assert!(c.0.lock().unwrap().requests.is_empty());
}

#[test]
fn expired_token_region_scope_and_non_json_auth_stop_retries_without_leaking() {
    for (http, code, plain) in
        [(401, "1103", false), (403, "1309", false), (400, "1307", false), (401, "", true), (403, "", true)]
    {
        let c = Cloud::new();
        let mut h = ready(&c);
        {
            let mut s = c.0.lock().unwrap();
            s.fail = http;
            s.code = code.into();
            s.plain = plain;
        }
        advance(&mut h);
        assert_eq!(connection(&h), "needs_setup");
        assert_eq!(value(&h, "washer-1", "currentState"), "unavailable");
        let count = c.0.lock().unwrap().requests.len();
        h.advance(Duration::from_secs(180)).unwrap();
        h.restart().unwrap();
        assert_eq!(c.0.lock().unwrap().requests.len(), count);
        assert!(!format!("{:?}", h.host().logs).contains("private-pat"));
        for id in h.host().entities.keys() {
            assert!(!h.state(id).attributes.to_string().contains("private-pat"));
        }
        c.0.lock().unwrap().fail = 0;
        let mut config = cfg();
        config["token"] = json!("replacement-pat");
        h.reconfigure(config).unwrap();
        h.advance(Duration::from_secs(5)).unwrap();
        assert_eq!(connection(&h), "connected");
        assert_eq!(value(&h, "washer-1", "currentState"), "running");
        assert_eq!(c.0.lock().unwrap().clients.len(), 2);
    }
}

#[test]
fn rate_limit_retry_survives_restart_and_manual_test_cannot_bypass_it() {
    for plain in [false, true] {
        let c = Cloud::new();
        let mut h = ready(&c);
        {
            let mut s = c.0.lock().unwrap();
            s.fail = 429;
            s.code = "1306".into();
            s.plain = plain;
        }
        advance(&mut h);
        assert_eq!(connection(&h), "unavailable");
        assert_eq!(value(&h, "dryer-1", "currentState"), "unavailable");
        let count = c.0.lock().unwrap().requests.len();
        h.restart().unwrap();
        h.advance(Duration::from_secs(240)).unwrap();
        assert_eq!(c.0.lock().unwrap().requests.len(), count);
        assert!(h.call("lg_thinq.test_connection", &[], json!({})).is_err());
        c.0.lock().unwrap().fail = 0;
        advance(&mut h);
        assert_eq!(value(&h, "washer-1", "currentState"), "running");
        assert!(!format!("{:?}", h.host().logs).contains("private-pat"));
    }
}

#[test]
fn unknown_fields_errors_offline_and_recovery_preserve_reported_semantics() {
    let c = Cloud::new();
    let mut h = ready(&c);
    {
        let mut s = c.0.lock().unwrap();
        let v = &mut s.states.get_mut("washer-1").unwrap()[0];
        v["timer"] = json!({"remainHour":0,"remainMinute":0});
        v["error"] = Value::Null;
        v["runState"]["currentState"] = json!("FUTURE_UNLISTED_STATE");
    }
    advance(&mut h);
    assert_eq!(value(&h, "washer-1", "remaining_time"), "0");
    assert_eq!(value(&h, "washer-1", "total_time"), "unknown");
    assert_eq!(value(&h, "washer-1", "error"), "unknown");
    assert_eq!(value(&h, "washer-1", "currentState"), "unknown");
    {
        let mut s = c.0.lock().unwrap();
        s.states.get_mut("washer-1").unwrap()[0]["timer"] = json!({"remainMinute":30});
        s.offline = Some("dryer-1".into());
    }
    c.state("RINSING");
    advance(&mut h);
    assert_eq!(value(&h, "washer-1", "remaining_time"), "unknown");
    assert_eq!(value(&h, "washer-1", "currentState"), "rinsing");
    assert_eq!(value(&h, "dryer-1", "currentState"), "unavailable");
    c.0.lock().unwrap().offline = None;
    advance(&mut h);
    assert_eq!(value(&h, "dryer-1", "currentState"), "power_off");
    c.0.lock().unwrap().malformed = true;
    advance(&mut h);
    assert_eq!(connection(&h), "unavailable");
    assert_eq!(value(&h, "washer-1", "currentState"), "unavailable");
    c.0.lock().unwrap().malformed = false;
    h.advance(Duration::from_secs(180)).unwrap();
    assert_eq!(value(&h, "washer-1", "currentState"), "rinsing");
}

#[test]
fn selection_removal_bad_ids_and_profile_permissions_are_enforced() {
    let c = Cloud::new();
    let mut config = cfg();
    config["device_ids"] = json!(["washer-1"]);
    let mut h = start(&c, config);
    h.advance(Duration::from_secs(3)).unwrap();
    assert!(c.0.lock().unwrap().requests.iter().all(|(_, p)| !p.contains("dryer-1")));
    {
        let mut s = c.0.lock().unwrap();
        s.profiles.get_mut("washer-1").unwrap()["property"][0]["operation"]["washerOperationMode"]["mode"] =
            json!(["w"]);
    }
    h.call("lg_thinq.test_connection", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(value(&h, "washer-1", "washerOperationMode"), "unavailable");
    c.0.lock().unwrap().list = json!([]);
    h.call("lg_thinq.test_connection", &[], json!({})).unwrap();
    assert_eq!(value(&h, "washer-1", "currentState"), "unavailable");
    assert_eq!(connection(&h), "needs_setup");
    c.0.lock().unwrap().list = json!([{"deviceId":"../not-a-device","deviceInfo":{"deviceType":"DEVICE_WASHER"}}]);
    h.call("lg_thinq.test_connection", &[], json!({})).unwrap();
    assert_eq!(connection(&h), "unavailable");
    assert!(c.0.lock().unwrap().requests.iter().all(|(_, p)| !p.contains("..")));
}

#[test]
fn washtower_and_washcombo_locations_do_not_mix_cycles() {
    let c = Cloud::new();
    {
        let mut s = c.0.lock().unwrap();
        s.list = json!([{"deviceId":"tower","deviceInfo":{"alias":"Tower","deviceType":"DEVICE_WASHTOWER","modelName":"tower-fixture"}},
        {"deviceId":"combo","deviceInfo":{"alias":"Combo","deviceType":"DEVICE_WASHCOMBO_MAIN","modelName":"combo-fixture"}}]);
        s.profiles.insert("tower".into(), json!({"washer":{"property":property()},"dryer":{"property":property()}}));
        s.states.insert("tower".into(), json!({"washer":report("RUNNING"),"dryer":report("POWER_OFF")}));
        let mut main = property();
        main["location"] = json!({"locationName":"MAIN"});
        let mut mini = property();
        mini["location"] = json!({"locationName":"MINI"});
        s.profiles.insert("combo".into(), json!({"property":[main,mini]}));
        let mut main = report("RINSING");
        main["location"] = json!({"locationName":"MAIN"});
        let mut mini = report("END");
        mini["location"] = json!({"locationName":"MINI"});
        s.states.insert("combo".into(), json!([main, mini]));
    }
    let mut h = ready(&c);
    assert_eq!(h.state(&h.find("sensor", &uid("tower", "washer", "currentState"))).state, "running");
    assert_eq!(h.state(&h.find("sensor", &uid("tower", "dryer", "currentState"))).state, "power_off");
    assert_eq!(value(&h, "combo", "currentState"), "rinsing");
    assert!(!h.host().entities.values().any(|e| e.unique_id == uid("combo", "mini", "currentState")));
    c.0.lock().unwrap().states.get_mut("tower").unwrap()["washer"] = Value::Null;
    advance(&mut h);
    assert_eq!(h.state(&h.find("sensor", &uid("tower", "washer", "currentState"))).state, "unknown");
    assert_eq!(h.state(&h.find("sensor", &uid("tower", "dryer", "currentState"))).state, "power_off");
}

#[test]
fn profile_refresh_preserves_identity_when_main_changes_between_object_and_location_array() {
    let c = Cloud::new();
    {
        let mut s = c.0.lock().unwrap();
        s.profiles.get_mut("washer-1").unwrap()["property"] = property();
        s.states.insert("washer-1".into(), report("RUNNING"));
    }
    let mut h = ready(&c);
    let id = h.find("sensor", &uid("washer-1", "main", "currentState"));
    let identities: Vec<_> = h.host().entities.keys().cloned().collect();
    assert_eq!(h.state(&id).state, "running");

    for (array, mode) in [(true, "RINSING"), (false, "SPINNING")] {
        {
            let mut s = c.0.lock().unwrap();
            let mut props = property();
            let mut state = report(mode);
            if array {
                props["location"] = json!({"locationName":"MAIN"});
                state["location"] = json!({"locationName":"MAIN"});
                props = json!([props]);
                state = json!([state]);
            }
            s.profiles.get_mut("washer-1").unwrap()["property"] = props;
            s.states.insert("washer-1".into(), state);
        }
        let previous_state = h.state(&id).state.clone();
        h.call("lg_thinq.test_connection", &[], json!({})).unwrap();
        h.advance(Duration::from_secs(1)).unwrap();
        // A fresh profile must not re-register an existing measurement as unavailable.
        assert_eq!(h.state(&id).state, previous_state);
        h.advance(Duration::from_secs(4)).unwrap();
        assert_eq!(h.find("sensor", &uid("washer-1", "main", "currentState")), id);
        assert_eq!(h.host().entities.keys().cloned().collect::<Vec<_>>(), identities);
        assert_eq!(h.state(&id).state, mode.to_ascii_lowercase());
        assert_eq!(value(&h, "washer-1", "remaining_time"), "59");
        advance(&mut h);
        assert_eq!(h.state(&id).state, mode.to_ascii_lowercase());
    }
}

#[test]
fn completion_automation_requires_a_reported_cycle_transition_not_zero_or_recovery() {
    use runewatt_core::{Context, EntityId, Runewatt, ServiceDescription, SetStateOptions};
    let c = Cloud::new();
    let mut h = ready(&c);
    let id = h.find("sensor", &uid("washer-1", "main", "currentState"));
    let mut steps = vec![(h.state(&id).clone(), false)];
    c.0.lock().unwrap().states.get_mut("washer-1").unwrap()[0]["timer"] = json!({"remainHour":0,"remainMinute":0});
    advance(&mut h);
    steps.push((h.state(&id).clone(), false));
    c.state("END");
    advance(&mut h);
    steps.push((h.state(&id).clone(), true));
    advance(&mut h);
    steps.push((h.state(&id).clone(), false));
    c.0.lock().unwrap().fail = 503;
    advance(&mut h);
    steps.push((h.state(&id).clone(), false));
    assert_eq!(value(&h, "dryer-1", "currentState"), "unavailable");
    c.0.lock().unwrap().fail = 0;
    h.advance(Duration::from_secs(180)).unwrap();
    steps.push((h.state(&id).clone(), false));
    c.state("RUNNING");
    advance(&mut h);
    steps.push((h.state(&id).clone(), false));
    c.state("POWER_OFF");
    advance(&mut h);
    steps.push((h.state(&id).clone(), false));
    c.state("END");
    advance(&mut h);
    steps.push((h.state(&id).clone(), false));
    let home = Runewatt::new_in_memory();
    let bus = home.bus.clone();
    home.services
        .register_fn("notify", "laundry_fixture", ServiceDescription::default(), move |_| {
            let bus = bus.clone();
            async move {
                bus.fire("laundry_notice", json!({}), Context::new());
                Ok(None)
            }
        })
        .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let engine=runewatt_automation::Engine::new(home.clone(),Arc::new(runewatt_automation::AllowAll));
        engine.start_manual_clock(chrono::Utc::now());
        let (automation,problems)=runewatt_automation::parse(&json!({"id":"laundry_finished",
            "triggers":[{"trigger":"state","entity_id":id,"from":"running","to":"end"}],"actions":[{"action":"notify.laundry_fixture"}]}));
        assert!(problems.iter().all(|p|p.severity!=runewatt_automation::Severity::Error),"{problems:?}");
        engine.set(automation.unwrap(),true);let mut notices=home.bus.subscribe(Some("laundry_notice"));
        for (state,expected) in steps {
            home.states.set(EntityId::new(&id).unwrap(),&state.state,state.attributes.as_object().unwrap().clone(),SetStateOptions::default()).unwrap();
            if expected {tokio::time::timeout(Duration::from_secs(5),notices.recv()).await.unwrap().unwrap();}
            assert!(tokio::time::timeout(Duration::from_millis(30),notices.recv()).await.is_err());
        }
    });
}

#[test]
fn missing_selection_warning_survives_other_devices_successful_reads() {
    let c = Cloud::new();
    let mut config = cfg();
    config["device_ids"] = json!(["washer-1", "missing-1"]);
    let mut h = start(&c, config);
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(connection(&h), "needs_setup");
    assert_eq!(value(&h, "washer-1", "currentState"), "running");
    advance(&mut h);
    assert_eq!(connection(&h), "needs_setup");
}
