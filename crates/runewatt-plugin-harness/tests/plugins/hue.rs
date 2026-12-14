use runewatt_harness::fakes::hue::Bridge;
use runewatt_harness::*;
use runewatt_harness::{MdnsService, Trust};
use std::time::Duration;

const IP: &str = "192.168.1.30";
const KITCHEN: &str = "a1b2c3d4-0000-4000-8000-000000000001";
const HALL: &str = "a1b2c3d4-0000-4000-8000-000000000002";
const NOW: u64 = 1797012000000;

fn management_bridge() -> Bridge {
    let b = Bridge::new();
    let mut s = b.0.lock().unwrap();
    s.resources.push(json!({"id":"room-motion","type":"room","metadata":{"name":"Motion room"},"children":[{"rid":"dev-0001","rtype":"device"},{"rid":"dev-0002","rtype":"device"},{"rid":"dev-0003","rtype":"device"},{"rid":"dev-0004","rtype":"device"}]}));
    for n in 1..=4 {
        let device = format!("dev-{n:04}");
        if n >= 3 {
            s.resources.push(json!({"id":device,"type":"device","metadata":{"name":format!("Motion light {n}")}}));
            s.lights.push(json!({"id":format!("light-{n}"),"type":"light","owner":{"rid":device,"rtype":"device"},"metadata":{"name":format!("Motion light {n}")},"on":{"on":true}}));
        }
        s.resources.push(json!({"id":format!("candidate-{n}"),"type":"motion_area_candidate","owner":{"rid":device,"rtype":"device"}}));
    }
    drop(s);
    b
}
fn motion_choice(h: &Harness, field: &str, contains: &str) -> String {
    h.attr(&h.find("sensor", "connection"), "config_choices")[field]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["value"].as_str().unwrap().contains(contains))
        .unwrap()["value"]
        .as_str()
        .unwrap()
        .into()
}
fn motion_draft(h: &Harness) -> Value {
    json!({"host":IP,"app_key":"valid-key","motion_name":"New motion area",
        "motion_group":motion_choice(h,"motion_group",":room-motion:"),
        "motion_participants":(1..=3).map(|n| motion_choice(h,"motion_participants",&format!(":candidate-{n}:"))).collect::<Vec<_>>()})
}
fn management_host(b: &Bridge) -> Harness {
    b.0.lock().unwrap().keys.push("valid-key".into());
    let mut h = Harness::new("hue").net(net(b)).config(json!({"host":IP,"app_key":"valid-key"})).build().unwrap();
    h.init().unwrap();
    h
}
fn management_writes(b: &Bridge) -> usize {
    b.state()
        .requests
        .iter()
        .filter(|(method, path)| method != "GET" && path.contains("motion_area_configuration"))
        .count()
}

#[test]
fn motion_management_setup_create_update_delete_only_on_explicit_actions() {
    let b = management_bridge();
    let mut h = management_host(&b);
    let mut draft = motion_draft(&h);
    h.reconfigure(draft.clone()).unwrap();
    assert_eq!(management_writes(&b), 0, "saving a draft never writes the bridge");
    let result = h.call("hue_bridge.create_motion_area", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["resource_id"], "area-created-1");
    assert_eq!(b.state().motion_creates.len(), 1);
    let area = h.find("sensor", "area-created-1");
    assert_eq!(h.state(&area).state, "recovering", "calibration is reported, never invented");
    assert!(
        h.call("hue_bridge.create_motion_area", &[], json!({})).is_err(),
        "repeat click cannot duplicate the same named area"
    );
    draft["motion_area"] = json!(motion_choice(&h, "motion_area", ":area-created-1:"));
    draft["motion_name"] = json!("Updated motion");
    draft["motion_participants"] = json!(
        (2..=4).map(|n| motion_choice(&h, "motion_participants", &format!(":candidate-{n}:"))).collect::<Vec<_>>()
    );
    h.reconfigure(draft.clone()).unwrap();
    assert_eq!(management_writes(&b), 1);
    h.call("hue_bridge.update_motion_area", &[], json!({})).unwrap();
    let s = b.state();
    let updated = s.resources.iter().find(|v| v["id"] == "area-created-1").unwrap();
    assert_eq!(updated["name"], "Updated motion");
    assert_eq!(updated["participants"][0]["resource"]["rid"], "candidate-2");
    assert_eq!(h.find("sensor", "area-created-1"), area, "editing preserves entity identity");
    h.call("hue_bridge.delete_motion_area", &[], json!({})).unwrap();
    assert_eq!(b.state().motion_deletes, vec!["area-created-1"]);
    assert!(!h.host().entities.contains_key(&area));
    assert_eq!(b.state().lights.len(), 4);
    assert!(b.state().resources.iter().any(|v| v["id"] == "room-motion"));
    assert!(h.call("hue_bridge.delete_motion_area", &[], json!({})).is_err());
    assert_eq!(management_writes(&b), 3);
}

#[test]
fn motion_management_revalidates_bridge_owner_type_membership_and_reachability() {
    for fault in ["bridge", "owner", "type", "membership", "offline", "duplicate", "count"] {
        let b = management_bridge();
        let mut h = management_host(&b);
        let mut draft = motion_draft(&h);
        if fault == "duplicate" {
            draft["motion_participants"][1] = json!(draft["motion_participants"][0]);
        }
        if fault == "count" {
            draft["motion_participants"].as_array_mut().unwrap().pop();
        }
        if fault == "duplicate" {
            assert!(h.reconfigure(draft).is_err(), "schema rejects duplicate choices");
            continue;
        }
        h.reconfigure(draft).unwrap();
        match fault {
            "bridge" => b.set_resource("bridge-res",|v| v["bridge_id"] = json!("different-bridge")),
            "owner" => b.set_resource("candidate-1",|v| v["owner"]["rid"] = json!("dev-0004")),
            "type" => b.set_resource("candidate-1",|v| v["type"] = json!("motion")),
            "membership" => b.set_resource("room-motion",|v| v["children"] = json!([])),
            "offline" => b.0.lock().unwrap().resources.push(json!({"id":"offline-device","type":"zigbee_connectivity","owner":{"rid":"dev-0001","rtype":"device"},"status":"disconnected"})),
            _ => {}
        }
        assert!(h.call("hue_bridge.create_motion_area", &[], json!({})).is_err(), "{fault}");
        assert_eq!(management_writes(&b), 0, "{fault}: reject before any mutation");
    }
}

