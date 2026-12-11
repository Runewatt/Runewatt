use runewatt_harness::fakes::hue::Bridge;
use runewatt_harness::*;
use runewatt_harness::{MdnsService, Trust};
use std::time::Duration;

const IP: &str = "192.168.1.30";
const KITCHEN: &str = "a1b2c3d4-0000-4000-8000-000000000001";
const HALL: &str = "a1b2c3d4-0000-4000-8000-000000000002";

fn groups(b: &Bridge) {
    b.0.lock().unwrap().resources.extend([
        json!({"id":"room-kitchen","type":"room","metadata":{"name":"Kitchen"},"children":[{"rid":"dev-0001","rtype":"device"}],"services":[{"rid":"group-kitchen","rtype":"grouped_light"}]}),
        json!({"id":"zone-downstairs","type":"zone","metadata":{"name":"Downstairs"},"children":[{"rid":"dev-0001","rtype":"device"},{"rid":"dev-0002","rtype":"device"}],"services":[{"rid":"group-downstairs","rtype":"grouped_light"}]}),
        json!({"id":"group-kitchen","type":"grouped_light","owner":{"rid":"room-kitchen","rtype":"room"},"on":{"on":true},"dimming":{"brightness":50.0},"color":{},"color_temperature":{}}),
        json!({"id":"group-downstairs","type":"grouped_light","owner":{"rid":"zone-downstairs","rtype":"zone"},"on":{"on":true},"dimming":{"brightness":50.0}}),
        json!({"id":"scene-evening","type":"scene","metadata":{"name":"Evening"},"group":{"rid":"room-kitchen","rtype":"room"},"status":{"active":"inactive"}}),
    ]);
}

