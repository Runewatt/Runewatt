//! The Redfish plugin against a simulated Supermicro BMC (fakes::redfish), shaped after a
//! real one's open service root (Redfish 1.21, sessions, `$expand`, `xBasic` 401s).
use runewatt_harness::fakes::redfish::{Bmc, KEY};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.0.127";

/// Settings as 0.1 saved them (one login for every address): the plugin turns them into one
/// entry per address, so these tests cover that too.
fn config() -> Value {
    json!({"hosts": [IP], "username": "ADMIN", "password": "secret"})
}
/// Settings as entered now: each BMC with its own login.
fn bmc_config(user: &str, password: &str) -> Value {
    json!({"bmcs": [{"address": IP, "username": user, "password": password}]})
}
fn net(b: &Bmc) -> FakeNet {
    let mut n = FakeNet::new().http(IP, b.clone());
    n.required_trust.insert(IP.into(), |t| matches!(t, Trust::TrustOnFirstUse));
    n
}
fn start_with(cfg: Value, n: FakeNet) -> Harness {
    let mut h = Harness::new("redfish").config(cfg).net(n).build().unwrap();
    h.init().unwrap();
    h.advance(Duration::from_secs(2)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    h
}
fn start(b: &Bmc, cfg: Value) -> Harness {
    start_with(cfg, net(b))
}
fn id(h: &Harness, domain: &str, what: &str) -> String {
    h.find(domain, &format!("{KEY}_{what}"))
}
fn has(h: &Harness, domain: &str, what: &str) -> bool {
    let uid = format!("{KEY}_{what}");
    h.host().entities.values().any(|e| e.domain == domain && e.unique_id == uid)
}
fn val(h: &Harness, domain: &str, what: &str) -> String {
    h.state(&id(h, domain, what)).state.clone()
}
fn status(h: &Harness) -> String {
    h.state(&h.find("sensor", "connection")).state.clone()
}
fn press(h: &mut Harness, what: &str) -> Result<Option<Value>, String> {
    let b = id(h, "button", what);
    h.call("button.press", &[&b], json!({}))
}

#[test]
fn reads_power_health_sensors_and_the_event_log_through_one_session() {
    let b = Bmc::supermicro();
    let mut h = start(&b, config());
    assert_eq!(status(&h), "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "hosts")[IP]["login"], "session");
    assert_eq!(val(&h, "binary_sensor", "power"), "on");
    assert_eq!(val(&h, "sensor", "health"), "ok");
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "52");
    assert_eq!(val(&h, "sensor", "inlet_temperature"), "24");
    assert_eq!(val(&h, "sensor", "hottest_temperature"), "52");
    assert_eq!(h.attr(&id(&h, "sensor", "hottest_temperature"), "sensor"), "CPU1 Temp");
    assert_eq!(val(&h, "sensor", "fan_speed"), "4300");
    assert_eq!(h.state(&id(&h, "sensor", "fan_speed")).unit.as_deref(), Some("RPM"));
    assert_eq!(val(&h, "sensor", "power_draw"), "142");
    assert_eq!(val(&h, "sensor", "bmc_firmware"), "01.04.08");
    assert_eq!(val(&h, "sensor", "last_event"), "CPU1 Temp upper non-critical going high");
    assert_eq!(h.attr(&id(&h, "sensor", "last_event"), "severity"), "Warning");
    // Single sensors exist (off by default); absent ones are never made.
    assert_eq!(val(&h, "sensor", "temp_dimma1_temp"), "35");
    assert_eq!(val(&h, "sensor", "fan_fan2"), "4400");
    assert!(!has(&h, "sensor", "temp_cpu2_temp"));
    assert!(!has(&h, "sensor", "fan_fan3"));

    // One login; later refreshes reuse the session and ask little of the BMC.
    assert_eq!(b.state().logins, 1);
    let before = b.state().requests.len();
    h.advance(Duration::from_secs(60)).unwrap();
    let polled = b.state().requests.len() - before;
    assert!((1..=6).contains(&polled), "{polled} requests in one refresh");
    assert_eq!(b.state().logins, 1);

    b.state().temps[0].2 = 61.0;
    b.state().watts = 180.0;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "61");
    assert_eq!(val(&h, "sensor", "power_draw"), "180");

    // The session is closed on the way out.
    h.shutdown();
    assert!(b.state().sessions.is_empty());
    assert!(b.state().requests.iter().any(|r| r.starts_with("DELETE /redfish/v1/SessionService/Sessions/")));
}

#[test]
fn one_device_per_server_with_its_address_and_macs() {
    let b = Bmc::supermicro();
    let h = start(&b, config());
    let e = h.state(&id(&h, "binary_sensor", "power"));
    assert_eq!(e.device.as_deref(), Some("Supermicro SYS-510T-MR"));
    assert!(e.device_identifiers.contains(&format!("redfish:{KEY}")));
    for mac in ["3c:ec:ef:12:34:56", "3c:ec:ef:12:34:57"] {
        assert!(e.device_connections.contains(&("mac".into(), mac.into())), "{:?}", e.device_connections);
    }
}

