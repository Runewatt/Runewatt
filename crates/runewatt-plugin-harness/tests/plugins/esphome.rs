use runewatt_harness::fakes::esphome::{Device, F};
use runewatt_harness::*;
use std::time::Duration;

const RATGDO_IP: &str = "192.168.1.80";
const PROXY_IP: &str = "192.168.1.81";
const KEY_B64: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="; // bytes 0..31
const KEY: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30,
    31,
];

struct Home {
    ratgdo: Device,
    proxy: Device,
}

fn home() -> Home {
    Home { ratgdo: Device::ratgdo(KEY), proxy: Device::proxy() }
}

fn net(h: &Home) -> FakeNet {
    FakeNet::new()
        .mdns(h.ratgdo.mdns(RATGDO_IP))
        .mdns(h.proxy.mdns(PROXY_IP))
        .tcp(RATGDO_IP, 6053, h.ratgdo.session())
        .tcp(PROXY_IP, 6053, h.proxy.session())
}

fn start(h: &Home, config: Value) -> Harness {
    let mut x = Harness::new("esphome").config(config).net(net(h)).build().unwrap();
    x.init().unwrap();
    x
}

fn running(h: &Home) -> Harness {
    start(h, json!({ "api_keys": [{ "device": "ratgdov25i-1a2b3c", "key": KEY_B64 }] }))
}

fn uid(mac: &str, domain: &str, key: u32) -> String {
    format!("{}-{domain}-{key:08x}", mac.replace(':', "").to_lowercase())
}
const R: &str = "AA:BB:CC:1A:2B:3C";
const P: &str = "11:22:33:44:55:66";

#[test]
fn ratgdo_over_noise_and_proxy_in_plaintext() {
    let h = home();
    let x = running(&h);
    assert!(x.timer_errors.is_empty(), "{:?}", x.timer_errors);
    assert!(
        x.host().logs.iter().any(|(_, m)| m.contains("connected to Garage Door") && m.contains("encrypted")),
        "{:?}",
        x.host().logs
    );

    let door = x.find("cover", &uid(R, "cover", 0x1001));
    assert_eq!(door, "cover.garage_door_door");
    assert_eq!(x.state(&door).state, "closed");
    assert_eq!(x.attr(&door, "current_position"), json!(0));
    assert_eq!(x.state(&x.find("light", &uid(R, "light", 0x1002))).state, "off");
    assert_eq!(x.state(&x.find("lock", &uid(R, "lock", 0x1003))).state, "unlocked");
    assert_eq!(x.state(&x.find("binary_sensor", &uid(R, "binary_sensor", 0x1004))).state, "off");
    assert_eq!(x.state(&x.find("sensor", &uid(R, "sensor", 0x1006))).state, "1234");
    assert_eq!(x.state(&x.find("number", &uid(R, "number", 0x1008))).state, "14.5");

    let t = x.find("sensor", &uid(P, "sensor", 0x2001));
    assert_eq!(x.state(&t).state, "21.4", "rounded to accuracy_decimals");
    let lamp = x.find("light", &uid(P, "light", 0x2002));
    assert_eq!(x.attr(&lamp, "supported_color_modes"), json!(["color_temp", "rgb"]), "packed repeated enum");
    assert_eq!((x.attr(&lamp, "brightness"), x.attr(&lamp, "color_temp_kelvin")), (json!(128), json!(4000)));
    let hp = x.find("climate", &uid(P, "climate", 0x2004));
    assert_eq!(x.state(&hp).state, "heat");
    assert_eq!(x.attr(&hp, "hvac_modes"), json!(["off", "heat", "cool", "auto"]));
    assert_eq!((x.attr(&hp, "current_temperature"), x.attr(&hp, "hvac_action")), (json!(20.5), json!("heating")));
    assert_eq!(x.attr(&x.find("fan", &uid(P, "fan", 0x2005)), "percentage"), json!(67.0));
    assert_eq!(x.state(&x.find("sensor", &uid(P, "text_sensor", 0x2006))).state, "192.168.1.81");
    // Devices asked for the time and got an answer.
    assert!(h.ratgdo.0.lock().unwrap().time_received.is_some());
}

#[test]
fn garage_door_commands() {
    let h = home();
    let mut x = running(&h);
    let door = x.find("cover", &uid(R, "cover", 0x1001));
    x.call("cover.open_cover", &[&door], json!({})).unwrap();
    let c = h.ratgdo.last_command(30).unwrap();
    assert!(c.b(4) && c.f(5) == 1.0, "position-based open");
    assert_eq!(x.state(&door).state, "open");
    x.call("cover.set_cover_position", &[&door], json!({ "position": 40 })).unwrap();
    assert_eq!(x.attr(&door, "current_position"), json!(40));
    x.call("cover.stop_cover", &[&door], json!({})).unwrap();
    assert!(h.ratgdo.last_command(30).unwrap().b(8));

    let lock = x.find("lock", &uid(R, "lock", 0x1003));
    x.call("lock.lock", &[&lock], json!({})).unwrap();
    assert_eq!(x.state(&lock).state, "locked");
    x.call("button.press", &[&x.find("button", &uid(R, "button", 0x1007))], json!({})).unwrap();
    assert_eq!(h.ratgdo.last_command(62).unwrap().u(1), 0x1007);
    let dur = x.find("number", &uid(R, "number", 0x1008));
    x.call("number.set_value", &[&dur], json!({ "value": 16.2 })).unwrap();
    assert_eq!(x.state(&dur).state, "16.2");
}

