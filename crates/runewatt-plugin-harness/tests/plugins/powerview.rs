use runewatt_harness::fakes::powerview::Hub;
use runewatt_harness::*;

fn harness(generation: u8, host: &str) -> (Hub, Harness) {
    let hub = Hub::new(generation);
    let mut h = Harness::new("powerview")
        .config(json!({ "host": host }))
        .net(FakeNet::new().http(host, hub.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    (hub, h)
}

#[test]
fn gen3_detect_list_and_move() {
    let (hub, mut h) = harness(3, "powerview-g3.local");
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("Three")));
    let left = h.find("cover", "powerview-g3.local-11");
    assert_eq!(left, "cover.living_room_left");
    assert_eq!(h.state(&left).state, "open");
    assert_eq!(h.attr(&left, "current_position"), json!(100));
    assert_eq!(h.attr(&left, "battery"), json!("high"));
    let right = h.find("cover", "powerview-g3.local-13");
    assert_eq!(h.state(&right).state, "closed");

    h.call("cover.set_cover_position", &[&left], json!({ "position": 25 })).unwrap();
    assert_eq!(hub.shade(11).primary, 0.25);
    assert_eq!(h.attr(&left, "current_position"), json!(25));

    h.call("cover.close_cover", &[&left, &right], json!({})).unwrap();
    assert_eq!(hub.shade(11).primary, 0.0);
    assert_eq!(h.state(&left).state, "closed");

    h.call("cover.open_cover", &[&right], json!({})).unwrap();
    h.call("cover.stop_cover", &[&right], json!({})).unwrap();
    assert!(!hub.shade(13).moving);
    assert!(hub.state().requests.iter().any(|r| r == "PUT http://powerview-g3.local/home/shades/stop?ids=13"));
}

#[test]
fn gen2_raw_positions_and_base64_names() {
    let (hub, mut h) = harness(2, "192.168.1.40");
    let bed = h.find("cover", "192.168.1.40-22");
    assert_eq!(bed, "cover.bedroom");
    assert_eq!(h.attr(&bed, "current_position"), json!(50));
    h.call("cover.set_cover_position", &[&bed], json!({ "position": 80 })).unwrap();
    assert!((hub.shade(22).primary - 0.8).abs() < 0.0001);
    h.call("cover.stop_cover", &[&bed], json!({})).unwrap();
    let last = h.host().http_log.last().unwrap().clone();
    assert_eq!(last.request_body, r#"{"shade":{"motion":"stop"}}"#);
}

#[test]
fn polling_and_unreachable_hub() {
    let (hub, mut h) = harness(3, "powerview-g3.local");
    hub.0.lock().unwrap().shades[2].primary = 1.0;
    h.advance(std::time::Duration::from_secs(30)).unwrap();
    assert_eq!(h.attr(&h.find("cover", "powerview-g3.local-22"), "current_position"), json!(100));

    h.host_mut().lan.net = Box::new(FakeNet::new());
    h.advance(std::time::Duration::from_secs(90)).unwrap();
    assert_eq!(h.state(&h.find("cover", "powerview-g3.local-22")).state, "unavailable");
}

#[test]
fn no_hub_at_address() {
    let mut h =
        Harness::new("powerview").config(json!({ "host": "192.168.1.99" })).net(FakeNet::new()).build().unwrap();
    assert!(h.init().unwrap_err().contains("no PowerView hub"));
}
