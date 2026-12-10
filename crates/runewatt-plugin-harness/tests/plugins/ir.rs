use runewatt_harness::fakes::ir::{BROADLINK_PORT, Broadlink, ITACH_PORT, Itach};
use runewatt_harness::*;
use std::time::Duration;

const ITACH: &str = "192.168.1.90";
const RM: &str = "192.168.1.91";
const RM_MAC: [u8; 6] = [0xaa, 0xbb, 0xcc, 0x01, 0x02, 0x03];
const CODES: &str = "[Living room TV] 192.168.1.90 1:3\npower = NEC:0x04:0x08\nvolume_up = sony12 1 18\n\n[Soundbar] aa:bb:cc:01:02:03\nmute = 38000: +9000 -4500 +560 -560 +560 -40000\n";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("ir").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn an_itach_sends_codes_by_name_button_and_code() {
    let itach = Itach::new();
    let net = FakeNet::new().tcp(ITACH, ITACH_PORT, itach.factory());
    let mut h = started(net, json!({ "itach_hosts": [ITACH], "discover": false, "codes": CODES }));

    let remote = h.find("remote", "itach-192_168_1_90");
    assert_eq!(h.state(&remote).state, "on");
    assert_eq!(h.attr(&remote, "connectors"), json!(["1:1", "1:2", "1:3"]));
    assert_eq!(h.attr(&remote, "devices")["Living room TV"], json!(["power", "volume_up"]));

    let power = h.find("button", "ir-living_room_tv-power");
    h.call("button.press", &[&power], json!({})).unwrap();
    let line = itach.state().sent.pop().unwrap();
    assert!(line.starts_with("sendir,1:3,"), "{line}");
    assert!(line.contains(",38000,1,69,342,171,"), "{line}");

    h.call("remote.send_command", &[&remote], json!({ "device": "living room tv", "command": "Volume Up" })).unwrap();
    let line = itach.state().sent.pop().unwrap();
    assert!(line.contains(",40000,1,79,96,24,"), "{line}");

    // A code written out goes to the first connector.
    h.call("ir.send_code", &[], json!({ "code": "0000 006D 0001 0000 0157 00AC" })).unwrap();
    let line = itach.state().sent.pop().unwrap();
    assert!(line.starts_with("sendir,1:1,") && line.ends_with(",38029,1,1,343,172"), "{line}");

    let err = h.call("remote.send_command", &[&remote], json!({ "command": "nonsense" })).unwrap_err();
    assert!(err.contains("isn't a known command"), "{err}");

    itach.set_busy(true);
    let err = h.call("button.press", &[&power], json!({})).unwrap_err();
    assert!(err.contains("busy"), "{err}");

    h.call("remote.turn_off", &[&remote], json!({})).unwrap();
    assert_eq!(h.state(&remote).state, "off");
    let err = h.call("button.press", &[&power], json!({})).unwrap_err();
    assert!(err.contains("turned off"), "{err}");
}

#[test]
fn a_broadlink_is_found_and_sends() {
    let rm = Broadlink::rm4(RM_MAC, "Den RM4");
    let net = FakeNet::new().udp(RM, BROADLINK_PORT, rm.device());
    let udp = net.udp_handle();
    let mut h = started(net, json!({ "codes": CODES }));
    assert_eq!(udp.sent()[0].0.to_string(), "255.255.255.255");
    assert!(rm.state().authed);

    let remote = h.find("remote", "broadlink-aabbcc010203");
    assert_eq!(h.attr(&remote, "kind"), json!("broadlink"));
    assert_eq!(h.attr(&remote, "model"), json!("RM4 (0x6539)"));
    // Only the device set up for its MAC; the TV is the iTach's.
    assert_eq!(h.attr(&remote, "devices")["Soundbar"], json!(["mute"]));

    let mute = h.find("button", "ir-soundbar-mute");
    h.call("button.press", &[&mute], json!({})).unwrap();
    let packet = rm.state().sent.pop().unwrap();
    assert_eq!(&packet[..2], &[0x26, 0]);
    // 9000 µs is 296 ticks: written long.
    assert_eq!(&packet[4..7], &[0x00, 0x01, 0x28]);

    let code = "JgAIAAABKJMSExI3";
    h.call(
        "remote.send_command",
        &[&remote],
        json!({ "command": format!("b64:{code}"), "num_repeats": 2, "delay_secs": 0 }),
    )
    .unwrap();
    let sent = rm.state().sent;
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[1], sent[2]);
    assert_eq!(sent[2][4..], [0x00, 0x01, 0x28, 0x93, 0x12, 0x13, 0x12, 0x37]);
}