#[test]
fn motion_management_area_move_and_automation_dependencies_prevent_unintended_deletion() {
    let b = management_bridge();
    let mut h = management_host(&b);
    let mut draft = motion_draft(&h);
    h.reconfigure(draft.clone()).unwrap();
    h.call("hue_bridge.create_motion_area", &[], json!({})).unwrap();
    draft["motion_area"] = json!(motion_choice(&h, "motion_area", ":area-created-1:"));
    h.reconfigure(draft).unwrap();
    b.set_resource("area-created-1", |v| v["group"]["rid"] = json!("different-room"));
    assert!(h.call("hue_bridge.delete_motion_area", &[], json!({})).is_err());
    b.set_resource("area-created-1", |v| v["group"]["rid"] = json!("room-motion"));
    b.0.lock().unwrap().resources.push(json!({"id":"user-automation","type":"behavior_instance","configuration":{"source":{"rid":"area-created-1","rtype":"motion_area_configuration"}}}));
    assert!(h.call("hue_bridge.delete_motion_area", &[], json!({})).is_err());
    assert_eq!(management_writes(&b), 1);
    assert!(b.state().resources.iter().any(|r| r["id"] == "user-automation"));
}

#[test]
fn motion_management_partial_ack_reconciles_and_never_retries_or_duplicates_create() {
    for response in [
        json!({"errors":[{"description":"valid-key private bridge error"}],"data":[]}),
        json!({"errors":[],"data":[{"rid":"other","rtype":"light"}]}),
        json!({"errors":[],"data":[{"rid":"existing-area","rtype":"motion_area_configuration"}]}),
        json!("not an envelope"),
    ] {
        let b = management_bridge();
        b.0.lock().unwrap().resources.push(json!({"id":"existing-area","type":"motion_area_configuration","name":"Existing area","enabled":true,"health":"recovering","group":{"rid":"room-motion","rtype":"room"},"services":[],"participants":[]}));
        let mut h = management_host(&b);
        h.reconfigure(motion_draft(&h)).unwrap();
        b.0.lock().unwrap().motion_post_reply = Some((207, response));
        assert!(h.call("hue_bridge.create_motion_area", &[], json!({})).is_err());
        assert_eq!(management_writes(&b), 1);
        assert!(
            h.host().entities.values().any(|e| e.unique_id == "area-created-1"),
            "read discovers partially acknowledged creation"
        );
        h.advance(Duration::from_secs(60)).unwrap();
        h.restart().unwrap();
        assert_eq!(management_writes(&b), 1, "timers/restart cannot replay create");
        assert!(h.call("hue_bridge.create_motion_area", &[], json!({})).is_err());
        assert_eq!(management_writes(&b), 1, "fresh inventory prevents a duplicate after uncertain acknowledgement");
        assert!(!format!("{:?}", h.host().logs).contains("private bridge error"));
    }
}

#[test]
fn motion_management_provider_errors_do_not_write_or_parse_untrusted_bodies() {
    for status in [401, 403, 429, 503] {
        let b = management_bridge();
        let mut h = management_host(&b);
        h.reconfigure(motion_draft(&h)).unwrap();
        b.0.lock().unwrap().responses.insert(
            "POST /clip/v2/resource/motion_area_configuration".into(),
            (status, json!("valid-key private bridge error")),
        );
        assert!(h.call("hue_bridge.create_motion_area", &[], json!({})).is_err());
        assert_eq!(management_writes(&b), 1);
        assert!(b.state().motion_creates.is_empty());
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(management_writes(&b), 1);
        assert!(!format!("{:?}", h.host().logs).contains("private bridge error"));
    }
}

fn actions(b: &Bridge) {
    b.0.lock().unwrap().resources.extend([
        json!({"id":"remote","type":"device","metadata":{"name":"Dimmer"}}),
        json!({"id":"button-one","type":"button","owner":{"rid":"remote","rtype":"device"},"metadata":{"control_id":1},"button":{"button_report":{"event":"short_release","updated":"2026-12-11T17:59:00Z"}}}),
        json!({"id":"dial","type":"relative_rotary","owner":{"rid":"remote","rtype":"device"},"relative_rotary":{"rotary_report":{"action":"start","rotation":{"direction":"clock_wise","steps":10,"duration":100},"updated":"2026-12-11T17:59:00Z"}}}),
    ]);
}
fn stream_net(b: &Bridge) -> FakeNet {
    let a = b.clone();
    let c = b.clone();
    net(b)
        .cert(&format!("{IP}:443"), &"11".repeat(32))
        .cert(&format!("{IP}:8443"), &"11".repeat(32))
        .tcp_with(IP, 443, move |info| {
            assert!(info.tls);
            Some(a.stream_session())
        })
        .tcp_with(IP, 8443, move |info| {
            assert!(info.tls);
            Some(c.stream_session())
        })
}
fn streaming(b: &Bridge) -> Harness {
    b.0.lock().unwrap().keys.push("valid-key".into());
    let mut h =
        Harness::new("hue").net(stream_net(b)).config(json!({"host":IP,"app_key":"valid-key"})).build().unwrap();
    h.host_mut().clock_ms = NOW;
    h.init().unwrap();
    h.fire_timer("events").unwrap();
    assert_eq!(
        h.attr(&h.find("sensor", "connection"), "updates"),
        "push",
        "{:?}",
        h.attr(&h.find("sensor", "connection"), "stream_error")
    );
    h
}
fn envelope(id: &str, kind: &str, second: u64, data: Value) -> Value {
    json!([{"id":id,"type":kind,"creationtime":format!("2026-12-11T18:00:{second:02}Z"),"data":data}])
}
fn press(second: u64) -> Value {
    json!({"id":"button-one","type":"button","button":{"button_report":{"event":"short_release","updated":format!("2026-12-11T18:00:{second:02}Z")}}})
}
fn fired(h: &Harness) -> Vec<Value> {
    h.host().fired.iter().filter(|(name, _)| name == "hue_bridge_event").map(|(_, v)| v.clone()).collect()
}