#[test]
fn each_bmc_logs_in_with_its_own_user() {
    let b = Bmc::supermicro();
    {
        let mut s = b.state();
        s.user = "operator".into();
        s.password = "own".into();
    }
    let h = start(&b, bmc_config("operator", "own"));
    assert_eq!(status(&h), "connected");
    assert_eq!(b.state().logins, 1);
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "52");
}

#[test]
fn a_redirected_expand_is_followed_on_the_same_bmc() {
    let b = Bmc::supermicro();
    b.state().expand_redirect = true;
    let h = start(&b, bmc_config("ADMIN", "secret"));
    assert_eq!(status(&h), "connected");
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "52");
    let requests = b.state().requests.clone();
    assert!(requests.iter().any(|r| r == "GET /redfish/v1/Systems/"), "{requests:?}");
}

#[test]
fn basic_auth_and_no_expand_still_work() {
    let b = Bmc::supermicro();
    {
        let mut s = b.state();
        s.sessions_supported = false;
        s.expand = false;
    }
    let h = start(&b, config());
    assert_eq!(status(&h), "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "hosts")[IP]["login"], "basic");
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "52");
    assert_eq!(b.state().logins, 0);
    assert!(!b.state().requests.iter().any(|r| r.contains("$expand")));
}

#[test]
fn thermal_subsystem_and_environment_metrics_without_the_older_resources() {
    let b = Bmc::supermicro();
    b.state().legacy_thermal = false;
    let h = start(&b, config());
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "52");
    assert_eq!(val(&h, "sensor", "inlet_temperature"), "24");
    assert_eq!(val(&h, "sensor", "fan_speed"), "4300");
    assert_eq!(val(&h, "sensor", "power_draw"), "142");
    assert!(!has(&h, "sensor", "fan_fan3"));
    assert!(!b.state().requests.iter().any(|r| r.ends_with("/Thermal") || r.ends_with("/Power")));
}

#[test]
fn a_session_the_bmc_dropped_is_replaced_once() {
    let b = Bmc::supermicro();
    let mut h = start(&b, config());
    b.state().sessions.clear();
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(b.state().logins, 2);
    assert_eq!(b.state().failed_logins, 0);
}

#[test]
fn a_restart_reuses_the_saved_session() {
    let b = Bmc::supermicro();
    let mut h = start(&b, config());
    h.restart().unwrap();
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(b.state().logins, 1);
}

#[test]
fn buttons_are_the_allowed_reset_types_and_forced_ones_wait_for_the_setting() {
    let b = Bmc::supermicro();
    let h = start(&b, config());
    assert_eq!(val(&h, "button", "power_on"), "unavailable", "already on");
    assert_eq!(val(&h, "button", "shutdown"), "unknown");
    assert_eq!(val(&h, "button", "restart"), "unknown");
    assert_eq!(h.attr(&id(&h, "button", "shutdown"), "reset_type"), "GracefulShutdown");
    assert_eq!(h.attr(&id(&h, "button", "shutdown"), "destructive"), false);
    for forced in ["force_off", "force_restart", "power_cycle"] {
        assert!(!has(&h, "button", forced), "{forced}");
    }

    let b = Bmc::supermicro();
    let mut cfg = config();
    cfg["allow_forced_power"] = json!(true);
    let h = start(&b, cfg);
    assert_eq!(h.attr(&id(&h, "button", "force_off"), "reset_type"), "ForceOff");
    assert_eq!(h.attr(&id(&h, "button", "force_off"), "destructive"), true);
    assert_eq!(h.attr(&id(&h, "button", "force_restart"), "reset_type"), "ForceRestart");
    // Supermicro offers no PowerCycle.
    assert!(!has(&h, "button", "power_cycle"));

    // Reset types listed inline in the action, without graceful restart.
    let b = Bmc::supermicro();
    {
        let mut s = b.state();
        s.inline_allowable = true;
        s.allowed = vec!["On".into(), "GracefulShutdown".into()];
    }
    let h = start(&b, config());
    assert!(has(&h, "button", "power_on"));
    assert!(has(&h, "button", "shutdown"));
    assert!(!has(&h, "button", "restart"));
    assert!(!b.state().requests.iter().any(|r| r.contains("ResetActionInfo")));
}