#[test]
fn proxy_device_commands() {
    let h = home();
    let mut x = running(&h);
    let lamp = x.find("light", &uid(P, "light", 0x2002));
    x.call("light.turn_on", &[&lamp], json!({ "rgb_color": [255, 0, 0], "brightness": 255, "transition": 2 })).unwrap();
    let c = h.proxy.last_command(32).unwrap();
    assert_eq!((c.f(7), c.f(8), c.u(15)), (1.0, 0.0, 2000));
    assert_eq!((x.attr(&lamp, "color_mode"), x.attr(&lamp, "rgb_color")), (json!("rgb"), json!([255, 0, 0])));
    x.call("light.turn_on", &[&lamp], json!({ "color_temp_kelvin": 2500 })).unwrap();
    assert_eq!(x.attr(&lamp, "color_mode"), "color_temp");
    x.call("light.turn_off", &[&lamp], json!({})).unwrap();
    assert_eq!(x.state(&lamp).state, "off");

    let relay = x.find("switch", &uid(P, "switch", 0x2003));
    x.call("switch.turn_on", &[&relay], json!({})).unwrap();
    assert_eq!(x.state(&relay).state, "on");
    let hp = x.find("climate", &uid(P, "climate", 0x2004));
    x.call("climate.set_temperature", &[&hp], json!({ "temperature": 23.5 })).unwrap();
    x.call("climate.set_hvac_mode", &[&hp], json!({ "hvac_mode": "cool" })).unwrap();
    assert_eq!((x.state(&hp).state.as_str(), x.attr(&hp, "temperature")), ("cool", json!(23.5)));
    let fan = x.find("fan", &uid(P, "fan", 0x2005));
    x.call("fan.set_percentage", &[&fan], json!({ "percentage": 100 })).unwrap();
    assert_eq!(h.proxy.last_command(31).unwrap().u(11), 3);
    x.call("fan.turn_off", &[&fan], json!({})).unwrap();
    assert_eq!(x.state(&fan).state, "off");
}

#[test]
fn pushes_pings_and_reconnect() {
    let h = home();
    let mut x = running(&h);
    let obstruction = x.find("binary_sensor", &uid(R, "binary_sensor", 0x1004));
    h.ratgdo.set(0x1004, 2, F::B(true));
    h.ratgdo.ping_client();
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.state(&obstruction).state, "on");
    x.advance(Duration::from_secs(20)).unwrap();
    assert!(h.ratgdo.0.lock().unwrap().pings_from_client >= 1, "client keepalive");

    let before = x.entity_ids().len();
    h.ratgdo.kick();
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.state(&obstruction).state, "unavailable");
    h.ratgdo.set(0x1004, 2, F::B(false));
    x.advance(Duration::from_secs(31)).unwrap();
    assert_eq!(x.state(&obstruction).state, "off");
    assert_eq!(x.entity_ids().len(), before, "entities reused after reconnect");
}

const WRONG_KEY_B64: &str = "//////////////////////////////////////////8=";

#[test]
fn older_encryption_key_lines_still_work() {
    let opened = |config: Value| {
        let h = home();
        let x = start(&h, config);
        x.entity_ids().iter().any(|e| e.starts_with("cover."))
    };
    let line = |key: &str| format!("ratgdov25i-1a2b3c={key}");
    let entry = |key: &str| json!([{ "device": "ratgdov25i-1a2b3c", "key": key }]);
    assert!(opened(json!({ "encryption_keys": [line(KEY_B64)] })));
    // The list wins for a device in both.
    assert!(opened(json!({ "encryption_keys": [line(WRONG_KEY_B64)], "api_keys": entry(KEY_B64) })));
    assert!(!opened(json!({ "encryption_keys": [line(KEY_B64)], "api_keys": entry(WRONG_KEY_B64) })));
}