#[test]
fn an_rm_mini_frames_commands_without_a_length() {
    let rm = Broadlink::rm_mini(RM_MAC, "Mini");
    let net = FakeNet::new().udp(RM, BROADLINK_PORT, rm.device());
    let mut h = started(net, json!({ "broadlink_hosts": [RM], "discover": false }));
    h.call("ir.send_code", &[], json!({ "code": "NEC:1:2" })).unwrap();
    assert_eq!(rm.state().sent.len(), 1);
}

#[test]
fn a_broadlink_learns_and_forgets_codes() {
    let rm = Broadlink::rm4(RM_MAC, "Den RM4");
    let net = FakeNet::new().udp(RM, BROADLINK_PORT, rm.device());
    let mut h = started(net, json!({}));
    let remote = h.find("remote", "broadlink-aabbcc010203");

    h.call("remote.learn_command", &[&remote], json!({ "device": "Fan", "command": ["on", "off"] })).unwrap();
    assert!(rm.state().learning);
    assert_eq!(h.attr(&remote, "learning"), json!("Fan on"));

    h.advance(Duration::from_secs(2)).unwrap();
    rm.press_remote(&[0x26, 0, 4, 0, 0x10, 0x20, 0x10, 0x30]);
    h.advance(Duration::from_secs(1)).unwrap();
    h.find("button", "ir-fan-on");
    assert_eq!(h.attr(&remote, "learning"), json!("Fan off"));
    let fired = &h.host().fired;
    let learned = fired.iter().find(|(t, _)| t == "ir_command_learned").unwrap();
    assert_eq!(learned.1["code"], json!("JgAEABAgEDA="));

    rm.press_remote(&[0x26, 0, 2, 0, 0x11, 0x22]);
    h.advance(Duration::from_secs(1)).unwrap();
    h.find("button", "ir-fan-off");
    assert_eq!(h.attr(&remote, "learning"), Value::Null);

    // Learned codes are kept across restarts.
    h.restart().unwrap();
    let on = h.find("button", "ir-fan-on");
    h.call("button.press", &[&on], json!({})).unwrap();
    assert_eq!(rm.state().sent.pop().unwrap(), vec![0x26, 0, 4, 0, 0x10, 0x20, 0x10, 0x30]);

    let list = h.call("ir.list_commands", &[], json!({})).unwrap().unwrap();
    assert_eq!(list["devices"]["Fan"]["commands"]["off"], json!("JgACABEi"));

    h.call("remote.delete_command", &[&remote], json!({ "device": "fan", "command": "on" })).unwrap();
    assert!(h.entity_ids().iter().all(|e| *e != on));
    let err = h.call("remote.delete_command", &[&remote], json!({ "device": "fan", "command": "on" })).unwrap_err();
    assert!(err.contains("no learned command"), "{err}");
}

#[test]
fn learning_gives_up_after_thirty_seconds() {
    let rm = Broadlink::rm4(RM_MAC, "Den RM4");
    let net = FakeNet::new().udp(RM, BROADLINK_PORT, rm.device());
    let mut h = started(net, json!({}));
    let remote = h.find("remote", "broadlink-aabbcc010203");
    h.call("remote.learn_command", &[&remote], json!({ "device": "Fan", "command": "on" })).unwrap();
    h.advance(Duration::from_secs(32)).unwrap();
    assert_eq!(h.attr(&remote, "learning"), Value::Null);
    let learned = h.host().fired.iter().find(|(t, _)| t == "ir_command_learned").cloned().unwrap();
    assert_eq!(learned.1["error"], json!("timed out"));
}

#[test]
fn convert_gives_every_spelling() {
    let itach = Itach::new();
    let net = FakeNet::new().tcp(ITACH, ITACH_PORT, itach.factory());
    let mut h = started(net, json!({ "itach_hosts": [ITACH], "discover": false }));
    let r = h.call("ir.convert", &[], json!({ "code": "NEC:0x04:0x08" })).unwrap().unwrap();
    assert_eq!(r["format"], json!("Protocol code"));
    assert_eq!(r["frequency"], json!(38000));
    assert!(r["pronto"].as_str().unwrap().starts_with("0000 006D 0022 0002 "), "{r}");
    assert!(r["broadlink"].as_str().unwrap().starts_with("Jg"), "{r}");
    assert!(r["sendir"].as_str().unwrap().starts_with("sendir,1:1,1,38000,1,"), "{r}");
    assert!(h.call("ir.convert", &[], json!({ "code": "hello" })).is_err());
    assert!(itach.state().sent.is_empty());
}