#[test]
fn a_press_sends_one_reset_and_refuses_what_does_not_apply() {
    let b = Bmc::supermicro();
    let mut h = start(&b, config());
    press(&mut h, "shutdown").unwrap();
    assert_eq!(b.state().resets, ["GracefulShutdown"]);
    h.advance(Duration::from_secs(11)).unwrap();
    assert_eq!(val(&h, "binary_sensor", "power"), "off");
    assert_eq!(val(&h, "button", "shutdown"), "unavailable");
    assert_eq!(val(&h, "button", "power_on"), "unknown");

    let err = press(&mut h, "shutdown").unwrap_err();
    assert!(err.contains("off"), "{err}");
    assert_eq!(b.state().resets.len(), 1);

    press(&mut h, "power_on").unwrap();
    assert_eq!(b.state().resets, ["GracefulShutdown", "On"]);
    h.advance(Duration::from_secs(11)).unwrap();
    assert_eq!(val(&h, "binary_sensor", "power"), "on");

    // A failed press is never repeated by the plugin.
    b.state().broken = true;
    let before = b.state().requests.len();
    assert!(press(&mut h, "restart").is_err());
    let posts = b.state().requests[before..].iter().filter(|r| r.starts_with("POST")).count();
    assert_eq!(posts, 1);
    assert_eq!(b.state().resets.len(), 2);
}

#[test]
fn forced_presses_need_the_setting() {
    let b = Bmc::supermicro();
    let mut cfg = config();
    cfg["allow_forced_power"] = json!(true);
    let mut h = start(&b, cfg);
    press(&mut h, "force_off").unwrap();
    assert_eq!(b.state().resets, ["ForceOff"]);
}

#[test]
fn a_refused_password_stops_logins_until_the_connection_is_tested() {
    let b = Bmc::supermicro();
    let mut cfg = config();
    cfg["password"] = json!("wrong");
    let mut h = start(&b, cfg);
    assert_eq!(status(&h), "needs_setup");
    assert!(h.attr(&h.find("sensor", "connection"), "error").as_str().unwrap().contains("refused"));
    // No retries that could lock the BMC account.
    h.advance(Duration::from_secs(600)).unwrap();
    assert_eq!(b.state().failed_logins, 1);

    let r = h.call("redfish.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(r["hosts"][0]["ok"], false);
    assert_eq!(b.state().failed_logins, 2);

    // The BMC's password now matches; testing again clears the block.
    b.state().password = "wrong".into();
    let r = h.call("redfish.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(r["hosts"][0]["ok"], true);
    assert_eq!(r["hosts"][0]["servers"], 1);
    assert_eq!(r["hosts"][0]["vendor"], "Supermicro");
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "52");
}

#[test]
fn a_fixed_password_in_the_settings_connects() {
    let b = Bmc::supermicro();
    let mut cfg = config();
    cfg["password"] = json!("wrong");
    let mut h = start(&b, cfg);
    assert_eq!(status(&h), "needs_setup");
    h.reconfigure(config()).unwrap();
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(status(&h), "connected");
}

#[test]
fn a_failing_bmc_goes_unavailable_and_comes_back() {
    let b = Bmc::supermicro();
    let mut h = start(&b, config());
    b.state().broken = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(status(&h), "unavailable");
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "unavailable");
    assert_eq!(val(&h, "binary_sensor", "power"), "unavailable");
    b.state().broken = false;
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(val(&h, "sensor", "cpu_temperature"), "52");
}

#[test]
fn a_pinned_certificate_is_checked() {
    let b = Bmc::supermicro();
    let pin = "ab".repeat(32);
    let mut cfg = config();
    cfg["cert_sha256"] = json!(pin);
    let h = start_with(cfg.clone(), FakeNet::new().http(IP, b.clone()).cert(IP, &pin));
    assert_eq!(status(&h), "connected");

    let b = Bmc::supermicro();
    let h = start_with(cfg, FakeNet::new().http(IP, b.clone()).cert(IP, &"cd".repeat(32)));
    assert_eq!(status(&h), "unavailable");
    let err = h.attr(&h.find("sensor", "connection"), "error");
    assert!(err.as_str().unwrap().contains("certificate"), "{err}");
    assert_eq!(b.state().logins, 0);
}

#[test]
fn without_an_address_or_login_it_is_not_set_up_yet() {
    let b = Bmc::supermicro();
    let mut h = Harness::new("redfish")
        .config(json!({"hosts": [], "username": "", "password": ""}))
        .net(net(&b))
        .build()
        .unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("not set up yet"), "{err}");
    assert!(b.state().requests.is_empty());
    let mut h = Harness::new("redfish").config(json!({})).net(net(&b)).build().unwrap();
    assert!(h.init().unwrap_err().contains("not set up yet"));
    let mut h = Harness::new("redfish")
        .config(json!({"bmcs": [{"address": IP, "username": "ADMIN", "password": ""}]}))
        .net(net(&b))
        .build()
        .unwrap();
    assert!(h.init().unwrap_err().contains(IP));
    assert!(b.state().requests.is_empty());
}