#[test]
fn encryption_errors_are_clear() {
    // Wrong key.
    let h = home();
    let x = start(&h, json!({ "api_keys": [{ "device": "ratgdov25i-1a2b3c", "key": WRONG_KEY_B64 }] }));
    assert!(x.host().logs.iter().any(|(_, m)| m.contains("invalid encryption key")), "{:?}", x.host().logs);
    assert_eq!(h.ratgdo.0.lock().unwrap().handshake_failures, 1);
    assert!(!x.entity_ids().iter().any(|e| e.starts_with("cover.")));
    assert!(x.entity_ids().iter().any(|e| e.starts_with("climate.")), "the plaintext proxy is unaffected");

    // Discovered as encrypted but no key: says so instead of trying.
    let h = home();
    let x = start(&h, json!({}));
    assert!(x.host().logs.iter().any(|(_, m)| m.contains("needs an API encryption key")), "{:?}", x.host().logs);
    assert_eq!(h.ratgdo.0.lock().unwrap().handshake_failures, 0);

    // Configured by address only (no mDNS hint), no key: the device's answer explains it.
    let h = home();
    let x = start(&h, json!({ "discover": false, "hosts": [RATGDO_IP] }));
    assert!(x.host().logs.iter().any(|(_, m)| m.contains("requires encryption")), "{:?}", x.host().logs);
}

#[test]
fn legacy_password() {
    let h = home();
    h.proxy.0.lock().unwrap().password = Some("secret".into());
    let x = start(&h, json!({ "discover": false, "hosts": [PROXY_IP], "password": "wrong" }));
    assert!(x.host().logs.iter().any(|(_, m)| m.contains("invalid API password")), "{:?}", x.host().logs);
    let x = start(&h, json!({ "discover": false, "hosts": [PROXY_IP], "password": "secret" }));
    assert_eq!(x.state(&x.find("switch", &uid(P, "switch", 0x2003))).state, "off");
}

fn bthome_adv(name: &str, payload: &[u8]) -> Vec<u8> {
    let mut d = vec![0x02, 0x01, 0x06, (name.len() + 1) as u8, 0x09];
    d.extend(name.as_bytes());
    d.extend([(payload.len() + 3) as u8, 0x16, 0xD2, 0xFC]);
    d.extend(payload);
    d
}

#[test]
fn bthome_sensors_through_the_bluetooth_proxy() {
    let h = home();
    let mut x = running(&h);
    assert!(x.host().logs.iter().any(|(_, m)| m.contains("Living Room Proxy") && m.contains("Bluetooth proxy")));
    // Shelly BLU H&T style: packet id 1, battery 90 %, humidity 45.67 %, temperature 21.5 °C (0x45, 0.1 °C)
    let adv = bthome_adv("SBHT-003C", &[0x40, 0x00, 0x01, 0x01, 0x5A, 0x03, 0xD7, 0x11, 0x45, 0xD7, 0x00]);
    h.proxy.advertise(0x3C2EF5A1B2C3, -67, &adv);
    x.advance(Duration::from_secs(1)).unwrap();
    let temp = x.find("sensor", "bthome-3c2ef5a1b2c3-temperature");
    assert_eq!(temp, "sensor.sbht_003c_temperature");
    assert_eq!(x.state(&temp).state, "21.5");
    assert_eq!(x.attr(&temp, "rssi"), json!(-67));
    assert_eq!(x.state(&x.find("sensor", "bthome-3c2ef5a1b2c3-humidity")).state, "45.67");
    assert_eq!(x.state(&x.find("sensor", "bthome-3c2ef5a1b2c3-battery")).state, "90");

    // Same packet id again (another proxy, or a repeat): ignored. A new one updates.
    h.proxy.advertise(0x3C2EF5A1B2C3, -80, &bthome_adv("SBHT-003C", &[0x40, 0x00, 0x01, 0x45, 0x00, 0x01]));
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.state(&temp).state, "21.5");
    h.proxy.advertise(0x3C2EF5A1B2C3, -66, &bthome_adv("SBHT-003C", &[0x40, 0x00, 0x02, 0x45, 0x00, 0x01]));
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.state(&temp).state, "25.6");

    // A button: press fires an event, window sensor becomes a binary sensor.
    h.proxy.advertise(0xA4C138000001, -50, &bthome_adv("BLU Button", &[0x44, 0x00, 0x09, 0x2D, 0x01, 0x3A, 0x01]));
    x.advance(Duration::from_secs(1)).unwrap();
    assert!(x.host().fired.iter().any(|(t, d)| t == "esphome_native_ble_button"
        && d["event"] == "press"
        && d["address"] == "A4:C1:38:00:00:01"));
    assert_eq!(x.state(&x.find("binary_sensor", "bthome-a4c138000001-window")).state, "on");

    // Encrypted BTHome (no bindkey) and non-BTHome adverts are ignored.
    let before = x.entity_ids().len();
    h.proxy.advertise(0x010203040506, -70, &bthome_adv("Enc", &[0x45, 0xAA, 0xBB, 0xCC]));
    h.proxy.advertise(0x010203040507, -70, &[0x02, 0x01, 0x06, 0x03, 0xFF, 0x4C, 0x00]);
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.entity_ids().len(), before);

    // Out of range for 15 minutes: unavailable (it sends on a timer: device info 0x40, not
    // 0x44, which marks devices that send only when something happens).
    x.advance(Duration::from_secs(16 * 60)).unwrap();
    assert_eq!(x.state(&temp).state, "unavailable");
}

