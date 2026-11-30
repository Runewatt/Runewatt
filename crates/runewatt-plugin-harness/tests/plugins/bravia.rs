use runewatt_harness::fakes::bravia::Tv;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.70";
const PSK: &str = "1234";
const UID: &str = "bravia-4012345";

fn net(tv: &Tv) -> FakeNet {
    FakeNet::new().http(IP, tv.clone()).ssdp(tv.ssdp(IP))
}

fn tv() -> (Tv, FakeNet) {
    let tv = Tv::new("KD-55X85J", "4012345", PSK);
    let n = net(&tv);
    (tv, n)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("bravia").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_the_tv_and_reads_it() {
    let (_tv, net) = tv();
    let h = started(net, json!({ "psk": PSK }));
    let e = h.find("media_player", UID);
    assert_eq!(e, "media_player.sony_kd_55x85j");
    assert_eq!(h.state(&e).state, "on");
    assert_eq!(h.state(&e).supported_features, 23997);
    assert_eq!(h.attr(&e, "device_class"), json!("tv"));
    assert_eq!(h.attr(&e, "source_list"), json!(["HDMI 1", "PlayStation", "Netflix", "YouTube"]));
    assert_eq!(h.attr(&e, "source"), json!("PlayStation"));
    assert_eq!(h.attr(&e, "media_title"), json!("HDMI 2"));
    assert_eq!(h.attr(&e, "volume_level"), json!(0.18));
    assert_eq!(h.attr(&e, "is_volume_muted"), json!(false));
}

#[test]
fn power_volume_sources_and_buttons() {
    let (tv, net) = tv();
    let mut h = started(net, json!({ "psk": PSK }));
    let e = h.find("media_player", UID);

    h.call("media_player.volume_set", &[&e], json!({ "volume_level": 0.25 })).unwrap();
    assert_eq!(tv.state().volume, 25);
    assert_eq!(h.attr(&e, "volume_level"), json!(0.25));
    h.call("media_player.volume_up", &[&e], json!({})).unwrap();
    assert_eq!(tv.state().volume, 26);
    h.call("media_player.volume_mute", &[&e], json!({ "is_volume_muted": true })).unwrap();
    assert!(tv.state().mute);
    assert_eq!(h.attr(&e, "is_volume_muted"), json!(true));

    h.call("media_player.select_source", &[&e], json!({ "source": "hdmi 1" })).unwrap();
    assert_eq!(tv.state().playing.as_deref(), Some("extInput:hdmi?port=1"));
    assert_eq!(h.attr(&e, "source"), json!("HDMI 1"));
    h.call("media_player.select_source", &[&e], json!({ "source": "Netflix" })).unwrap();
    assert!(tv.state().app.as_deref().unwrap().contains("netflix"));
    // In an app, there's no input to show.
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.attr(&e, "source"), Value::Null);
    let err = h.call("media_player.select_source", &[&e], json!({ "source": "Laserdisc" })).unwrap_err();
    assert!(err.contains("no input or app \"Laserdisc\""), "{err}");

    h.call("media_player.media_pause", &[&e], json!({})).unwrap();
    h.call("media_player.media_next_track", &[&e], json!({})).unwrap();
    h.call("bravia.send_command", &[&e], json!({ "command": "home" })).unwrap();
    assert_eq!(tv.state().buttons, vec!["Pause", "Next", "Home"]);
    let err = h.call("bravia.send_command", &[&e], json!({ "command": "Teletext" })).unwrap_err();
    assert!(err.contains("no \"Teletext\" button"), "{err}");

    h.call("media_player.turn_off", &[&e], json!({})).unwrap();
    assert_eq!(tv.state().power, "standby");
    assert_eq!(h.state(&e).state, "off");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&e).state, "off");
    assert_eq!(h.attr(&e, "volume_level"), Value::Null);
    h.call("media_player.turn_on", &[&e], json!({})).unwrap();
    assert_eq!(tv.state().power, "active");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&e).state, "on");
}

#[test]
fn explains_a_wrong_key_and_notices_outages() {
    let (tv, n) = tv();
    let h = started(n, json!({ "psk": "9999" }));
    assert!(h.entity_ids().is_empty());
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("refused the pre-shared key")), "{:?}", h.host().logs);

    let mut bad = Harness::new("bravia").config(json!({})).net(net(&tv)).build().unwrap();
    assert!(bad.init().unwrap_err().contains("pre-shared key"));

    let mut h = started(net(&tv), json!({ "psk": PSK }));
    let e = h.find("media_player", UID);
    tv.state().offline = true;
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&e).state, "unavailable");
    tv.state().offline = false;
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&e).state, "on");
}

#[test]
fn uses_a_typed_address() {
    let tv = Tv::new("XR-65A80J", "4099999", PSK);
    let net = FakeNet::new().http("192.168.1.71", tv.clone());
    let h = started(net, json!({ "psk": PSK, "hosts": ["192.168.1.71"], "discover": false }));
    let e = h.find("media_player", "bravia-4099999");
    assert_eq!(e, "media_player.sony_xr_65a80j");
    assert_eq!(h.state(&e).state, "on");
}
