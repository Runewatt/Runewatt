use runewatt_harness::fakes::roku::Device;
use runewatt_harness::*;
use std::time::Duration;

const TV: &str = "192.168.1.60";
const STICK: &str = "192.168.1.61";

fn devices() -> (Device, Device, FakeNet) {
    let (tv, stick) =
        (Device::new("Living Room TV", "X00400ABCDEF", true), Device::new("Bedroom", "YN00AA112233", false));
    let net = FakeNet::new().http(TV, tv.clone()).http(STICK, stick.clone()).ssdp(tv.ssdp(TV)).ssdp(stick.ssdp(STICK));
    (tv, stick, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("roku").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_devices_by_ssdp() {
    let (_tv, _stick, net) = devices();
    let h = started(net, json!({}));
    let tv = h.find("media_player", "roku-X00400ABCDEF");
    assert_eq!(tv, "media_player.living_room_tv");
    assert_eq!(h.state(&tv).state, "idle");
    assert_eq!(h.state(&tv).supported_features, 19897);
    assert_eq!(h.attr(&tv, "device_class"), json!("tv"));
    assert_eq!(h.attr(&tv, "source_list"), json!(["Home", "Netflix", "YouTube", "Hulu & Live"]));
    assert_eq!(h.attr(&tv, "source"), json!("Home"));
    let stick = h.find("media_player", "roku-YN00AA112233");
    assert_eq!(h.state(&stick).supported_features, 18481);
    assert_eq!(h.attr(&stick, "device_class"), json!("receiver"));
}

#[test]
fn apps_playback_and_tv_controls() {
    let (tv, stick, net) = devices();
    let mut h = started(net, json!({}));
    let t = h.find("media_player", "roku-X00400ABCDEF");
    h.call("media_player.select_source", &[&t], json!({ "source": "youtube" })).unwrap();
    assert_eq!(tv.state().launched, vec!["837"]);
    assert_eq!(h.attr(&t, "source"), json!("YouTube"));
    assert_eq!(h.attr(&t, "app_id"), json!("837"));
    assert!(h.call("media_player.select_source", &[&t], json!({ "source": "Nope" })).is_err());

    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&t).state, "playing");
    assert_eq!(h.attr(&t, "media_duration"), json!(5400.0));

    // Play is a toggle on Roku: play while playing sends nothing.
    h.call("media_player.media_play", &[&t], json!({})).unwrap();
    assert!(tv.state().keys.is_empty());
    h.call("media_player.media_pause", &[&t], json!({})).unwrap();
    assert_eq!(tv.state().keys, vec!["Play"]);
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&t).state, "paused");

    h.call("media_player.volume_up", &[&t], json!({})).unwrap();
    assert_eq!(tv.state().volume, 11);
    h.call("roku_ecp.send_key", &[&t], json!({ "key": "home" })).unwrap();
    assert_eq!(tv.state().keys.last().unwrap(), "Home");
    assert!(h.call("roku_ecp.send_key", &[&t], json!({ "key": "Explode" })).is_err());
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&t).state, "idle");

    h.call("media_player.turn_off", &[&t], json!({})).unwrap();
    assert_eq!(tv.state().power, "DisplayOff");
    assert_eq!(h.state(&t).state, "off");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&t).state, "off");
    h.call("media_player.turn_on", &[&t], json!({})).unwrap();
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&t).state, "idle");

    // A player has no power or volume.
    let s = h.find("media_player", "roku-YN00AA112233");
    assert!(h.call("media_player.turn_off", &[&s], json!({})).is_err());
    assert!(h.call("media_player.volume_up", &[&s], json!({})).is_err());
    assert!(stick.state().keys.is_empty());
}

#[test]
fn changes_elsewhere_lockout_and_going_away() {
    let (tv, _stick, net) = devices();
    let mut h = started(net, json!({ "poll_seconds": 5 }));
    let t = h.find("media_player", "roku-X00400ABCDEF");

    // Someone used the remote.
    {
        let mut s = tv.state();
        s.active = Some("12".into());
        s.player = "play".into();
        s.position_ms = 61_000;
    }
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&t).state, "playing");
    assert_eq!(h.attr(&t, "source"), json!("Netflix"));
    assert_eq!(h.attr(&t, "media_position"), json!(61.0));

    // "Control by mobile apps" is off.
    tv.state().locked = true;
    let e = h.call("media_player.media_pause", &[&t], json!({})).unwrap_err();
    assert!(e.contains("Control by mobile apps"), "{e}");
    tv.state().locked = false;

    tv.state().offline = true;
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&t).state, "unavailable");
    tv.state().offline = false;
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&t).state, "playing");
}

#[test]
fn typed_addresses_without_discovery() {
    let tv = Device::new("Den", "X004000000AA", true);
    let net = FakeNet::new().http(TV, tv.clone());
    let h = started(net, json!({ "hosts": [TV], "discover": false }));
    assert_eq!(h.find("media_player", "roku-X004000000AA"), "media_player.den");

    let mut bad = Harness::new("roku").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
}