#[test]
fn encrypted_bthome_and_dimmers_through_the_bluetooth_proxy() {
    // bthome.io's encryption example: 25.06 °C and 50.55 %, counter 0x00112233.
    const MAC: &str = "54:48:E6:8F:80:A5";
    let sealed = [0x41, 0xE4, 0x45, 0xF3, 0xC9, 0x96, 0x2B, 0x33, 0x22, 0x11, 0x00, 0x6C, 0x7C, 0x45, 0x19];
    let h = home();
    let mut x = running(&h);
    h.proxy.advertise(0x5448E68F80A5, -60, &bthome_adv("ATC_8F80A5", &sealed));
    x.advance(Duration::from_secs(1)).unwrap();
    assert!(x.host().logs.iter().any(|(_, m)| m.contains(MAC) && m.contains("add its bindkey")), "{:?}", x.host().logs);
    assert!(!x.entity_ids().iter().any(|e| x.state(e).unique_id.starts_with("bthome-")));

    let h = home();
    let mut x = start(
        &h,
        json!({
            "api_keys": [{ "device": "ratgdov25i-1a2b3c", "key": KEY_B64 }],
            "bluetooth_bindkeys": [{ "address": MAC, "bindkey": "231d39c1d7cc1ab1aee224cd096db932", "name": "Hallway" }],
        }),
    );
    h.proxy.advertise(0x5448E68F80A5, -60, &bthome_adv("ATC_8F80A5", &sealed));
    // A dimmer turned three steps right.
    h.proxy.advertise(0xA4C138000002, -55, &bthome_adv("BLU RC", &[0x44, 0x00, 0x05, 0x3C, 0x02, 0x03]));
    x.advance(Duration::from_secs(1)).unwrap();
    let t = x.find("sensor", "bthome-5448e68f80a5-temperature");
    assert_eq!(x.state(&t).state, "25.06");
    assert_eq!(x.state(&x.find("sensor", "bthome-5448e68f80a5-humidity")).state, "50.55");
    assert!(
        x.host().fired.iter().any(|(t, d)| t == "esphome_native_ble_button"
            && d["button"] == "dimmer"
            && d["event"] == "rotate_right"
            && d["steps"] == 3),
        "{:?}",
        x.host().fired
    );
}

/// Raw advertisement data: a name, then MiBeacon service data or manufacturer data.
fn raw_adv(name: &str, service_data: Option<&[u8]>, manufacturer: Option<(u16, &[u8])>) -> Vec<u8> {
    let mut d = vec![0x02, 0x01, 0x06, (name.len() + 1) as u8, 0x09];
    d.extend(name.as_bytes());
    if let Some(sd) = service_data {
        d.extend([(sd.len() + 3) as u8, 0x16, 0x95, 0xFE]);
        d.extend(sd);
    }
    if let Some((company, md)) = manufacturer {
        d.extend([(md.len() + 3) as u8, 0xFF]);
        d.extend(company.to_le_bytes());
        d.extend(md);
    }
    d
}