#[test]
fn the_catalog_finds_tries_and_adds_remotes() {
    let itach = Itach::new();
    let net = FakeNet::new().tcp(ITACH, ITACH_PORT, itach.factory());
    let mut h = started(net, json!({ "itach_hosts": [ITACH], "discover": false }));
    let id = "TVs/Samsung/Samsung_AA-00721A";

    let found = h.call("ir.search_catalog", &[], json!({ "query": "samsung tvs" })).unwrap().unwrap();
    let items = found["items"].as_array().unwrap();
    assert!(found["total"].as_u64().unwrap() > 30, "{found}");
    let item = items.iter().find(|i| i["id"] == id).unwrap();
    assert_eq!(item["title"], json!("Samsung AA-00721A"));
    assert_eq!(item["subtitle"], json!("TV · Samsung"));
    assert!(item["detail"].as_str().unwrap().contains("commands: Power, Input"), "{item}");

    // Trying sends its power code and makes nothing.
    let tried = h.call("ir.try_catalog", &[], json!({ "id": id })).unwrap().unwrap();
    assert_eq!(tried["sent"], json!("Power"));
    let line = itach.state().sent.pop().unwrap();
    assert!(line.starts_with("sendir,1:1,") && line.contains(",38000,1,") && line.contains(",171,171,"), "{line}");
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("button.")));

    let added =
        h.call("ir.add_from_catalog", &[], json!({ "id": id, "name": "Bedroom TV", "connector": "1:2" })).unwrap();
    assert_eq!(added.unwrap()["device"], json!("Bedroom TV"));
    let power = h.find("button", "ir-bedroom_tv-power");
    h.call("button.press", &[&power], json!({})).unwrap();
    assert!(itach.state().sent.pop().unwrap().starts_with("sendir,1:2,"));
    let remote = h.find("remote", "itach-192_168_1_90");
    assert!(h.attr(&remote, "devices")["Bedroom TV"].as_array().unwrap().len() > 20);
    h.call("remote.send_command", &[&remote], json!({ "device": "bedroom tv", "command": "vol_up" })).unwrap();

    // The same name twice is refused; the same remote again is fine.
    let err =
        h.call("ir.add_from_catalog", &[], json!({ "id": "TVs/Samsung/Samsung", "name": "Bedroom TV" })).unwrap_err();
    assert!(err.contains("already a device called"), "{err}");
    h.call("ir.add_from_catalog", &[], json!({ "id": id, "name": "Bedroom TV" })).unwrap();
    let err = h.call("ir.try_catalog", &[], json!({ "id": "TVs/Nobody/Nothing" })).unwrap_err();
    assert!(err.contains("no remote"), "{err}");

    // Added devices are kept across restarts, and removed with remove_device.
    h.restart().unwrap();
    let power = h.find("button", "ir-bedroom_tv-power");
    let commands = h.call("ir.catalog_commands", &[], json!({ "id": id })).unwrap().unwrap();
    assert_eq!(commands["commands"]["Power"], json!("Samsung32:0x7:0x2"));
    h.call("ir.remove_device", &[], json!({ "device": "Bedroom TV" })).unwrap();
    assert!(h.entity_ids().iter().all(|e| *e != power));
    assert!(h.call("ir.remove_device", &[], json!({ "device": "Bedroom TV" })).is_err());
}

/// A small SmartIR climate file in place of SmartIR's file 1000; its codes are protocol codes,
/// which the plugin reads like the Broadlink ones real files hold.
fn smartir_file() -> Value {
    json!({
        "manufacturer": "Toyotomi",
        "supportedModels": ["AKIRA GAN/GAG-A128 VL"],
        "supportedController": "Broadlink",
        "commandsEncoding": "Base64",
        "minTemperature": 16, "maxTemperature": 30, "precision": 1,
        "operationModes": ["heat", "cool"],
        "fanModes": ["low", "auto"],
        "commands": {
            "off": "NEC:0x01:0x00",
            "cool": {
                "low": {"20": "NEC:0x01:0x20", "24": "NEC:0x01:0x24"},
                "auto": {"20": "NEC:0x01:0x30", "24": "NEC:0x01:0x34"}
            },
            "heat": {"low": {"24": "NEC:0x01:0x44"}, "auto": {"24": "NEC:0x01:0x54"}}
        }
    })
}