#[test]
fn push_updates_partial_resources_without_polling_and_parses_fragmented_chunks() {
    let b = Bridge::new();
    sensors(&b);
    actions(&b);
    let mut h = streaming(&b);
    assert!(fired(&h).is_empty(), "snapshot button reports never fire");
    let requests = b.state().requests.len();
    b.0.lock().unwrap().stream.fragment = 3;
    b.push_event(envelope("update-one","update",1,json!([
        {"id":KITCHEN,"type":"light","on":{"on":false}},
        {"id":"temperature","type":"temperature","temperature":{"temperature_report":{"temperature":19.2}}}, press(1)
    ])));
    h.host_mut().clock_ms = NOW + 1000;
    for _ in 0..100 {
        h.fire_timer("events").unwrap();
    }
    assert_eq!(h.state(&h.find("light", KITCHEN)).state, "off");
    assert_eq!(h.state(&h.find("sensor", "temperature")).state, "19.2");
    assert_eq!(b.state().requests.len(), requests, "push does not fetch the whole inventory");
    let events = fired(&h);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["domain"], "hue");
    assert_eq!(events[0]["type"], "short_release");
    assert_eq!(events[0]["subtype"], "button_1");
    assert_eq!(events[0]["entity_id"], h.find("event", "button-one"));
    assert_eq!(events[0]["device_trigger"], true);
    let request = &b.state().stream.requests[0];
    assert!(request.contains("Accept-Encoding: identity"));
    assert!(!request.to_ascii_lowercase().contains("last-event-id"));
}

#[test]
fn buttons_repeat_but_duplicate_old_and_restart_reports_never_replay() {
    let b = Bridge::new();
    actions(&b);
    let mut h = streaming(&b);
    h.host_mut().clock_ms = NOW + 1000;
    let event = envelope("press-one", "update", 1, json!([press(1)]));
    b.push_event(event.clone());
    h.fire_timer("events").unwrap();
    b.push_event(event.clone());
    h.fire_timer("events").unwrap();
    b.push_event(envelope("same-report-new-envelope", "update", 1, json!([press(1)])));
    h.fire_timer("events").unwrap();
    assert_eq!(fired(&h).len(), 1);
    h.restart().unwrap();
    h.fire_timer("events").unwrap();
    b.push_event(event);
    h.fire_timer("events").unwrap();
    b.push_event(envelope("old-report-different-id", "update", 1, json!([press(1)])));
    h.fire_timer("events").unwrap();
    assert!(fired(&h).is_empty(), "deduplication survives restart");
    h.host_mut().clock_ms = NOW + 2000;
    b.push_event(envelope("press-two", "update", 2, json!([press(2)])));
    h.fire_timer("events").unwrap();
    assert_eq!(fired(&h).len(), 1, "the same action can occur again");
    b.0.lock().unwrap().stream.disconnects += 1;
    h.fire_timer("events").unwrap();
    assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "polling");
    assert_eq!(h.state(&h.find("event", "button-one")).state, "unavailable");
    h.host_mut().clock_ms = NOW + 32000;
    h.fire_timer("events").unwrap();
    b.push_event(envelope("old-new-id", "update", 2, json!([press(2)])));
    h.fire_timer("events").unwrap();
    assert_eq!(fired(&h).len(), 1, "reconnecting does not replay events from the outage");
    b.push_event(envelope("press-new", "update", 32, json!([press(32)])));
    h.fire_timer("events").unwrap();
    assert_eq!(fired(&h).len(), 2);
}

#[test]
fn rotary_and_legacy_button_actions_are_validated_and_keep_their_device_definitions() {
    let b = Bridge::new();
    actions(&b);
    let mut h = streaming(&b);
    h.host_mut().clock_ms = NOW + 1000;
    b.push_event(envelope(
        "legacy-one",
        "update",
        1,
        json!([{"id":"button-one","type":"button","button":{"last_event":"repeat"}}]),
    ));
    h.fire_timer("events").unwrap();
    b.push_event(envelope("dial-one","update",1,json!([{"id":"dial","type":"relative_rotary","relative_rotary":{"rotary_report":{"action":"repeat","rotation":{"direction":"counter_clock_wise","steps":25,"duration":50},"updated":"2026-12-11T18:00:01Z"}}}])));
    h.fire_timer("events").unwrap();
    let events = fired(&h);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["type"], "repeat");
    assert_eq!(events[1]["type"], "repeat_counter_clock_wise");
    assert_eq!(events[1]["rotation"]["steps"], 25);
    assert!(
        h.attr(&h.find("event", "dial"), "device_triggers")
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["type"] == "repeat_counter_clock_wise")
    );
    b.push_event(envelope("invalid-dial","update",1,json!([{"id":"dial","type":"relative_rotary","relative_rotary":{"rotary_report":{"action":"repeat","rotation":{"direction":"clock_wise","steps":99999,"duration":50},"updated":"2026-12-11T18:00:02Z"}}}])));
    h.fire_timer("events").unwrap();
    assert_eq!(fired(&h).len(), 2);
}

#[test]
fn push_additions_deletion_and_bad_batches_reconcile_without_partial_actions() {
    let b = Bridge::new();
    actions(&b);
    let mut h = streaming(&b);
    h.host_mut().clock_ms = NOW + 1000;
    b.push_event(envelope("new-sensor","add",1,json!([{"id":"new-contact","type":"contact","owner":{"rid":"remote","rtype":"device"},"enabled":true,"contact_report":{"state":"no_contact"}}])));
    h.fire_timer("events").unwrap();
    let contact = h.find("binary_sensor", "new-contact");
    assert_eq!(h.state(&contact).state, "on");
    b.push_event(envelope("remove-sensor", "delete", 1, json!([{"id":"new-contact","type":"contact"}])));
    h.fire_timer("events").unwrap();
    assert!(!h.entity_ids().contains(&contact));
    b.push_event(envelope(
        "bad-batch",
        "update",
        1,
        json!([press(1),{"id":"missing-resource","type":"light","on":{"on":false}}]),
    ));
    h.fire_timer("events").unwrap();
    assert!(fired(&h).is_empty());
    assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "polling");
    assert_eq!(h.state(&h.find("light", KITCHEN)).state, "on");
}