#[test]
fn xiaomi_and_govee_sensors_through_the_bluetooth_proxy() {
    use runewatt_harness::fakes::ble_sensors::{
        ENCRYPTED, ENCRYPTED_MAC, KEY, mibeacon, object, packed, sensorpush_htw_data,
    };
    let h = home();
    let mut x = start(
        &h,
        json!({
            "api_keys": [{ "device": "ratgdov25i-1a2b3c", "key": KEY_B64 }],
            "bluetooth_bindkeys": [{ "address": ENCRYPTED_MAC, "bindkey": KEY }],
        }),
    );

    // A Mi thermometer (23.4 °C, 56.7 %, battery 87) and a Govee H5075 (21.4 °C, 45.5 %, 76).
    let thermo = "A4:C1:38:1A:2B:3C";
    let sd = mibeacon(thermo, 0x01AA, 1, &[object(0x100D, &[0xEA, 0x00, 0x37, 0x02]), object(0x100A, &[87])].concat());
    h.proxy.advertise(0xA4C1381A2B3C, -61, &raw_adv("MJ_HT_V1", Some(&sd), None));
    let p = packed(214, 455);
    h.proxy.advertise(
        0xA4C138778899,
        -72,
        &raw_adv("GVH5075_8899", None, Some((0xEC88, &[0, p[0], p[1], p[2], 76, 0]))),
    );
    // An Inkbird IBS-TH: 22.54 °C where the company id goes.
    h.proxy.advertise(0x494206001122, -77, &raw_adv("sps", None, Some((0x08CE, &[0x66, 0x12, 0, 0, 0, 77, 0]))));
    // A SensorPush HT.w with no name, known by the 128-bit service it lists (little-endian).
    let (company, md) = sensorpush_htw_data(21.5, 40.0);
    let mut sp = raw_adv("", None, Some((company, &md)));
    sp.extend([17, 0x07]);
    sp.extend([0xb0, 0x0a, 0x09, 0xec, 0xd7, 0x9d, 0xb8, 0x93, 0xba, 0x42, 0xd6, 0x11, 0x00, 0x00, 0x09, 0xef]);
    h.proxy.advertise(0xC00000000CA1, -70, &sp);
    // An encrypted LYWSD03MMC, opened with its bindkey.
    h.proxy.advertise(0xA4C1385D6E7F, -65, &raw_adv("LYWSD03MMC", Some(&ENCRYPTED), None));
    x.advance(Duration::from_secs(1)).unwrap();

    let t = x.find("sensor", "ble-a4c1381a2b3c-temperature");
    assert_eq!(t, "sensor.xiaomi_thermometer_2b3c_temperature");
    assert_eq!(x.state(&t).state, "23.4");
    assert_eq!(x.attr(&t, "rssi"), json!(-61));
    assert_eq!(x.attr(&t, "via"), json!("Living Room Proxy"));
    assert_eq!(x.state(&x.find("sensor", "ble-a4c1381a2b3c-battery")).state, "87");
    let g = x.find("sensor", "ble-a4c138778899-temperature");
    assert_eq!(g, "sensor.govee_h5075_8899_temperature");
    assert_eq!(x.state(&g).state, "21.4");
    assert_eq!(x.state(&x.find("sensor", "ble-a4c138778899-humidity")).state, "45.5");
    assert_eq!(x.state(&x.find("sensor", "ble-494206001122-temperature")).state, "22.54");
    assert_eq!(x.state(&x.find("sensor", "ble-c00000000ca1-humidity")).state, "40");
    assert_eq!(x.state(&x.find("sensor", "ble-a4c1385d6e7f-temperature")).state, "21.5");
    assert_eq!(x.state(&x.find("sensor", "ble-a4c1385d6e7f-humidity")).state, "48");

    // The same packet through the proxy again changes nothing; a new one does.
    let again = mibeacon(thermo, 0x01AA, 1, &object(0x1004, &[0x00, 0x00]));
    h.proxy.advertise(0xA4C1381A2B3C, -61, &raw_adv("MJ_HT_V1", Some(&again), None));
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.state(&t).state, "23.4");
    let next = mibeacon(thermo, 0x01AA, 2, &object(0x1004, &[0xDC, 0x00]));
    h.proxy.advertise(0xA4C1381A2B3C, -61, &raw_adv("MJ_HT_V1", Some(&next), None));
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.state(&t).state, "22");

    // An hour without a reading: unavailable.
    x.advance(Duration::from_secs(61 * 60)).unwrap();
    assert_eq!(x.state(&g).state, "unavailable");
}

#[test]
fn encrypted_xiaomi_without_a_bindkey_says_so() {
    use runewatt_harness::fakes::ble_sensors::ENCRYPTED;
    let h = home();
    let mut x = running(&h);
    h.proxy.advertise(0xA4C1385D6E7F, -65, &raw_adv("LYWSD03MMC", Some(&ENCRYPTED), None));
    x.advance(Duration::from_secs(1)).unwrap();
    assert!(!x.entity_ids().iter().any(|e| x.state(e).unique_id.starts_with("ble-")));
    assert!(x.host().logs.iter().any(|(_, m)| m.contains("A4:C1:38:5D:6E:7F") && m.contains("add its bindkey")));

    let short = json!({ "bluetooth_bindkeys": [{ "address": "A4:C1:38:5D:6E:7F", "bindkey": "1234" }] });
    let bad = Harness::new("esphome").config(short).net(net(&h)).build();
    assert!(bad.err().expect("refused").to_string().contains("config rejected"));
    let mut bad =
        Harness::new("esphome").config(json!({ "bindkeys": ["A4:C1:38:5D:6E:7F 1234"] })).net(net(&h)).build().unwrap();
    assert!(bad.init().unwrap_err().contains("32 hex digits"));
}

/// Settings saved by versions before the list: bindkeys as text, a line per sensor. They
/// still work, alongside the list, which wins for an address in both.
#[test]
fn older_bindkey_lines_still_work() {
    use runewatt_harness::fakes::ble_sensors::{ENCRYPTED, ENCRYPTED_MAC, KEY};
    const WRONG: &str = "00112233445566778899aabbccddeeff";
    let opened = |config: Value| {
        let h = home();
        let mut x = start(&h, config);
        h.proxy.advertise(0xA4C1385D6E7F, -65, &raw_adv("LYWSD03MMC", Some(&ENCRYPTED), None));
        x.advance(Duration::from_secs(1)).unwrap();
        x.entity_ids().iter().any(|e| x.state(e).unique_id == "ble-a4c1385d6e7f-temperature")
    };
    let keys = |older: &str, list: &str| {
        json!({
            "api_keys": [{ "device": "ratgdov25i-1a2b3c", "key": KEY_B64 }],
            "bindkeys": [format!("{ENCRYPTED_MAC} {older}")],
            "bluetooth_bindkeys": [{ "address": ENCRYPTED_MAC, "bindkey": list }],
        })
    };
    assert!(opened(json!({
        "api_keys": [{ "device": "ratgdov25i-1a2b3c", "key": KEY_B64 }],
        "bindkeys": [format!("{ENCRYPTED_MAC} {KEY}")],
    })));
    assert!(opened(keys(WRONG, KEY)));
    assert!(!opened(keys(KEY, WRONG)));
}