/// The timings part of a sendir line, without the connector and command id.
fn times(line: &str) -> String {
    line.split(',').skip(3).collect::<Vec<_>>().join(",")
}

/// One more code went out since the last check, and it's `want`.
fn sends(itach: &Itach, seen: &mut usize, want: &str) {
    let sent = itach.state().sent;
    assert_eq!(sent.len(), *seen + 1, "{sent:?}");
    assert_eq!(times(sent.last().unwrap()), want);
    *seen += 1;
}

#[test]
fn air_conditioners_are_found_tried_added_and_run() {
    let itach = Itach::new();
    let file = smartir_file();
    let net =
        FakeNet::new().tcp(ITACH, ITACH_PORT, itach.factory()).http("raw.githubusercontent.com", move |r: &Req| {
            if r.path.starts_with("/smartHomeHub/SmartIR/") && r.path.ends_with("/codes/climate/1000.json") {
                Resp::json(200, &file)
            } else {
                Resp::not_found()
            }
        });
    let mut h = started(net, json!({ "itach_hosts": [ITACH], "discover": false }));
    let code = |h: &mut Harness, c: &str| {
        let v = h.call("ir.convert", &[], json!({ "code": c })).unwrap().unwrap();
        times(v["sendir"].as_str().unwrap())
    };
    let (cool_auto_24, cool_low_24, cool_low_20, heat_low_24, off) = (
        code(&mut h, "NEC:0x01:0x34"),
        code(&mut h, "NEC:0x01:0x24"),
        code(&mut h, "NEC:0x01:0x20"),
        code(&mut h, "NEC:0x01:0x44"),
        code(&mut h, "NEC:0x01:0x00"),
    );

    // The fake's state is a copy: count what was sent, and compare the newest.
    let mut seen = 0;
    let found = h.call("ir.search_ac", &[], json!({ "query": "toyotomi ac" })).unwrap().unwrap();
    let item = found["items"].as_array().unwrap().iter().find(|i| i["id"] == "1000").cloned().unwrap();
    assert_eq!(item["title"], json!("Toyotomi AKIRA GAN/GAG-A128 VL"));
    assert!(item["subtitle"].as_str().unwrap().contains("Broadlink codes"), "{item}");

    // Trying turns it on cooling at 24° with the auto fan, and makes nothing.
    let tried = h.call("ir.try_ac", &[], json!({ "id": "1000" })).unwrap().unwrap();
    assert_eq!(tried["sent"], json!("cool 24°"));
    sends(&itach, &mut seen, &cool_auto_24);
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("climate.")));

    h.set_foreign("sensor.bedroom", "70.2", json!({ "unit_of_measurement": "°F" })).unwrap();
    let added = h
        .call("ir.add_ac", &[], json!({ "id": "1000", "name": "Bedroom AC", "temperature_sensor": "sensor.bedroom" }))
        .unwrap()
        .unwrap();
    let ac = added["entity_id"].as_str().unwrap().to_string();
    assert_eq!(h.host().http_log.len(), 1, "adding after trying fetches nothing more");
    assert_eq!(h.state(&ac).state, "off");
    assert_eq!(h.attr(&ac, "hvac_modes"), json!(["off", "heat", "cool"]));
    assert_eq!(h.attr(&ac, "fan_modes"), json!(["low", "auto"]));
    assert_eq!((h.attr(&ac, "temperature"), h.attr(&ac, "min_temp")), (json!(24.0), json!(16.0)));
    assert_eq!(itach.state().sent.len(), seen, "nothing more was sent");
    // The room sensor shows as the current temperature, in the air conditioner's unit.
    assert_eq!(h.attr(&ac, "current_temperature"), json!(21.2));
    h.set_foreign("sensor.bedroom", "68", json!({ "unit_of_measurement": "°F" })).unwrap();
    assert_eq!(h.attr(&ac, "current_temperature"), json!(20.0));

    // Changes while it's off are remembered, then sent all at once when it's turned on.
    h.call("climate.set_fan_mode", &[&ac], json!({ "fan_mode": "low" })).unwrap();
    assert_eq!(itach.state().sent.len(), seen, "nothing more was sent");
    h.call("climate.turn_on", &[&ac], json!({})).unwrap();
    sends(&itach, &mut seen, &cool_low_24);
    assert_eq!(h.state(&ac).state, "cool");
    h.call("climate.set_temperature", &[&ac], json!({ "temperature": 19.6 })).unwrap();
    sends(&itach, &mut seen, &cool_low_20);
    assert_eq!(h.attr(&ac, "temperature"), json!(20.0));
    h.call("climate.set_temperature", &[&ac], json!({ "temperature": 24, "hvac_mode": "heat" })).unwrap();
    sends(&itach, &mut seen, &heat_low_24);
    let err = h.call("climate.set_hvac_mode", &[&ac], json!({ "hvac_mode": "dry" })).unwrap_err();
    assert!(err.contains("no hvac_mode dry"), "{err}");
    h.call("climate.turn_off", &[&ac], json!({})).unwrap();
    sends(&itach, &mut seen, &off);

    // Kept across restarts with its codes, so nothing is fetched again.
    h.restart().unwrap();
    let ac = h.find("climate", "ir-ac-bedroom_ac");
    assert_eq!(h.attr(&ac, "fan_mode"), json!("low"));
    h.call("climate.turn_on", &[&ac], json!({})).unwrap();
    sends(&itach, &mut seen, &heat_low_24);
    assert!(h.host().http_log.is_empty(), "{:?}", h.host().http_log);
    assert_eq!(h.attr(&ac, "current_temperature"), json!(20.0));
    h.call("ir.set_ac_sensor", &[], json!({ "device": ac })).unwrap();
    assert_eq!(h.attr(&ac, "current_temperature"), Value::Null);
    let err = h.call("ir.set_ac_sensor", &[], json!({ "device": ac, "temperature_sensor": "light.x" })).unwrap_err();
    assert!(err.contains("isn't a sensor"), "{err}");
    let listed = h.call("ir.list_commands", &[], json!({})).unwrap().unwrap();
    assert_eq!(listed["air_conditioners"][0]["mode"], json!("heat"));

    let err = h.call("ir.add_ac", &[], json!({ "id": "1001", "name": "Bedroom AC" })).unwrap_err();
    assert!(err.contains("already a device called"), "{err}");
    let err = h.call("ir.try_ac", &[], json!({ "id": "1001" })).unwrap_err();
    assert!(err.contains("answered 404"), "{err}");
    h.call("ir.remove_device", &[], json!({ "device": "bedroom ac" })).unwrap();
    assert!(h.entity_ids().iter().all(|e| *e != ac));
}