#[test]
fn permissions_discovery_ambiguity_and_manual_ports_are_explained() {
    let b = Bridge::new();
    let mut h = Harness::new("hue").net(net(&b)).revoke("lan:discover:mdns:_hue._tcp.local.").build().unwrap();
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    let mut h = Harness::new("hue")
        .net(net(&b))
        .config(json!({"host":IP,"app_key":"valid-key"}))
        .revoke("lan:http:{config.host}")
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
    assert!(b.state().requests.is_empty());
    let mut h = Harness::new("hue")
        .net(net(&b).mdns(MdnsService {
            instance_name: "Second Hue".into(),
            service_type: "_hue._tcp.local.".into(),
            hostname: "second.local.".into(),
            addresses: vec!["192.168.1.31".into()],
            port: 443,
            txt: vec![],
        }))
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    assert!(h.attr(&h.find("sensor", "connection"), "error").as_str().unwrap().contains("2 Hue bridges"));
    b.0.lock().unwrap().keys.push("valid-key".into());
    let mut h = Harness::new("hue")
        .net(net(&b))
        .config(json!({"host":format!("{IP}:8443"),"app_key":"valid-key"}))
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

fn configured(b: &Bridge) -> Harness {
    b.0.lock().unwrap().keys.push("valid-key".into());
    let mut h = Harness::new("hue").net(net(b)).config(json!({"host":IP,"app_key":"valid-key"})).build().unwrap();
    h.init().unwrap();
    h
}

fn sensors(b: &Bridge) {
    groups(b);
    b.0.lock().unwrap().resources.extend([
        json!({"id":"dev-sensor","type":"device","metadata":{"name":"Hall sensor"},"product_data":{"manufacturer_name":"Signify","model_id":"SML001"}}),
        json!({"id":"motion","type":"motion","owner":{"rid":"dev-sensor","rtype":"device"},"enabled":true,"motion":{"motion_valid":true,"motion":false,"motion_report":{"motion":true,"changed":"2026-12-11T18:00:00Z"}}}),
        json!({"id":"temperature","type":"temperature","owner":{"rid":"dev-sensor","rtype":"device"},"enabled":true,"temperature":{"temperature_valid":true,"temperature":12,"temperature_report":{"temperature":21.7,"changed":"2026-12-11T18:00:00Z"}}}),
        json!({"id":"light-level","type":"light_level","owner":{"rid":"dev-sensor","rtype":"device"},"enabled":true,"light":{"light_level_valid":true,"light_level":1,"light_level_report":{"light_level":20001,"changed":"2026-12-11T18:00:00Z"}}}),
        json!({"id":"battery","type":"device_power","owner":{"rid":"dev-sensor","rtype":"device"},"power_state":{"battery_level":83,"battery_state":"normal"}}),
        json!({"id":"contact","type":"contact","owner":{"rid":"dev-sensor","rtype":"device"},"enabled":true,"contact_report":{"state":"contact","changed":"2026-12-11T18:00:00Z"}}),
        json!({"id":"tamper","type":"tamper","owner":{"rid":"dev-sensor","rtype":"device"},"tamper_reports":[{"source":"battery_door","state":"not_tampered","changed":"2026-12-11T18:00:00Z"}]}),
        json!({"id":"camera-motion","type":"camera_motion","owner":{"rid":"dev-sensor","rtype":"device"},"enabled":true,"motion":{"motion":false,"motion_valid":true}}),
        json!({"id":"group-motion","type":"grouped_motion","owner":{"rid":"room-kitchen","rtype":"room"},"enabled":true,"motion":{"motion_report":{"motion":false}}}),
        json!({"id":"group-light-level","type":"grouped_light_level","owner":{"rid":"room-kitchen","rtype":"room"},"enabled":true,"light":{"light_level_report":{"light_level":10001}}}),
        json!({"id":"sensor-connectivity","type":"zigbee_connectivity","owner":{"rid":"dev-sensor","rtype":"device"},"status":"connected"}),
    ]);
    b.set_resource("room-kitchen", |r| {
        r["children"].as_array_mut().unwrap().push(json!({"rid":"dev-sensor","rtype":"device"}));
    });
}

fn refresh(h: &mut Harness) {
    h.call("hue_bridge.test_connection", &[], json!({})).unwrap();
}

#[test]
fn sensor_reports_use_native_units_and_prefer_modern_values() {
    let b = Bridge::new();
    sensors(&b);
    let mut h = configured(&b);
    for (domain, id, state, class, unit) in [
        ("binary_sensor", "motion", "on", "motion", None),
        ("sensor", "temperature", "21.7", "temperature", Some("°C")),
        ("sensor", "light-level", "100", "illuminance", Some("lx")),
        ("sensor", "battery", "83", "battery", Some("%")),
        ("binary_sensor", "contact", "off", "opening", None),
        ("binary_sensor", "tamper", "off", "tamper", None),
        ("binary_sensor", "camera-motion", "off", "motion", None),
        ("binary_sensor", "group-motion", "off", "motion", None),
        ("sensor", "group-light-level", "10", "illuminance", Some("lx")),
    ] {
        let e = h.state(&h.find(domain, id));
        assert_eq!(e.state, state, "{id}");
        assert_eq!(e.device_class.as_deref(), Some(class));
        assert_eq!(e.unit.as_deref(), unit);
        assert!(e.device.is_some(), "{id} belongs to its Hue device or room");
    }
    assert_eq!(h.attr(&h.find("sensor", "light-level"), "light_level"), 20001);
    assert_eq!(h.state(&h.find("sensor", "temperature")).device, h.state(&h.find("binary_sensor", "motion")).device);
    assert_eq!(h.attr(&h.find("sensor", "connection"), "sensors"), 9);
    b.set_resource("temperature", |r| r["temperature"] = json!({"temperature":-5.5,"temperature_valid":true}));
    b.set_resource("motion", |r| r["motion"] = json!({"motion":false,"motion_valid":true}));
    b.set_resource("light-level", |r| r["light"] = json!({"light_level":0,"light_level_valid":true}));
    b.set_resource("contact", |r| r["contact_report"]["state"] = json!("no_contact"));
    b.set_resource("battery", |r| r["power_state"] = json!({"battery_level":0,"battery_state":"critical"}));
    b.set_resource("tamper", |r| {
        r["tamper_reports"].as_array_mut().unwrap().push(json!({"source":"other","state":"tampered"}));
    });
    h.advance(Duration::from_secs(5)).unwrap();
    for (domain, id, state) in [
        ("sensor", "temperature", "-5.5"),
        ("binary_sensor", "motion", "off"),
        ("sensor", "light-level", "0"),
        ("binary_sensor", "contact", "on"),
        ("sensor", "battery", "0"),
        ("binary_sensor", "tamper", "on"),
    ] {
        assert_eq!(h.state(&h.find(domain, id)).state, state);
    }
    assert_eq!(h.attr(&h.find("sensor", "battery"), "battery_state"), "critical");
    assert!(b.state().puts.is_empty(), "sensors are read-only");
}

#[test]
fn sensor_invalid_disabled_and_missing_values_never_become_observations() {
    let b = Bridge::new();
    sensors(&b);
    let mut h = configured(&b);
    for (id, field, value, domain) in [
        (
            "motion",
            "motion",
            json!({"motion":true,"motion_valid":false,"motion_report":{"motion":true}}),
            "binary_sensor",
        ),
        ("motion", "motion", json!({"motion":true,"motion_report":{"motion":"false"}}), "binary_sensor"),
        ("motion", "motion", json!(null), "binary_sensor"),
        ("temperature", "temperature", json!({"temperature":15,"temperature_report":{"temperature":"bad"}}), "sensor"),
        ("temperature", "temperature", json!({"temperature":15,"temperature_valid":false}), "sensor"),
        ("temperature", "temperature", json!({"temperature":-274}), "sensor"),
        ("light-level", "light", json!({"light_level":-1}), "sensor"),
        ("light-level", "light", json!({"light_level":65536}), "sensor"),
        ("light-level", "light", json!({"light_level":1.5}), "sensor"),
        ("light-level", "light", json!({"light_level":20001,"light_level_valid":false}), "sensor"),
        ("battery", "power_state", json!({"battery_level":101}), "sensor"),
        ("battery", "power_state", json!({"battery_level":null}), "sensor"),
        ("contact", "contact_report", json!({"state":"future-value"}), "binary_sensor"),
        ("tamper", "tamper_reports", json!([]), "binary_sensor"),
        ("tamper", "tamper_reports", json!([{"state":"not_tampered"},{"state":"future-value"}]), "binary_sensor"),
    ] {
        b.set_resource(id, |r| r[field] = value);
        refresh(&mut h);
        assert_eq!(h.state(&h.find(domain, id)).state, "unknown", "{id}");
        assert_eq!(h.state(&h.find("light", KITCHEN)).state, "on", "bad readings do not hide working lights");
    }
    b.set_resource("motion", |r| {
        r["motion"] = json!({"motion":true});
        r["enabled"] = json!(false);
    });
    refresh(&mut h);
    assert_eq!(h.state(&h.find("binary_sensor", "motion")).state, "unavailable");
    b.set_resource("motion", |r| r["enabled"] = json!(true));
    refresh(&mut h);
    assert_eq!(h.state(&h.find("binary_sensor", "motion")).state, "on");
}

#[test]
fn sensor_inventory_survives_outages_and_reconciles_metadata_and_deletion() {
    let b = Bridge::new();
    sensors(&b);
    let mut h = configured(&b);
    let temperature = h.find("sensor", "temperature");
    let motion = h.find("binary_sensor", "motion");
    b.set_resource("sensor-connectivity", |r| r["status"] = json!("disconnected"));
    refresh(&mut h);
    assert_eq!(h.state(&temperature).state, "unavailable");
    assert_eq!(h.state(&motion).state, "unavailable");
    assert_eq!(h.state(&h.find("light", KITCHEN)).state, "on");
    b.set_resource("sensor-connectivity", |r| r["status"] = json!("connected"));
    b.set_resource("dev-sensor", |r| r["metadata"]["name"] = json!("Entry sensor"));
    refresh(&mut h);
    assert_eq!(h.find("sensor", "temperature"), temperature);
    assert_eq!(h.state(&temperature).state, "21.7");
    assert_eq!(h.state(&temperature).device.as_deref(), Some("Entry sensor"));
    b.0.lock().unwrap().responses.insert("GET /clip/v2/resource".into(), (503, json!({})));
    h.restart().unwrap();
    assert_eq!(h.find("sensor", "temperature"), temperature);
    assert_eq!(h.state(&temperature).state, "unavailable");
    b.0.lock().unwrap().responses.clear();
    b.0.lock().unwrap().resources.retain(|r| r["id"] != "temperature");
    h.advance(Duration::from_secs(30)).unwrap();
    assert!(!h.entity_ids().contains(&temperature));
    assert_eq!(h.state(&motion).state, "on");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "sensors"), 8);
    let old_battery = h.find("sensor", "battery");
    b.set_resource("battery", |r| {
        r["type"] = json!("contact");
        r["contact_report"] = json!({"state":"no_contact"});
    });
    refresh(&mut h);
    assert!(!h.entity_ids().contains(&old_battery), "a reused ID does not leave a stale sensor in another domain");
    assert_eq!(h.state(&h.find("binary_sensor", "battery")).state, "on");
}

