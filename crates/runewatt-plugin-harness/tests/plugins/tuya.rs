use runewatt_harness::fakes::tuya::{ANNOUNCE_PORT, Cloud, CloudDevice, Device};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.40";
const ID: &str = "bf1234567890abcdef";
const KEY: &str = "0123456789abcdef";

fn lamp(ver: &str) -> Device {
    Device::new(IP, ID, KEY, ver, json!({ "1": true, "9": 0, "21": "white" }))
}

/// The desk lamp in the settings' device list, with `more` fields set.
fn desk_lamp(more: Value) -> Value {
    let mut d = json!({ "device_id": ID, "address": IP, "local_key": KEY, "name": "Desk lamp" });
    for (k, v) in more.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

fn config(device: Value) -> Value {
    json!({ "local_devices": [device] })
}

/// Settings from 0.1: one `address | device id | local key | name | options` line per device.
fn older_config(line: &str) -> Value {
    json!({ "hosts": [IP], "devices": [line] })
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("tuya").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

/// Switches and sensors from the DPs, pushes from the device, changes from Runewatt.
fn follows_and_controls(ver: &str, config: Value) {
    let given = config["local_devices"][0]["version"].as_str().is_some_and(|v| v != "auto")
        || config["devices"][0].as_str().is_some_and(|l| l.contains("| 3."));
    let d = lamp(ver);
    let mut h = started(d.register(FakeNet::new()), config);
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    assert_eq!(sw, "switch.desk_lamp", "{ver}");
    assert_eq!(h.state(&sw).state, "on");
    let timer = h.find("sensor", &format!("tuya-{ID}-9"));
    assert_eq!(h.state(&timer).state, "0");
    let mode = h.find("sensor", &format!("tuya-{ID}-21"));
    assert_eq!(h.state(&mode).state, "white");

    // Changes on the device arrive by themselves.
    d.set_dp("1", json!(false));
    d.set_dp("21", json!("scene"));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&sw).state, "off", "{ver}");
    assert_eq!(h.state(&mode).state, "scene");

    h.call("switch.turn_on", &[&sw], json!({})).unwrap();
    assert_eq!(d.state().dps["1"], json!(true));
    assert_eq!(h.state(&sw).state, "on");
    h.call("switch.toggle", &[&sw], json!({})).unwrap();
    assert_eq!(d.state().dps["1"], json!(false));
    h.call("tuya_local.set_dp", &[&timer], json!({ "dp": 9, "value": 600 })).unwrap();
    assert_eq!(d.state().dps["9"], json!(600));
    assert_eq!(h.state(&timer).state, "600");
    // A DP no entity has yet appears once the device reports it.
    h.call("tuya_local.set_dp", &[&sw], json!({ "dp": "101", "value": true })).unwrap();
    assert_eq!(h.state(&h.find("switch", &format!("tuya-{ID}-101"))).state, "on");
    assert_eq!(d.state().controls.len(), 4);

    // Heartbeats and polls keep the one connection going.
    h.advance(Duration::from_secs(65)).unwrap();
    assert_eq!(h.state(&sw).state, "off");
    // Working the version out takes one connection per version tried.
    let tried = if given { 1 } else { 1 + ["3.3", "3.4", "3.5"].iter().position(|v| *v == ver).unwrap() };
    assert_eq!(d.state().connections, tried as u32);
    assert!(d.state().commands.contains(&9), "{:?}", d.state().commands);
}

#[test]
fn speaks_3_3() {
    follows_and_controls("3.3", config(desk_lamp(json!({}))));
}

#[test]
fn works_out_3_4_and_remembers_it() {
    let d = lamp("3.4");
    follows_and_controls("3.4", config(desk_lamp(json!({ "version": "auto" }))));

    // Learned once, then used straight away after a restart.
    let mut h = started(d.register(FakeNet::new()), config(desk_lamp(json!({}))));
    assert_eq!(d.state().connections, 2);
    h.restart().unwrap();
    assert_eq!(h.state("switch.desk_lamp").state, "on");
    assert_eq!(d.state().connections, 3);
}

