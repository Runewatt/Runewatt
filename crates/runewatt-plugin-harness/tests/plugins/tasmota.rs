use runewatt_harness::fakes::mqtt::Broker;
use runewatt_harness::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BROKER: &str = "192.168.1.5";
const HTTP_PLUG: &str = "192.168.1.77";

const PLUG: &str = "A4CF12B3C4D5";
const BULB: &str = "84F3EB1A2B3C";
const BLINDS: &str = "C8C9A3E5F601";

fn so() -> Value {
    json!({ "4": 0, "11": 0, "13": 0, "17": 0, "20": 0, "30": 0, "68": 0, "73": 0, "82": 0, "114": 0, "117": 0 })
}

/// Discovery messages as Tasmota 14 publishes them.
fn announce(b: &Broker) {
    // A Sonoff POW-style plug: one relay and an energy monitor.
    b.publish(
        &format!("tasmota/discovery/{PLUG}/config"),
        &json!({
            "ip": "192.168.1.60", "dn": "Kitchen Plug", "fn": ["Kitchen Plug", null, null, null, null, null, null, null],
            "hn": "tasmota-B3C4D5-1237", "mac": PLUG, "md": "Sonoff Pow R2", "ty": 0, "if": 0,
            "ofln": "Offline", "onln": "Online", "state": ["OFF", "ON", "TOGGLE", "HOLD"], "sw": "14.3.0",
            "t": "kitchen_plug", "ft": "%prefix%/%topic%/", "tp": ["cmnd", "stat", "tele"],
            "rl": [1, 0, 0, 0, 0, 0, 0, 0], "swc": [-1, -1, -1, -1, -1, -1, -1, -1], "swn": [null, null, null, null, null, null, null, null],
            "btn": [0, 0, 0, 0, 0, 0, 0, 0], "so": so(), "lk": 0, "lt_st": 0, "bat": 0, "dslp": 0, "sho": [], "sht": [], "ver": 1
        })
        .to_string(),
        true,
    );
    b.publish(
        &format!("tasmota/discovery/{PLUG}/sensors"),
        &json!({ "sn": { "Time": "2026-12-09T09:00:00",
            "ENERGY": { "TotalStartTime": "2026-01-01T00:00:00", "Total": 12.345, "Yesterday": 0.81, "Today": 0.123,
                        "Power": 52, "ApparentPower": 60, "ReactivePower": 30, "Factor": 0.87, "Voltage": 231, "Current": 0.226 } },
            "ver": 1 })
        .to_string(),
        true,
    );
    // An RGB bulb with cold and warm white, on a full topic of its own.
    b.publish(
        &format!("tasmota/discovery/{BULB}/config"),
        &json!({
            "ip": "192.168.1.61", "dn": "Living Room Bulb", "fn": ["Living Room Bulb", null, null, null, null, null, null, null],
            "hn": "tasmota-1A2B3C-2876", "mac": BULB, "md": "Generic", "ofln": "Offline", "onln": "Online",
            "state": ["OFF", "ON", "TOGGLE", "HOLD"], "sw": "14.3.0", "t": "bulb", "ft": "home/%topic%/%prefix%/",
            "tp": ["cmnd", "stat", "tele"], "rl": [2, 0, 0, 0, 0, 0, 0, 0], "so": so(), "lk": 1, "lt_st": 5, "sho": [], "ver": 1
        })
        .to_string(),
        true,
    );
    // Two shutters on four relays, with a temperature and humidity sensor.
    b.publish(
        &format!("tasmota/discovery/{BLINDS}/config"),
        &json!({
            "ip": "192.168.1.62", "dn": "Bedroom Blinds", "fn": [null, null, null, null, null, null, null, null],
            "hn": "blinds", "mac": BLINDS, "md": "Shelly 2.5", "ofln": "Offline", "onln": "Online",
            "sw": "14.3.0", "t": "blinds", "ft": "%prefix%/%topic%/", "tp": ["cmnd", "stat", "tele"],
            "rl": [3, 3, 3, 3, 0, 0, 0, 0], "so": so(), "lk": 0, "lt_st": 0, "sho": [0, 1, 0, 0], "ver": 1
        })
        .to_string(),
        true,
    );
    b.publish(
        &format!("tasmota/discovery/{BLINDS}/sensors"),
        &json!({ "sn": { "Time": "2026-12-09T09:00:00", "AM2301": { "Temperature": 21.4, "Humidity": 48.2, "DewPoint": 10.1 },
                         "Shutter1": { "Position": 30, "Direction": 0, "Target": 30 },
                         "Shutter2": { "Position": 0, "Direction": 0, "Target": 0 }, "TempUnit": "C" }, "ver": 1 })
        .to_string(),
        true,
    );
    // Not a Tasmota discovery message: ignored without errors.
    b.publish("tasmota/discovery/000000000000/config", "not json", true);
}

