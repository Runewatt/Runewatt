use runewatt_harness::fakes::smartthings::{CLIENT_ID, CLIENT_SECRET, CODE, Cloud, REDIRECT};
use runewatt_harness::*;
use std::time::Duration;

fn harness(c: &Cloud) -> Harness {
    let mut h = Harness::new("samsung-smartthings")
        .config(config())
        .net(FakeNet::new().http("api.smartthings.com", c.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn config() -> Value {
    json!({ "client_id": CLIENT_ID, "client_secret": CLIENT_SECRET, "redirect_uri":REDIRECT })
}
fn callback(h: &mut Harness) -> String {
    let response = h.call("smartthings.authorize", &[], json!({})).unwrap().unwrap();
    let url = response["url"].as_str().unwrap();
    assert!(url.starts_with("https://api.smartthings.com/oauth/authorize?"));
    assert!(url.contains("scope=r%3Adevices%3A"));
    assert!(!url.contains(CLIENT_SECRET));
    let pending: Value = serde_json::from_slice(&h.host().storage["pending"]).unwrap();
    assert_eq!(pending["state"].as_str().unwrap().len(), 64);
    format!("{REDIRECT}?code={CODE}&state={}", pending["state"].as_str().unwrap())
}

fn authorized(c: &Cloud) -> Harness {
    let mut h = harness(c);
    let mut cfg = config();
    cfg["callback_url"] = json!(callback(&mut h));
    h.reconfigure(cfg).unwrap();
    h.call("smartthings.complete_sign_in", &[], json!({})).unwrap();
    h
}

#[test]
fn oauth_then_devices_by_capability() {
    let c = Cloud::new();
    let h = authorized(&c);
    assert!(!h.imports().iter().any(|i| i.starts_with("runewatt:lan")));
    assert_eq!(h.state("sensor.washer").state, "run");
    assert_eq!(h.attr("sensor.washer", "job_state"), json!("rinse"));
    assert_eq!(h.state("sensor.washer_power").state, "410");
    assert_eq!(h.state("media_player.bedroom_tv").state, "on");
    assert_eq!(h.attr("media_player.bedroom_tv", "volume_level"), json!(0.14));
    assert_eq!(h.attr("media_player.bedroom_tv", "source"), json!("HDMI1"));
    assert_eq!(h.state("light.hall_dimmer").state, "off");
    assert_eq!(h.state("binary_sensor.back_door").state, "off");
    assert_eq!(h.state("sensor.back_door_battery").state, "88");
    assert_eq!(h.state("lock.front_door_lock").state, "locked");
    let t = "climate.upstairs_thermostat";
    assert_eq!(h.state(t).state, "heat_cool");
    assert_eq!(h.attr(t, "target_temp_low"), json!(68));
    assert_eq!(h.attr(t, "current_temperature"), json!(70.5));
    assert_eq!(h.state("sensor.upstairs_thermostat_humidity").state, "38");
    // Second page was followed; devices with nothing mappable are skipped.
    assert!(!h.entity_ids().iter().any(|e| e.contains("mystery")));
}

#[test]
fn commands() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    h.call("light.turn_on", &["light.hall_dimmer"], json!({ "brightness": 255 })).unwrap();
    assert_eq!(c.get("dimmer-1", "switchLevel", "level"), json!(100));
    assert_eq!(h.attr("light.hall_dimmer", "brightness"), json!(255));

    h.call("media_player.volume_set", &["media_player.bedroom_tv"], json!({ "volume_level": 0.3 })).unwrap();
    h.call("media_player.select_source", &["media_player.bedroom_tv"], json!({ "source": "HDMI2" })).unwrap();
    h.call("media_player.volume_mute", &["media_player.bedroom_tv"], json!({ "is_volume_muted": true })).unwrap();
    assert_eq!(h.attr("media_player.bedroom_tv", "volume_level"), json!(0.3));
    assert_eq!(h.attr("media_player.bedroom_tv", "source"), json!("HDMI2"));
    assert_eq!(h.attr("media_player.bedroom_tv", "is_volume_muted"), json!(true));

    h.call("lock.unlock", &["lock.front_door_lock"], json!({})).unwrap();
    assert_eq!(h.state("lock.front_door_lock").state, "unlocked");

    let t = "climate.upstairs_thermostat";
    h.call("climate.set_temperature", &[t], json!({ "target_temp_low": 66, "target_temp_high": 77 })).unwrap();
    h.call("climate.set_hvac_mode", &[t], json!({ "hvac_mode": "cool" })).unwrap();
    h.call("climate.set_temperature", &[t], json!({ "temperature": 74 })).unwrap();
    assert_eq!(h.state(t).state, "cool");
    assert_eq!(h.attr(t, "temperature"), json!(74.0));
    assert_eq!(c.get("ecobee-1", "thermostatHeatingSetpoint", "heatingSetpoint"), json!(66.0));
}

#[test]
fn tokens_refresh_rotate_and_persist() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    c.expire();
    h.advance(Duration::from_secs(30)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(c.0.lock().unwrap().refreshes, 1);
    let stored = String::from_utf8(h.host().storage["tokens"].clone()).unwrap();
    assert!(stored.contains("rt-2"), "rotated refresh token saved: {stored}");
    // Proactive refresh before the 24 h expiry.
    h.advance(Duration::from_secs(86_400 - 200)).unwrap();
    assert!(c.0.lock().unwrap().refreshes >= 2);
    h.restart().unwrap();
    assert!(h.entity_ids().len() >= 10, "restart reuses stored tokens");
}

#[test]
fn unauthorized_start_and_bad_code() {
    let c = Cloud::new();
    let mut h = harness(&c);
    assert_eq!(h.entity_ids().len(), 1);
    let setup = h.find("sensor", "connection");
    assert_eq!(h.state(&setup).state, "needs_setup");
    assert!(h.attr(&setup, "error").as_str().unwrap().contains("start sign-in"));
    assert!(c.0.lock().unwrap().requests.is_empty(), "unsigned setup does not contact device APIs");
    let e = h.call("smartthings.finish", &[], json!({ "code": "nope" })).unwrap_err();
    assert!(e.contains("authorization failed"), "{e}");
    assert!(!e.contains("never-print-this-token"));
    assert_eq!(h.state(&setup).state, "needs_setup");
}

fn component(id: &str, label: &str, caps: &[&str]) -> Value {
    json!({"id":id,"label":label,"capabilities":caps.iter().map(|cap| json!({"id":cap,"version":1})).collect::<Vec<_>>()})
}
fn appliances(c: &Cloud) {
    let mut cloud = c.0.lock().unwrap();
    cloud.devices.push(json!({"deviceId":"laundry-center","label":"Laundry Center","deviceModel":"fixture-model-only",
        "manufacturerName":"Samsung Electronics","components":[
        component("dryer", "Dryer", &["dryerOperatingState","dryerMode","powerMeter"]),
        component("main", "Washer", &["washerOperatingState","washerMode","contactSensor"]),
        component("auxiliary", "Auxiliary", &["switch"])]}));
    cloud.status.insert(
        "laundry-center".into(),
        json!({
        "main":{"washerOperatingState":{"machineState":{"value":"run"},"washerJobState":{"value":"aIWash"},
            "completionTime":{"value":"2026-01-01T02:00:00+01:00"},"supportedMachineStates":{"value":["run","stop"]}},
            "washerMode":{"washerMode":{"value":"heavy"}},"contactSensor":{"contact":{"value":"closed"}}},
        "dryer":{"dryerOperatingState":{"machineState":{"value":"pause"},"dryerJobState":{"value":"wrinklePrevent"},
            "completionTime":{"value":"2026-01-01T00:30:00Z"}},"dryerMode":{"dryerMode":{"value":"lowHeat"}},
            "powerMeter":{"power":{"value":0,"unit":"W"}}}}),
    );
    cloud.devices.push(json!({"deviceId":"oven-1","label":"Oven","components":[
        component("upper", "Upper", &["ovenOperatingState","ovenMode","temperatureMeasurement"]),
        component("lower", "Lower", &["ovenOperatingState"])]}));
    cloud.status.insert("oven-1".into(), json!({
        "upper":{"ovenOperatingState":{"machineState":{"value":"running","timestamp":"2026-01-01T00:00:00Z"},
            "ovenJobState":{"value":"preheat","timestamp":"2026-01-01T00:00:01Z"},"operationTime":{"value":1200},
            "progress":{"value":0},"supportedMachineStates":{"value":["running","paused","ready"]}},
            "ovenMode":{"ovenMode":{"value":"ConvectionBake"}},"temperatureMeasurement":{"temperature":{"value":180.5,"unit":"C"}}},
        "lower":{"ovenOperatingState":{"machineState":{"value":"ready"},"ovenJobState":{"value":"finished"},"progress":{"value":100}}}}));
    cloud.devices.push(json!({"deviceId":"dishes-1","label":"Dishwasher","components":[component("main","Main", &["dishwasherOperatingState","dishwasherMode"])]}));
    cloud.status.insert("dishes-1".into(), json!({"main":{"dishwasherOperatingState":{"machineState":{"value":"run"},
        "dishwasherJobState":{"value":"preDrain"},"progress":{"value":25}},"dishwasherMode":{"dishwasherMode":{"value":"eco"}}}}));
}
fn poll(h: &mut Harness) {
    h.advance(Duration::from_secs(30)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
}
#[test]
fn appliance_named_components_preserve_main_ids_group_by_physical_device_and_poll_once() {
    let c = Cloud::new();
    appliances(&c);
    let mut h = authorized(&c);
    let washer = h.find("sensor", "laundry-center");
    let dryer = h.find("sensor", "component:laundry-center:dryer");
    assert!(!h.host().entities.values().any(|e| e.unique_id == "component:laundry-center:auxiliary"));
    assert_eq!(h.state(&washer).state, "run");
    assert_eq!(h.attr(&washer, "component_id"), "main");
    assert_eq!(h.attr(&washer, "job_state"), "aIWash");
    assert_eq!(h.attr(&washer, "mode"), "heavy");
    assert_eq!(h.attr(&washer, "door"), "closed");
    assert_eq!(h.attr(&washer, "completion_time"), "2026-01-01T01:00:00Z");
    assert_eq!(h.attr(&washer, "supported_machine_states"), json!(["run", "stop"]));
    assert_eq!(h.state(&dryer).state, "pause");
    assert_eq!(h.attr(&dryer, "job_state"), "wrinklePrevent");
    assert_eq!(h.attr(&dryer, "mode"), "lowHeat");
    let power = h.find("sensor", "component:laundry-center:dryer:attribute:power");
    assert_eq!(h.state(&power).state, "0");
    for id in [&washer, &dryer, &power] {
        assert_eq!(h.state(id).device_identifiers, vec!["smartthings:laundry-center"]);
        assert_eq!(h.state(id).supported_features, 0);
    }
    let requests = c.0.lock().unwrap().requests.clone();
    assert_eq!(requests.iter().filter(|p| *p == "/v1/devices/laundry-center/status").count(), 1);
    assert_eq!(requests.iter().filter(|p| *p == "/v1/devices/laundry-center/health").count(), 1);
    assert!(h.call("sensor.turn_on", &[&washer, &dryer], json!({})).is_err());
    assert!(c.0.lock().unwrap().commands.is_empty());
    let ids = h.entity_ids();
    h.restart().unwrap();
    assert_eq!(h.entity_ids(), ids);
    assert_eq!(h.find("sensor", "laundry-center"), washer);
    assert_eq!(h.find("sensor", "component:laundry-center:dryer"), dryer);
}
#[test]
fn oven_and_dishwasher_use_reported_job_progress_and_their_own_state_vocabulary() {
    let c = Cloud::new();
    appliances(&c);
    let mut h = authorized(&c);
    let upper = h.find("sensor", "component:oven-1:upper");
    let lower = h.find("sensor", "component:oven-1:lower");
    let dishes = h.find("sensor", "dishes-1");
    assert_eq!(h.state(&upper).state, "running");
    assert_eq!(h.attr(&upper, "job_state"), "preheat");
    assert_eq!(h.attr(&upper, "mode"), "ConvectionBake");
    assert_eq!(h.attr(&upper, "progress"), 0);
    assert_eq!(h.attr(&upper, "operation_time"), 1200);
    assert_eq!(h.attr(&upper, "current_temperature"), 180.5);
    assert_eq!(h.attr(&upper, "temperature_unit"), "C");
    assert_eq!(h.attr(&upper, "options"), json!(["ready", "running", "paused"]));
    assert_eq!(h.attr(&upper, "job_state_reported_at"), "2026-01-01T00:00:01Z");
    assert_eq!(h.state(&lower).state, "ready");
    assert_eq!(h.attr(&lower, "job_state"), "finished");
    assert_eq!(h.attr(&lower, "progress"), 100);
    assert_eq!(h.attr(&dishes, "job_state"), "preDrain");
    assert_eq!(h.attr(&dishes, "progress"), 25);
    assert_eq!(h.attr(&dishes, "mode"), "eco");
    // An elapsed estimate, pause or stopped state cannot manufacture completion.
    c.0.lock().unwrap().status.get_mut("oven-1").unwrap()["upper"]["ovenOperatingState"] =
        json!({"machineState":{"value":"paused"},"completionTime":{"value":"2020-01-01T00:00:00Z"}});
    poll(&mut h);
    assert_eq!(h.state(&upper).state, "paused");
    assert_eq!(h.attr(&upper, "job_state"), Value::Null);
    assert!(h.host().fired.is_empty());
    assert!(c.0.lock().unwrap().commands.is_empty());
}
#[test]
fn appliance_malformed_or_missing_fields_clear_old_values_and_never_fabricate_dates() {
    let c = Cloud::new();
    appliances(&c);
    let mut h = authorized(&c);
    let upper = h.find("sensor", "component:oven-1:upper");
    for completion in
        [json!("11:49"), json!("2026-02-30T11:49:00Z"), json!("2026-01-01T11:49:00"), json!(42), Value::Null]
    {
        c.0.lock().unwrap().status.get_mut("oven-1").unwrap()["upper"]["ovenOperatingState"] = json!({
            "machineState":{"value":"run"},"ovenJobState":{"value":"fakeFinished"},"completionTime":{"value":completion},
            "progress":{"value":101},"operationTime":{"value":-1},"supportedMachineStates":{"value":["ready","ready"]}});
        poll(&mut h);
        assert_eq!(h.state(&upper).state, "unknown");
        for field in [
            "job_state",
            "completion_time",
            "progress",
            "operation_time",
            "supported_machine_states",
            "job_state_reported_at",
        ] {
            assert_eq!(h.attr(&upper, field), Value::Null, "{field}");
        }
    }
    c.0.lock().unwrap().status.get_mut("oven-1").unwrap()["upper"] = json!({});
    poll(&mut h);
    assert_eq!(h.state(&upper).state, "unknown");
    assert_eq!(h.attr(&upper, "mode"), Value::Null);
    assert_eq!(h.attr(&upper, "current_temperature"), Value::Null);
    assert!(h.host().fired.is_empty());
}
#[test]
fn appliance_offline_missing_component_and_http_errors_clear_live_state_and_recover() {
    let c = Cloud::new();
    appliances(&c);
    let mut h = authorized(&c);
    let dryer = h.find("sensor", "component:laundry-center:dryer");
    let washer = h.find("sensor", "laundry-center");
    let power = h.find("sensor", "component:laundry-center:dryer:attribute:power");
    for health in ["OFFLINE", "UNHEALTHY", "invalid"] {
        c.0.lock().unwrap().health.insert("laundry-center".into(), health.into());
        poll(&mut h);
        for id in [&washer, &dryer, &power] {
            assert_eq!(h.state(id).state, "unavailable");
            assert_eq!(h.state(id).attributes, json!({}));
        }
        c.0.lock().unwrap().health.insert("laundry-center".into(), "ONLINE".into());
        poll(&mut h);
        assert_eq!(h.state(&washer).state, "run");
        assert_eq!(h.state(&dryer).state, "pause");
    }
    c.0.lock().unwrap().status_errors.insert("laundry-center".into(), 503);
    poll(&mut h);
    assert_eq!(h.state(&washer).state, "unavailable");
    c.0.lock().unwrap().status_errors.clear();
    let removed =
        c.0.lock().unwrap().status.get_mut("laundry-center").unwrap().as_object_mut().unwrap().remove("dryer").unwrap();
    poll(&mut h);
    assert_eq!(h.state(&washer).state, "run");
    assert_eq!(h.state(&dryer).state, "unavailable");
    assert_eq!(h.state(&power).state, "unavailable");
    c.0.lock().unwrap().status.get_mut("laundry-center").unwrap()["dryer"] = removed;
    poll(&mut h);
    assert_eq!(h.state(&dryer).state, "pause");
    assert!(h.host().fired.is_empty());
}
#[test]
fn revoked_authentication_is_unavailable_and_can_be_authorized_again_after_restart() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    c.expire();
    c.0.lock().unwrap().revoke_refresh = true;
    poll(&mut h);
    assert!(h.host().entities.values().filter(|e| e.unique_id != "connection").all(|e| e.state == "unavailable"));
    h.restart().unwrap();
    assert!(h.call("smartthings.authorize", &[], json!({})).unwrap().is_some());
    h.call("smartthings.finish", &[], json!({"code":CODE})).unwrap();
    assert_eq!(h.state("sensor.washer").state, "run");
    assert!(c.0.lock().unwrap().commands.is_empty());
}
#[test]
fn rate_limits_pause_requests_and_pagination_cannot_send_tokens_to_a_different_host() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    c.0.lock().unwrap().status_errors.insert("washer-1".into(), 429);
    poll(&mut h);
    assert_eq!(h.state("sensor.washer").state, "unavailable");
    let count = c.0.lock().unwrap().requests.len();
    poll(&mut h);
    assert_eq!(c.0.lock().unwrap().requests.len(), count);
    c.0.lock().unwrap().status_errors.clear();
    poll(&mut h);
    assert_eq!(h.state("sensor.washer").state, "run");
    let c = Cloud::new();
    c.0.lock().unwrap().next_page = Some("https://untrusted.example/devices".into());
    let mut h = harness(&c);
    assert!(h.call("smartthings.finish", &[], json!({"code":CODE})).unwrap_err().contains("invalid API page URL"));
    assert!(h.entity_ids().len() == 1);
    assert!(!h.host().http_log.iter().any(|r| r.url.contains("untrusted")));
}
#[test]
fn escaped_component_identifiers_do_not_collide_with_each_other_or_extra_sensors() {
    let c = Cloud::new();
    {
        let mut cloud = c.0.lock().unwrap();
        let ids = ["a", "a:attribute:power", "a%3Aattribute%3Apower", "a-power"];
        cloud.devices.push(json!({"deviceId":"collision","label":"Collision","components":ids.iter().map(|id| component(id,id,&["washerOperatingState","powerMeter"])).collect::<Vec<_>>()}));
        let mut status = json!({});
        for id in ids {
            status[id] =
                json!({"washerOperatingState":{"machineState":{"value":"stop"}},"powerMeter":{"power":{"value":0}}});
        }
        cloud.status.insert("collision".into(), status);
    }
    let h = authorized(&c);
    let items: Vec<_> =
        h.host().entities.values().filter(|e| e.device_identifiers == vec!["smartthings:collision"]).collect();
    assert_eq!(items.len(), 8);
    let unique: std::collections::BTreeSet<_> = items.iter().map(|e| &e.unique_id).collect();
    assert_eq!(unique.len(), 8);
}

#[test]
fn startup_inventory_outage_retries_complete_discovery_and_recovers_without_reauthorization() {
    for failed_page in [1, 2] {
        let c = Cloud::new();
        appliances(&c);
        let mut h = authorized(&c);
        let ids = h.entity_ids();
        let token_generation = c.0.lock().unwrap().token_gen;
        c.0.lock().unwrap().failed_inventory_page = Some(failed_page);
        // Fresh plugin instance has no in-memory devices. The host retains IDs,
        // but no earlier reading may remain available after failed discovery.
        h.restart().unwrap();
        assert!(
            h.host()
                .entities
                .values()
                .filter(|e| e.unique_id != "connection")
                .all(|e| e.state == "unavailable" && e.attributes == json!({}))
        );
        assert!(h.host().logs.iter().any(|(_, message)| message.contains("connection failed")));
        assert!(h.call("smartthings.authorize", &[], json!({})).unwrap().is_some());
        let attempts = c.0.lock().unwrap().requests.iter().filter(|p| *p == "/v1/devices").count();
        c.0.lock().unwrap().failed_inventory_page = None;
        poll(&mut h);
        assert_eq!(h.entity_ids(), ids);
        assert_eq!(h.state("sensor.washer").state, "run");
        let dryer = h.find("sensor", "component:laundry-center:dryer");
        assert_eq!(h.state(&dryer).state, "pause");
        let cloud = c.0.lock().unwrap();
        assert!(cloud.requests.iter().filter(|p| *p == "/v1/devices").count() > attempts);
        assert_eq!(cloud.token_gen, token_generation, "usable saved credentials need no new authorization");
        assert!(cloud.commands.is_empty());
    }
}
#[test]
fn startup_status_failure_marks_only_failed_devices_unavailable_and_recovers_on_next_poll() {
    let c = Cloud::new();
    appliances(&c);
    c.0.lock().unwrap().status_errors.insert("laundry-center".into(), 503);
    let mut h = authorized(&c);
    for e in h.host().entities.values().filter(|e| e.device_identifiers == vec!["smartthings:laundry-center"]) {
        assert_eq!(e.state, "unavailable");
        assert_eq!(e.attributes, json!({}));
    }
    assert_eq!(h.state("sensor.washer").state, "run", "other device reports remain usable");
    assert_eq!(h.state("media_player.bedroom_tv").state, "on");
    assert!(h.host().logs.iter().any(|(_, message)| message.contains("status for laundry-center failed")));
    c.0.lock().unwrap().status_errors.clear();
    poll(&mut h);
    let washer = h.find("sensor", "laundry-center");
    let dryer = h.find("sensor", "component:laundry-center:dryer");
    assert_eq!(h.state(&washer).state, "run");
    assert_eq!(h.state(&dryer).state, "pause");
    assert!(h.host().fired.is_empty());
    assert!(c.0.lock().unwrap().commands.is_empty());
}

#[test]
fn partial_start_registration_failure_retries_inventory_and_does_not_leave_orphan_entities() {
    // Cap 1 fails while creating the first component's meters; cap 3 fails after
    // that complete component, leaving a nonempty internal inventory to recover.
    for cap in [1, 3] {
        let c = Cloud::new();
        let mut h = harness(&c);
        let limit = h.host().policy.max_entities;
        h.host_mut().policy.max_entities = cap;
        assert!(h.call("smartthings.finish", &[], json!({"code":CODE})).is_err());
        assert!(h.host().entities.values().filter(|e| e.unique_id != "connection").all(|e| e.state == "unavailable"));
        h.host_mut().policy.max_entities = limit;
        poll(&mut h);
        assert_eq!(h.state("sensor.washer").state, "run");
        assert_eq!(h.state("sensor.washer_power").state, "410");
        assert_eq!(h.state("media_player.bedroom_tv").state, "on");
        assert_eq!(h.state("lock.front_door_lock").state, "locked");
        assert!(c.0.lock().unwrap().commands.is_empty());
    }
}

fn connection(h: &Harness) -> String {
    h.state(&h.find("sensor", "connection")).state.clone()
}
fn token_requests(c: &Cloud) -> usize {
    c.0.lock().unwrap().requests.iter().filter(|p| p.as_str() == "/oauth/token").count()
}
fn save_callback(h: &mut Harness, callback: &str) {
    let mut cfg = config();
    cfg["callback_url"] = json!(callback);
    h.reconfigure(cfg).unwrap();
}

#[test]
fn normal_setup_survives_restart_and_consumes_only_the_checked_callback() {
    let c = Cloud::new();
    let mut h = harness(&c);
    assert_eq!(connection(&h), "needs_setup");
    let cb = callback(&mut h);
    let setup = h.find("sensor", "connection");
    assert!(h.attr(&setup, "authorization_url").as_str().unwrap().contains("state="));
    assert!(!h.attr(&setup, "error").as_str().unwrap().contains("https://"));
    h.restart().unwrap();
    assert_eq!(connection(&h), "needs_pairing");
    save_callback(&mut h, &cb);
    h.call("smartthings.complete_sign_in", &[], json!({})).unwrap();
    assert_eq!(connection(&h), "connected");
    assert!(!h.host().storage.contains_key("pending"));
    assert!(h.call("smartthings.complete_sign_in", &[], json!({})).is_err());
    assert_eq!(token_requests(&c), 1);
    let tokens: Value = serde_json::from_slice(&h.host().storage["tokens"]).unwrap();
    assert_eq!(tokens["binding"].as_str().unwrap().len(), 64);
    assert_eq!(tokens["installed_app_id"], "fixture-installation");
    h.restart().unwrap();
    h.call("smartthings.test_connection", &[], json!({})).unwrap();
    assert_eq!(connection(&h), "connected");
    assert_eq!(token_requests(&c), 1);
}

#[test]
fn setup_rejects_wrong_state_redirect_duplicate_query_denial_and_expiry_without_token_calls() {
    let c = Cloud::new();
    let mut h = harness(&c);
    let cb = callback(&mut h);
    for bad in [
        cb.replace("state=", "state=wrong"),
        cb.replace("runewatt.example", "attacker.example"),
        format!("{cb}&state=duplicate"),
        format!("{cb}&code=duplicate"),
        format!("{cb}#fragment"),
    ] {
        save_callback(&mut h, &bad);
        assert!(h.call("smartthings.complete_sign_in", &[], json!({})).is_err());
        assert_eq!(token_requests(&c), 0);
    }
    save_callback(&mut h, &format!("{cb}&error=access_denied"));
    assert!(h.call("smartthings.complete_sign_in", &[], json!({})).unwrap_err().contains("denied"));
    assert_eq!(connection(&h), "needs_setup");
    let cb = callback(&mut h);
    h.advance(Duration::from_secs(601)).unwrap();
    save_callback(&mut h, &cb);
    assert!(h.call("smartthings.complete_sign_in", &[], json!({})).is_err());
    assert_eq!(token_requests(&c), 0);
}

#[test]
fn empty_install_is_configurable_and_new_authorization_requires_an_explicit_safe_redirect() {
    let c = Cloud::new();
    let mut h = Harness::new("samsung-smartthings")
        .config(json!({}))
        .net(FakeNet::new().http("api.smartthings.com", c.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(connection(&h), "needs_setup");
    assert!(h.call("smartthings.authorize", &[], json!({})).is_err());
    for redirect in [
        "",
        "http://external.example/callback",
        "https://user:password@example.com/callback",
        "https://example.com/callback?x=1",
    ] {
        let mut cfg = config();
        cfg["redirect_uri"] = json!(redirect);
        h.reconfigure(cfg).unwrap();
        assert!(h.call("smartthings.authorize", &[], json!({})).is_err());
    }
    assert!(c.0.lock().unwrap().requests.is_empty());
    h.reconfigure(config()).unwrap();
    // Explicit advanced compatibility path still accepts caller-validated codes.
    h.call("smartthings.finish", &[], json!({"code":CODE})).unwrap();
    assert_eq!(connection(&h), "connected");
}

#[test]
fn legacy_tokens_are_verified_before_use_and_config_changes_invalidate_the_binding() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    let mut tokens: Value = serde_json::from_slice(&h.host().storage["tokens"]).unwrap();
    tokens.as_object_mut().unwrap().remove("binding");
    h.host_mut().storage.insert("tokens".into(), serde_json::to_vec(&tokens).unwrap());
    c.0.lock().unwrap().requests.clear();
    h.restart().unwrap();
    assert_eq!(c.0.lock().unwrap().requests.first().unwrap(), "/oauth/token");
    let tokens: Value = serde_json::from_slice(&h.host().storage["tokens"]).unwrap();
    assert!(!tokens["binding"].as_str().unwrap().is_empty());
    let before = token_requests(&c);
    let mut cfg = config();
    cfg["client_secret"] = json!("different-secret");
    h.reconfigure(cfg).unwrap();
    assert_eq!(connection(&h), "needs_setup");
    assert_eq!(h.state("sensor.washer").state, "unavailable");
    h.restart().unwrap();
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(token_requests(&c), before);
    assert!(!h.host().storage.contains_key("tokens"));
}

#[test]
fn rejected_imports_do_not_retry_after_restart_and_replacing_the_seed_recovers() {
    let c = Cloud::new();
    let mut h = harness(&c);
    let mut cfg = config();
    cfg["refresh_token"] = json!("invalid-seed");
    h.reconfigure(cfg.clone()).unwrap();
    assert_eq!(connection(&h), "needs_setup");
    assert_eq!(token_requests(&c), 1);
    h.advance(Duration::from_secs(300)).unwrap();
    h.restart().unwrap();
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(token_requests(&c), 1);
    c.0.lock().unwrap().refresh = "fresh-seed".into();
    cfg["refresh_token"] = json!("fresh-seed");
    h.reconfigure(cfg).unwrap();
    assert_eq!(connection(&h), "connected");
    assert_eq!(h.state("sensor.washer").state, "run");
    assert!(!h.host().storage.contains_key("rejected_seed"));
}

#[test]
fn non_json_auth_errors_stop_or_back_off_without_exposing_response_content() {
    for status in [400, 401, 403, 429, 503] {
        let c = Cloud::new();
        let mut h = authorized(&c);
        {
            let mut s = c.0.lock().unwrap();
            s.token_error = Some(status);
            s.token_error_text = true;
            s.access = "expired".into();
        }
        poll(&mut h);
        assert_eq!(h.state("sensor.washer").state, "unavailable");
        let count = token_requests(&c);
        if status == 429 || status == 503 {
            assert_eq!(connection(&h), "unavailable");
            h.advance(Duration::from_secs(60)).unwrap();
            assert_eq!(token_requests(&c), count);
            c.0.lock().unwrap().token_error = None;
            poll(&mut h);
            assert_eq!(connection(&h), "connected");
        } else {
            assert_eq!(connection(&h), "needs_setup");
            assert!(!h.host().storage.contains_key("tokens"));
            h.advance(Duration::from_secs(300)).unwrap();
            h.restart().unwrap();
            assert_eq!(token_requests(&c), count);
        }
        let exposed = format!("{:?} {:?} {:?}", h.host().logs, h.host().entities, h.timer_errors);
        assert!(!exposed.contains("never-print-this-token"));
        assert!(!exposed.contains(CLIENT_SECRET));
    }
}

#[test]
fn incomplete_rotated_token_response_requires_new_sign_in_instead_of_reusing_consumed_refresh() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    {
        let mut s = c.0.lock().unwrap();
        s.incomplete_tokens = true;
        s.access = "expired".into();
    }
    poll(&mut h);
    assert_eq!(connection(&h), "needs_setup");
    assert!(!h.host().storage.contains_key("tokens"));
    let count = token_requests(&c);
    h.advance(Duration::from_secs(300)).unwrap();
    h.restart().unwrap();
    assert_eq!(token_requests(&c), count);
    c.0.lock().unwrap().incomplete_tokens = false;
    let cb = callback(&mut h);
    save_callback(&mut h, &cb);
    h.call("smartthings.complete_sign_in", &[], json!({})).unwrap();
    assert_eq!(connection(&h), "connected");
}

#[test]
fn failed_reauthorization_preserves_existing_tokens_and_removes_consumed_sign_in_link() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    let tokens = h.host().storage["tokens"].clone();
    let cb = callback(&mut h).replace(&format!("code={CODE}"), "code=invalid");
    save_callback(&mut h, &cb);
    let error = h.call("smartthings.complete_sign_in", &[], json!({})).unwrap_err();
    assert!(error.contains("authorization failed"));
    assert!(!error.contains("never-print-this-token"));
    assert_eq!(h.host().storage["tokens"], tokens);
    assert!(!h.host().storage.contains_key("pending"));
    let setup = h.find("sensor", "connection");
    assert!(h.attr(&setup, "authorization_url").is_null());
    assert_eq!(h.state("sensor.washer").state, "run");
    let count = token_requests(&c);
    poll(&mut h);
    assert_eq!(connection(&h), "connected");
    assert_eq!(token_requests(&c), count);
}