#[test]
fn speaks_3_5_with_the_version_and_names_given() {
    follows_and_controls("3.5", config(desk_lamp(json!({ "version": "3.5" }))));
    let d = lamp("3.5");
    let h = started(
        d.register(FakeNet::new()),
        json!({
            "local_devices": [desk_lamp(json!({ "version": "3.5" }))],
            "dp_names": [{ "device_id": ID, "dp": 9, "name": "Timer" }]
        }),
    );
    assert_eq!(d.state().connections, 1);
    let timer = h.find("sensor", &format!("tuya-{ID}-9"));
    assert_eq!(timer, "sensor.desk_lamp_timer");
}

/// Settings from 0.1 still work as they did: the same entities, the version and names from
/// the line's options. A device also in the new list takes the list's settings instead.
#[test]
fn older_device_lines_still_work() {
    follows_and_controls("3.3", older_config(&format!("{IP} | {ID} | {KEY} | Desk lamp")));
    follows_and_controls("3.5", older_config(&format!("{IP} | {ID} | {KEY} | Desk lamp | 3.5")));
    let d = lamp("3.5");
    let h =
        started(d.register(FakeNet::new()), older_config(&format!("{IP} | {ID} | {KEY} | Desk lamp | 3.5, 9=Timer")));
    assert_eq!(d.state().connections, 1);
    assert_eq!(h.find("sensor", &format!("tuya-{ID}-9")), "sensor.desk_lamp_timer");

    // In both: the list's name, and the line's names for data points aren't read.
    let d = lamp("3.3");
    let mut both = older_config(&format!("{IP} | {ID} | fedcba9876543210 | Old name | 3.5, 9=Timer"));
    both["local_devices"] = json!([desk_lamp(json!({ "name": "Reading lamp" }))]);
    let h = started(d.register(FakeNet::new()), both);
    assert_eq!(h.find("switch", &format!("tuya-{ID}-1")), "switch.reading_lamp");
    assert_eq!(h.find("sensor", &format!("tuya-{ID}-9")), "sensor.reading_lamp_9");
    assert_eq!(h.state("switch.reading_lamp").state, "on");
}

#[test]
fn wrong_key_and_outages() {
    // Another key: no version reads, and it says what to check.
    let d = lamp("3.4");
    let h = started(d.register(FakeNet::new()), config(desk_lamp(json!({ "local_key": "fedcba9876543210" }))));
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "check its local key"), "{:?}", h.host().logs);

    // Off the network: unavailable, then back by itself.
    let d = lamp("3.3");
    let mut h = started(d.register(FakeNet::new()), config(desk_lamp(json!({}))));
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    d.set(|s| s.offline = true);
    h.advance(Duration::from_secs(11)).unwrap();
    assert_eq!(h.state(&sw).state, "unavailable");
    assert!(h.call("switch.turn_off", &[&sw], json!({})).unwrap_err().contains("isn't connected"));

    // Its entities stay across a restart while it's away.
    h.restart().unwrap();
    assert_eq!(h.state(&sw).state, "unavailable");
    d.set(|s| s.offline = false);
    h.advance(Duration::from_secs(16)).unwrap();
    assert_eq!(h.state(&sw).state, "on");
    assert!(logged(&h, "Desk lamp connected"), "{:?}", h.host().logs);
}

#[test]
fn settings_mistakes() {
    let bad = |config: Value| {
        let mut h = Harness::new("tuya").config(config).net(FakeNet::new()).build().unwrap();
        h.init().unwrap_err()
    };
    assert!(bad(json!({ "discover": false })).contains("no devices"));
    assert!(
        bad(json!({ "discover": false, "local_devices": [{ "device_id": ID, "local_key": KEY }] }))
            .contains("needs its address")
    );
    assert!(bad(config(json!({ "device_id": ID, "address": IP }))).contains("needs its local key"));
    assert!(bad(json!({ "local_devices": [desk_lamp(json!({})), desk_lamp(json!({}))] })).contains("listed twice"));
    // The schema catches a key of the wrong length before the plugin starts.
    let short =
        Harness::new("tuya").config(config(desk_lamp(json!({ "local_key": "short" })))).net(FakeNet::new()).build();
    assert!(short.err().unwrap().to_string().contains("config rejected"));

    // Mistakes in lines from 0.1.
    assert!(bad(json!({ "discover": false, "devices": [format!(" | {ID} | {KEY}")] })).contains("should be address"));
    assert!(
        bad(json!({ "hosts": [], "devices": [format!("{IP} | {ID} | {KEY}")] }))
            .contains("isn't in the device addresses")
    );
    assert!(bad(older_config(&format!("{IP} | {ID} | short"))).contains("16 characters"));
}

