use runewatt_harness::fakes::iaqualink::{Cloud, HOSTS};
use runewatt_harness::*;
use std::time::Duration;

fn harness(cloud: &Cloud) -> Harness {
    let mut net = FakeNet::new();
    for h in HOSTS {
        net = net.http(h, cloud.clone());
    }
    Harness::new("iaqualink")
        .config(json!({ "email": "nick@example.com", "password": "hunter2" }))
        .net(net)
        .build()
        .unwrap()
}

#[test]
fn discovers_iaqua_system_and_entities() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    assert!(
        !h.imports().iter().any(|i| i.starts_with("runewatt:lan")),
        "cloud-only plugin must not need LAN permissions: {:?}",
        h.imports()
    );

    let pool = h.find("sensor", "ABC123XYZ-pool_temp");
    assert_eq!(h.state(&pool).state, "78");
    assert_eq!(h.attr(&pool, "unit_of_measurement"), json!("°F"));
    assert_eq!(h.state(&h.find("switch", "ABC123XYZ-pool_pump")).state, "on");

    let spa = h.find("climate", "ABC123XYZ-spa_heater");
    assert_eq!(h.state(&spa).state, "heat", "heater state 3 = enabled");
    assert_eq!(h.attr(&spa, "hvac_action"), json!("idle"));
    assert_eq!(h.attr(&spa, "temperature"), json!(102.0));
    assert_eq!(h.attr(&spa, "current_temperature"), json!(101.0));

    assert_eq!(h.state(&h.find("light", "ABC123XYZ-aux_2")).state, "off");
    assert_eq!(h.state(&h.find("switch", "ABC123XYZ-aux_3")).state, "on");
    // Empty values (solar heater, pH) produce no entities.
    assert!(!h.entity_ids().iter().any(|e| e.contains("solar") || e.contains("ph")));
}

#[test]
fn toggles_only_when_state_differs() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    let pump = h.find("switch", "ABC123XYZ-pool_pump");

    h.call("switch.turn_on", &[&pump], json!({})).unwrap();
    assert!(cloud.state().commands.is_empty(), "pump already on; a toggle would turn it OFF");

    h.call("switch.turn_off", &[&pump], json!({})).unwrap();
    assert_eq!(cloud.state().commands, vec!["set_pool_pump"]);
    assert_eq!(h.state(&pump).state, "off");

    let light = h.find("light", "ABC123XYZ-aux_2");
    h.call("light.turn_on", &[&light], json!({})).unwrap();
    assert_eq!(cloud.state().commands.last().unwrap(), "set_aux_2");
    assert_eq!(h.state(&light).state, "on");
}

#[test]
fn heater_mode_and_set_points() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    let pool = h.find("climate", "ABC123XYZ-pool_heater");

    h.call("climate.set_temperature", &[&pool], json!({ "temperature": 85 })).unwrap();
    let s = cloud.state();
    assert_eq!(s.home["pool_set_point"], "85");
    assert_eq!(s.home["spa_set_point"], "102", "spa set point is resent unchanged");
    assert_eq!(h.attr(&pool, "temperature"), json!(85.0));

    h.call("climate.set_hvac_mode", &[&pool], json!({ "hvac_mode": "heat" })).unwrap();
    assert_eq!(h.state(&pool).state, "heat");
    assert_eq!(cloud.state().commands.last().unwrap(), "set_pool_heater");

    let err = h.call("climate.set_temperature", &[&pool], json!({ "temperature": 140 })).unwrap_err();
    assert!(err.contains("outside"), "{err}");
}

#[test]
fn expired_token_refreshes_then_relogs() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    assert_eq!(cloud.state().logins, 1);

    cloud.expire_token();
    h.advance(Duration::from_secs(30)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(cloud.state().refreshes, 1);
    assert_eq!(cloud.state().logins, 1);

    // Refresh token revoked too -> full login.
    cloud.set(|s| s.refresh_token = "revoked".into());
    cloud.expire_token();
    h.advance(Duration::from_secs(30)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(cloud.state().logins, 2);
}

#[test]
fn auth_survives_restart_without_relogin() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    h.restart().unwrap();
    assert_eq!(cloud.state().logins, 1, "stored tokens are reused after a restart");
}

