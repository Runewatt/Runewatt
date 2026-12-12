use super::*;
use runewatt_harness::fakes::wsserver::b64;
const PNG: &[u8] = include_bytes!("../../../../web/public/icon-192.png");
const JPEG: &[u8] = include_bytes!("../../../../web/public/demo/camera-front-door.jpg");

fn source(h: &mut Harness, id: &str) -> Value {
    h.call("camera.content_source", &[id], json!({})).unwrap().unwrap()
}

#[test]
fn mqtt_camera_pictures_use_native_snapshots_with_binary_or_base64_frames_and_retained_restart() {
    for encoded in [false, true] {
        let b = Broker::new();
        let mut cfg = json!({"uniq_id":"porch","t":"~/frame","~":"cam","qos":2,"json_attr_t":"cam/attrs"});
        if encoded {
            cfg["img_e"] = json!("b64");
        }
        b.publish("homeassistant/camera/porch/config", &cfg.to_string(), true);
        let payload = if encoded { b64(PNG).into_bytes() } else { PNG.to_vec() };
        b.publish_bytes("cam/frame", &payload, true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("camera", "porch");
        assert_eq!(h.state(&id).state, "idle");
        assert_eq!(h.attr(&id, "snapshot_only"), true);
        assert_eq!(h.attr(&id, "supported_features"), 0);
        assert_eq!(h.attr(&id, "content_type"), "image/png");
        assert_eq!(
            h.call("camera.stream_source", &[&id], json!({})).unwrap().unwrap(),
            json!({"snapshot_content":true})
        );
        let info = source(&mut h, &id);
        assert_eq!(info["size"], PNG.len());
        assert_eq!(
            h.call("camera.content_chunk", &[&id], json!({"revision":info["revision"],"offset":0})).unwrap().unwrap()["data"],
            b64(PNG)
        );
        let updated = h.attr(&id, "image_last_updated").clone();
        b.publish("cam/attrs",r#"{"snapshot_only":false,"supported_features":999,"access_token":"fake","brand":"fake","model_name":"fake","motion_detection":true,"image_revision":"fake","custom":"kept"}"#,true);
        tick(&mut h);
        assert_eq!(h.attr(&id, "snapshot_only"), true);
        assert_eq!(h.attr(&id, "image_revision"), info["revision"]);
        for field in ["access_token", "brand", "model_name", "motion_detection"] {
            assert_eq!(h.attr(&id, field), Value::Null);
        }
        assert_eq!(h.attr(&id, "custom"), "kept");
        b.publish_bytes("cam/frame", b"broken", false);
        tick(&mut h);
        assert_eq!(h.attr(&id, "image_last_updated"), updated);
        assert!(h.attr(&id, "image_error").is_string());
        let payload = if encoded { b64(JPEG).into_bytes() } else { JPEG.to_vec() };
        b.publish_bytes("cam/frame", &payload, true);
        tick(&mut h);
        assert_eq!(h.attr(&id, "content_type"), "image/jpeg");
        assert_eq!(h.attr(&id, "image_error"), Value::Null);
        assert!(h.call("camera.content_chunk", &[&id], json!({"revision":info["revision"],"offset":0})).is_err());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(source(&mut h, &id)["size"], JPEG.len());
        assert!(h.state(&id).attributes.to_string().len() < 2048);
        assert!(h.call("image.content_source", &[&id], json!({})).is_err());
        assert!(h.call("camera.turn_on", &[&id], json!({})).is_err());
    }
}

#[test]
fn mqtt_camera_availability_edits_and_device_migration_do_not_reuse_old_routes() {
    let b = Broker::new();
    let mut cfg = json!({"uniq_id":"porch","t":"cam/frame","avty_t":"cam/online"});
    b.publish("homeassistant/camera/porch/config", &cfg.to_string(), true);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("camera", "porch");
    b.publish_bytes("cam/frame", PNG, false);
    tick(&mut h);
    assert!(h.call("camera.content_source", &[&id], json!({})).is_err());
    b.publish("cam/online", "online", true);
    tick(&mut h);
    let info = source(&mut h, &id);
    cfg["name"] = json!("Renamed");
    b.publish("homeassistant/camera/porch/config", &cfg.to_string(), true);
    tick(&mut h);
    assert_eq!(source(&mut h, &id), info);
    for (field, value) in [("t", json!("bad/#/topic")), ("img_e", json!("raw")), ("img_e", json!(42))] {
        let mut bad = cfg.clone();
        bad[field] = value;
        b.publish("homeassistant/camera/porch/config", &bad.to_string(), true);
        tick(&mut h);
        assert_eq!(source(&mut h, &id), info);
    }
    b.publish("homeassistant/camera/porch/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    b.publish_bytes("cam/frame", JPEG, false);
    tick(&mut h);
    assert!(h.call("camera.content_source", &[&id], json!({})).is_err());
    cfg["p"] = json!("camera");
    b.publish(
        "homeassistant/device/cam/config",
        &json!({"dev":{"ids":"cam"},"o":{"name":"fixture"},"cmps":{"camera":cfg}}).to_string(),
        true,
    );
    tick(&mut h);
    b.publish("cam/online", "online", true);
    tick(&mut h);
    assert_eq!(h.find("camera", "porch"), id);
    assert_eq!(source(&mut h, &id), info);
    cfg["t"] = json!("cam/new");
    b.publish(
        "homeassistant/device/cam/config",
        &json!({"dev":{"ids":"cam"},"o":{"name":"fixture"},"cmps":{"camera":cfg}}).to_string(),
        true,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "has_image"), false);
    b.publish_bytes("cam/frame", PNG, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "has_image"), false);
    b.publish_bytes("cam/new", JPEG, false);
    tick(&mut h);
    assert_eq!(source(&mut h, &id)["content_type"], "image/jpeg");
    b.kick();
    tick(&mut h);
    assert!(h.call("camera.content_source", &[&id], json!({})).is_err());
    h.advance(Duration::from_secs(17)).unwrap();
    tick(&mut h);
    assert_eq!(source(&mut h, &id)["content_type"], "image/jpeg");
    b.publish("homeassistant/device/cam/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}