#[test]
fn sensor_owner_validation_preserves_inventory_until_a_complete_snapshot_arrives() {
    let b = Bridge::new();
    sensors(&b);
    let mut h = configured(&b);
    let ids = h.entity_ids();
    b.set_resource("temperature", |r| r["owner"]["rid"] = json!("missing-owner"));
    assert!(h.call("hue_bridge.test_connection", &[], json!({})).is_err());
    assert_eq!(h.entity_ids(), ids);
    assert_eq!(h.state(&h.find("sensor", "temperature")).state, "unavailable");
    b.set_resource("temperature", |r| r["owner"]["rid"] = json!("dev-sensor"));
    refresh(&mut h);
    assert_eq!(h.state(&h.find("sensor", "temperature")).state, "21.7");
}

#[test]
fn rooms_zones_and_scenes_use_their_own_resources_and_keep_names_current() {
    let b = Bridge::new();
    groups(&b);
    let mut h = configured(&b);
    let group = h.find("light", "group-kitchen");
    let zone = h.find("light", "group-downstairs");
    let scene = h.find("scene", "scene-evening");
    assert_eq!(h.attr(&group, "supported_color_modes"), json!(["color_temp", "xy"]));
    assert!(h.attr(&group, "xy_color").is_null(), "group capability objects do not contain a measured color");
    assert_eq!(h.attr(&scene, "friendly_name"), "Kitchen Evening");
    h.call("light.turn_on", &[&group], json!({"brightness_pct":20,"color_temp_kelvin":4000})).unwrap();
    assert_eq!(b.state().puts.last().unwrap().0, "group-kitchen");
    assert_eq!(b.state().puts.last().unwrap().1["color_temperature"]["mirek"], 250);
    h.call("light.turn_off", &[&zone], json!({})).unwrap();
    assert_eq!(h.state(&zone).state, "off");
    h.call("scene.turn_on", &[&scene], json!({"transition":2.5})).unwrap();
    assert_eq!(
        b.state().puts.last().unwrap(),
        &("scene-evening".into(), json!({"recall":{"action":"active","duration":2500}}))
    );
    assert_eq!(h.attr(&scene, "active"), "static");
    assert_eq!(h.state(&scene).state, "2026-12-11T18:00:00Z");
    b.0.lock().unwrap().resources.iter_mut().find(|r| r["id"] == "room-kitchen").unwrap()["metadata"]["name"] =
        json!("Cooking");
    h.call("hue_bridge.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.find("light", "group-kitchen"), group);
    assert_eq!(h.attr(&group, "friendly_name"), "Cooking");
    assert_eq!(h.find("scene", "scene-evening"), scene);
    assert_eq!(h.attr(&scene, "friendly_name"), "Cooking Evening");
}

#[test]
fn malformed_snapshots_preserve_inventory_and_valid_snapshots_remove_deleted_resources() {
    let b = Bridge::new();
    groups(&b);
    let mut h = configured(&b);
    let ids = h.entity_ids();
    for body in [
        json!({}),
        json!({"data":[]}),
        json!({"data":[{"id":"bad/path","type":"light"}]}),
        json!({"errors":[{"description":"busy"}],"data":[]}),
    ] {
        b.0.lock().unwrap().responses.insert("GET /clip/v2/resource".into(), (200, body));
        assert!(h.call("hue_bridge.test_connection", &[], json!({})).is_err());
        assert_eq!(h.entity_ids(), ids);
        assert_eq!(h.state(&h.find("light", KITCHEN)).state, "unavailable");
    }
    b.0.lock().unwrap().responses.clear();
    h.call("hue_bridge.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&h.find("light", KITCHEN)).state, "on");
    {
        let mut s = b.0.lock().unwrap();
        s.lights.retain(|l| l["id"] != HALL);
        s.resources.retain(|r| r["id"] != "scene-evening" && r["id"] != "group-downstairs");
    }
    h.restart().unwrap();
    assert_eq!(h.entity_ids().len(), 3, "cached inventory is reconciled after restart");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

#[test]
fn revoked_keys_are_recoverable_and_pairing_survives_a_configured_bad_key() {
    let b = Bridge::new();
    let mut h = configured(&b);
    b.0.lock().unwrap().keys.clear();
    assert!(h.call("hue_bridge.test_connection", &[], json!({})).is_err());
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_pairing");
    assert!(h.call("light.turn_on", &[&h.find("light", KITCHEN)], json!({})).is_err());
    b.press_link_button();
    h.call("hue_bridge.pair", &[], json!({})).unwrap();
    h.restart().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    b.0.lock().unwrap().keys.push("rotated-key".into());
    h.reconfigure(json!({"host":IP,"app_key":"rotated-key"})).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

#[test]
fn cached_devices_stay_unavailable_on_restart_during_an_outage() {
    let b = Bridge::new();
    let mut h = configured(&b);
    let light = h.find("light", KITCHEN);
    b.0.lock().unwrap().responses.insert("GET /clip/v2/resource".into(), (503, json!({"data":[]})));
    h.restart().unwrap();
    assert_eq!(h.find("light", KITCHEN), light);
    assert_eq!(h.state(&light).state, "unavailable");
    b.0.lock().unwrap().responses.clear();
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&light).state, "on");
}

#[test]
fn commands_validate_every_target_and_reject_unacknowledged_and_http_error_responses() {
    let b = Bridge::new();
    let mut h = configured(&b);
    let k = h.find("light", KITCHEN);
    let hall = h.find("light", HALL);
    for data in [
        json!({"brightness":-1}),
        json!({"brightness_pct":101}),
        json!({"xy_color":["bad",0.3]}),
        json!({"rgb_color":[300,0,0]}),
        json!({"transition":-1}),
        json!({"color_temp_kelvin":0}),
    ] {
        assert!(h.call("light.turn_on", &[&k], data).is_err());
    }
    assert!(h.call("light.turn_on", &[&k, &hall], json!({"xy_color":[0.2,0.3]})).is_err());
    assert!(b.state().puts.is_empty(), "all targets are checked before sending any command");
    for (status, body) in [
        (500, json!({"errors":[],"data":[]})),
        (302, json!({"errors":[],"data":[{}]})),
        (200, json!({"errors":[],"data":[]})),
        (200, json!({"errors":[],"data":[{"rid":"a-different-light"}]})),
    ] {
        b.0.lock().unwrap().responses.insert(format!("PUT /clip/v2/resource/light/{KITCHEN}"), (status, body));
        let before = b.state().requests.iter().filter(|(m, _)| m == "PUT").count();
        assert!(h.call("light.turn_on", &[&k], json!({})).is_err());
        assert_eq!(b.state().requests.iter().filter(|(m, _)| m == "PUT").count(), before + 1, "never retry a write");
    }
    b.0.lock().unwrap().responses.clear();
    h.call("light.turn_on", &[&k], json!({"brightness":0})).unwrap();
    assert_eq!(b.state().puts.last().unwrap().1["on"]["on"], false);
    b.0.lock().unwrap().responses.insert("GET /clip/v2/resource".into(), (503, json!({})));
    let before = b.state().puts.len();
    h.call("light.turn_on", &[&k], json!({})).unwrap();
    assert_eq!(b.state().puts.len(), before + 1, "a successful command is not retried when the following read fails");
    assert_eq!(h.state(&k).state, "unavailable");
}

#[test]
fn stored_pairing_is_not_sent_to_a_different_bridge() {
    let first = Bridge::new();
    let second = Bridge::new();
    first.press_link_button();
    let mut h = Harness::new("hue")
        .net(net(&first).http("192.168.1.31", second.clone()))
        .config(json!({"host":IP}))
        .build()
        .unwrap();
    h.init().unwrap();
    h.call("hue_bridge.pair", &[], json!({})).unwrap();
    h.reconfigure(json!({"host":"192.168.1.31"})).unwrap();
    assert!(second.state().requests.is_empty(), "no stored credential reaches the new address");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_pairing");
}

#[test]
fn disconnected_bulbs_are_unavailable_and_recover_with_the_same_identity() {
    let b = Bridge::new();
    b.0.lock().unwrap().resources.push(json!({"id":"conn-kitchen","type":"zigbee_connectivity","owner":{"rid":"dev-0001","rtype":"device"},"status":"disconnected"}));
    let mut h = configured(&b);
    let k = h.find("light", KITCHEN);
    assert_eq!(h.state(&k).state, "unavailable");
    assert!(h.call("light.turn_on", &[&k], json!({})).is_err());
    b.0.lock().unwrap().resources.iter_mut().find(|r| r["id"] == "conn-kitchen").unwrap()["status"] =
        json!("connected");
    h.call("hue_bridge.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.find("light", KITCHEN), k);
    assert_eq!(h.state(&k).state, "on");
}

fn net(b: &Bridge) -> FakeNet {
    let mut n = FakeNet::new().http(IP, b.clone()).mdns(MdnsService {
        instance_name: "Hue Bridge - 2A3B4C".into(),
        service_type: "_hue._tcp.local.".into(),
        hostname: "ecb5fa2a3b4c.local.".into(),
        addresses: vec![IP.into()],
        port: 443,
        txt: vec![("bridgeid".into(), "001788fffe2a3b4c".into())],
    });
    // The bridge only completes a handshake for pinned/TOFU trust, never public roots.
    n.required_trust.insert(IP.into(), |t| matches!(t, Trust::TrustOnFirstUse | Trust::CertSha256(_)));
    n
}

fn paired(b: &Bridge) -> Harness {
    b.press_link_button();
    let mut h = Harness::new("hue").net(net(b)).build().unwrap();
    h.init().unwrap();
    let r = h.call("hue_bridge.pair", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "paired": true, "lights": 2, "scenes": 0 })));
    h
}

