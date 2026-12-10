use runewatt_harness::fakes::rest::Pool;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.60";

fn devices() -> String {
    json!([{
        "name": "Pool", "url": format!("http://{IP}"), "manufacturer": "Acme",
        "entities": [
            { "type": "sensor", "name": "Water temperature", "get": "/status", "value": "temp",
              "unit": "°C", "device_class": "temperature", "precision": 1 },
            { "type": "sensor", "name": "Flow", "get": "/status", "value": "flow.lpm", "unit": "L/min" },
            { "type": "sensor", "name": "Filter pressure", "get": "/status", "value": "filters[0].dp", "unit": "bar" },
            { "type": "sensor", "name": "Mode", "get": "/status", "value": "mode",
              "map": { "0": "idle", "1": "heating", "2": "cooling" } },
            { "type": "sensor", "name": "Firmware", "get": "/info.txt", "regex": "fw=([0-9.]+)" },
            { "type": "binary_sensor", "name": "Running", "get": "/status", "value": "pump" },
            { "type": "switch", "name": "Pump", "get": "/status", "value": "pump",
              "turn_on": { "path": "/pump", "body": { "state": "on" } },
              "turn_off": { "path": "/pump", "body": { "state": "off" } } },
            { "type": "number", "name": "Speed", "get": "/status", "value": "flow.rpm", "unit": "rpm",
              "min": 600, "max": 3450, "step": 50,
              "set": { "method": "PUT", "path": "/speed", "body": { "rpm": "{value}" } } },
            { "type": "button", "name": "Backwash", "press": { "path": "/backwash" } }
        ] }, {
        "name": "Pool light", "url": format!("http://{IP}"),
        "entities": [{ "type": "switch", "name": "Light",
            "turn_on": { "path": "/light?on=1" }, "turn_off": { "path": "/light?on=0" } }]
    }])
    .to_string()
}

fn started(p: &Pool, devices: String) -> Result<Harness, String> {
    let mut h = Harness::new("rest")
        .config(json!({ "hosts": [IP], "devices": devices }))
        .net(FakeNet::new().http(IP, p.clone()))
        .build()
        .unwrap();
    h.init()?;
    Ok(h)
}

fn state(h: &Harness, domain: &str, uid: &str) -> String {
    h.state(&h.find(domain, uid)).state.clone()
}

#[test]
fn reads_json_and_text() {
    let p = Pool::new();
    let h = started(&p, devices()).unwrap();
    assert_eq!(state(&h, "sensor", "pool_water_temperature"), "26.5");
    assert_eq!(state(&h, "sensor", "pool_flow"), "42");
    assert_eq!(state(&h, "sensor", "pool_filter_pressure"), "0.31");
    assert_eq!(state(&h, "sensor", "pool_mode"), "heating");
    assert_eq!(state(&h, "sensor", "pool_firmware"), "2.1.7");
    assert_eq!(state(&h, "binary_sensor", "pool_running"), "on");
    assert_eq!(state(&h, "switch", "pool_pump"), "on");
    assert_eq!(state(&h, "number", "pool_speed"), "1800");
    assert_eq!(state(&h, "switch", "pool_light_light"), "off");
    let mode = h.find("sensor", "pool_mode");
    assert_eq!(h.attr(&mode, "options"), json!(["idle", "heating", "cooling"]));
    let speed = h.find("number", "pool_speed");
    assert_eq!(h.attr(&speed, "max"), json!(3450.0));
    // Each path is asked once a poll, however many entities read it.
    let gets = p.state().seen.iter().filter(|l| l.starts_with("GET /status")).count();
    assert_eq!(gets, 1);
}

#[test]
fn switches_numbers_and_buttons_send_their_requests() {
    let p = Pool::new();
    let mut h = started(&p, devices()).unwrap();
    let pump = h.find("switch", "pool_pump");
    h.call("switch.turn_off", &[&pump], json!({})).unwrap();
    assert!(!p.state().pump);
    assert!(p.state().seen.contains(&r#"POST /pump {"state":"off"}"#.to_string()));
    assert_eq!(h.state(&pump).state, "off");
    assert_eq!(state(&h, "binary_sensor", "pool_running"), "off");
    h.call("switch.toggle", &[&pump], json!({})).unwrap();
    assert!(p.state().pump);

    let speed = h.find("number", "pool_speed");
    h.call("number.set_value", &[&speed], json!({ "value": 1200 })).unwrap();
    assert_eq!(p.state().rpm, 1200);
    assert_eq!(h.state(&speed).state, "1200");
    let err = h.call("number.set_value", &[&speed], json!({ "value": 99 })).unwrap_err();
    assert!(err.contains("HTTP 400"), "{err}");

    h.call("button.press", &[&h.find("button", "pool_backwash")], json!({})).unwrap();
    assert_eq!(p.state().backwashes, 1);

    // Nothing reads the light back, so it shows what was asked.
    let light = h.find("switch", "pool_light_light");
    h.call("switch.turn_on", &[&light], json!({})).unwrap();
    assert!(p.state().light);
    assert_eq!(h.state(&light).state, "on");
}

#[test]
fn request_service_stays_on_the_listed_addresses() {
    let p = Pool::new();
    let mut h = started(&p, devices()).unwrap();
    let out = h.call("rest.request", &[], json!({ "url": format!("http://{IP}/status") })).unwrap().unwrap();
    assert_eq!(out["status"], 200);
    assert_eq!(out["json"]["flow"]["rpm"], 1800);
    let out = h.call("rest.request", &[], json!({ "url": format!("http://{IP}/info.txt") })).unwrap().unwrap();
    assert!(out["text"].as_str().unwrap().contains("uptime=86400"));
    let out = h
        .call(
            "rest.request",
            &[],
            json!({ "url": format!("http://{IP}/pump"), "method": "post", "body": { "state": "off" } }),
        )
        .unwrap()
        .unwrap();
    assert_eq!(out["ok"], true);
    assert!(!p.state().pump);
    let err = h.call("rest.request", &[], json!({ "url": "http://192.168.1.99/" })).unwrap_err();
    assert!(err.contains("isn't one of"), "{err}");
}

#[test]
fn unavailable_after_three_misses_then_back() {
    let p = Pool::new();
    let mut h = started(&p, devices()).unwrap();
    p.state().offline = true;
    h.advance(Duration::from_secs(30)).unwrap();
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "sensor", "pool_water_temperature"), "26.5");
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "sensor", "pool_water_temperature"), "unavailable");
    assert_eq!(state(&h, "sensor", "pool_firmware"), "unavailable");
    p.state().offline = false;
    p.state().temp = 27.0;
    h.advance(Duration::from_secs(30)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(state(&h, "sensor", "pool_water_temperature"), "27.0");
}

#[test]
fn headers_and_settings_errors() {
    let p = Pool::new();
    p.state().token = Some("s3cret".into());
    let with_token = devices().replacen(
        r#""manufacturer":"Acme""#,
        r#""manufacturer":"Acme","headers":{"Authorization":"Bearer s3cret"}"#,
        1,
    );
    assert_ne!(with_token, devices());
    let h = started(&p, with_token).unwrap();
    assert_eq!(state(&h, "sensor", "pool_water_temperature"), "26.5");

    let other = devices().replace(&format!("http://{IP}"), "http://192.168.1.61");
    let err = started(&Pool::new(), other).err().unwrap();
    assert!(err.contains("isn't under Addresses"), "{err}");
    let err = started(&Pool::new(), "[{\"name\": \"X\"}]".into()).err().unwrap();
    assert!(err.contains("url"), "{err}");
}
