//! The HomeKit bridge, driven end to end by the HomeKit *controller* plugin:
//! two plugins, two harnesses, talking HAP through the host's listener and
//! mDNS announcement (the controller plays the iPhone).

use runewatt_harness::Inbound;
use runewatt_harness::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RUNEWATT_IP: &str = "192.168.1.2";
const PHONE_IP: &str = "192.168.1.60";

type Shared = Arc<Mutex<Harness>>;

fn bridge() -> (Shared, Inbound) {
    bridge_with(json!({
        "name": "Runewatt Bridge",
        "accessories": [
            { "entity": "light.kitchen" },
            { "entity": "switch.coffee", "type": "outlet", "name": "Coffee Maker" },
            { "entity": "lock.front_door", "type": "auto" },
            { "entity": "cover.garage_door" },
            { "entity": "cover.office_blind" },
            { "entity": "sensor.porch_temperature" },
            { "entity": "binary_sensor.back_door" },
            { "entity": "climate.hallway" },
            { "entity": "fan.attic" },
            { "entity": "sensor.wifi_signal" }
        ]
    }))
}

fn bridge_with(config: Value) -> (Shared, Inbound) {
    let net = FakeNet::new();
    let inbound = net.inbound();
    let mut b = Harness::new("homekit-bridge").config(config).net(net).self_ip(RUNEWATT_IP).build().unwrap();
    // Entities owned by other integrations (Hue, Z-Wave, ecobee ...).
    b.set_foreign(
        "light.kitchen",
        "on",
        json!({ "friendly_name": "Kitchen", "brightness": 128, "supported_color_modes": ["brightness"] }),
    )
    .unwrap();
    b.set_foreign("switch.coffee", "off", json!({})).unwrap();
    b.set_foreign("lock.front_door", "locked", json!({ "friendly_name": "Front Door" })).unwrap();
    b.set_foreign("cover.garage_door", "closed", json!({ "friendly_name": "Garage Door", "device_class": "garage" }))
        .unwrap();
    b.set_foreign("cover.office_blind", "open", json!({ "friendly_name": "Office Blind", "current_position": 60 }))
        .unwrap();
    b.set_foreign(
        "sensor.porch_temperature",
        "68",
        json!({ "friendly_name": "Porch", "unit_of_measurement": "°F", "device_class": "temperature" }),
    )
    .unwrap();
    b.set_foreign("binary_sensor.back_door", "off", json!({ "friendly_name": "Back Door", "device_class": "door" }))
        .unwrap();
    b.set_foreign(
        "climate.hallway",
        "heat",
        json!({ "friendly_name": "Hallway", "temperature": 70, "current_temperature": 68, "hvac_action": "heating", "temperature_unit": "°F" }),
    )
    .unwrap();
    b.set_foreign("fan.attic", "off", json!({ "friendly_name": "Attic Fan", "percentage": 0 })).unwrap();
    b.set_foreign("sensor.wifi_signal", "-61", json!({ "unit_of_measurement": "dBm" })).unwrap();
    b.init().unwrap();
    (Arc::new(Mutex::new(b)), inbound)
}

/// A controller ("the iPhone") on the same network, finding the bridge by its announcement.
fn phone(b: &Shared, inbound: &Inbound) -> Harness {
    let ad = inbound.advert("_hap._tcp.local.").expect("bridge announced itself");
    let port = ad.port;
    let bb = b.clone();
    let pump = move || {
        bb.lock().unwrap().poll_network().unwrap();
    };
    let net = FakeNet::new().mdns(ad).tcp(RUNEWATT_IP, port, inbound.bridge(port, PHONE_IP, pump));
    let mut p = Harness::new("homekit").net(net).build().unwrap();
    p.init().unwrap();
    p
}

/// What the bridge saved about each entity: its accessory id and what it shows it as.
fn saved(b: &Shared) -> Value {
    let st = b.lock().unwrap().host().storage["bridge"].clone();
    serde_json::from_slice(&st).unwrap()
}