fn model() -> Value {
    json!({ "modelId": "m1", "services": [{ "properties": [
        { "abilityId": 1, "code": "switch_1", "accessMode": "rw", "typeSpec": { "type": "bool" } },
        { "abilityId": 2, "code": "work_mode", "accessMode": "rw", "typeSpec": { "type": "enum", "range": ["white", "scene", "music"] } },
        { "abilityId": 3, "code": "bright_value", "accessMode": "rw", "typeSpec": { "type": "value", "min": 10, "max": 1000, "step": 1, "scale": 0, "unit": "" } },
        { "abilityId": 6, "code": "cur_voltage", "accessMode": "ro", "typeSpec": { "type": "value", "min": 0, "max": 5000, "step": 1, "scale": 1, "unit": "V" } },
        { "abilityId": 8, "code": "fault_alarm", "accessMode": "ro", "typeSpec": { "type": "bool" } },
        { "abilityId": 30, "code": "cycle_time", "accessMode": "rw", "typeSpec": { "type": "raw" } }
    ]}]})
}

fn cloud(secret: &str) -> Cloud {
    Cloud::new("acc1", secret).with(CloudDevice {
        id: ID.into(),
        name: "Desk lamp".into(),
        key: KEY.into(),
        category: "dj".into(),
        product: "Smart bulb".into(),
        model: model(),
    })
}

fn bulb(ver: &str) -> Device {
    Device::new(IP, ID, KEY, ver, json!({ "1": true, "2": "white", "3": 500, "6": 2301, "8": false, "30": "AAEC" }))
}

fn cloud_config() -> Value {
    json!({ "local_devices": [{ "device_id": ID, "address": IP }], "access_id": "acc1", "access_secret": "sec1" })
}

#[test]
fn keys_and_meanings_from_the_cloud() {
    let (d, c) = (bulb("3.4"), cloud("sec1"));
    let mut h = started(c.register(d.register(FakeNet::new())), cloud_config());
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    assert_eq!(sw, "switch.desk_lamp");
    assert_eq!(h.state(&sw).state, "on");
    let bright = h.find("number", &format!("tuya-{ID}-3"));
    assert_eq!(bright, "number.desk_lamp_bright_value");
    assert_eq!(h.state(&bright).state, "500");
    assert_eq!(h.attr(&bright, "min"), json!(10.0));
    assert_eq!(h.attr(&bright, "max"), json!(1000.0));
    let volts = h.find("sensor", &format!("tuya-{ID}-6"));
    assert_eq!(h.state(&volts).state, "230.1");
    assert_eq!(h.attr(&volts, "unit_of_measurement"), json!("V"));
    assert_eq!(h.attr(&volts, "device_class"), json!("voltage"));
    let mode = h.find("select", &format!("tuya-{ID}-2"));
    assert_eq!(h.state(&mode).state, "white");
    assert_eq!(h.attr(&mode, "options"), json!(["white", "scene", "music"]));
    let fault = h.find("binary_sensor", &format!("tuya-{ID}-8"));
    assert_eq!(h.state(&fault).state, "off");
    assert!(!h.entity_ids().iter().any(|e| e.contains("cycle")), "{:?}", h.entity_ids());

    h.call("number.set_value", &[&bright], json!({ "value": 250 })).unwrap();
    assert_eq!(d.state().dps["3"], json!(250));
    assert_eq!(h.state(&bright).state, "250");
    h.call("select.select_option", &[&mode], json!({ "option": "Scene" })).unwrap();
    assert_eq!(d.state().dps["2"], json!("scene"));
    let err = h.call("select.select_option", &[&mode], json!({ "option": "disco" })).unwrap_err();
    assert!(err.contains("isn't one of"), "{err}");
    d.set_dp("6", json!(2299));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&volts).state, "229.9");

    // The account's devices, for writing the lines; no keys in the answer.
    let r = h.call("tuya_local.cloud_devices", &[], json!({})).unwrap().unwrap();
    assert_eq!(r["devices"][0]["id"], ID);
    assert_eq!(r["devices"][0]["name"], "Desk lamp");
    assert!(r["devices"][0].get("local_key").is_none());

    // What the cloud said is kept: a restart doesn't ask again.
    let asked = c.state().requests.len();
    h.restart().unwrap();
    assert_eq!(h.state(&bright).state, "250");
    assert_eq!(c.state().requests.len(), asked);
}