// ------------------------------------------------------------------ TECHO5 ----

const SHOW_IP: &str = "192.168.1.90";
const S: &str = "AA:BB:CC:00:11:22";

fn show(dev: &Device, config: Value) -> Harness {
    show_with(dev, config, |b| b)
}

fn show_with(dev: &Device, config: Value, f: impl FnOnce(Builder) -> Builder) -> Harness {
    let net = FakeNet::new().mdns(dev.mdns(SHOW_IP)).tcp(SHOW_IP, 6053, dev.session());
    let mut x = f(Harness::new("esphome").config(config).net(net)).build().unwrap();
    x.init().unwrap();
    x
}

fn kv(k: &str, v: &str) -> fakes::esphome::Fields {
    [(1, F::S(k.into())), (2, F::S(v.into()))].into_iter().collect()
}

#[test]
fn techo5_settings_speaker_firmware_and_button() {
    let dev = Device::techo5();
    let mut x = show(&dev, json!({}));
    assert!(x.timer_errors.is_empty(), "{:?}", x.timer_errors);

    let timeout = x.find("select", &uid(S, "select", 0x5001));
    assert_eq!(x.state(&timeout).state, "1 min");
    assert_eq!(x.attr(&timeout, "options"), json!(["30 s", "1 min", "5 min"]));
    x.call("select.select_option", &[&timeout], json!({ "option": "5 min" })).unwrap();
    assert_eq!(dev.last_command(54).unwrap().s(2), "5 min");
    assert_eq!(x.state(&timeout).state, "5 min");
    x.call("select.select_next", &[&timeout], json!({})).unwrap();
    assert_eq!(x.state(&timeout).state, "30 s", "wraps around");
    x.call("select.select_previous", &[&timeout], json!({ "cycle": false })).unwrap();
    assert_eq!(x.state(&timeout).state, "30 s", "stays at the first without cycle");
    assert!(x.call("select.select_option", &[&timeout], json!({ "option": "forever" })).is_err());

    let greeting = x.find("text", &uid(S, "text", 0x5002));
    assert_eq!(x.state(&greeting).state, "Hello");
    assert_eq!((x.attr(&greeting, "min"), x.attr(&greeting, "max")), (json!(1), json!(32)));
    x.call("text.set_value", &[&greeting], json!({ "value": "Good morning" })).unwrap();
    assert_eq!(x.state(&greeting).state, "Good morning");
    assert!(x.call("text.set_value", &[&greeting], json!({ "value": "x".repeat(33) })).is_err());

    let speaker = x.find("media_player", &uid(S, "media_player", 0x5003));
    assert_eq!(x.state(&speaker).state, "idle");
    assert_eq!(x.attr(&speaker, "volume_level"), json!(0.5));
    x.call("media_player.volume_set", &[&speaker], json!({ "volume_level": 0.0 })).unwrap();
    let c = dev.last_command(65).unwrap();
    assert!(c.b(4) && c.0.contains_key(&5) && c.f(5) == 0.0, "a volume of zero is sent: {c:?}");
    assert_eq!(x.attr(&speaker, "volume_level"), json!(0.0));
    x.call("media_player.media_play", &[&speaker], json!({})).unwrap();
    assert_eq!(x.state(&speaker).state, "playing");
    x.call("media_player.volume_mute", &[&speaker], json!({ "is_volume_muted": true })).unwrap();
    assert_eq!(dev.last_command(65).unwrap().u(3), 3);
    assert_eq!(x.attr(&speaker, "is_volume_muted"), json!(true));
    let url = "http://192.168.1.5/doorbell.mp3";
    x.call("media_player.play_media", &[&speaker], json!({ "media_content_id": url, "announce": true })).unwrap();
    let c = dev.last_command(65).unwrap();
    assert_eq!((c.b(6), c.s(7), c.b(8), c.b(9)), (true, url.to_string(), true, true));
    assert_eq!(x.state(&speaker).state, "playing", "announcing shows as playing");

    let firmware = x.find("update", &uid(S, "update", 0x5004));
    assert_eq!(x.state(&firmware).state, "on");
    assert_eq!(
        (x.attr(&firmware, "installed_version"), x.attr(&firmware, "latest_version")),
        (json!("v1.6.20"), json!("v1.6.21"))
    );
    x.call("update.install", &[&firmware], json!({})).unwrap();
    assert_eq!(dev.last_command(118).unwrap().u(2), 1);
    assert_eq!(x.attr(&firmware, "in_progress"), json!(true));

    let button = x.find("event", &uid(S, "event", 0x5005));
    assert_eq!(x.state(&button).state, "unknown");
    assert_eq!(x.attr(&button, "event_types"), json!(["press", "double_press"]));
    dev.fire_event(0x5005, "double_press");
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.attr(&button, "event_type"), json!("double_press"));
    let at = x.state(&button).state.clone();
    assert!(at.len() == 29 && at.ends_with("+00:00") && at.as_bytes()[10] == b'T', "RFC 3339: {at}");
}