#[test]
fn offline_system_goes_unavailable() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    cloud.set(|s| {
        s.home.insert("status".into(), "Offline".into());
    });
    h.advance(Duration::from_secs(30)).unwrap();
    let pool = h.find("sensor", "ABC123XYZ-pool_temp");
    assert_eq!(h.state(&pool).state, "unavailable");
}

#[test]
fn bad_password_and_missing_grant() {
    let cloud = Cloud::new();
    let mut net = FakeNet::new();
    for host in HOSTS {
        net = net.http(host, cloud.clone());
    }
    let mut h = Harness::new("iaqualink")
        .config(json!({ "email": "nick@example.com", "password": "wrong" }))
        .net(net)
        .build()
        .unwrap();
    h.init().unwrap();
    let status = h.find("sensor", "connection");
    assert_eq!(h.state(&status).state, "needs_setup");
    assert!(h.attr(&status, "error").as_str().unwrap().contains("rejected"));

    let mut h = Harness::new("iaqualink")
        .config(json!({ "email": "a@b.c", "password": "x" }))
        .revoke("network:http")
        .build()
        .unwrap();
    h.init().unwrap();
    let status = h.find("sensor", "connection");
    assert_eq!(h.state(&status).state, "needs_setup");
    assert!(h.attr(&status, "error").as_str().unwrap().contains("network:http"));
}

#[test]
fn config_schema_is_enforced() {
    let err = Harness::new("iaqualink").config(json!({ "poll_seconds": -1 })).build().err().unwrap();
    assert!(err.to_string().contains("poll_seconds"));
}

