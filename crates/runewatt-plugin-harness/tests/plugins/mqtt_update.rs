use super::{BROKER, start, tick};
use runewatt_harness::{fakes::mqtt::Broker, *};
use std::time::Duration;
fn config() -> Value {
    json!({"uniq_id":"firmware","stat_t":"firmware/state","cmd_t":"firmware/install","pl_inst":"UPDATE","dev_cla":"firmware"})
}
fn discover(b: &Broker, c: &Value) {
    b.publish("homeassistant/update/test/config", &c.to_string(), true);
}
fn report(b: &Broker, h: &mut Harness, report: Value) {
    b.publish("firmware/state", &report.to_string(), false);
    tick(h);
}
#[test]
fn update_partial_reports_progress_templates_and_protected_attributes() {
    let b = Broker::new();
    let mut c = config();
    c["installed_version"] = json!("fake");
    c["latest_version"] = json!("fake");
    c["l_ver_t"] = json!("firmware/latest");
    c["tit"] = json!("Firmware");
    c["rel_s"] = json!("Release summary");
    c["rel_u"] = json!("https://example.com/releases");
    c["dsp_prc"] = json!(2);
    c["json_attr_t"] = json!("firmware/attrs");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("update", "firmware");
    assert_eq!(h.state(&id).supported_features, 5);
    assert_eq!(h.state(&id).state, "unknown");
    assert_eq!(h.attr(&id, "installed_version"), Value::Null);
    b.publish("firmware/state", "1.0.0", true);
    b.publish("firmware/latest", "1.1.0", true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    assert_eq!(h.attr(&id, "title"), "Firmware");
    report(&b, &mut h, json!({"update_percentage":12.25}));
    assert_eq!(h.attr(&id, "in_progress"), true);
    assert_eq!(h.attr(&id, "update_percentage"), 12.25);
    assert_eq!(h.attr(&id, "installed_version"), "1.0.0");
    assert_eq!(h.attr(&id, "display_precision"), 2);
    for bad in [
        json!({"update_percentage":101}),
        json!({"in_progress":"true"}),
        json!({"latest_version":4}),
        json!({"title":null}),
        json!({"release_url":"javascript:bad"}),
        json!({"installed_version":"9.0.0","unknown":true}),
    ] {
        report(&b, &mut h, bad);
        assert_eq!(h.attr(&id, "update_percentage"), 12.25);
        assert_eq!(h.attr(&id, "installed_version"), "1.0.0");
    }
    report(
        &b,
        &mut h,
        json!({"update_percentage":45,"in_progress":false,"title":"New firmware","release_summary":"x".repeat(300)}),
    );
    assert_eq!(h.attr(&id, "update_percentage"), Value::Null);
    assert_eq!(h.attr(&id, "release_summary").as_str().unwrap().len(), 255);
    report(&b, &mut h, json!({"update_percentage":0}));
    assert_eq!(h.attr(&id, "in_progress"), true);
    report(&b, &mut h, json!({"update_percentage":null}));
    assert_eq!(h.attr(&id, "in_progress"), false);
    b.publish("firmware/attrs",r#"{"installed_version":"fake","latest_version":"fake","in_progress":true,"skipped_version":"fake","mqtt_update_error":"fake","mqtt_restore_error":"fake","battery":80}"#,false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "installed_version"), "1.0.0");
    assert_eq!(h.attr(&id, "in_progress"), false);
    assert_eq!(h.attr(&id, "skipped_version"), Value::Null);
    assert_eq!(h.attr(&id, "mqtt_update_error"), Value::Null);
    assert_eq!(h.attr(&id, "battery"), 80);
    c["val_tpl"] = json!("{{ value_json.installed }}");
    c["l_ver_tpl"] = json!("{{ value_json.latest }}");
    discover(&b, &c);
    tick(&mut h);
    b.publish("firmware/state", r#"{"installed":"2.0.0"}"#, false);
    b.publish("firmware/latest", r#"{"latest":"2.1.0"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    for text in ["{}", r#"{"unrelated":1}"#, r#"{"installed":null}"#] {
        b.publish("firmware/state", text, false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "installed_version"), "2.0.0");
    }
}
#[test]
fn update_version_comparison_does_not_offer_known_downgrades() {
    let b = Broker::new();
    discover(&b, &config());
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("update", "firmware");
    for (installed, latest, expected) in [
        ("1.0.0", "1.0.0", "off"),
        ("v2.0.0", "1.9.9", "off"),
        ("2026.12", "2027.1", "on"),
        ("1.10", "1.9", "off"),
        ("1.0", "1.0.0", "off"),
        ("1.0.0-rc.1", "1.0.0", "on"),
        ("1.0.0", "1.0.0-rc.1", "off"),
        ("1.0.0+one", "1.0.0+two", "off"),
        ("opaque-one", "opaque-two", "on"),
    ] {
        report(&b, &mut h, json!({"installed_version":installed,"latest_version":latest}));
        assert_eq!(h.state(&id).state, expected, "{installed} -> {latest}");
    }
}
#[test]
fn update_install_qos_retention_and_all_target_validation() {
    for qos in 0..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        c["ret"] = json!(true);
        discover(&b, &c);
        let mut ro = config();
        ro["uniq_id"] = json!("readonly");
        ro.as_object_mut().unwrap().remove("pl_inst");
        b.publish("homeassistant/update/ro/config", &ro.to_string(), true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("update", "firmware");
        let rid = h.find("update", "readonly");
        assert_eq!(h.state(&rid).supported_features, 4);
        assert!(h.attr(&rid, "mqtt_update_error").is_string());
        assert!(h.call("update.install", &[&id], json!({})).is_err());
        report(&b, &mut h, json!({"installed_version":"1.0.0","latest_version":"1.1.0"}));
        let before = b.published().len();
        for data in
            [json!({"version":"1.1.0"}), json!({"backup":true}), json!({"backup":"false"}), json!({"force":true})]
        {
            assert!(h.call("update.install", &[&id], data).is_err());
        }
        assert!(h.call("update.install", &[&id, &rid], json!({})).is_err());
        assert_eq!(b.published().len(), before);
        h.call("update.install", &[&id], json!({"backup":false,"version":null})).unwrap();
        assert_eq!(b.last_to("firmware/install").as_deref(), Some("UPDATE"));
        assert_eq!(b.0.lock().unwrap().retained["firmware/install"], b"UPDATE");
        assert_eq!(h.attr(&id, "in_progress"), false);
        assert_eq!(h.attr(&id, "installed_version"), "1.0.0");
        report(&b, &mut h, json!({"in_progress":true}));
        let before = b.published().len();
        assert!(h.call("update.install", &[&id], json!({})).is_err());
        assert!(h.call("update.skip", &[&id], json!({})).is_err());
        assert_eq!(b.published().len(), before);
    }
}
#[test]
fn update_skip_restores_expires_and_storage_failures_are_honest() {
    let b = Broker::new();
    let mut c = config();
    discover(&b, &c);
    b.publish("firmware/state", r#"{"installed_version":"1.0.0","latest_version":"1.1.0"}"#, true);
    let mut h = start(&b, json!({"broker":BROKER,"username":"one"}));
    let id = h.find("update", "firmware");
    h.call("update.skip", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "skipped_version"), "1.1.0");
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    assert!(b.last_to("firmware/install").is_none());
    c["name"] = json!("Renamed");
    discover(&b, &c);
    tick(&mut h);
    assert_eq!(h.attr(&id, "skipped_version"), "1.1.0");
    h.call("update.clear_skipped", &[&id], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "on");
    h.host_mut().grants.storage_bytes = 1;
    assert!(h.call("update.skip", &[&id], json!({})).is_err());
    assert_eq!(h.state(&id).state, "on");
    // A delivered install must not become a retryable failure because local storage is full.
    h.call("update.install", &[&id], json!({})).unwrap();
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    h.host_mut().grants.storage_bytes = 1_000_000;
    h.call("update.skip", &[&id], json!({})).unwrap();
    report(&b, &mut h, json!({"latest_version":"1.2.0"}));
    assert_eq!(h.attr(&id, "skipped_version"), Value::Null);
    assert_eq!(h.state(&id).state, "on");
    h.call("update.skip", &[&id], json!({})).unwrap();
    report(&b, &mut h, json!({"installed_version":"1.2.0"}));
    assert_eq!(h.attr(&id, "skipped_version"), Value::Null);
    report(&b, &mut h, json!({"installed_version":"1.0.0","latest_version":"1.1.0"}));
    h.call("update.skip", &[&id], json!({})).unwrap();
    h.reconfigure(json!({"broker":BROKER,"username":"two"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    h.reconfigure(json!({"broker":BROKER,"username":"one","password":"rotated"})).unwrap();
    tick(&mut h);
    assert_eq!(h.state(&id).state, "off");
    let key = h.host().storage.keys().find(|k| k.starts_with("mqtt-update-v1:")).unwrap().clone();
    h.host_mut().storage.insert(key, b"bad".to_vec());
    b.0.lock().unwrap().retained.remove("firmware/state");
    h.restart().unwrap();
    tick(&mut h);
    assert!(h.attr(&id, "mqtt_restore_error").is_string());
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("homeassistant/update/test/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
    // The other broker account has its own independent cache.
    assert_eq!(h.host().storage.keys().filter(|k| k.starts_with("mqtt-update-v1:")).count(), 1);
}
#[test]
fn update_device_envelopes_config_validation_migration_and_availability() {
    let b = Broker::new();
    let mut c = config();
    c["avty_t"] = json!("firmware/available");
    discover(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("update", "firmware");
    report(&b, &mut h, json!({"installed_version":"1.0.0","latest_version":"1.1.0"}));
    assert_eq!(h.state(&id).state, "unavailable");
    assert!(h.call("update.install", &[&id], json!({})).is_err());
    b.publish("firmware/available", "online", true);
    tick(&mut h);
    h.call("update.skip", &[&id], json!({})).unwrap();
    for (key, bad) in [
        ("stat_t", json!("a/#/b")),
        ("cmd_t", json!("a/+")),
        ("pl_inst", json!(42)),
        ("dsp_prc", json!(-1)),
        ("dev_cla", json!("wrong")),
        ("l_ver_tpl", json!(42)),
        ("rel_u", json!("javascript:bad")),
        ("ret", json!("yes")),
    ] {
        let mut badc = c.clone();
        badc[key] = bad;
        discover(&b, &badc);
        tick(&mut h);
        assert_eq!(h.attr(&id, "skipped_version"), "1.1.0");
    }
    b.publish("homeassistant/update/test/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unavailable");
    c["p"] = json!("update");
    b.publish(
        "homeassistant/device/firmware/config",
        &json!({"dev":{"ids":"board"},"o":{"name":"fixture"},"cmps":{"firmware":c}}).to_string(),
        true,
    );
    tick(&mut h);
    assert_eq!(h.find("update", "firmware"), id);
    b.publish("firmware/available", "online", true);
    tick(&mut h);
    assert_eq!(h.attr(&id, "skipped_version"), "1.1.0");
    c["stat_t"] = json!("firmware/new");
    b.publish(
        "homeassistant/device/firmware/config",
        &json!({"dev":{"ids":"board"},"o":{"name":"fixture"},"cmps":{"firmware":c}}).to_string(),
        true,
    );
    tick(&mut h);
    assert_eq!(h.state(&id).state, "unknown");
    report(&b, &mut h, json!({"installed_version":"1.0.0","latest_version":"1.1.0"}));
    assert_eq!(h.state(&id).state, "unknown");
    b.publish("firmware/new", r#"{"installed_version":"2.0.0","latest_version":"2.1.0"}"#, false);
    tick(&mut h);
    assert_eq!(h.state(&id).state, "on");
    b.publish("homeassistant/device/firmware/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
#[test]
fn update_reports_during_ack_win_and_disconnect_never_replays_install() {
    for qos in 1..=2 {
        let b = Broker::new();
        let mut c = config();
        c["qos"] = json!(qos);
        discover(&b, &c);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("update", "firmware");
        report(&b, &mut h, json!({"installed_version":"1.0.0","latest_version":"1.1.0"}));
        let mut once = true;
        b.respond(move |topic, _| {
            if topic == "firmware/install" && std::mem::take(&mut once) {
                vec![("firmware/state".into(), r#"{"update_percentage":10}"#.into())]
            } else {
                vec![]
            }
        });
        h.call("update.install", &[&id], json!({})).unwrap();
        assert_eq!(h.attr(&id, "in_progress"), true);
        assert_eq!(h.attr(&id, "update_percentage"), 10);
        report(&b, &mut h, json!({"in_progress":false}));
        if qos == 1 {
            b.0.lock().unwrap().omit_puback = true;
        } else {
            b.0.lock().unwrap().omit_pubcomp = true;
        }
        assert!(h.call("update.install", &[&id], json!({})).is_err());
        assert_eq!(h.state(&id).state, "unavailable");
        h.advance(Duration::from_secs(17)).unwrap();
        tick(&mut h);
        assert_eq!(h.state(&id).state, "unknown");
        assert_eq!(b.published().iter().filter(|(t, _)| t == "firmware/install").count(), 2);
    }
}