#[test]
fn discovers_bridge_and_requires_link_button() {
    let b = Bridge::new();
    let mut h = Harness::new("hue").net(net(&b)).build().unwrap();
    h.init().unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("discovered Hue Bridge")));
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_pairing");

    let err = h.call("hue_bridge.pair", &[], json!({})).unwrap_err();
    assert!(err.contains("press the link button"), "{err}");

    b.press_link_button();
    h.call("hue_bridge.pair", &[], json!({})).unwrap();
    assert_eq!(h.host().storage.get("app_key").map(Vec::as_slice), Some(b"runewatt-key-1".as_slice()));
    assert_eq!(h.entity_ids().len(), 3);
}

#[test]
fn light_state_maps_to_home_assistant_attributes() {
    let b = Bridge::new();
    let h = paired(&b);
    let k = h.find("light", KITCHEN);
    assert_eq!(k, "light.kitchen_pendant");
    assert_eq!(h.state(&k).state, "on");
    assert_eq!(h.attr(&k, "brightness"), json!(128));
    assert_eq!(h.attr(&k, "color_mode"), json!("color_temp"));
    assert_eq!(h.attr(&k, "color_temp_kelvin"), json!(2702));
    assert_eq!(h.attr(&k, "supported_color_modes"), json!(["color_temp", "xy"]));
    assert_eq!(h.attr(&k, "min_color_temp_kelvin"), json!(2000));
    assert_eq!(h.attr(&k, "max_color_temp_kelvin"), json!(6535));

    let hall = h.find("light", HALL);
    assert_eq!(h.state(&hall).state, "off");
    assert_eq!(h.attr(&hall, "supported_color_modes"), json!(["brightness"]));
}