#[test]
fn stream_permission_is_independent_and_custom_address_ports_are_supported() {
    let b = Bridge::new();
    actions(&b);
    b.0.lock().unwrap().keys.push("valid-key".into());
    let mut h = Harness::new("hue")
        .net(stream_net(&b))
        .config(json!({"host":IP,"app_key":"valid-key"}))
        .revoke("lan:tcp:{config.host}:{endpoint.host.443}")
        .build()
        .unwrap();
    h.init().unwrap();
    h.fire_timer("events").unwrap();
    assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "polling");
    assert!(b.state().stream.requests.is_empty());
    h.call("light.turn_off", &[&h.find("light", KITCHEN)], json!({})).unwrap();
    let mut h = Harness::new("hue")
        .net(stream_net(&b))
        .config(json!({"host":format!("{IP}:8443"),"app_key":"valid-key"}))
        .build()
        .unwrap();
    h.init().unwrap();
    h.fire_timer("events").unwrap();
    assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "push");
    assert!(b.state().stream.requests.last().unwrap().contains(&format!("Host: {IP}:8443")));
}

#[test]
fn sse_identity_multiline_utf8_comments_and_final_chunk_are_supported() {
    let b = Bridge::new();
    actions(&b);
    b.0.lock().unwrap().stream.response =
        Some("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n\r\n".into());
    let mut h = streaming(&b);
    h.host_mut().clock_ms = NOW + 1000;
    let event = envelope("multiline", "update", 1, json!([press(1)]));
    let wire = format!("\u{feff}: café\rdata: [\rdata: {}\rdata: ]\r\r", event[0]);
    b.0.lock().unwrap().stream.fragment = 1;
    b.0.lock().unwrap().stream.bytes.push_back(wire.into_bytes());
    for _ in 0..200 {
        h.fire_timer("events").unwrap();
    }
    assert_eq!(fired(&h).len(), 1);
    let b = Bridge::new();
    actions(&b);
    let mut h = streaming(&b);
    h.host_mut().clock_ms = NOW + 1000;
    b.push_event(envelope("final-event", "update", 1, json!([press(1)])));
    b.0.lock().unwrap().stream.bytes.push_back(b"0\r\n\r\n".to_vec());
    h.fire_timer("events").unwrap();
    assert_eq!(fired(&h).len(), 1);
    h.fire_timer("events").unwrap();
    assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "polling");
}

#[test]
fn oversized_sse_lines_and_excessive_batches_are_bounded() {
    for data in [format!("data: {}\n\n", " ".repeat(256 * 1024)), "data: []\n\n".repeat(65)] {
        let b = Bridge::new();
        let mut h = streaming(&b);
        b.0.lock().unwrap().stream.bytes.push_back(format!("{:x}\r\n{data}\r\n", data.len()).into_bytes());
        for _ in 0..12 {
            h.fire_timer("events").unwrap();
        }
        assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "polling");
        assert!(fired(&h).is_empty());
        assert_eq!(b.state().stream.requests.len(), 1);
    }
}

#[test]
fn discovered_streams_use_the_advertised_port_and_quiet_connections_are_renewed() {
    let b = Bridge::new();
    b.0.lock().unwrap().keys.push("valid-key".into());
    let copy = b.clone();
    let network = FakeNet::new()
        .http(IP, b.clone())
        .cert(&format!("{IP}:8443"), &"11".repeat(32))
        .tcp(IP, 8443, move || copy.stream_session())
        .mdns(MdnsService {
            instance_name: "Hue".into(),
            service_type: "_hue._tcp.local.".into(),
            hostname: "hue.local.".into(),
            addresses: vec![IP.into()],
            port: 8443,
            txt: vec![],
        });
    let mut h = Harness::new("hue").net(network).config(json!({"app_key":"valid-key"})).build().unwrap();
    h.host_mut().clock_ms = NOW;
    h.init().unwrap();
    h.fire_timer("events").unwrap();
    assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "push");
    h.host_mut().clock_ms = NOW + 90_000;
    h.fire_timer("events").unwrap();
    assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "push");
    assert_eq!(b.state().stream.requests.len(), 2);
}

#[test]
fn out_of_order_and_legacy_reports_do_not_lower_action_watermarks() {
    let b = Bridge::new();
    actions(&b);
    let mut h = streaming(&b);
    h.host_mut().clock_ms = NOW + 2000;
    b.push_event(envelope("newer-first", "update", 2, json!([press(2), press(1)])));
    h.fire_timer("events").unwrap();
    b.push_event(envelope("newer-again", "update", 2, json!([press(2)])));
    h.fire_timer("events").unwrap();
    assert_eq!(fired(&h).len(), 1);
    h.restart().unwrap();
    h.fire_timer("events").unwrap();
    b.push_event(envelope(
        "legacy-then-old",
        "update",
        2,
        json!([
            {"id":"button-one","type":"button","button":{"last_event":"repeat"}}, press(2)
        ]),
    ));
    h.fire_timer("events").unwrap();
    let events = fired(&h);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["type"], "repeat");
}

