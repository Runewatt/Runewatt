use runewatt_harness::fakes::smartthings::{CLIENT_ID, CLIENT_SECRET, CODE, Cloud};
use runewatt_harness::*;
use std::time::Duration;

fn harness(c: &Cloud) -> Harness {
    let mut h = Harness::new("samsung-smartthings")
        .config(json!({ "client_id": CLIENT_ID, "client_secret": CLIENT_SECRET }))
        .net(FakeNet::new().http("api.smartthings.com", c.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn authorized(c: &Cloud) -> Harness {
    let mut h = harness(c);
    let r = h.call("smartthings.authorize", &[], json!({})).unwrap().unwrap();
    let url = r["url"].as_str().unwrap();
    assert!(url.starts_with("https://api.smartthings.com/v1/oauth/authorize?client_id=st-client&response_type=code"));
    assert!(url.contains("scope=r%3Adevices%3A%2A"));
    h.call("smartthings.finish", &[], json!({ "code": CODE })).unwrap();
    h
}

#[test]
fn oauth_then_devices_by_capability() {
    let c = Cloud::new();
    let h = authorized(&c);
    assert!(h.core_only());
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
    assert!(h.entity_ids().is_empty());
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("smartthings.authorize")));
    let e = h.call("smartthings.finish", &[], json!({ "code": "nope" })).unwrap_err();
    assert!(e.contains("invalid_grant"), "{e}");
}
