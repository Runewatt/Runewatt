use runewatt_harness::fakes::switchbot::{GATT, RX, TX, bot, contact, curtain, device, meter};
use runewatt_harness::*;
use std::time::Duration;

const METER: &str = "C1:00:00:00:00:01";
const DOOR: &str = "C1:00:00:00:00:02";
const BOT: &str = "C1:00:00:00:00:03";
const CURTAIN: &str = "C1:00:00:00:00:04";
const OTHER: &str = "C1:00:00:00:00:05";

fn uid(addr: &str, key: &str) -> String {
    format!("switchbot-{}-{key}", addr.replace(':', "").to_lowercase())
}

fn started(air: &FakeBle) -> Harness {
    let mut h = Harness::new("switchbot").config(json!({})).ble(air).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn hears_meters_and_sensors() {
    let air = FakeBle::new();
    air.advertise(meter(METER, -3.5, 61, 90));
    air.advertise(contact(DOOR, true, false, 80));
    let mut h = started(&air);
    let t = h.find("sensor", &uid(METER, "temperature"));
    assert_eq!(t, "sensor.switchbot_meter_0001_temperature");
    assert_eq!(h.state(&t).state, "-3.5");
    assert_eq!(h.state(&h.find("sensor", &uid(METER, "humidity"))).state, "61");
    assert_eq!(h.state(&h.find("sensor", &uid(METER, "battery"))).state, "90");
    let door = h.find("binary_sensor", &uid(DOOR, "door"));
    assert_eq!(h.state(&door).state, "on");
    assert_eq!(h.state(&h.find("binary_sensor", &uid(DOOR, "motion"))).state, "off");

    air.advertise(contact(DOOR, false, true, 80));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&door).state, "off");
    assert_eq!(h.state(&h.find("binary_sensor", &uid(DOOR, "motion"))).state, "on");

    // An hour without a word: unavailable.
    h.advance(Duration::from_secs(61 * 60)).unwrap();
    assert_eq!(h.state(&t).state, "unavailable");
}

#[test]
fn bots_switch_and_press() {
    let air = FakeBle::new();
    let (sw, press) = (device(1), device(1));
    air.peripheral(BOT, sw.clone()).peripheral(OTHER, press.clone());
    air.advertise(bot(BOT, true, false, 95));
    air.advertise(bot(OTHER, false, false, 95));
    let mut h = started(&air);
    let s = h.find("switch", &uid(BOT, "switch"));
    assert_eq!(h.state(&s).state, "off");
    h.call("switch.turn_on", &[&s], json!({})).unwrap();
    assert_eq!(sw.written(GATT, TX), Some(vec![0x57, 0x01, 0x01]));
    assert_eq!(h.state(&s).state, "on");
    // One connection per command, closed after.
    assert_eq!(sw.state().connects, 1);
    assert!(!sw.state().connected);
    h.call("switch.toggle", &[&s], json!({})).unwrap();
    assert_eq!(sw.written(GATT, TX), Some(vec![0x57, 0x01, 0x02]));
    assert_eq!(h.state(&s).state, "off");
    // Someone pressed it by hand.
    air.advertise(bot(BOT, true, true, 94));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&s).state, "on");

    let b = h.find("button", &uid(OTHER, "press"));
    h.call("button.press", &[&b], json!({})).unwrap();
    assert_eq!(press.written(GATT, TX), Some(vec![0x57, 0x01, 0x00]));
    assert!(h.call("switch.turn_on", &[&b], json!({})).is_err());
}

#[test]
fn curtains_move() {
    let air = FakeBle::new();
    let c = device(1);
    air.peripheral(CURTAIN, c.clone());
    air.advertise(curtain(CURTAIN, 100, false, 70));
    let mut h = started(&air);
    let cover = h.find("cover", &uid(CURTAIN, "cover"));
    assert_eq!(h.state(&cover).state, "open");
    assert_eq!(h.attr(&cover, "current_position"), json!(100));
    assert_eq!(h.state(&cover).supported_features, 15);

    h.call("cover.set_cover_position", &[&cover], json!({ "position": 25 })).unwrap();
    assert_eq!(c.written(GATT, TX), Some(vec![0x57, 0x0f, 0x45, 0x01, 0x05, 0xff, 75]));
    assert_eq!(h.state(&cover).state, "closing");
    air.advertise(curtain(CURTAIN, 60, true, 70));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&cover).state, "closing");
    assert_eq!(h.attr(&cover, "current_position"), json!(60));
    air.advertise(curtain(CURTAIN, 25, false, 70));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&cover).state, "open");
    assert_eq!(h.attr(&cover, "current_position"), json!(25));

    h.call("cover.stop_cover", &[&cover], json!({})).unwrap();
    assert_eq!(c.written(GATT, TX), Some(vec![0x57, 0x0f, 0x45, 0x00, 0x01]));
    h.call("cover.close_cover", &[&cover], json!({})).unwrap();
    assert_eq!(c.written(GATT, TX), Some(vec![0x57, 0x0f, 0x45, 0x01, 0x05, 0xff, 100]));
    air.advertise(curtain(CURTAIN, 0, false, 70));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&cover).state, "closed");
}

#[test]
fn devices_that_dont_answer_or_have_a_password() {
    let air = FakeBle::new();
    let (gone, locked) = (device(1), device(5));
    gone.state().reachable = false;
    air.peripheral(BOT, gone).peripheral(OTHER, locked.clone());
    air.advertise(bot(BOT, true, false, 95));
    air.advertise(bot(OTHER, true, false, 95));
    let mut h = started(&air);
    let s = h.find("switch", &uid(BOT, "switch"));
    assert!(h.call("switch.turn_on", &[&s], json!({})).is_err());
    assert_eq!(h.state(&s).state, "off");
    let l = h.find("switch", &uid(OTHER, "switch"));
    let e = h.call("switch.turn_on", &[&l], json!({})).unwrap_err();
    assert!(e.contains("password"), "{e}");
    assert_eq!(h.state(&l).state, "off");
    // The answer came on the notify characteristic.
    assert!(locked.state().values.contains_key(&(full_uuid(GATT).unwrap(), full_uuid(RX).unwrap())));
}