#[test]
fn stream_http_errors_oversized_frames_and_invalid_encoding_fall_back_without_retry_loops() {
    for response in [
        "HTTP/1.1 302 Found\r\nLocation: https://other/\r\n\r\n",
        "HTTP/1.1 403 Forbidden\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: gzip\r\n\r\n",
    ] {
        let b = Bridge::new();
        b.0.lock().unwrap().keys.push("valid-key".into());
        b.0.lock().unwrap().stream.response = Some(response.into());
        let mut h =
            Harness::new("hue").net(stream_net(&b)).config(json!({"host":IP,"app_key":"valid-key"})).build().unwrap();
        h.init().unwrap();
        h.fire_timer("events").unwrap();
        h.fire_timer("events").unwrap();
        assert_eq!(b.state().stream.requests.len(), 1);
        assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "polling");
    }
    for bytes in [b"100001\r\n".to_vec(), b"zz\r\n".to_vec(), b"2\r\n\xff\n\r\n".to_vec(), b"0\r\n\r\n".to_vec()] {
        let b = Bridge::new();
        let mut h = streaming(&b);
        b.0.lock().unwrap().stream.bytes.push_back(bytes);
        h.fire_timer("events").unwrap();
        assert_eq!(h.attr(&h.find("sensor", "connection"), "updates"), "polling");
        assert!(fired(&h).is_empty());
    }
}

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

fn sensor_controls(b: &Bridge) {
    sensors(b);
    b.set_resource("motion", |r| r["sensitivity"] = json!({"sensitivity":1,"sensitivity_max":2,"status":"set"}));
    b.set_resource("camera-motion", |r| {
        r["sensitivity"] = json!({"sensitivity":5,"sensitivity_max":10,"status":"set"});
    });
}

fn motion_area(b: &Bridge) {
    groups(b);
    b.0.lock().unwrap().resources.extend([
        json!({"id":"area-kitchen","type":"motion_area_configuration","name":"Kitchen motion area","group":{"rid":"room-kitchen","rtype":"room"},"enabled":true,"health":"healthy",
            "participants":[{"resource":{"rid":"candidate-one","rtype":"motion_area_candidate"},"status":{"health":"healthy"}},{"resource":{"rid":"candidate-two","rtype":"motion_area_candidate"},"status":{"health":"unhealthy"}}],
            "services":[{"rid":"area-convenience","rtype":"convenience_area_motion"},{"rid":"area-security","rtype":"security_area_motion"}]}),
        json!({"id":"area-convenience","type":"convenience_area_motion","owner":{"rid":"area-kitchen","rtype":"motion_area_configuration"},"enabled":true,
            "motion":{"motion":false,"motion_valid":true,"motion_report":{"motion":true,"changed":"2026-12-11T18:00:00Z"}},"sensitivity":{"sensitivity":2,"sensitivity_max":4}}),
        json!({"id":"area-security","type":"security_area_motion","owner":{"rid":"area-kitchen","rtype":"motion_area_configuration"},"enabled":true,
            "motion":{"motion":false,"motion_valid":false},"sensitivity":{"sensitivity":1,"sensitivity_max":4}}),
    ]);
}

#[test]
fn motionaware_keeps_services_distinct_and_binds_health_and_controls_to_the_area() {
    let b = Bridge::new();
    motion_area(&b);
    let mut h = configured(&b);
    let convenience = h.find("binary_sensor", "area-convenience");
    let security = h.find("binary_sensor", "area-security");
    let health = h.find("sensor", "area-kitchen");
    assert_eq!(h.state(&convenience).state, "on");
    assert_eq!(h.state(&security).state, "unknown", "invalid inactive-service data must not report no motion");
    assert_eq!(h.state(&convenience).name.as_deref(), Some("Kitchen motion area Convenience motion"));
    assert_eq!(h.state(&security).name.as_deref(), Some("Kitchen motion area Security motion"));
    assert_eq!(h.state(&health).state, "healthy");
    assert_eq!(h.attr(&health, "participants"), 2);
    assert_eq!(h.attr(&health, "unhealthy_participants"), 1);
    for (domain, uid) in [
        ("binary_sensor", "area-convenience"),
        ("binary_sensor", "area-security"),
        ("sensor", "area-kitchen"),
        ("switch", "area-kitchen:enabled"),
        ("switch", "area-convenience:enabled"),
        ("number", "area-security:sensitivity"),
    ] {
        assert_eq!(h.state(&h.find(domain, uid)).device.as_deref(), Some("Kitchen motion area"));
    }
    assert!(b.state().puts.is_empty());
    b.set_resource("area-convenience", |r| r["motion"] = json!({"motion":true,"motion_valid":false}));
    b.set_resource("area-security", |r| r["motion"] = json!({"motion_report":{"motion":false},"motion_valid":true}));
    refresh(&mut h);
    assert_eq!(h.state(&convenience).state, "unknown");
    assert_eq!(h.state(&security).state, "off");
    b.set_resource("area-security", |r| {
        r.as_object_mut().unwrap().remove("motion");
    });
    refresh(&mut h);
    assert_eq!(h.state(&security).state, "unknown");
}

#[test]
fn motionaware_area_and_service_controls_use_exact_endpoints_and_report_observed_states() {
    let b = Bridge::new();
    motion_area(&b);
    let mut h = configured(&b);
    let area = h.find("switch", "area-kitchen:enabled");
    h.call("switch.turn_off", &[&area], json!({})).unwrap();
    assert!(
        b.state().requests.contains(&("PUT".into(), "/clip/v2/resource/motion_area_configuration/area-kitchen".into()))
    );
    assert_eq!(b.state().puts.last().unwrap().1, json!({"enabled":false}));
    assert_eq!(h.state(&area).state, "off");
    assert_eq!(h.state(&h.find("binary_sensor", "area-convenience")).state, "unavailable");
    assert_eq!(
        h.state(&h.find("switch", "area-convenience:enabled")).state,
        "on",
        "area off does not prevent editing service settings"
    );
    h.call("switch.turn_on", &[&area], json!({})).unwrap();
    for (id, kind) in [("area-convenience", "convenience_area_motion"), ("area-security", "security_area_motion")] {
        let enable = h.find("switch", &format!("{id}:enabled"));
        let sensitivity = h.find("number", &format!("{id}:sensitivity"));
        h.call("switch.turn_off", &[&enable], json!({})).unwrap();
        assert_eq!(h.state(&h.find("binary_sensor", id)).state, "unavailable");
        h.call("switch.turn_on", &[&enable], json!({})).unwrap();
        assert!(h.call("number.set_value", &[&sensitivity], json!({"value":5})).is_err());
        h.call("number.set_value", &[&sensitivity], json!({"value":4})).unwrap();
        assert_eq!(h.state(&sensitivity).state, "4");
        assert_eq!(b.state().puts.last().unwrap().1, json!({"sensitivity":{"sensitivity":4}}));
        assert!(b.state().requests.contains(&("PUT".into(), format!("/clip/v2/resource/{kind}/{id}"))));
    }
}