#[test]
fn techo5_actions_are_services() {
    let dev = Device::techo5();
    let mut x = show(&dev, json!({}));
    let names: Vec<String> =
        x.host().services.iter().filter(|s| s.domain == "esphome_native").map(|s| s.service.clone()).collect();
    for s in ["kitchen_show_alarm_set", "kitchen_show_status", "kitchen_show_chime"] {
        assert!(names.iter().any(|n| n == s), "{s} in {names:?}");
    }
    let alarm = x.host().services.iter().find(|s| s.service == "kitchen_show_alarm_set").unwrap().clone();
    let schema: Value = serde_json::from_str(alarm.fields_schema.as_deref().unwrap()).unwrap();
    assert_eq!(schema["required"], json!(["time"]));
    assert_eq!(schema["properties"]["days"], json!({ "type": "array", "items": { "type": "integer" } }));

    let r = x
        .call(
            "esphome_native.kitchen_show_alarm_set",
            &[],
            json!({ "time": "07:30", "volume": 0.8, "days": [1, 2, -3] }),
        )
        .unwrap();
    assert_eq!(r, None);
    let c = dev.last_command(42).unwrap();
    assert_eq!(c.u(1), 0x5006);
    assert_ne!(c.u(3), 0, "a call id, since it answers");
    let args = c.msgs(2);
    assert_eq!(args.len(), 4, "one per listed argument, in order");
    assert_eq!(args[0].s(4), "07:30");
    assert!(!args[1].b(1), "an absent bool is false");
    assert!((args[2].f(3) - 0.8).abs() < 1e-6);
    let zz = |v: u64| ((v >> 1) as i64) ^ -((v & 1) as i64);
    assert_eq!(args[3].us(7).into_iter().map(zz).collect::<Vec<_>>(), vec![1, 2, -3]);

    let err = x.call("esphome_native.kitchen_show_alarm_set", &[], json!({ "volume": 1 })).unwrap_err();
    assert!(err.contains("needs time"), "{err}");

    let r = x.call("esphome_native.kitchen_show_status", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "args": 0 })), "the device's answer comes back");

    x.call("esphome_native.kitchen_show_chime", &[], json!({})).unwrap();
    assert_eq!(dev.last_command(42).unwrap().u(3), 0, "an action that doesn't answer gets no call id");
}