fn retained_states(b: &Broker) {
    b.publish("tele/kitchen_plug/LWT", "Online", true);
    b.publish("home/bulb/tele/LWT", "Online", true);
    b.publish("tele/blinds/LWT", "Online", true);
}

/// The devices answer `STATE` the way Tasmota does, on `RESULT`.
fn answer_state(b: &Broker) {
    b.respond(|topic, _| match topic {
        "cmnd/kitchen_plug/STATE" => vec![("stat/kitchen_plug/RESULT".into(), r#"{"POWER":"ON"}"#.into())],
        "home/bulb/cmnd/STATE" => vec![(
            "home/bulb/stat/RESULT".into(),
            r#"{"POWER":"ON","Dimmer":40,"Color":"FF8000","HSBColor":"30,100,40","White":0,"CT":250}"#.into(),
        )],
        _ => vec![],
    });
}

fn start(b: &Broker, config: Value) -> Harness {
    let mut h =
        Harness::new("tasmota").config(config).net(FakeNet::new().tcp(BROKER, 1883, b.session())).build().unwrap();
    h.init().unwrap();
    // The answers to the state requests arrive at the next look.
    h.advance(Duration::from_secs(1)).unwrap();
    h
}

fn running() -> (Broker, Harness) {
    let b = Broker::new();
    announce(&b);
    retained_states(&b);
    answer_state(&b);
    let h = start(&b, json!({ "broker": BROKER }));
    (b, h)
}

#[test]
fn discovery_builds_entities() {
    let (b, h) = running();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    let subs = b.subscriptions();
    for t in ["tasmota/discovery/+/config", "tasmota/discovery/+/sensors", "stat/kitchen_plug/+", "home/bulb/tele/+"] {
        assert!(subs.contains(&t.to_string()), "{t} in {subs:?}");
    }
    // It asked each device for its state and sensors.
    assert_eq!(b.last_to("cmnd/kitchen_plug/STATE").as_deref(), Some(""));
    assert_eq!(b.last_to("home/bulb/cmnd/STATUS").as_deref(), Some("10"));

    let plug = h.find("switch", &format!("{PLUG}_relay_1"));
    assert_eq!(h.state(&plug).state, "on");
    let power = h.find("sensor", &format!("{PLUG}_sensor_ENERGY-Power"));
    assert_eq!(h.state(&power).state, "52");
    assert_eq!(h.attr(&power, "unit_of_measurement"), json!("W"));
    let energy = h.find("sensor", &format!("{PLUG}_sensor_ENERGY-Total"));
    assert_eq!(h.state(&energy).state, "12.345");
    assert_eq!(h.attr(&energy, "unit_of_measurement"), json!("kWh"));
    assert_eq!(h.attr(&energy, "state_class"), json!("total_increasing"));
    assert_eq!(h.state(&h.find("sensor", &format!("{PLUG}_sensor_ENERGY-Voltage"))).state, "231");

    let bulb = h.find("light", &format!("{BULB}_light_1"));
    assert_eq!(h.state(&bulb).state, "on");
    assert_eq!(h.attr(&bulb, "supported_color_modes"), json!(["color_temp", "hs"]));
    assert_eq!(h.attr(&bulb, "color_mode"), json!("hs"));
    assert_eq!(h.attr(&bulb, "brightness"), json!(102));
    assert_eq!(h.attr(&bulb, "hs_color"), json!([30.0, 100.0]));

    let first = h.find("cover", &format!("{BLINDS}_shutter_1"));
    assert_eq!((h.state(&first).state.as_str(), h.attr(&first, "current_position")), ("open", json!(30)));
    // The second shutter is inverted (100 is closed on the device).
    let second = h.find("cover", &format!("{BLINDS}_shutter_2"));
    assert_eq!((h.state(&second).state.as_str(), h.attr(&second, "current_position")), ("open", json!(100)));
    let temp = h.find("sensor", &format!("{BLINDS}_sensor_AM2301-Temperature"));
    assert_eq!(h.state(&temp).state, "21.4");
    assert_eq!(h.attr(&temp, "unit_of_measurement"), json!("°C"));
    assert_eq!(h.state(&h.find("sensor", &format!("{BLINDS}_sensor_AM2301-Humidity"))).state, "48.2");
    // The shutter relays aren't switches of their own.
    assert!(!h.entity_ids().iter().any(|e| e.starts_with("switch.bedroom")));
}

#[test]
fn live_updates_and_availability() {
    let (b, mut h) = running();
    let plug = h.find("switch", &format!("{PLUG}_relay_1"));
    let power = h.find("sensor", &format!("{PLUG}_sensor_ENERGY-Power"));
    b.publish("stat/kitchen_plug/POWER", "OFF", false);
    b.publish("tele/kitchen_plug/SENSOR", r#"{"Time":"2026-12-09T09:05:00","ENERGY":{"Power":0,"Total":12.4}}"#, false);
    b.publish("tele/blinds/SENSOR", r#"{"Shutter1":{"Position":45,"Direction":1,"Target":100}}"#, false);
    b.publish(
        "home/bulb/tele/STATE",
        r#"{"POWER":"ON","Dimmer":100,"HSBColor":"0,0,100","White":100,"CT":370}"#,
        false,
    );
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "off");
    assert_eq!(h.state(&power).state, "0");
    let blinds = h.find("cover", &format!("{BLINDS}_shutter_1"));
    assert_eq!((h.state(&blinds).state.as_str(), h.attr(&blinds, "current_position")), ("opening", json!(45)));
    let bulb = h.find("light", &format!("{BULB}_light_1"));
    assert_eq!(h.attr(&bulb, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&bulb, "color_temp_kelvin"), json!(2703));

    // The plug drops off the network: its will says Offline.
    b.publish("tele/kitchen_plug/LWT", "Offline", true);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "unavailable");
    assert_eq!(h.state(&power).state, "unavailable");
    assert_eq!(h.state(&bulb).state, "on");
    b.publish("tele/kitchen_plug/LWT", "Online", true);
    h.advance(Duration::from_secs(1)).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&power).state, "0");
    assert_eq!(h.state(&plug).state, "on", "asked for its state again when it came back");
}