fn info(b: &Shared) -> Value {
    b.lock().unwrap().call("homekit_bridge.pairing_info", &[], json!({})).unwrap().unwrap()
}

fn paired() -> (Shared, Inbound, Harness, String) {
    let (b, inbound) = bridge();
    let mut p = phone(&b, &inbound);
    let i = info(&b);
    let id = i["accessory_id"].as_str().unwrap().to_string();
    let r = p.call("hap_controller.pair", &[], json!({ "id": id, "setup_code": i["setup_code"] })).unwrap().unwrap();
    assert_eq!(r["entities"], json!(9), "{r}");
    (b, inbound, p, id.replace(':', ""))
}

fn uid(id: &str, aid: u64) -> String {
    // the controller's unique ids are "<accessory id>-<aid>-<service iid>"
    let mut colon = String::new();
    for (i, c) in id.chars().enumerate() {
        if i > 0 && i % 2 == 0 {
            colon.push(':');
        }
        colon.push(c);
    }
    format!("{colon}-{aid}-8")
}

#[test]
fn announces_itself_with_the_hosts_address() {
    let (b, inbound) = bridge();
    let ad = inbound.advert("_hap._tcp.local.").unwrap();
    assert_eq!(ad.addresses, vec![RUNEWATT_IP.to_string()]);
    assert_eq!(ad.port, 21070);
    let txt: std::collections::BTreeMap<_, _> = ad.txt.iter().cloned().collect();
    assert_eq!((txt["sf"].as_str(), txt["ci"].as_str(), txt["md"].as_str()), ("1", "2", "Runewatt Bridge"));
    assert!(ad.instance_name.starts_with("Runewatt Bridge "));
    let i = info(&b);
    let code = i["setup_code"].as_str().unwrap();
    assert!(code.len() == 10 && code.chars().filter(|c| *c == '-').count() == 2, "{code}");
    let uri = i["setup_uri"].as_str().unwrap();
    assert!(uri.starts_with("X-HM://") && uri.len() == 7 + 9 + 4, "{uri}");
    assert_eq!(i["accessories"], json!(9));
    let logs = b.lock().unwrap().host().logs.clone();
    assert!(logs.iter().any(|(_, m)| m.contains("sensor.wifi_signal: no HomeKit equivalent")));
    assert!(logs.iter().any(|(_, m)| m.contains("LISTENING hap on port 21070")));
}

#[test]
fn an_apple_controller_pairs_and_sees_runewatts_entities() {
    let (b, inbound, p, id) = paired();
    assert!(b.lock().unwrap().host().logs.iter().any(|(_, m)| m.contains(&format!("NEW INBOUND CLIENT {PHONE_IP}"))));
    assert_eq!(
        inbound.advert("_hap._tcp.local.").unwrap().txt.iter().find(|(k, _)| k == "sf").unwrap().1,
        "0",
        "no longer pairable"
    );
    assert!(
        b.lock().unwrap().host().lan.keystore["accessory"].key_pem.starts_with("ED25519-SEED:"),
        "bridge key stays in the host"
    );

    let aid_of = |entity: &str| -> u64 {
        let st = b.lock().unwrap().host().storage["bridge"].clone();
        let v: Value = serde_json::from_slice(&st).unwrap();
        v["aids"][entity].as_u64().unwrap()
    };
    let light = p.find("light", &uid(&id, aid_of("light.kitchen")));
    assert_eq!(light, "light.kitchen");
    assert_eq!((p.state(&light).state.as_str(), p.attr(&light, "brightness")), ("on", json!(128)));
    let coffee = p.find("switch", &uid(&id, aid_of("switch.coffee")));
    assert_eq!(coffee, "switch.coffee_maker");
    assert_eq!(p.state(&p.find("lock", &uid(&id, aid_of("lock.front_door")))).state, "locked");
    assert_eq!(p.state(&p.find("cover", &uid(&id, aid_of("cover.garage_door")))).state, "closed");
    let blind = p.find("cover", &uid(&id, aid_of("cover.office_blind")));
    assert_eq!(p.attr(&blind, "current_position"), json!(60));
    assert_eq!(
        p.state(&p.find("sensor", &uid(&id, aid_of("sensor.porch_temperature")))).state,
        "20",
        "68 °F shown as 20 °C"
    );
    assert_eq!(p.state(&p.find("binary_sensor", &uid(&id, aid_of("binary_sensor.back_door")))).state, "off");
    let t = p.find("climate", &uid(&id, aid_of("climate.hallway")));
    assert_eq!(
        (p.state(&t).state.as_str(), p.attr(&t, "temperature"), p.attr(&t, "current_temperature")),
        ("heat", json!(21.0), json!(20.0))
    );
    assert_eq!(p.attr(&t, "hvac_action"), "heating");
    assert_eq!(p.state(&p.find("fan", &uid(&id, aid_of("fan.attic")))).state, "off");
}