#[test]
fn a_device_paired_again_gets_its_new_key() {
    let (d, c) = (bulb("3.3"), cloud("sec1"));
    let mut h = started(c.register(d.register(FakeNet::new())), cloud_config());
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    assert_eq!(h.state(&sw).state, "on");

    // Paired again in the app: a new key on the device and in the cloud.
    d.set(|s| s.offline = true);
    h.advance(Duration::from_secs(11)).unwrap();
    assert_eq!(h.state(&sw).state, "unavailable");
    d.set(|s| {
        s.key = *b"fedcba9876543210";
        s.offline = false;
    });
    c.set(|s| s.devices[0].key = "fedcba9876543210".into());
    h.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(h.state(&sw).state, "on");
    assert!(logged(&h, "has a new local key"), "{:?}", h.host().logs);

    // The wrong secret: the cloud refuses, and it says so.
    let d = bulb("3.3");
    let c = cloud("another-secret");
    let h = started(c.register(d.register(FakeNet::new())), cloud_config());
    assert!(logged(&h, "sign invalid"), "{:?}", h.host().logs);
    assert!(logged(&h, "no local key"), "{:?}", h.host().logs);
    assert!(h.entity_ids().is_empty());
}

fn prop(dp: u32, code: &str, mode: &str, spec: Value) -> Value {
    json!({ "abilityId": dp, "code": code, "accessMode": mode, "typeSpec": spec })
}

fn device_model(props: Vec<Value>) -> Value {
    json!({ "modelId": "m", "services": [{ "properties": props }] })
}

fn range(min: i64, max: i64, unit: &str) -> Value {
    json!({ "type": "value", "min": min, "max": max, "step": 1, "scale": 0, "unit": unit })
}

fn choice(o: &[&str]) -> Value {
    json!({ "type": "enum", "range": o })
}