#[test]
fn commands_publish_tasmota_commands() {
    let (b, mut h) = running();
    let plug = h.find("switch", &format!("{PLUG}_relay_1"));
    h.call("switch.turn_off", &[&plug], json!({})).unwrap();
    assert_eq!(b.last_to("cmnd/kitchen_plug/POWER1").as_deref(), Some("OFF"));
    h.call("switch.turn_on", &[&plug], json!({})).unwrap();
    assert_eq!(b.last_to("cmnd/kitchen_plug/POWER1").as_deref(), Some("ON"));

    let bulb = h.find("light", &format!("{BULB}_light_1"));
    h.call("light.turn_on", &[&bulb], json!({ "brightness": 128, "color_temp_kelvin": 2700 })).unwrap();
    assert_eq!(b.last_to("home/bulb/cmnd/CT").as_deref(), Some("370"));
    assert_eq!(b.last_to("home/bulb/cmnd/Dimmer").as_deref(), Some("50"));
    assert_eq!(b.last_to("home/bulb/cmnd/POWER1").as_deref(), Some("ON"));
    h.call("light.turn_on", &[&bulb], json!({ "hs_color": [120, 80] })).unwrap();
    assert_eq!(b.last_to("home/bulb/cmnd/HSBColor").as_deref(), Some("120,80,40"));
    h.call("light.turn_off", &[&bulb], json!({})).unwrap();
    assert_eq!(b.last_to("home/bulb/cmnd/POWER1").as_deref(), Some("OFF"));

    let first = h.find("cover", &format!("{BLINDS}_shutter_1"));
    h.call("cover.set_cover_position", &[&first], json!({ "position": 60 })).unwrap();
    assert_eq!(b.last_to("cmnd/blinds/ShutterPosition1").as_deref(), Some("60"));
    let second = h.find("cover", &format!("{BLINDS}_shutter_2"));
    h.call("cover.set_cover_position", &[&second], json!({ "position": 25 })).unwrap();
    assert_eq!(b.last_to("cmnd/blinds/ShutterPosition2").as_deref(), Some("75"));
    h.call("cover.stop_cover", &[&first], json!({})).unwrap();
    assert_eq!(b.last_to("cmnd/blinds/ShutterStop1").as_deref(), Some(""));
    h.call("cover.open_cover", &[&second], json!({})).unwrap();
    assert!(b.published().iter().any(|(t, _)| t == "cmnd/blinds/ShutterOpen2"));
}

#[test]
fn empty_config_removes_and_new_device_appears() {
    let (b, mut h) = running();
    let plug = h.find("switch", &format!("{PLUG}_relay_1"));
    b.publish(&format!("tasmota/discovery/{PLUG}/config"), "", true);
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(!h.entity_ids().contains(&plug));
    assert!(!h.entity_ids().iter().any(|e| e.contains("kitchen_plug")));

    // A two-gang switch flashed while running.
    b.publish(
        "tasmota/discovery/DC4F22000001/config",
        &json!({ "dn": "Porch", "fn": ["Porch Light", "Porch Fan"], "mac": "DC4F22000001", "t": "porch",
                 "ft": "%prefix%/%topic%/", "tp": ["cmnd", "stat", "tele"], "rl": [1, 1], "lt_st": 0, "so": so() })
        .to_string(),
        true,
    );
    h.advance(Duration::from_secs(1)).unwrap();
    b.publish("stat/porch/RESULT", r#"{"POWER2":"ON"}"#, false);
    b.publish("stat/porch/POWER1", "OFF", false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("switch", "DC4F22000001_relay_1")).state, "off");
    assert_eq!(h.state(&h.find("switch", "DC4F22000001_relay_2")).state, "on");
}