#[test]
fn motionaware_unready_areas_never_present_stale_motion_as_current() {
    let b = Bridge::new();
    motion_area(&b);
    let mut h = configured(&b);
    let motion = h.find("binary_sensor", "area-convenience");
    let health = h.find("sensor", "area-kitchen");
    for value in
        [json!("not_running"), json!("recovering"), json!("unrecoverable"), json!("future-status"), Value::Null]
    {
        b.set_resource("area-kitchen", |r| r["health"] = value.clone());
        refresh(&mut h);
        assert_eq!(h.state(&motion).state, "unavailable");
        let expected = if value == "future-status" || value.is_null() { "unknown" } else { value.as_str().unwrap() };
        assert_eq!(h.state(&health).state, expected);
        assert_eq!(
            h.state(&h.find("switch", "area-kitchen:enabled")).state,
            "on",
            "configuration stays usable during recovery"
        );
    }
    b.set_resource("area-kitchen", |r| r["health"] = json!("degraded"));
    refresh(&mut h);
    assert_eq!(h.state(&motion).state, "on");
    assert_eq!(h.attr(&motion, "motion_area_health"), "degraded");
    b.set_resource("area-kitchen", |r| r["enabled"] = json!(false));
    refresh(&mut h);
    assert_eq!(h.state(&motion).state, "unavailable");
    b.set_resource("area-kitchen", |r| r["enabled"] = json!(true));
    b.set_resource("area-convenience", |r| {
        r.as_object_mut().unwrap().remove("enabled");
    });
    refresh(&mut h);
    assert_eq!(h.state(&motion).state, "unavailable");
}

#[test]
fn motionaware_resolves_owner_or_service_list_and_isolates_missing_or_conflicting_areas() {
    let b = Bridge::new();
    motion_area(&b);
    let mut h = configured(&b);
    let motion = h.find("binary_sensor", "area-convenience");
    let control = h.find("switch", "area-convenience:enabled");
    b.set_resource("area-kitchen", |r| r["services"] = json!([]));
    refresh(&mut h);
    assert_eq!(h.state(&motion).state, "on", "owner identifies the area even when services are omitted");
    b.set_resource("area-kitchen", |r| {
        r["services"] = json!([{"rid":"area-convenience","rtype":"convenience_area_motion"}]);
    });
    b.set_resource("area-convenience", |r| r["owner"] = json!({"rid":"bridge-res","rtype":"bridge"}));
    refresh(&mut h);
    assert_eq!(h.state(&motion).state, "on", "a unique service binding resolves a bridge-owned resource");
    let saved = b.state().resources.into_iter().find(|r| r["id"] == "area-kitchen").unwrap();
    b.0.lock().unwrap().resources.retain(|r| r["id"] != "area-kitchen");
    refresh(&mut h);
    assert_eq!(h.state(&motion).state, "unavailable");
    assert_eq!(h.state(&control).state, "unavailable");
    assert_eq!(h.state(&h.find("light", KITCHEN)).state, "on");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    assert!(h.call("switch.turn_off", &[&control], json!({})).is_err());
    b.0.lock().unwrap().resources.push(saved.clone());
    refresh(&mut h);
    assert_eq!(h.find("binary_sensor", "area-convenience"), motion);
    assert_eq!(h.state(&motion).state, "on");
    let mut conflict = saved;
    conflict["id"] = json!("area-conflict");
    b.0.lock().unwrap().resources.push(conflict);
    refresh(&mut h);
    assert_eq!(h.state(&motion).state, "unavailable");
    assert!(h.attr(&motion, "error").as_str().unwrap().contains("conflicting"));
    assert!(b.state().puts.is_empty());
}

#[test]
fn motionaware_push_changes_area_names_health_and_services_without_polling() {
    let b = Bridge::new();
    motion_area(&b);
    let mut h = streaming(&b);
    let motion = h.find("binary_sensor", "area-convenience");
    let security = h.find("binary_sensor", "area-security");
    let count = b.state().requests.len();
    b.push_event(envelope("area-state","update",1,json!([
        {"id":"area-kitchen","type":"motion_area_configuration","name":"Cooking motion","health":"not_running"},
        {"id":"area-security","type":"security_area_motion","motion":{"motion_valid":true,"motion_report":{"motion":true}}}
    ])));
    h.host_mut().clock_ms = NOW + 1000;
    h.fire_timer("events").unwrap();
    assert_eq!(h.state(&motion).state, "unavailable");
    assert_eq!(h.state(&security).state, "unavailable");
    assert_eq!(h.state(&motion).device.as_deref(), Some("Cooking motion"));
    b.push_event(envelope(
        "area-ready",
        "update",
        2,
        json!([{"id":"area-kitchen","type":"motion_area_configuration","health":"healthy"}]),
    ));
    h.host_mut().clock_ms = NOW + 2000;
    h.fire_timer("events").unwrap();
    assert_eq!(h.state(&security).state, "on");
    b.push_event(envelope(
        "area-removed",
        "delete",
        3,
        json!([{"id":"area-kitchen","type":"motion_area_configuration"}]),
    ));
    h.host_mut().clock_ms = NOW + 3000;
    h.fire_timer("events").unwrap();
    assert_eq!(h.state(&motion).state, "unavailable");
    assert_eq!(b.state().requests.len(), count, "area events use the same bounded snapshot reconciliation");
}