#[test]
fn lights_covers_and_air_conditioners_as_one_entity_each() {
    let (ip2, ip3) = ("192.168.1.41", "192.168.1.42");
    let (id2, id3) = ("bf00000000000000cl", "bf00000000000000kt");
    let bulb = Device::new(
        IP,
        ID,
        KEY,
        "3.4",
        json!({ "20": true, "21": "white", "22": 1000, "23": 0, "24": "000003e803e8", "26": 0 }),
    );
    let blind = Device::new(ip2, id2, KEY, "3.3", json!({ "1": "stop", "2": 100, "3": 100, "5": "forward" }));
    let ac = Device::new(ip3, id3, KEY, "3.3", json!({ "1": true, "2": 24, "3": 27, "4": "cold", "5": "auto" }));
    let dev = |id: &str, name: &str, category: &str, model: Value| CloudDevice {
        id: id.into(),
        name: name.into(),
        key: KEY.into(),
        category: category.into(),
        product: name.into(),
        model,
    };
    let c = Cloud::new("acc1", "sec1")
        .with(dev(
            ID,
            "Bulb",
            "dj",
            device_model(vec![
                prop(20, "switch_led", "rw", json!({ "type": "bool" })),
                prop(21, "work_mode", "rw", choice(&["white", "colour", "scene", "music"])),
                prop(22, "bright_value_v2", "rw", range(10, 1000, "")),
                prop(23, "temp_value_v2", "rw", range(0, 1000, "")),
                prop(24, "colour_data_v2", "rw", json!({ "type": "string", "maxlen": 255 })),
                prop(26, "countdown_1", "rw", range(0, 86400, "s")),
            ]),
        ))
        .with(dev(
            id2,
            "Blind",
            "cl",
            device_model(vec![
                prop(1, "control", "rw", choice(&["open", "stop", "close", "continue"])),
                prop(2, "percent_control", "rw", range(0, 100, "%")),
                prop(3, "percent_state", "ro", range(0, 100, "%")),
                prop(5, "control_back_mode", "rw", choice(&["forward", "back"])),
            ]),
        ))
        .with(dev(
            id3,
            "Air conditioner",
            "kt",
            device_model(vec![
                prop(1, "switch", "rw", json!({ "type": "bool" })),
                prop(2, "temp_set", "rw", range(16, 30, "℃")),
                prop(3, "temp_current", "ro", range(-20, 50, "℃")),
                prop(4, "mode", "rw", choice(&["cold", "hot", "wet", "wind", "auto"])),
                prop(5, "fan_speed_enum", "rw", choice(&["low", "mid", "high", "auto"])),
            ]),
        ));
    let net = c.register(ac.register(blind.register(bulb.register(FakeNet::new()))));
    let config = json!({
        "local_devices": [
            { "device_id": ID, "address": IP },
            { "device_id": id2, "address": ip2, "inverted": true },
            { "device_id": id3, "address": ip3 }
        ],
        "access_id": "acc1", "access_secret": "sec1",
    });
    let mut h = started(net, config);

    // The bulb: one light, its timer still a number of its own.
    let light = h.find("light", &format!("tuya-{ID}-light"));
    assert_eq!(light, "light.bulb");
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(h.attr(&light, "supported_color_modes"), json!(["hs", "color_temp"]));
    assert_eq!(h.attr(&light, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&light, "color_temp_kelvin"), json!(2700));
    assert_eq!(h.attr(&light, "brightness"), json!(255));
    h.find("number", &format!("tuya-{ID}-26"));
    assert!(
        !h.entity_ids().iter().any(|e| e.starts_with("switch.") || e.starts_with("select.bulb")),
        "{:?}",
        h.entity_ids()
    );
    h.call("light.turn_on", &[&light], json!({ "hs_color": [240, 100], "brightness": 128 })).unwrap();
    assert_eq!(bulb.state().dps["21"], json!("colour"));
    assert_eq!(bulb.state().dps["24"], json!("00f003e801f6"));
    assert_eq!(h.attr(&light, "color_mode"), json!("hs"));
    assert_eq!(h.attr(&light, "hs_color"), json!([240.0, 100.0]));
    assert_eq!(h.attr(&light, "brightness"), json!(128));
    h.call("light.turn_off", &[&light], json!({})).unwrap();
    assert_eq!(h.state(&light).state, "off");

    // The blind counts the other way: 100 is closed.
    let cover = h.find("cover", &format!("tuya-{id2}-cover"));
    assert_eq!(h.state(&cover).state, "closed");
    assert_eq!(h.attr(&cover, "current_position"), json!(0));
    assert_eq!(h.state(&cover).supported_features, 15);
    h.call("cover.set_cover_position", &[&cover], json!({ "position": 30 })).unwrap();
    assert_eq!(blind.state().dps["2"], json!(70));
    blind.set_dp("3", json!(70));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&cover).state, "open");
    assert_eq!(h.attr(&cover, "current_position"), json!(30));
    h.call("cover.stop_cover", &[&cover], json!({})).unwrap();
    assert_eq!(blind.state().dps["1"], json!("stop"));
    h.find("select", &format!("tuya-{id2}-5"));

    // The air conditioner: modes, fan speeds and the set temperature on one entity.
    let clim = h.find("climate", &format!("tuya-{id3}-climate"));
    assert_eq!(clim, "climate.air_conditioner");
    assert_eq!(h.state(&clim).state, "cool");
    assert_eq!(h.attr(&clim, "hvac_modes"), json!(["off", "cool", "heat", "dry", "fan_only", "heat_cool"]));
    assert_eq!(h.attr(&clim, "current_temperature"), json!(27.0));
    assert_eq!(h.attr(&clim, "fan_modes"), json!(["low", "mid", "high", "auto"]));
    h.call("climate.set_temperature", &[&clim], json!({ "temperature": 22 })).unwrap();
    assert_eq!(ac.state().dps["2"], json!(22));
    assert_eq!(h.attr(&clim, "temperature"), json!(22.0));
    h.call("climate.set_hvac_mode", &[&clim], json!({ "hvac_mode": "heat" })).unwrap();
    assert_eq!(ac.state().dps["4"], json!("hot"));
    assert_eq!(h.state(&clim).state, "heat");
    h.call("climate.set_fan_mode", &[&clim], json!({ "fan_mode": "high" })).unwrap();
    assert_eq!(ac.state().dps["5"], json!("high"));
    h.call("climate.set_hvac_mode", &[&clim], json!({ "hvac_mode": "off" })).unwrap();
    assert_eq!((ac.state().dps["1"].clone(), h.state(&clim).state.clone()), (json!(false), "off".to_string()));
    let err = h.call("climate.set_hvac_mode", &[&clim], json!({ "hvac_mode": "eco" })).unwrap_err();
    assert!(err.contains("isn't one of"), "{err}");

    // After a restart with the bulb unplugged, its light is there, unavailable.
    bulb.set(|s| s.offline = true);
    h.restart().unwrap();
    assert_eq!(h.state(&light).state, "unavailable");
}