#[test]
fn credentials_and_reconnect() {
    let b = Broker::with_credentials("tasmota", "s3cret");
    announce(&b);
    retained_states(&b);
    let mut bad = start(&b, json!({ "broker": BROKER, "username": "tasmota", "password": "nope" }));
    assert!(bad.host().logs.iter().any(|(_, m)| m.contains("bad username or password")));
    assert!(bad.entity_ids().is_empty());
    bad.shutdown();

    let mut h = start(&b, json!({ "broker": BROKER, "username": "tasmota", "password": "s3cret" }));
    assert!(b.0.lock().unwrap().client_ids.contains(&"runewatt-tasmota".to_string()));
    let plug = h.find("switch", &format!("{PLUG}_relay_1"));
    b.kick();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "unavailable");
    b.publish("stat/kitchen_plug/POWER", "ON", true);
    h.advance(Duration::from_secs(16)).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&plug).state, "on", "subscribed again and got the retained state");
}

/// A plug at an address, without MQTT: `/cm?cmnd=`.
fn http_plug(on: Arc<Mutex<bool>>, seen: Arc<Mutex<Vec<String>>>) -> impl FakeHttp {
    move |req: &Req| {
        if req.path != "/cm" {
            return Resp::not_found();
        }
        if req.q("user") != Some("admin") || req.q("password") != Some("pw") {
            return Resp::json(401, &json!({ "WARNING": "Need user=<username>&password=<password>" }));
        }
        let cmnd = req.q("cmnd").unwrap_or("").to_string();
        seen.lock().unwrap().push(cmnd.clone());
        let mut on = on.lock().unwrap();
        let power = |on: bool| if on { "ON" } else { "OFF" };
        match cmnd.as_str() {
            "Status 0" => Resp::json(
                200,
                &json!({
                    "Status": { "Module": 0, "DeviceName": "Garage Plug", "FriendlyName": ["Garage Plug"], "Topic": "garage", "Power": "1" },
                    "StatusFWR": { "Version": "14.3.0(release-tasmota)" },
                    "StatusNET": { "Hostname": "garage-1234", "IPAddress": HTTP_PLUG, "Mac": "AA:BB:CC:00:11:22" },
                    "StatusSNS": { "Time": "2026-12-09T09:00:00", "ENERGY": { "Power": if *on { 300 } else { 0 }, "Total": 1.5 } },
                    "StatusSTS": { "POWER": power(*on) }
                }),
            ),
            c if c.eq_ignore_ascii_case("POWER1 ON") || c.eq_ignore_ascii_case("POWER1 OFF") => {
                *on = c.ends_with("ON");
                Resp::json(200, &json!({ "POWER1": power(*on) }))
            }
            _ => Resp::json(200, &json!({ "Command": "Unknown" })),
        }
    }
}

#[test]
fn http_fallback_reads_and_commands() {
    let on = Arc::new(Mutex::new(true));
    let seen = Arc::new(Mutex::new(vec![]));
    let net = FakeNet::new().http(HTTP_PLUG, http_plug(on.clone(), seen.clone()));
    let config = json!({ "broker": "", "hosts": [HTTP_PLUG], "web_password": "pw", "poll_seconds": 5 });
    let mut h = Harness::new("tasmota").config(config).net(net).build().unwrap();
    h.init().unwrap();
    let plug = h.find("switch", "AABBCC001122_relay_1");
    assert_eq!(h.state(&plug).state, "on");
    let power = h.find("sensor", "AABBCC001122_sensor_ENERGY-Power");
    assert_eq!(h.state(&power).state, "300");

    h.call("switch.turn_off", &[&plug], json!({})).unwrap();
    assert!(seen.lock().unwrap().iter().any(|c| c == "POWER1 OFF"), "{:?}", seen.lock().unwrap());
    assert_eq!(h.state(&plug).state, "off");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&power).state, "0");

    // A wrong web password says so in the log.
    let net = FakeNet::new().http(HTTP_PLUG, http_plug(on, seen));
    let config = json!({ "broker": "", "hosts": [HTTP_PLUG], "web_password": "nope" });
    let mut bad = Harness::new("tasmota").config(config).net(net).build().unwrap();
    bad.init().unwrap();
    assert!(bad.host().logs.iter().any(|(_, m)| m.contains("web password")), "{:?}", bad.host().logs);
    assert!(bad.entity_ids().is_empty());
}