#[test]
fn motionaware_cache_recovers_and_removes_deleted_area_entities_after_restart() {
    let b = Bridge::new();
    motion_area(&b);
    let mut h = configured(&b);
    let ids: Vec<_> =
        h.host().entities.values().filter(|e| e.unique_id.starts_with("area-")).map(|e| e.entity_id.clone()).collect();
    b.0.lock().unwrap().responses.insert("GET /clip/v2/resource".into(), (503, json!({})));
    h.restart().unwrap();
    for id in &ids {
        assert_eq!(h.state(id).state, "unavailable");
    }
    b.0.lock().unwrap().responses.clear();
    refresh(&mut h);
    assert_eq!(h.state(&h.find("binary_sensor", "area-convenience")).state, "on");
    b.0.lock().unwrap().resources.retain(|r| !r["id"].as_str().unwrap().starts_with("area-"));
    h.restart().unwrap();
    for id in ids {
        assert!(!h.entity_ids().contains(&id));
    }
    assert!(b.state().puts.is_empty());
}

#[test]
fn sensor_enable_controls_use_the_correct_resource_and_can_reenable_disabled_sensors() {
    let b = Bridge::new();
    sensor_controls(&b);
    let mut h = configured(&b);
    assert!(b.state().puts.is_empty(), "discovering configuration controls never writes them");
    for (id, kind) in [
        ("motion", "motion"),
        ("camera-motion", "camera_motion"),
        ("group-motion", "grouped_motion"),
        ("temperature", "temperature"),
        ("light-level", "light_level"),
        ("group-light-level", "grouped_light_level"),
        ("contact", "contact"),
    ] {
        let control = h.find("switch", &format!("{id}:enabled"));
        assert_eq!(h.state(&control).state, "on");
        h.call("switch.turn_off", &[&control], json!({})).unwrap();
        assert_eq!(h.state(&control).state, "off", "a disabled sensor's enable switch stays available");
        assert_eq!(b.state().puts.last().unwrap(), &(id.into(), json!({"enabled":false})));
        assert!(b.state().requests.contains(&("PUT".into(), format!("/clip/v2/resource/{kind}/{id}"))));
        let count = b.state().puts.len();
        h.call("switch.toggle", &[&control, &control], json!({})).unwrap();
        assert_eq!(b.state().puts.len(), count + 1, "duplicate targets are written once");
        assert_eq!(h.state(&control).state, "on");
    }
    let motion = h.find("binary_sensor", "motion");
    let enable = h.find("switch", "motion:enabled");
    assert_eq!(h.state(&enable).device, h.state(&motion).device);
    h.call("switch.turn_off", &[&enable], json!({})).unwrap();
    assert_eq!(h.state(&motion).state, "unavailable");
    h.call("switch.turn_on", &[&enable], json!({})).unwrap();
    assert_eq!(h.state(&motion).state, "on");
    assert!(
        !h.host()
            .entities
            .values()
            .any(|e| e.domain == "switch" && matches!(e.unique_id.as_str(), "battery:enabled" | "tamper:enabled"))
    );
}

#[test]
fn sensor_sensitivity_uses_reported_limits_and_validates_all_targets_before_writing() {
    let b = Bridge::new();
    sensor_controls(&b);
    let mut h = configured(&b);
    let motion = h.find("number", "motion:sensitivity");
    let camera = h.find("number", "camera-motion:sensitivity");
    assert_eq!(h.attr(&motion, "min"), 0);
    assert_eq!(h.attr(&motion, "max"), 2);
    assert_eq!(h.attr(&camera, "max"), 10);
    assert_eq!(h.attr(&motion, "step"), 1);
    for data in [
        json!({}),
        json!({"value":-1}),
        json!({"value":3}),
        json!({"value":1.5}),
        json!({"value":"1"}),
        json!({"value":true}),
        json!({"value":null}),
        json!({"value":1,"max":10}),
    ] {
        assert!(h.call("number.set_value", &[&motion], data).is_err());
    }
    assert!(h.call("number.set_value", &[&camera, &motion], json!({"value":5})).is_err());
    let enable = h.find("switch", "motion:enabled");
    assert!(h.call("switch.turn_on", &[&enable], json!({"enabled":false})).is_err());
    let light = h.find("light", KITCHEN);
    assert!(h.call("switch.turn_off", &[&enable, &light], json!({})).is_err());
    assert!(h.call("number.set_value", &[&enable], json!({"value":1})).is_err());
    assert!(b.state().puts.is_empty());
    for value in [0.0, 2.0] {
        h.call("number.set_value", &[&motion], json!({"value":value})).unwrap();
        assert_eq!(b.state().puts.last().unwrap().1, json!({"sensitivity":{"sensitivity":value as u32}}));
        assert_eq!(h.state(&motion).state, (value as u32).to_string());
    }
    h.call("number.set_value", &[&camera], json!({"value":10})).unwrap();
    assert!(b.state().requests.contains(&("PUT".into(), "/clip/v2/resource/camera_motion/camera-motion".into())));
    b.set_resource("motion", |r| r["sensitivity"]["sensitivity_max"] = json!(1));
    refresh(&mut h);
    assert_eq!(h.attr(&motion, "max"), 1);
    assert_eq!(h.state(&motion).state, "unknown", "out-of-range reported values are not clamped into observations");
    assert!(h.call("number.set_value", &[&motion], json!({"value":2})).is_err());
}

#[test]
fn sensor_controls_follow_push_updates_capability_removal_and_device_availability() {
    let b = Bridge::new();
    sensor_controls(&b);
    let mut h = streaming(&b);
    let enable = h.find("switch", "motion:enabled");
    let sensitivity = h.find("number", "motion:sensitivity");
    b.push_event(envelope(
        "sensor-settings",
        "update",
        1,
        json!([
            {"id":"motion","type":"motion","enabled":false,"sensitivity":{"sensitivity":2,"status":"changing"}}
        ]),
    ));
    h.host_mut().clock_ms = NOW + 1000;
    h.fire_timer("events").unwrap();
    assert_eq!(h.state(&enable).state, "off");
    assert_eq!(h.state(&sensitivity).state, "2");
    assert_eq!(h.attr(&sensitivity, "sensitivity_status"), "changing");
    b.push_event(envelope(
        "sensor-disconnected",
        "update",
        2,
        json!([
            {"id":"sensor-connectivity","type":"zigbee_connectivity","status":"disconnected"}
        ]),
    ));
    h.host_mut().clock_ms = NOW + 2000;
    h.fire_timer("events").unwrap();
    assert_eq!(h.state(&enable).state, "unavailable");
    assert_eq!(h.state(&sensitivity).state, "unavailable");
    assert!(h.call("switch.turn_on", &[&enable], json!({})).is_err());
    assert!(h.call("number.set_value", &[&sensitivity], json!({"value":1})).is_err());
    assert!(b.state().puts.is_empty());
    b.push_event(envelope(
        "remove-capability",
        "update",
        3,
        json!([
            {"id":"motion","type":"motion","sensitivity":null}
        ]),
    ));
    h.host_mut().clock_ms = NOW + 3000;
    h.fire_timer("events").unwrap();
    assert!(!h.entity_ids().contains(&sensitivity));
    b.push_event(envelope("remove-motion", "delete", 4, json!([{"id":"motion","type":"motion"}])));
    h.host_mut().clock_ms = NOW + 4000;
    h.fire_timer("events").unwrap();
    assert!(!h.entity_ids().contains(&enable));
}

