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
    assert!(h.core_only(), "cloud-only plugin must load without the LAN extension: {:?}", h.imports());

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
    assert!(h.init().unwrap_err().contains("rejected"));

    let mut h = Harness::new("iaqualink")
        .config(json!({ "email": "a@b.c", "password": "x" }))
        .revoke("network:http")
        .build()
        .unwrap();
    assert!(h.init().unwrap_err().contains("denied: network:http"));
}

#[test]
fn config_schema_is_enforced() {
    let err = Harness::new("iaqualink").config(json!({ "email": "a@b.c" })).build().err().unwrap();
    assert!(err.to_string().contains("password"));
}
