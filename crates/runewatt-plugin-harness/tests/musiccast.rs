use runewatt_harness::fakes::musiccast::{OtherRenderer, Receiver, other_ssdp};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.70";
const TV: &str = "192.168.1.71";

fn receiver() -> (Receiver, FakeNet) {
    let r = Receiver::new("Living Room", "AC44F2A1B2C3");
    let net = FakeNet::new().http(IP, r.clone()).http(TV, OtherRenderer).ssdp(r.ssdp(IP)).ssdp(other_ssdp(TV));
    (r, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("musiccast").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_receivers_and_their_zones() {
    let (_r, net) = receiver();
    let h = started(net, json!({}));
    let main = h.find("media_player", "musiccast-AC44F2A1B2C3-main");
    assert_eq!(main, "media_player.living_room");
    assert_eq!(h.state(&main).state, "on");
    assert_eq!(h.state(&main).supported_features, 89533);
    assert_eq!(h.attr(&main, "source_list"), json!(["Spotify", "Net radio", "Apple TV", "Optical"]));
    assert_eq!(h.attr(&main, "source"), json!("Apple TV"));
    assert_eq!(h.attr(&main, "sound_mode_list"), json!(["Straight", "Hall in Munich", "2ch stereo"]));
    assert_eq!(h.attr(&main, "sound_mode"), json!("Straight"));
    assert_eq!(h.attr(&main, "volume_level"), json!(0.5));
    assert_eq!(h.attr(&main, "is_volume_muted"), json!(false));
    let patio = h.find("media_player", "musiccast-AC44F2A1B2C3-zone2");
    assert_eq!(patio, "media_player.living_room_patio");
    assert_eq!(h.state(&patio).state, "off");
    assert_eq!(h.state(&patio).supported_features, 23997);
    // The TV that also answered the search isn't a media player here.
    assert_eq!(h.entity_ids().iter().filter(|e| e.starts_with("media_player.")).count(), 2);
}

#[test]
fn zone_commands_and_playback() {
    let (r, net) = receiver();
    let mut h = started(net, json!({}));
    let main = h.find("media_player", "musiccast-AC44F2A1B2C3-main");
    h.call("media_player.volume_set", &[&main], json!({ "volume_level": 0.25 })).unwrap();
    assert_eq!(
        r.state().requests.iter().rfind(|q| q.starts_with("main/setVolume")).unwrap(),
        "main/setVolume?volume=40"
    );
    assert_eq!(h.attr(&main, "volume_level"), json!(0.25));
    h.call("media_player.volume_up", &[&main], json!({})).unwrap();
    assert_eq!(r.zone("main").volume, 41);
    h.call("media_player.volume_mute", &[&main], json!({ "is_volume_muted": true })).unwrap();
    assert_eq!(h.attr(&main, "is_volume_muted"), json!(true));
    h.call("media_player.select_sound_mode", &[&main], json!({ "sound_mode": "hall in munich" })).unwrap();
    assert_eq!(r.zone("main").program, "munich");
    assert_eq!(h.attr(&main, "sound_mode"), json!("Hall in Munich"));

    // Play controls need a network input.
    assert!(h.call("media_player.media_play", &[&main], json!({})).is_err());
    h.call("media_player.select_source", &[&main], json!({ "source": "Spotify" })).unwrap();
    assert_eq!(h.state(&main).state, "idle");
    assert_eq!(h.attr(&main, "media_title"), json!("Blue in Green"));
    assert_eq!(h.attr(&main, "media_artist"), json!("Miles Davis"));
    assert_eq!(h.attr(&main, "entity_picture"), json!(format!("http://{IP}/YamahaRemoteControl/AllArtwork/0.jpg")));
    h.call("media_player.media_play", &[&main], json!({})).unwrap();
    assert_eq!(h.state(&main).state, "playing");
    h.call("media_player.media_next_track", &[&main], json!({})).unwrap();
    assert_eq!(h.attr(&main, "media_title"), json!("next track"));
    h.call("media_player.media_pause", &[&main], json!({})).unwrap();
    assert_eq!(h.state(&main).state, "paused");
    assert!(h.call("media_player.select_source", &[&main], json!({ "source": "Phono" })).is_err());

    h.call("media_player.turn_off", &[&main], json!({})).unwrap();
    assert_eq!(r.zone("main").power, "standby");
    assert_eq!(h.state(&main).state, "off");

    // A zone in standby refuses volume, and says why.
    let patio = h.find("media_player", "musiccast-AC44F2A1B2C3-zone2");
    let e = h.call("media_player.volume_up", &[&patio], json!({})).unwrap_err();
    assert!(e.contains("guarded"), "{e}");
    h.call("media_player.turn_on", &[&patio], json!({})).unwrap();
    assert_eq!(h.state(&patio).state, "on");
    // Each zone has its own inputs.
    assert!(h.call("media_player.select_source", &[&patio], json!({ "source": "Apple TV" })).is_err());
    h.call("media_player.volume_set", &[&patio], json!({ "volume_level": 1.0 })).unwrap();
    assert_eq!(r.zone("zone2").volume, 60);
}

#[test]
fn changes_elsewhere_and_going_away() {
    let (r, net) = receiver();
    let mut h = started(net, json!({}));
    let main = h.find("media_player", "musiccast-AC44F2A1B2C3-main");
    let patio = h.find("media_player", "musiccast-AC44F2A1B2C3-zone2");

    // Someone used the MusicCast app.
    r.set_zone("main", |z| z.input = "net_radio".into());
    {
        let mut s = r.state();
        s.playback = "play".into();
        s.play_time = 42;
    }
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&main).state, "playing");
    assert_eq!(h.attr(&main, "source"), json!("Net radio"));
    assert_eq!(h.attr(&main, "media_position"), json!(42));
    assert_eq!(h.attr(&main, "media_duration"), json!(337));

    r.state().offline = true;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&main).state, "unavailable");
    assert_eq!(h.state(&patio).state, "unavailable");
    r.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&main).state, "playing");
    assert_eq!(h.state(&patio).state, "off");
}

#[test]
fn typed_addresses_without_discovery() {
    let r = Receiver::new("Den", "AC44F2000001");
    let net = FakeNet::new().http(IP, r.clone());
    let h = started(net, json!({ "hosts": [IP], "discover": false }));
    assert_eq!(h.find("media_player", "musiccast-AC44F2000001-main"), "media_player.den");

    let mut bad = Harness::new("musiccast").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
}