fn setup_state(h: &Harness) -> String {
    h.state(&h.find("sensor", "connection")).state.clone()
}
fn choices(h: &Harness) -> Value {
    h.attr(&h.find("sensor", "connection"), "config_choices")["serial"].clone()
}
fn systems() -> Value {
    json!([
     {"serial_number":"ABC123XYZ","name":"Backyard","device_type":"iaqua","model":"AquaLink RS"},
     {"serial_number":"POOL2","name":"Holiday pool","device_type":"iaqua","model":"AquaLink PDA"},
     {"serial_number":"ROBOT1","name":"Robot","device_type":"i2d_robot"}
    ])
}
fn cfg(serial: Option<&str>) -> Value {
    let mut cfg = json!({"email":"nick@example.com","password":"hunter2"});
    if let Some(s) = serial {
        cfg["serial"] = json!(s);
    }
    cfg
}
#[test]
fn named_system_choices_require_explicit_saved_selection_and_keep_device_identity() {
    let cloud = Cloud::new();
    cloud.set(|s| s.systems = Some(systems()));
    let mut h = harness(&cloud);
    h.init().unwrap();
    assert_eq!(setup_state(&h), "needs_setup");
    assert_eq!(h.entity_ids().len(), 1);
    assert!(cloud.state().session_serials.is_empty());
    assert_eq!(
        choices(&h),
        json!([{"value":"ABC123XYZ","label":"Backyard","description":"AquaLink RS"},{"value":"POOL2","label":"Holiday pool","description":"AquaLink PDA"}])
    );
    h.call("iaqualink.test_connection", &[], json!({"serial":"POOL2"})).unwrap();
    assert!(cloud.state().session_serials.is_empty());
    assert!(cloud.state().commands.is_empty());
    h.reconfigure(cfg(Some("POOL2"))).unwrap();
    assert_eq!(setup_state(&h), "connected");
    let pump = h.find("switch", "POOL2-pool_pump");
    assert_eq!(h.state(&pump).device_identifiers, vec!["iaqualink:POOL2"]);
    h.call("switch.turn_off", &[&pump], json!({})).unwrap();
    assert!(cloud.state().session_serials.iter().all(|s| s == "POOL2"));
    let cmds = cloud.state().commands.len();
    h.restart().unwrap();
    assert_eq!(h.find("switch", "POOL2-pool_pump"), pump);
    assert_eq!(cloud.state().commands.len(), cmds);
    h.reconfigure(cfg(Some("ABC123XYZ"))).unwrap();
    assert!(!h.entity_ids().contains(&pump));
    assert_eq!(h.state(&h.find("switch", "ABC123XYZ-pool_pump")).device_identifiers, vec!["iaqualink:ABC123XYZ"]);
    assert!(h.call("switch.turn_on", &[&pump], json!({})).is_err());
    assert_eq!(cloud.state().commands.len(), cmds);
}
#[test]
fn invalid_serial_unsupported_model_and_ambiguous_inventory_never_send_system_requests() {
    let cloud = Cloud::new();
    cloud.set(|s| s.systems = Some(systems()));
    let mut h = harness(&cloud);
    h.init().unwrap();
    for serial in ["MISSING", "ROBOT1"] {
        h.reconfigure(cfg(Some(serial))).unwrap();
        assert_eq!(setup_state(&h), "needs_setup");
        assert_eq!(choices(&h).as_array().unwrap().len(), 2);
        assert!(cloud.state().session_serials.is_empty());
    }
    cloud.set(|s| s.systems = Some(json!([{"serial_number":"ROBOT1","name":"Robot","device_type":"i2d_robot"}])));
    h.reconfigure(cfg(None)).unwrap();
    assert_eq!(setup_state(&h), "needs_setup");
    assert_eq!(choices(&h), json!([]));
    cloud.set(|s|s.systems=Some(json!([{"serial_number":"ABC123XYZ","name":"First","device_type":"iaqua"},{"serial_number":"ABC123XYZ","name":"Duplicate","device_type":"iaqua"}])));
    h.call("iaqualink.test_connection", &[], json!({})).unwrap_err();
    assert_eq!(setup_state(&h), "unavailable");
    assert!(cloud.state().commands.is_empty());
}
#[test]
fn setup_survives_empty_credentials_bad_password_and_permission_denial_without_retry_loops() {
    let cloud = Cloud::new();
    let mut net = FakeNet::new();
    for host in HOSTS {
        net = net.http(host, cloud.clone());
    }
    let mut h = Harness::new("iaqualink").config(json!({})).net(net).build().unwrap();
    h.init().unwrap();
    assert_eq!(setup_state(&h), "needs_setup");
    assert_eq!(cloud.state().requests, 0);
    h.reconfigure(json!({"email":"nick@example.com","password":"wrong"})).unwrap();
    assert_eq!(setup_state(&h), "needs_setup");
    let requests = cloud.state().requests;
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(cloud.state().requests, requests);
    h.reconfigure(cfg(None)).unwrap();
    assert_eq!(setup_state(&h), "connected");
    assert_eq!(cloud.state().logins, 1);
    let mut denied = Harness::new("iaqualink").config(cfg(None)).revoke("network:http").build().unwrap();
    denied.init().unwrap();
    assert_eq!(setup_state(&denied), "needs_setup");
    assert!(denied.call("iaqualink.test_connection", &[], json!({})).is_err());
    assert!(choices(&denied).as_array().unwrap().is_empty());
}
#[test]
fn initial_and_later_outages_clear_states_preserve_auth_and_recover_without_commands() {
    let cloud = Cloud::new();
    cloud.set(|s| s.inventory_status = 503);
    let mut h = harness(&cloud);
    h.init().unwrap();
    assert_eq!(setup_state(&h), "unavailable");
    assert_eq!(h.entity_ids().len(), 1);
    cloud.set(|s| s.inventory_status = 0);
    h.advance(Duration::from_secs(61)).unwrap();
    assert_eq!(setup_state(&h), "connected");
    assert_eq!(cloud.state().logins, 1);
    let pump = h.find("switch", "ABC123XYZ-pool_pump");
    cloud.set(|s| s.session_status = 503);
    h.fire_timer("poll").unwrap();
    assert_eq!(setup_state(&h), "unavailable");
    assert_eq!(h.state(&pump).state, "unavailable");
    assert!(h.call("switch.turn_off", &[&pump], json!({})).is_err());
    let requests = cloud.state().requests;
    h.fire_timer("poll").unwrap();
    assert_eq!(cloud.state().requests, requests);
    cloud.set(|s| s.session_status = 0);
    // The failure was fired between scheduled ticks; recovery occurs on the first
    // 30-second tick after the 60-second retry deadline.
    h.advance(Duration::from_secs(90)).unwrap();
    assert_eq!(h.state(&pump).state, "on");
    assert!(cloud.state().commands.is_empty());
}
#[test]
fn account_and_password_changes_cannot_reuse_another_accounts_cached_auth_or_choices() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    let old = h.find("switch", "ABC123XYZ-pool_pump");
    cloud.set(|s| {
        s.email = "other@example.com".into();
        s.password = "new-password".into();
        s.serial = "OTHER".into();
        s.id_token = "expired".into();
    });
    h.reconfigure(json!({"email":"other@example.com","password":"new-password"})).unwrap();
    assert_eq!(setup_state(&h), "connected");
    assert_eq!(cloud.state().logins, 2);
    assert_eq!(cloud.state().refreshes, 0);
    assert!(!h.entity_ids().contains(&old));
    assert_eq!(choices(&h)[0]["value"], "OTHER");
    h.restart().unwrap();
    assert_eq!(cloud.state().logins, 2);
    h.reconfigure(json!({"email":"other@example.com","password":"bad"})).unwrap();
    assert_eq!(setup_state(&h), "needs_setup");
    assert_eq!(choices(&h), json!([]));
    assert_eq!(h.state(&h.find("switch", "OTHER-pool_pump")).state, "unavailable");
    assert!(!h.host().storage.contains_key("auth"));
}
#[test]
fn refresh_outage_does_not_fallback_login_and_permanent_unauthorized_stops() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    cloud.expire_token();
    cloud.set(|s| s.refresh_status = 503);
    h.fire_timer("poll").unwrap();
    assert_eq!(setup_state(&h), "unavailable");
    assert_eq!(cloud.state().logins, 1);
    assert!(h.host().storage.contains_key("auth"));
    cloud.set(|s| s.refresh_status = 0);
    h.advance(Duration::from_secs(61)).unwrap();
    assert_eq!(setup_state(&h), "connected");
    assert_eq!(cloud.state().logins, 1);
    cloud.set(|s| s.reject_bearer = true);
    h.fire_timer("poll").unwrap();
    assert_eq!(setup_state(&h), "needs_setup");
    assert!(!h.host().storage.contains_key("auth"));
    let count = cloud.state().requests;
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(cloud.state().requests, count);
    assert_eq!(choices(&h), json!([]));
}
#[test]
fn choices_are_bounded_and_remote_errors_and_names_never_expose_credentials() {
    let cloud = Cloud::new();
    cloud.set(|s|s.systems=Some(json!((0..100).map(|i|json!({"serial_number":format!("POOL{i}"),"name":format!("hunter2 id-1 rt-1 sess-1 {}","x".repeat(700)),"device_type":"iaqua","model":"hunter2"})).collect::<Vec<_>>())));
    let mut h = harness(&cloud);
    h.init().unwrap();
    let list = choices(&h);
    assert!(list.as_array().unwrap().len() <= 64);
    assert!(list.to_string().len() < 8192);
    for secret in ["hunter2", "id-1", "rt-1", "sess-1"] {
        assert!(!list.to_string().contains(secret));
    }
    cloud.set(|s| s.inventory_status = 500);
    assert!(h.call("iaqualink.test_connection", &[], json!({})).is_err());
    let attrs = h.state(&h.find("sensor", "connection")).attributes.to_string();
    for secret in ["hunter2", "id-1", "rt-1", "sess-1"] {
        assert!(!attrs.contains(secret));
    }
}
#[test]
fn offline_restart_and_removed_controls_preserve_identity_without_toggling_stale_state() {
    let cloud = Cloud::new();
    let mut h = harness(&cloud);
    h.init().unwrap();
    let pump = h.find("switch", "ABC123XYZ-pool_pump");
    cloud.set(|s| {
        s.home.insert("status".into(), "Offline".into());
    });
    h.restart().unwrap();
    assert!(h.entity_ids().contains(&pump));
    assert_eq!(h.state(&pump).state, "unavailable");
    assert!(h.call("switch.turn_off", &[&pump], json!({})).is_err());
    assert!(cloud.state().commands.is_empty());
    cloud.set(|s| {
        s.home.insert("status".into(), "Online".into());
        s.home.insert("pool_pump".into(), "0".into());
    });
    h.call("switch.turn_off", &[&pump], json!({})).unwrap();
    assert!(cloud.state().commands.is_empty(), "fresh state must prevent toggling an already-off pump");
    cloud.set(|s| {
        s.home.insert("pool_pump".into(), String::new());
    });
    assert!(h.call("switch.turn_on", &[&pump], json!({})).is_err());
    assert_eq!(h.state(&pump).state, "unavailable");
    assert!(cloud.state().commands.is_empty());
}