/// Devices are found by what they broadcast: a device needs no address, follows the device
/// when it moves, and with a cloud project a device needs no settings at all.
#[test]
fn found_by_what_they_announce() {
    const IP2: &str = "192.168.1.41";
    let (d, moved) = (lamp("3.3"), Device::new(IP2, ID, KEY, "3.3", json!({ "1": false })));
    let net = moved.register(d.register(FakeNet::new()));
    let udp = net.udp_handle();
    udp.stray(IP, ANNOUNCE_PORT, &d.announcement());
    let mut h = started(net, json!({ "local_devices": [{ "device_id": ID, "local_key": KEY, "name": "Desk lamp" }] }));
    assert!(udp.sent().iter().any(|(_, port, _)| *port == ANNOUNCE_PORT), "{:?}", udp.sent());
    assert!(logged(&h, "Desk lamp is at 192.168.1.40"), "{:?}", h.host().logs);
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    assert_eq!(h.state(&sw).state, "on");

    // It moves, and says so when the plugin next listens (every five minutes).
    h.advance(Duration::from_secs(299)).unwrap();
    udp.stray(IP2, ANNOUNCE_PORT, &moved.announcement());
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(logged(&h, "Desk lamp moved from 192.168.1.40 to 192.168.1.41"), "{:?}", h.host().logs);
    assert_eq!(moved.state().connections, 1);
    assert_eq!(h.state(&sw).state, "off");

    // Where it was heard is kept for a restart.
    h.restart().unwrap();
    assert_eq!(moved.state().connections, 2);
    assert_eq!(h.state(&sw).state, "off");
}

#[test]
fn a_cloud_project_adds_what_it_hears() {
    let (d, c) = (bulb("3.5"), cloud("sec1"));
    let net = c.register(d.register(FakeNet::new()));
    let udp = net.udp_handle();
    udp.stray(IP, ANNOUNCE_PORT, &d.announcement());
    let mut h = started(
        net,
        json!({ "access_id": "acc1", "access_secret": "sec1", "dp_names": [{ "device_id": ID, "dp": 2, "name": "Mode" }] }),
    );
    assert!(logged(&h, "found Desk lamp at 192.168.1.40"), "{:?}", h.host().logs);
    let sw = h.find("switch", &format!("tuya-{ID}-1"));
    assert_eq!(sw, "switch.desk_lamp");
    assert_eq!(h.state(&sw).state, "on");
    // Names for its data points apply to a device added by itself too.
    assert_eq!(h.find("select", &format!("tuya-{ID}-2")), "select.desk_lamp_mode");
    h.call("switch.turn_off", &[&sw], json!({})).unwrap();
    assert_eq!(d.state().dps["1"], json!(false));

    // Back after a restart without hearing it or asking the cloud again.
    let asked = c.state().requests.len();
    h.restart().unwrap();
    assert_eq!(h.state(&sw).state, "off");
    assert_eq!(c.state().requests.len(), asked);
}

#[test]
fn without_a_cloud_says_what_it_heard() {
    let d = lamp("3.4");
    let net = d.register(FakeNet::new());
    let udp = net.udp_handle();
    udp.stray(IP, ANNOUNCE_PORT, &d.announcement());
    let h = started(net, json!({ "local_devices": [] }));
    assert!(
        logged(&h, &format!("heard a Tuya device, {ID}, at 192.168.1.40: add it to the devices")),
        "{:?}",
        h.host().logs
    );
    assert!(h.entity_ids().is_empty(), "{:?}", h.entity_ids());
    assert_eq!(d.state().connections, 0);
}
