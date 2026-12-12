use super::*;
use runewatt_harness::fakes::wsserver::b64;

fn config(b: &Broker, v: &Value) {
    b.publish("homeassistant/image/test/config", &v.to_string(), true);
}
fn source(h: &mut Harness, id: &str) -> Value {
    h.call("image.content_source", &[id], json!({})).unwrap().unwrap()
}
fn chunk(h: &mut Harness, id: &str, rev: &Value, offset: usize) -> Value {
    h.call("image.content_chunk", &[id], json!({"revision":rev,"offset":offset})).unwrap().unwrap()
}
fn png(size: usize) -> Vec<u8> {
    let mut p = b"\x89PNG\r\n\x1a\n".to_vec();
    p.resize(size, 0xff);
    p
}

#[test]
fn image_binary_and_base64_payloads_are_private_chunked_retained_and_revision_bound() {
    for encoding in ["raw", "b64"] {
        let b = Broker::new();
        config(
            &b,
            &json!({"uniq_id":"picture","img_t":"~/bytes","~":"photos","img_e":encoding,"cont_type":"image/png","qos":2}),
        );
        let bytes = png(96 * 1024 + 7);
        let payload = if encoding == "b64" { b64(&bytes).into_bytes() } else { bytes.clone() };
        b.publish_bytes("photos/bytes", &payload, true);
        let mut h = start(&b, json!({"broker":BROKER}));
        let id = h.find("image", "picture");
        assert_eq!(h.attr(&id, "has_image"), true);
        assert_eq!(h.attr(&id, "content_type"), "image/png");
        assert!(h.state(&id).attributes.to_string().len() < 1024);
        let info = source(&mut h, &id);
        assert_eq!(info["size"], bytes.len());
        for offset in (0..bytes.len()).step_by(32768) {
            let got = chunk(&mut h, &id, &info["revision"], offset);
            assert_eq!(got["data"], b64(&bytes[offset..(offset + 32768).min(bytes.len())]));
        }
        for offset in [1, bytes.len(), usize::MAX] {
            assert!(
                h.call("image.content_chunk", &[&id], json!({"revision":info["revision"],"offset":offset})).is_err()
            );
        }
        let stamp = h.state(&id).state.clone();
        b.publish_bytes("photos/bytes", b"invalid", false);
        tick(&mut h);
        assert_eq!(h.state(&id).state, stamp);
        assert!(h.attr(&id, "image_error").is_string());
        let changed = png(42);
        let payload = if encoding == "b64" { b64(&changed).into_bytes() } else { changed };
        b.publish_bytes("photos/bytes", &payload, true);
        tick(&mut h);
        assert_ne!(h.state(&id).state, stamp);
        assert!(h.call("image.content_chunk", &[&id], json!({"revision":info["revision"],"offset":0})).is_err());
        h.restart().unwrap();
        tick(&mut h);
        assert_eq!(source(&mut h, &id)["size"], 42);
        assert!(h.host().storage.values().all(|v| v.len() < 1024));
    }
}

#[test]
fn image_url_templates_validation_availability_and_migration_preserve_only_the_right_source() {
    let b = Broker::new();
    let mut c =
        json!({"uniq_id":"picture","url_t":"photo/url","url_tpl":"{{ value_json.url }}","avty_t":"photo/online"});
    config(&b, &c);
    let mut h = start(&b, json!({"broker":BROKER}));
    let id = h.find("image", "picture");
    b.publish("photo/url", r#"{"url":"https://photo.local/picture?token=private"}"#, true);
    tick(&mut h);
    assert!(h.call("image.content_source", &[&id], json!({})).is_err());
    b.publish("photo/online", "online", true);
    tick(&mut h);
    let info = source(&mut h, &id);
    assert_eq!(info["url"], "https://photo.local/picture?token=private");
    assert!(!h.state(&id).attributes.to_string().contains("private"));
    for bad in ["file:///photo", "javascript:alert(1)", "http://u:p@host/", "https://host/p#fragment"] {
        b.publish("photo/url", &json!({"url":bad}).to_string(), false);
        tick(&mut h);
        assert_eq!(source(&mut h, &id), info);
    }
    c["name"] = json!("Renamed");
    config(&b, &c);
    tick(&mut h);
    assert_eq!(source(&mut h, &id), info);
    let mut invalid = c.clone();
    invalid["img_t"] = json!("both");
    config(&b, &invalid);
    tick(&mut h);
    assert_eq!(source(&mut h, &id), info);
    invalid = c.clone();
    invalid["content_type"] = json!("image/png");
    config(&b, &invalid);
    tick(&mut h);
    assert_eq!(source(&mut h, &id), info);
    b.publish("homeassistant/image/test/config", r#"{"migrate_discovery":true}"#, true);
    tick(&mut h);
    b.publish("photo/url", r#"{"url":"https://wrong.local/"}"#, false);
    tick(&mut h);
    c["p"] = json!("image");
    b.publish(
        "homeassistant/device/photo/config",
        &json!({"dev":{"ids":"photo"},"o":{"name":"fixture"},"cmps":{"image":c}}).to_string(),
        true,
    );
    tick(&mut h);
    b.publish("photo/online", "online", true);
    tick(&mut h);
    assert_eq!(h.find("image", "picture"), id);
    assert_eq!(source(&mut h, &id), info);
    c["url_t"] = json!("photo/new");
    b.publish(
        "homeassistant/device/photo/config",
        &json!({"dev":{"ids":"photo"},"o":{"name":"fixture"},"cmps":{"image":c}}).to_string(),
        true,
    );
    tick(&mut h);
    assert_eq!(h.attr(&id, "has_image"), false);
    b.publish("photo/url", r#"{"url":"https://old.local/"}"#, false);
    tick(&mut h);
    assert_eq!(h.attr(&id, "has_image"), false);
    b.publish("photo/new", r#"{"url":"https://new.local/"}"#, false);
    tick(&mut h);
    assert_eq!(source(&mut h, &id)["url"], "https://new.local/");
    b.publish("homeassistant/device/photo/config", "", true);
    tick(&mut h);
    assert!(!h.entity_ids().contains(&id));
}

#[test]
fn image_formats_and_aggregate_memory_are_bounded_without_corrupting_previous_pictures() {
    let b = Broker::new();
    for i in 0..10 {
        b.publish(
            &format!("homeassistant/image/{i}/config"),
            &json!({"uniq_id":format!("p{i}"),"image_topic":format!("p/{i}"),"content_type":"image/png"}).to_string(),
            true,
        );
    }
    let mut h = start(&b, json!({"broker":BROKER}));
    let large = png(950 * 1024);
    for i in 0..10 {
        b.publish_bytes(&format!("p/{i}"), &large, false);
        tick(&mut h);
    }
    let loaded = (0..10).filter(|i| h.attr(&h.find("image", &format!("p{i}")), "has_image") == true).count();
    assert_eq!(loaded, 8);
    let id = h.find("image", "p0");
    let before = source(&mut h, &id);
    for bad in [b"<svg/>".as_slice(), b"\xff\xd8\xffwrong format", b""] {
        b.publish_bytes("p/0", bad, false);
        tick(&mut h);
        assert_eq!(source(&mut h, &id), before);
    }
    b.publish("homeassistant/image/0/config", "", true);
    tick(&mut h);
    b.publish_bytes("p/9", &large, false);
    tick(&mut h);
    let id = h.find("image", "p9");
    assert_eq!(source(&mut h, &id)["size"], large.len());
    h.restart().unwrap();
    tick(&mut h);
    assert_eq!(h.attr(&id, "has_image"), false);
}