#[test]
fn apple_home_controls_become_runewatt_service_calls() {
    let (b, _inbound, mut p, _id) = paired();
    let last = |b: &Shared| b.lock().unwrap().outbound_calls().last().cloned().unwrap();
    p.call("light.turn_on", &["light.kitchen"], json!({ "brightness": 255 })).unwrap();
    assert_eq!(last(&b), ("light.turn_on".into(), vec!["light.kitchen".into()], json!({ "brightness_pct": 100.0 })));
    p.call("light.turn_off", &["light.kitchen"], json!({})).unwrap();
    assert_eq!(last(&b).0, "light.turn_off");
    p.call("switch.turn_on", &["switch.coffee_maker"], json!({})).unwrap();
    assert_eq!(last(&b), ("switch.turn_on".into(), vec!["switch.coffee".into()], json!({})));
    p.call("lock.unlock", &["lock.front_door"], json!({})).unwrap();
    assert_eq!(last(&b), ("lock.unlock".into(), vec!["lock.front_door".into()], json!({})));
    p.call("cover.open_cover", &["cover.garage_door"], json!({})).unwrap();
    assert_eq!(last(&b), ("cover.open_cover".into(), vec!["cover.garage_door".into()], json!({})));
    p.call("cover.set_cover_position", &["cover.office_blind"], json!({ "position": 25 })).unwrap();
    assert_eq!(last(&b).2, json!({ "position": 25.0 }));
    p.call("climate.set_temperature", &["climate.hallway"], json!({ "temperature": 22.5 })).unwrap();
    assert_eq!(
        last(&b),
        ("climate.set_temperature".into(), vec!["climate.hallway".into()], json!({ "temperature": 73.0 })),
        "°C from Apple, °F to the entity"
    );
    p.call("climate.set_hvac_mode", &["climate.hallway"], json!({ "hvac_mode": "cool" })).unwrap();
    assert_eq!(last(&b).2, json!({ "hvac_mode": "cool" }));
    p.call("fan.set_percentage", &["fan.attic_fan"], json!({ "percentage": 40 })).unwrap();
    assert_eq!(last(&b).0, "fan.set_percentage");
}

#[test]
fn runewatt_changes_reach_apple_home_live() {
    let (b, _inbound, mut p, _id) = paired();
    // Someone opens the back door and the garage starts opening (other integrations report it).
    {
        let mut h = b.lock().unwrap();
        h.set_foreign("binary_sensor.back_door", "on", json!({ "device_class": "door" })).unwrap();
        h.set_foreign("cover.garage_door", "opening", json!({ "device_class": "garage" })).unwrap();
        h.set_foreign("light.kitchen", "on", json!({ "brightness": 51, "supported_color_modes": ["brightness"] }))
            .unwrap();
    }
    p.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(p.state("binary_sensor.back_door").state, "on");
    assert_eq!(p.state("cover.garage_door").state, "opening");
    assert_eq!(p.attr("light.kitchen", "brightness"), json!(51));
    b.lock().unwrap().set_foreign("cover.garage_door", "open", json!({ "device_class": "garage" })).unwrap();
    p.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(p.state("cover.garage_door").state, "open");
}