#[test]
fn sensor_control_inventory_recovers_from_outages_and_reconciles_after_restart() {
    let b = Bridge::new();
    sensor_controls(&b);
    let mut h = configured(&b);
    let enable = h.find("switch", "motion:enabled");
    let sensitivity = h.find("number", "motion:sensitivity");
    b.set_resource("dev-sensor", |r| r["metadata"]["name"] = json!("Entry sensor"));
    refresh(&mut h);
    assert_eq!(h.find("switch", "motion:enabled"), enable);
    assert_eq!(h.state(&enable).device.as_deref(), Some("Entry sensor"));
    b.0.lock().unwrap().responses.insert("GET /clip/v2/resource".into(), (503, json!({})));
    h.restart().unwrap();
    assert_eq!(h.state(&enable).state, "unavailable");
    assert_eq!(h.state(&sensitivity).state, "unavailable");
    assert!(h.call("switch.turn_on", &[&enable], json!({})).is_err());
    b.0.lock().unwrap().responses.clear();
    b.set_resource("motion", |r| r["sensitivity"] = Value::Null);
    refresh(&mut h);
    assert_eq!(h.state(&enable).state, "on");
    assert!(!h.entity_ids().contains(&sensitivity));
    b.0.lock().unwrap().resources.retain(|r| r["id"] != "motion");
    h.restart().unwrap();
    assert!(!h.entity_ids().contains(&enable));
    assert!(b.state().puts.is_empty());
}

#[test]
fn sensor_controls_reject_unconfirmed_writes_without_retry_or_optimistic_state() {
    let b = Bridge::new();
    sensor_controls(&b);
    let mut h = configured(&b);
    let sensitivity = h.find("number", "motion:sensitivity");
    for (status, body) in [
        (503, json!({})),
        (302, json!({})),
        (200, json!({"data":[]})),
        (200, json!({"data":[{"rid":"wrong"}]})),
        (200, json!({"errors":[{"description":"busy"}],"data":[{"rid":"motion"}]})),
    ] {
        b.0.lock().unwrap().responses.insert("PUT /clip/v2/resource/motion/motion".into(), (status, body));
        let before = b.state().requests.iter().filter(|(m, _)| m == "PUT").count();
        assert!(h.call("number.set_value", &[&sensitivity], json!({"value":2})).is_err());
        assert_eq!(b.state().requests.iter().filter(|(m, _)| m == "PUT").count(), before + 1);
        assert_eq!(h.state(&sensitivity).state, "1");
    }
    // Acknowledgment without an updated snapshot is accepted but is not a new observation.
    b.0.lock()
        .unwrap()
        .responses
        .insert("PUT /clip/v2/resource/motion/motion".into(), (200, json!({"data":[{"rid":"motion"}]})));
    h.call("number.set_value", &[&sensitivity], json!({"value":2})).unwrap();
    assert_eq!(h.state(&sensitivity).state, "1");
    b.0.lock().unwrap().responses.insert("GET /clip/v2/resource".into(), (503, json!({})));
    h.call("number.set_value", &[&sensitivity], json!({"value":2})).unwrap();
    assert_eq!(
        h.state(&sensitivity).state,
        "unavailable",
        "an accepted command with a failed refresh cannot invent state"
    );
}

#[test]
fn sensor_controls_require_supported_fields_and_do_not_guess_missing_limits() {
    let b = Bridge::new();
    sensor_controls(&b);
    for id in ["group-motion", "temperature", "battery", "tamper"] {
        b.set_resource(id, |r| {
            r["enabled"] = json!(true);
            r["sensitivity"] = json!({"sensitivity":1,"sensitivity_max":2});
        });
    }
    let mut h = configured(&b);
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "number").count(), 2);
    for max in [Value::Null, json!(-1), json!(2.5), json!("10"), json!(4294967296_u64)] {
        b.set_resource("motion", |r| r["sensitivity"]["sensitivity_max"] = max);
        refresh(&mut h);
        assert!(!h.host().entities.values().any(|e| e.domain == "number" && e.unique_id == "motion:sensitivity"));
    }
    b.set_resource("motion", |r| {
        r["enabled"] = json!("true");
        r["sensitivity"] = json!({"sensitivity":-1,"sensitivity_max":2,"status":"unexpected"});
    });
    refresh(&mut h);
    assert!(!h.host().entities.values().any(|e| e.domain == "switch" && e.unique_id == "motion:enabled"));
    let sensitivity = h.find("number", "motion:sensitivity");
    assert_eq!(h.state(&sensitivity).state, "unknown");
    assert_eq!(h.attr(&sensitivity, "sensitivity_status"), "unknown");
    assert!(b.state().puts.is_empty());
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
    let status = h.state(&h.find("sensor", "connection"));
    assert_eq!(status.state, "needs_pairing");
    assert!(
        status.attributes["prompt"]["text"].as_str().unwrap().contains("link button"),
        "the setup panel asks for it"
    );
    // Waiting to be paired isn't a failure: polling stays quiet until then.
    let said = |h: &Harness| h.host().logs.iter().filter(|(_, m)| m.contains("Pair bridge")).count();
    let before = said(&h);
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(said(&h), before, "{:?}", h.host().logs);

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