#[test]
fn corrupt_stored_tokens_recover_to_setup_without_exposing_values() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    h.host_mut().storage.insert("tokens".into(), br#"{"expires_at_ms":"never-print-this-token"}"#.to_vec());
    let count = token_requests(&c);
    h.restart().unwrap();
    assert_eq!(connection(&h), "needs_setup");
    assert!(!h.host().storage.contains_key("tokens"));
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(token_requests(&c), count);
    assert!(
        !format!("{:?} {:?} {:?}", h.host().logs, h.host().entities, h.timer_errors).contains("never-print-this-token")
    );
    let cb = callback(&mut h);
    save_callback(&mut h, &cb);
    h.call("smartthings.complete_sign_in", &[], json!({})).unwrap();
    assert_eq!(connection(&h), "connected");
}

fn device_choices(h: &Harness) -> Value {
    h.attr(&h.find("sensor", "connection"), "config_choices")["device_ids"].clone()
}
fn selection(ids: &[&str]) -> Value {
    let mut cfg = config();
    cfg["device_ids"] = json!(ids);
    cfg
}
#[test]
fn named_multi_device_selection_requires_save_preserves_tokens_and_survives_restart() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    let initial = h.entity_ids();
    assert_eq!(device_choices(&h).as_array().unwrap().len(), 6);
    assert!(device_choices(&h).as_array().unwrap().iter().any(|d| d["value"] == "washer-1" && d["label"] == "Washer"));
    assert!(!device_choices(&h).to_string().contains("weird-1"));
    let token_count = token_requests(&c);
    h.call("smartthings.test_connection", &[], json!({"device_ids":["washer-1"]})).unwrap();
    assert_eq!(h.entity_ids(), initial, "setup observation/action payload must not change saved selection");
    h.reconfigure(selection(&["washer-1", "tv-1"])).unwrap();
    assert_eq!(connection(&h), "connected");
    assert!(h.entity_ids().contains(&"sensor.washer".into()));
    assert!(h.entity_ids().contains(&"media_player.bedroom_tv".into()));
    assert!(!h.entity_ids().contains(&"light.hall_dimmer".into()));
    assert!(h.call("light.turn_on", &["light.hall_dimmer"], json!({})).is_err());
    assert_eq!(
        device_choices(&h).as_array().unwrap().len(),
        6,
        "choices retain the complete supported account inventory"
    );
    let selected = h.entity_ids();
    h.restart().unwrap();
    assert_eq!(h.entity_ids(), selected);
    assert_eq!(token_requests(&c), token_count);
    h.reconfigure(selection(&[])).unwrap();
    assert_eq!(h.entity_ids(), initial);
    assert!(c.0.lock().unwrap().commands.is_empty());
}
#[test]
fn live_inventory_updates_metadata_capabilities_components_and_removes_disappeared_entities() {
    let c = Cloud::new();
    appliances(&c);
    let mut h = authorized(&c);
    let washer = h.find("sensor", "washer-1");
    let dryer = h.find("sensor", "component:laundry-center:dryer");
    let before = c.0.lock().unwrap().requests.iter().filter(|p| *p == "/v1/devices").count();
    poll(&mut h);
    assert_eq!(c.0.lock().unwrap().requests.iter().filter(|p| *p == "/v1/devices").count(), before);
    {
        let mut cloud = c.0.lock().unwrap();
        cloud.devices.retain(|d| d["deviceId"] != "tv-1");
        let d = cloud.devices.iter_mut().find(|d| d["deviceId"] == "washer-1").unwrap();
        d["label"] = json!("Laundry washer");
        d["deviceModel"] = json!("WW-fixture");
        d["components"][0]["capabilities"] = json!([{"id":"washerOperatingState"},{"id":"battery"}]);
        cloud.status.get_mut("washer-1").unwrap()["main"]["battery"] = json!({"battery":{"value":72}});
        let laundry = cloud.devices.iter_mut().find(|d| d["deviceId"] == "laundry-center").unwrap();
        laundry["components"].as_array_mut().unwrap().retain(|c| c["id"] != "dryer");
        cloud.devices.push(json!({"deviceId":"new-device","label":"New washer","components":[component("main","Main",&["washerOperatingState"])]}));
        cloud
            .status
            .insert("new-device".into(), json!({"main":{"washerOperatingState":{"machineState":{"value":"stop"}}}}));
    }
    h.advance(Duration::from_secs(270)).unwrap();
    assert_eq!(h.find("sensor", "washer-1"), washer, "rename and capability change preserve main identity");
    assert_eq!(h.state(&washer).device_identifiers, vec!["smartthings:washer-1"]);
    assert_eq!(h.state(&h.find("sensor", "washer-1-battery")).state, "72");
    assert!(!h.entity_ids().contains(&"sensor.washer_power".into()));
    assert!(!h.entity_ids().contains(&"sensor.washer_energy".into()));
    assert!(!h.entity_ids().contains(&"media_player.bedroom_tv".into()));
    assert!(!h.entity_ids().contains(&dryer));
    assert_eq!(h.state(&h.find("sensor", "new-device")).state, "stop");
    assert!(
        device_choices(&h)
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["value"] == "washer-1" && d["label"] == "Laundry washer" && d["description"] == "WW-fixture")
    );
    assert!(c.0.lock().unwrap().commands.is_empty());
}
#[test]
fn failed_or_ambiguous_inventory_never_prunes_existing_entities_and_recovers() {
    for invalid in ["page", "duplicate_device", "duplicate_component", "missing_components", "oversized_inventory"] {
        let c = Cloud::new();
        let mut h = authorized(&c);
        let old = h.entity_ids();
        let saved = c.0.lock().unwrap().devices.clone();
        {
            let mut cloud = c.0.lock().unwrap();
            match invalid {
                "page" => {
                    cloud.failed_inventory_page = Some(2);
                    cloud.devices.remove(0);
                }
                "duplicate_device" => cloud.devices.push(saved[0].clone()),
                "oversized_inventory" => {
                    for device in &mut cloud.devices {
                        device["label"] = json!("x".repeat(310_000));
                    }
                }
                "duplicate_component" => {
                    let component = cloud.devices[0]["components"][0].clone();
                    cloud.devices[0]["components"].as_array_mut().unwrap().push(component);
                }
                _ => {
                    cloud.devices[0].as_object_mut().unwrap().remove("components");
                }
            }
        }
        assert!(h.call("smartthings.test_connection", &[], json!({})).is_err());
        assert_eq!(h.entity_ids(), old);
        assert_eq!(connection(&h), "unavailable");
        assert!(h.host().entities.values().filter(|e| e.unique_id != "connection").all(|e| e.state == "unavailable"));
        assert!(h.call("light.turn_on", &["light.hall_dimmer"], json!({})).is_err());
        let requests = c.0.lock().unwrap().requests.len();
        h.fire_timer("poll").unwrap();
        assert_eq!(c.0.lock().unwrap().requests.len(), requests);
        {
            let mut cloud = c.0.lock().unwrap();
            cloud.devices = saved;
            cloud.failed_inventory_page = None;
        }
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(h.entity_ids(), old);
        assert_eq!(h.state("sensor.washer").state, "run");
        assert!(c.0.lock().unwrap().commands.is_empty());
    }
}
#[test]
fn selected_missing_or_unsupported_devices_do_not_fallback_to_other_devices() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    for id in ["missing-device", "weird-1"] {
        c.0.lock().unwrap().requests.clear();
        h.reconfigure(selection(&[id])).unwrap();
        assert_eq!(connection(&h), "needs_setup");
        assert_eq!(h.entity_ids().len(), 1);
        assert!(!c.0.lock().unwrap().requests.iter().any(|p| p.ends_with("/status") || p.ends_with("/health")));
        assert!(!device_choices(&h).as_array().unwrap().is_empty());
    }
    h.reconfigure(selection(&["washer-1", "missing-device"])).unwrap();
    assert_eq!(connection(&h), "needs_setup");
    assert_eq!(h.state("sensor.washer").state, "run", "valid explicit selections remain monitored");
    assert!(h.reconfigure(selection(&["../devices"])).is_err());
    assert!(c.0.lock().unwrap().commands.is_empty());
}
#[test]
fn registration_failure_during_live_change_preserves_existing_identity_then_recovers() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    let old = h.entity_ids();
    let cap = h.host().policy.max_entities;
    h.host_mut().policy.max_entities = old.len();
    {
        let mut cloud = c.0.lock().unwrap();
        cloud.devices[0]["components"][0]["capabilities"].as_array_mut().unwrap().push(json!({"id":"battery"}));
        cloud.status.get_mut("washer-1").unwrap()["main"]["battery"] = json!({"battery":{"value":81}});
    }
    assert!(h.call("smartthings.test_connection", &[], json!({})).is_err());
    assert_eq!(h.entity_ids(), old);
    assert!(h.host().entities.values().filter(|e| e.unique_id != "connection").all(|e| e.state == "unavailable"));
    h.host_mut().policy.max_entities = cap;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.find("sensor", "washer-1"), "sensor.washer");
    assert_eq!(h.state(&h.find("sensor", "washer-1-battery")).state, "81");
    assert_eq!(connection(&h), "connected");
    assert!(c.0.lock().unwrap().commands.is_empty());
}
#[test]
fn choices_are_bounded_redacted_and_cleared_on_account_change() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    {
        let mut cloud = c.0.lock().unwrap();
        cloud.devices=(0..90).map(|i|json!({"deviceId":format!("device-{i}"),"label":format!("st-secret at-1 rt-1 {}","x".repeat(500)),"deviceModel":"st-secret","components":[component("main","Main",&["washerOperatingState"])]})).collect();
    }
    h.reconfigure(selection(&["missing-device"])).unwrap();
    let choices = device_choices(&h);
    assert!(choices.as_array().unwrap().len() <= 64);
    assert!(choices.to_string().len() < 8192);
    for secret in [CLIENT_SECRET, "at-1", "rt-1"] {
        assert!(!choices.to_string().contains(secret));
    }
    let mut cfg = selection(&[]);
    cfg["client_id"] = json!("different-client");
    h.reconfigure(cfg).unwrap();
    assert_eq!(device_choices(&h), json!([]));
    assert_eq!(connection(&h), "needs_setup");
    assert!(c.0.lock().unwrap().commands.is_empty());
}
#[test]
fn global_rate_limit_invalidates_earlier_devices_and_offline_restart_keeps_selected_ids() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    // Alphabetical polling reads the dimmer before the washer triggers global backoff.
    c.0.lock().unwrap().status_errors.insert("washer-1".into(), 429);
    poll(&mut h);
    assert!(h.host().entities.values().filter(|e| e.unique_id != "connection").all(|e| e.state == "unavailable"));
    c.0.lock().unwrap().status_errors.clear();
    h.advance(Duration::from_secs(60)).unwrap();
    h.reconfigure(selection(&["washer-1"])).unwrap();
    let old = h.entity_ids();
    c.0.lock().unwrap().health.insert("washer-1".into(), "OFFLINE".into());
    h.restart().unwrap();
    assert_eq!(h.entity_ids(), old);
    assert_eq!(h.state("sensor.washer").state, "unavailable");
    c.0.lock().unwrap().health.clear();
    poll(&mut h);
    assert_eq!(h.state("sensor.washer").state, "run");
    assert!(c.0.lock().unwrap().commands.is_empty());
}

#[test]
fn complete_empty_inventory_prunes_once_and_colliding_ids_fail_without_changing_registry() {
    let c = Cloud::new();
    let mut h = authorized(&c);
    let old = h.entity_ids();
    let saved = c.0.lock().unwrap().devices.clone();
    for id in ["connection", "washer-1-power"] {
        c.0.lock().unwrap().devices.push(json!({"deviceId":id,"label":"Collision","components":[component("main","Main",&["washerOperatingState"])]}));
        assert!(h.call("smartthings.test_connection", &[], json!({})).is_err());
        assert_eq!(h.entity_ids(), old);
        c.0.lock().unwrap().devices = saved.clone();
        h.advance(Duration::from_secs(60)).unwrap();
    }
    c.0.lock().unwrap().devices.clear();
    h.call("smartthings.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.entity_ids().len(), 1);
    assert_eq!(device_choices(&h), json!([]));
    let requests = c.0.lock().unwrap().requests.len();
    poll(&mut h);
    assert_eq!(c.0.lock().unwrap().requests.len(), requests, "a valid empty inventory is not a discovery failure");
    assert!(c.0.lock().unwrap().commands.is_empty());
}