#[test]
fn wrong_code_and_second_admin_are_refused() {
    let (b, inbound) = bridge();
    let mut p = phone(&b, &inbound);
    let id = info(&b)["accessory_id"].as_str().unwrap().to_string();
    let err = p.call("hap_controller.pair", &[], json!({ "id": id, "setup_code": "111-22-333" })).unwrap_err();
    assert!(err.contains("authentication failed"), "{err}");
    assert!(b.lock().unwrap().host().logs.iter().any(|(_, m)| m.contains("wrong setup code (1 failed)")));
    let code = info(&b)["setup_code"].clone();
    p.call("hap_controller.pair", &[], json!({ "id": id, "setup_code": code })).unwrap();

    // A second household member's phone can't do its own pair-setup (Apple shares access via /pairings instead).
    let mut other = phone(&b, &inbound);
    let err = other.call("hap_controller.pair", &[], json!({ "id": id, "setup_code": code })).unwrap_err();
    assert!(err.contains("already paired"), "{err}");
}

#[test]
fn unpair_and_restart() {
    let (b, inbound, mut p, id) = paired();
    let colon_id = info(&b)["accessory_id"].as_str().unwrap().to_string();
    // Bridge restart: same port, same pairing; the controller reconnects with pair-verify only.
    b.lock().unwrap().restart().unwrap();
    assert_eq!(inbound.advert("_hap._tcp.local.").unwrap().port, 21070);
    p.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(p.state("light.kitchen").state, "unavailable");
    p.advance(Duration::from_secs(31)).unwrap();
    assert_eq!(p.state("light.kitchen").state, "on", "{:?}", p.host().logs);
    let _ = id;

    p.call("hap_controller.unpair", &[], json!({ "id": colon_id })).unwrap();
    assert_eq!(info(&b)["paired"], json!(false));
    assert_eq!(
        inbound.advert("_hap._tcp.local.").unwrap().txt.iter().find(|(k, _)| k == "sf").unwrap().1,
        "1",
        "pairable again"
    );
}

/// Settings from 0.1, one `entity_id:type:Display Name` line per entity, still work, and an
/// entity also in the list takes the list's type and name.
#[test]
fn older_entity_lines_still_work() {
    let lines = json!([
        "light.kitchen",
        "switch.coffee:outlet:Coffee Maker",
        "lock.front_door",
        "cover.garage_door",
        "cover.office_blind",
        "sensor.porch_temperature",
        "binary_sensor.back_door",
        "climate.hallway",
        "fan.attic",
        "sensor.wifi_signal"
    ]);
    let (b, inbound) = bridge_with(json!({ "name": "Runewatt Bridge", "entities": lines }));
    assert_eq!(info(&b)["accessories"], json!(9));
    assert_eq!(saved(&b)["kinds"]["switch.coffee"], "outlet");
    let mut p = phone(&b, &inbound);
    let id = info(&b)["accessory_id"].as_str().unwrap().to_string();
    let r =
        p.call("hap_controller.pair", &[], json!({ "id": id, "setup_code": info(&b)["setup_code"] })).unwrap().unwrap();
    assert_eq!(r["entities"], json!(9), "{r}");
    let coffee = uid(&id.replace(':', ""), saved(&b)["aids"]["switch.coffee"].as_u64().unwrap());
    assert_eq!(p.find("switch", &coffee), "switch.coffee_maker");

    // Both: the list wins for the coffee maker, the lines still add the rest.
    let (b, _inbound) = bridge_with(json!({
        "entities": ["switch.coffee:outlet:Coffee Maker", "lock.front_door"],
        "accessories": [{ "entity": "switch.coffee", "type": "switch", "name": "Espresso" }, { "entity": "fan.attic" }]
    }));
    assert_eq!(info(&b)["accessories"], json!(3));
    let s = saved(&b);
    assert_eq!(
        (s["kinds"]["switch.coffee"].as_str(), s["kinds"]["lock.front_door"].as_str()),
        (Some("switch"), Some("lock"))
    );
    assert_eq!(s["kinds"]["fan.attic"], "fan");
}