#[test]
fn an_unfolded_circle_dock_sends_codes() {
    use runewatt_harness::fakes::unfolded_circle::{PIN, Remote};
    const UC: &str = "192.168.1.70";
    let remote = Remote::new();
    let net = FakeNet::new().http(UC, remote.clone());
    let mut h = started(
        net,
        json!({ "unfolded_circle_hosts": [UC], "unfolded_circle_key": PIN, "discover": false,
            "codes": "[TV] UCD3-1 2
power = NEC:0x04:0x08
" }),
    );
    // The inactive dock is left out.
    let dock = h.find("remote", "uc-192_168_1_70-ucd3_1");
    assert_eq!(h.attr(&dock, "kind"), json!("unfolded_circle"));
    assert_eq!(h.attr(&dock, "connectors"), json!(["1", "2"]));
    assert!(!h.host().entities.values().any(|e| e.unique_id == "uc-192_168_1_70-ucd3_2"));

    let power = h.find("button", "ir-tv-power");
    h.call("button.press", &[&power], json!({})).unwrap();
    let (emitter, body) = remote.state().ir.pop().unwrap();
    assert_eq!(emitter, "UCD3-1");
    assert_eq!(body["format"], "PRONTO");
    assert_eq!(body["port_id"], "2");
    assert!(body["code"].as_str().unwrap().starts_with("0000 006D"), "{body}");

    h.call("ir.send_code", &[], json!({ "code": "0000 006D 0001 0000 0157 00AC", "num_repeats": 3 })).unwrap();
    let (_, body) = remote.state().ir.pop().unwrap();
    assert_eq!(body["repeat"], 2);
    assert_eq!(body["port_id"], "1");
}

#[test]
fn an_unfolded_circle_remote_needs_its_pin() {
    use runewatt_harness::fakes::unfolded_circle::Remote;
    const UC: &str = "192.168.1.70";
    let net = FakeNet::new().http(UC, Remote::new());
    let h = started(net, json!({ "unfolded_circle_hosts": [UC], "unfolded_circle_key": "1111", "discover": false }));
    assert!(!h.host().entities.values().any(|e| e.unique_id.starts_with("uc-")));
}
