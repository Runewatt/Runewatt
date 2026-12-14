use runewatt_harness::fakes::ecobee::Ecobee;
use runewatt_harness::*;
use std::time::Duration;

const ID: &str = "511863779432";

fn harness(e: &Ecobee, cfg: Value) -> Harness {
    Harness::new("ecobee")
        .config(cfg)
        .net(FakeNet::new().http("auth.ecobee.com", e.clone()).http("api.ecobee.com", e.clone()))
        .build()
        .unwrap()
}
fn creds() -> Value {
    json!({ "username": "nick@example.com", "password": "pa55word" })
}

#[test]
fn web_login_with_pkce_then_thermostat() {
    let e = Ecobee::new();
    let mut h = harness(&e, creds());
    h.init().unwrap();
    assert!(h.core_only(), "the whole Auth0 flow runs on the frozen v0.1 contract: {:?}", h.imports());

    let c = h.find("climate", ID);
    assert_eq!(c, "climate.main_floor");
    assert_eq!(h.state(&c).state, "heat_cool");
    assert_eq!(h.attr(&c, "current_temperature"), json!(71.2));
    assert_eq!(h.attr(&c, "target_temp_low"), json!(68.0));
    assert_eq!(h.attr(&c, "target_temp_high"), json!(76.0));
    assert_eq!(h.attr(&c, "hvac_action"), json!("heating"));
    assert_eq!(h.state(&h.find("sensor", &format!("{ID}-rs:100-temp"))).state, "68.4");
    assert_eq!(h.state(&h.find("binary_sensor", &format!("{ID}-ei:0-occ"))).state, "on");
    assert_eq!(h.state(&h.find("sensor", &format!("{ID}-humidity"))).state, "41");

    // The plugin never fetched the off-domain callback; it read the code from Location.
    assert!(!h.host().http_log.iter().any(|x| x.url.starts_with("https://www.ecobee.com")));
    assert!(h.host().storage.contains_key("tokens"));
}

#[test]
fn mfa_challenge_then_code() {
    let e = Ecobee::new().with_mfa("424242");
    let mut h = harness(&e, creds());
    h.init().unwrap();
    assert!(h.entity_ids().is_empty(), "no thermostats until MFA completes");
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("submit_mfa_code")));

    let err = h.call("ecobee_cloud.submit_mfa_code", &[], json!({ "code": "000000" })).unwrap_err();
    assert!(err.contains("did not accept"), "{err}");
    // A wrong TOTP code keeps the challenge usable; the right one completes sign-in.
    h.call("ecobee_cloud.submit_mfa_code", &[], json!({ "code": "424242" })).unwrap();
    assert_eq!(h.state(&h.find("climate", ID)).state, "heat_cool");
}

#[test]
fn wrong_password() {
    let e = Ecobee::new();
    let mut h = harness(&e, json!({ "username": "nick@example.com", "password": "nope" }));
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: ") && e.contains("rejected the password"), "{e}");
}

#[test]
fn set_points_modes_fan_and_resume() {
    let e = Ecobee::new();
    let mut h = harness(&e, creds());
    h.init().unwrap();
    let c = h.find("climate", ID);

    h.call("climate.set_temperature", &[&c], json!({ "target_temp_low": 67, "target_temp_high": 74.5 })).unwrap();
    let hold = e.state().posts.last().unwrap()["functions"][0].clone();
    assert_eq!(hold["type"], "setHold");
    assert_eq!(hold["params"]["heatHoldTemp"], 670);
    assert_eq!(hold["params"]["coolHoldTemp"], 745);
    assert_eq!(h.attr(&c, "target_temp_high"), json!(74.5));

    let err =
        h.call("climate.set_temperature", &[&c], json!({ "target_temp_low": 72, "target_temp_high": 73 })).unwrap_err();
    assert!(err.contains("5°F apart") || err.contains("5 °F") || err.contains("apart"), "{err}");

    h.call("climate.set_hvac_mode", &[&c], json!({ "hvac_mode": "cool" })).unwrap();
    assert_eq!(h.state(&c).state, "cool");
    h.call("climate.set_temperature", &[&c], json!({ "temperature": 73 })).unwrap();
    assert_eq!(h.attr(&c, "temperature"), json!(73.0));
    let p = e.state().posts.last().unwrap()["functions"][0]["params"].clone();
    assert!(p["coolHoldTemp"].as_i64().unwrap() - p["heatHoldTemp"].as_i64().unwrap() >= 50);

    h.call("climate.set_fan_mode", &[&c], json!({ "fan_mode": "on" })).unwrap();
    assert_eq!(h.attr(&c, "fan_mode"), json!("on"));

    h.call("ecobee_cloud.resume_program", &[&c], json!({})).unwrap();
    assert_eq!(h.attr(&c, "fan_mode"), json!("auto"));

    h.call("climate.turn_off", &[&c], json!({})).unwrap();
    assert_eq!(h.state(&c).state, "off");
    assert_eq!(h.attr(&c, "hvac_action"), json!("off"));
}

#[test]
fn expired_token_refreshes_and_rotation_is_persisted() {
    let e = Ecobee::new();
    let mut h = harness(&e, creds());
    h.init().unwrap();
    e.expire_access_token();
    h.advance(Duration::from_secs(180)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(e.state().refreshes, 1);
    let stored = String::from_utf8(h.host().storage["tokens"].clone()).unwrap();
    assert!(stored.contains(&e.state().refresh_token), "rotated refresh token must be saved");

    // Restart reuses stored tokens; no new web login.
    h.restart().unwrap();
    assert_eq!(e.state().token_gen, 2);
}

#[test]
fn refresh_token_config_skips_login() {
    let e = Ecobee::new();
    e.set(|s| s.refresh_token = "rt-from-elsewhere".into());
    let mut h = harness(&e, json!({ "refresh_token": "rt-from-elsewhere" }));
    h.init().unwrap();
    assert_eq!(e.state().refreshes, 1);
    assert!(!h.host().http_log.iter().any(|x| x.url.contains("/u/login")));
}