#[test]
fn turn_on_with_brightness_color_and_transition() {
    let b = Bridge::new();
    let mut h = paired(&b);
    let k = h.find("light", KITCHEN);
    h.call("light.turn_on", &[&k], json!({ "brightness": 255, "rgb_color": [255, 0, 0], "transition": 1.5 })).unwrap();
    let (id, body) = b.state().puts.last().cloned().unwrap();
    assert_eq!(id, KITCHEN);
    assert_eq!(body["dimming"]["brightness"], json!(100.0));
    assert_eq!(body["dynamics"]["duration"], json!(1500));
    assert_eq!(body["color"]["xy"]["x"], json!(0.6401));
    assert_eq!(h.attr(&k, "color_mode"), json!("xy"));
    assert_eq!(h.attr(&k, "brightness"), json!(255));

    h.call("light.turn_on", &[&k], json!({ "color_temp_kelvin": 6500 })).unwrap();
    assert_eq!(b.light(KITCHEN)["color_temperature"]["mirek"], json!(154));
    assert_eq!(h.attr(&k, "color_mode"), json!("color_temp"));

    let hall = h.find("light", HALL);
    let err = h.call("light.turn_on", &[&hall], json!({ "xy_color": [0.2, 0.3] })).unwrap_err();
    assert!(err.contains("does not support color"));
    h.call("light.turn_off", &[&k, &hall], json!({})).unwrap();
    assert_eq!(h.state(&k).state, "off");
}

#[test]
fn polling_picks_up_changes_made_elsewhere() {
    let b = Bridge::new();
    let mut h = paired(&b);
    let hall = h.find("light", HALL);
    b.set_light(HALL, |l| l["on"]["on"] = json!(true));
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&hall).state, "on");
}

#[test]
fn stored_key_is_reused_after_restart() {
    let b = Bridge::new();
    let mut h = paired(&b);
    h.restart().unwrap();
    assert_eq!(h.entity_ids().len(), 3);
    assert_eq!(b.state().keys.len(), 1, "no second pairing");
}

#[test]
fn bridge_refuses_unpinned_tls_and_lan_rule_holds() {
    // A plugin that tried public-roots against the bridge would fail the
    // handshake (FakeNet.required_trust); and runewatt:lan refuses non-LAN hosts.
    let b = Bridge::new();
    let mut h = Harness::new("hue").config(json!({ "host": "8.8.8.8", "app_key": "x" })).net(net(&b)).build().unwrap();
    h.init().unwrap();
    let status = h.find("sensor", "connection");
    assert_eq!(h.state(&status).state, "unavailable");
    assert!(h.attr(&status, "error").as_str().unwrap().contains("not a LAN address"));
}