#[test]
fn techo5_follows_runewatt_states() {
    let dev = Device::techo5();
    let mut x = Harness::new("esphome")
        .config(json!({}))
        .net(FakeNet::new().mdns(dev.mdns(SHOW_IP)).tcp(SHOW_IP, 6053, dev.session()))
        .build()
        .unwrap();
    x.set_foreign("weather.home", "sunny", json!({ "temperature": 21.5, "friendly_name": "Home" })).unwrap();
    x.set_foreign("input_select.scene", "Day", json!({ "options": ["Day", "Night", "Kid's room"] })).unwrap();
    x.set_foreign("sun.sun", "above_horizon", json!({})).unwrap();
    x.init().unwrap();
    x.advance(Duration::from_secs(1)).unwrap();
    let sent = dev.ha_states();
    let has = |e: &str, s: &str, a: &str| sent.iter().any(|x| (x.0.as_str(), x.1.as_str(), x.2.as_str()) == (e, s, a));
    assert!(has("weather.home", "sunny", ""), "{sent:?}");
    assert!(has("weather.home", "21.5", "temperature"), "{sent:?}");
    assert!(
        has("input_select.scene", r#"['Day', 'Night', "Kid's room"]"#, "options"),
        "as Python writes a list: {sent:?}"
    );
    assert!(has("sun.sun", "above_horizon", ""), "{sent:?}");
    let before = sent.len();

    x.set_foreign("weather.home", "rainy", json!({ "temperature": 21.5, "friendly_name": "Home" })).unwrap();
    x.set_foreign("sun.sun", "below_horizon", json!({})).unwrap();
    x.advance(Duration::from_secs(1)).unwrap();
    let sent = dev.ha_states();
    assert_eq!(
        sent[before..],
        [("weather.home".into(), "rainy".into(), String::new())],
        "only what changed, once means once"
    );
}

#[test]
fn techo5_runs_runewatt_actions_when_allowed() {
    let dev = Device::techo5();
    let mut x = show(&dev, json!({ "allow_actions": ["kitchen-show"] }));
    let request = |service: &str, data: Vec<(&str, &str)>, templates: Vec<(&str, &str)>, call_id: u64| {
        let mut f: fakes::esphome::Fields = [(1, F::S(service.into())), (6, F::U(call_id))].into();
        f.insert(2, F::M(data.into_iter().map(|(k, v)| kv(k, v)).collect()));
        f.insert(3, F::M(templates.into_iter().map(|(k, v)| kv(k, v)).collect()));
        f
    };
    dev.ha_action(request("light.turn_on", vec![("entity_id", "light.porch")], vec![("brightness", "{{ 128 }}")], 7));
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(
        x.outbound_calls(),
        vec![("light.turn_on".to_string(), vec!["light.porch".to_string()], json!({ "brightness": 128 }))]
    );
    let r = dev.ha_replies();
    assert_eq!((r[0].u(1), r[0].b(2)), (7, true));

    // A real template is refused, saying why.
    let finder = "{% for s in states.timer_list %}{{ s.entity_id }}{% endfor %}";
    dev.ha_action(request("timer_list.add", vec![], vec![("entity_id", finder)], 8));
    x.advance(Duration::from_secs(1)).unwrap();
    let r = dev.ha_replies();
    assert_eq!((r[1].u(1), r[1].b(2)), (8, false));
    assert!(r[1].s(3).contains("template"), "{:?}", r[1].s(3));
    assert_eq!(x.outbound_calls().len(), 1);

    // Its own speaker: carried out here, since the host won't take a call back into the plugin.
    let speaker = x.find("media_player", &uid(S, "media_player", 0x5003));
    dev.ha_action(request(
        "media_player.volume_set",
        vec![("entity_id", &speaker)],
        vec![("volume_level", "{{ 0.3 }}")],
        0,
    ));
    x.advance(Duration::from_secs(1)).unwrap();
    assert!((dev.last_command(65).unwrap().f(5) - 0.3).abs() < 1e-6);
    assert_eq!(x.outbound_calls().len(), 1);

    // Events: only esphome.*, with the device's id.
    let mut ev = request("esphome.techo5_gesture", vec![("gesture", "swipe_left")], vec![], 0);
    ev.insert(5, F::B(true));
    dev.ha_action(ev);
    let mut other = request("call_service", vec![], vec![], 0);
    other.insert(5, F::B(true));
    dev.ha_action(other);
    x.advance(Duration::from_secs(1)).unwrap();
    let fired: Vec<_> = x.host().fired.iter().filter(|(t, _)| t.starts_with("esphome")).cloned().collect();
    assert_eq!(
        fired,
        vec![(
            "esphome.techo5_gesture".to_string(),
            json!({ "gesture": "swipe_left", "device_id": "esphome:aa:bb:cc:00:11:22" })
        )]
    );
}

#[test]
fn techo5_actions_need_allowing() {
    let dev = Device::techo5();
    let mut x = show(&dev, json!({}));
    dev.ha_action([(1, F::S("script.bedtime".into())), (6, F::U(3))].into());
    x.advance(Duration::from_secs(1)).unwrap();
    assert!(x.outbound_calls().is_empty());
    let r = dev.ha_replies();
    assert_eq!((r[0].u(1), r[0].b(2)), (3, false));
    assert!(
        x.host().logs.iter().any(|(_, m)| m.contains("asked to run script.bedtime") && m.contains("kitchen-show")),
        "{:?}",
        x.host().logs
    );
}

#[test]
fn techo5_waiting_to_be_added() {
    // Left alone unless asked to add it: Home Assistant may be about to.
    let dev = Device::techo5_waiting();
    let x = show(&dev, json!({}));
    assert!(x.host().logs.iter().any(|(_, m)| m.contains("waiting to be added")), "{:?}", x.host().logs);
    assert!(dev.0.lock().unwrap().key_set.is_none());
    assert!(!x.entity_ids().iter().any(|e| e.starts_with("select.")));

    let dev = Device::techo5_waiting();
    let mut x = show(&dev, json!({ "adopt": true }));
    x.advance(Duration::from_secs(1)).unwrap();
    let key = dev.0.lock().unwrap().key_set.clone().expect("it was given a key");
    assert_eq!(key.len(), 44);
    assert!(!dev.0.lock().unwrap().provisioning);
    let timeout = x.find("select", &uid(S, "select", 0x5001));
    assert_eq!(x.state(&timeout).state, "1 min", "connected again with the new key");
    let stored: Value = serde_json::from_slice(&x.host().storage["adopted"]).unwrap();
    assert_eq!(stored, json!({ "kitchen-show": key }));

    // After a restart it still knows the key.
    x.restart().unwrap();
    x.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(x.state(&timeout).state, "1 min");
    assert_eq!(dev.0.lock().unwrap().handshake_failures, 0);
}

#[test]
fn techo5_states_without_the_grant() {
    let dev = Device::techo5();
    let mut x = show_with(&dev, json!({}), |b| b.revoke("entities:read:*"));
    x.advance(Duration::from_secs(1)).unwrap();
    assert!(dev.ha_states().is_empty());
    assert!(x.timer_errors.is_empty(), "{:?}", x.timer_errors);
    assert!(x.host().logs.iter().any(|(_, m)| m.contains("may not read")), "{:?}", x.host().logs);
}
