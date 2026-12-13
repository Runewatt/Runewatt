use runewatt_harness::fakes::sonos::Player;
use runewatt_harness::*;
use std::time::Duration;

const LR: &str = "RINCON_48A6B8000001001400";
const KT: &str = "RINCON_48A6B8000002001400";

fn setup() -> (Player, Player, Harness) {
    let living =
        Player::new("192.168.1.21", "Living Room", LR).playing("Pyramid Song", "Radiohead", "Amnesiac & B-Sides");
    let kitchen = Player::new("192.168.1.22", "Kitchen", KT);
    let net = FakeNet::new()
        .http("192.168.1.21", living.clone())
        .http("192.168.1.22", kitchen.clone())
        .ssdp(living.ssdp())
        .ssdp(kitchen.ssdp());
    let mut h = Harness::new("sonos").net(net).build().unwrap();
    h.init().unwrap();
    (living, kitchen, h)
}

#[test]
fn discovers_players_and_now_playing() {
    let (_l, _k, h) = setup();
    let lr = h.find("media_player", LR);
    assert_eq!(lr, "media_player.living_room");
    assert_eq!(h.state(&lr).state, "playing");
    assert_eq!(h.attr(&lr, "media_title"), json!("Pyramid Song"));
    assert_eq!(h.attr(&lr, "media_artist"), json!("Radiohead"));
    assert_eq!(h.attr(&lr, "media_album_name"), json!("Amnesiac & B-Sides"), "double-escaped DIDL is decoded");
    assert_eq!(h.attr(&lr, "entity_picture"), json!("http://192.168.1.21:1400/getaa?s=1&u=x-sonos-spotify%3a1"));
    assert_eq!(h.attr(&lr, "media_duration"), json!(210));
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.2));
    let kt = h.find("media_player", KT);
    assert_eq!(h.state(&kt).state, "idle");
}

#[test]
fn transport_and_volume() {
    let (living, _k, mut h) = setup();
    let lr = h.find("media_player", LR);
    h.call("media_player.media_pause", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "paused");
    h.call("media_player.media_play_pause", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "playing");
    h.call("media_player.media_next_track", &[&lr], json!({})).unwrap();
    assert_eq!(h.attr(&lr, "media_title"), json!("Pyramid Song (Next)"));

    h.call("media_player.volume_set", &[&lr], json!({ "volume_level": 0.35 })).unwrap();
    assert_eq!(living.state().volume, 35);
    h.call("media_player.volume_up", &[&lr], json!({})).unwrap();
    assert_eq!(living.state().volume, 37);
    h.call("media_player.volume_mute", &[&lr], json!({ "is_volume_muted": true })).unwrap();
    assert_eq!(h.attr(&lr, "is_volume_muted"), json!(true));
}

#[test]
fn upnp_errors_surface_cleanly() {
    let (_l, kitchen, mut h) = setup();
    let kt = h.find("media_player", KT);
    let err = h.call("media_player.media_play", &[&kt], json!({})).unwrap_err();
    assert!(err.contains("UPnP error 701"), "{err}");

    kitchen.0.lock().unwrap().is_member = true;
    let err = h.call("media_player.media_stop", &[&kt], json!({})).unwrap_err();
    assert!(err.contains("UPnP error 800"), "{err}");
}

#[test]
fn polling_and_configured_hosts() {
    let (living, _k, mut h) = setup();
    living.0.lock().unwrap().transport = "STOPPED".into();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&h.find("media_player", LR)).state, "idle");

    // With explicit hosts, no SSDP capability is exercised, and only listed hosts are reachable.
    let kitchen = Player::new("192.168.1.22", "Kitchen", KT);
    let mut h = Harness::new("sonos")
        .config(json!({ "hosts": ["192.168.1.22"] }))
        .net(FakeNet::new().http("192.168.1.22", kitchen))
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(h.entity_ids(), vec!["media_player.kitchen".to_string()]);
}

#[test]
fn bonded_satellites_are_left_out() {
    const TV: &str = "RINCON_48A6B8000003001400";
    const SUB: &str = "RINCON_542A1B0000010001400";
    let zones = format!(
        r#"<ZoneGroupState><ZoneGroups><ZoneGroup Coordinator="{TV}" ID="{TV}:1"><ZoneGroupMember UUID="{TV}" ZoneName="Game Room TV" Invisible="0"><Satellite UUID="{SUB}" ZoneName="Sub" Invisible="1"/></ZoneGroupMember></ZoneGroup><ZoneGroup Coordinator="{LR}" ID="{LR}:2"><ZoneGroupMember UUID="{LR}" ZoneName="Living Room"/></ZoneGroup></ZoneGroups></ZoneGroupState>"#
    );
    // The sub answers SSDP and its description like any player, then refuses every command.
    let sub = Player::new("192.168.1.30", "Sub", SUB).satellite().zones(&zones);
    let tv = Player::new("192.168.1.31", "Game Room TV", TV).zones(&zones);
    let living = Player::new("192.168.1.21", "Living Room", LR).zones(&zones);
    let net = FakeNet::new()
        .http("192.168.1.30", sub.clone())
        .http("192.168.1.31", tv.clone())
        .http("192.168.1.21", living.clone())
        .ssdp(sub.ssdp())
        .ssdp(tv.ssdp())
        .ssdp(living.ssdp());
    let mut h = Harness::new("sonos").net(net).build().unwrap();
    h.init().unwrap();
    assert_eq!(h.entity_ids(), vec!["media_player.game_room_tv".to_string(), "media_player.living_room".to_string()]);
}

#[test]
fn revoked_discovered_grant_denies_players() {
    let living = Player::new("192.168.1.21", "Living Room", LR);
    let net = FakeNet::new().http("192.168.1.21", living.clone()).ssdp(living.ssdp());
    let mut h = Harness::new("sonos").net(net).revoke("lan:http:{discovered}").build().unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("denied: lan:http:192.168.1.21"), "{err}");
    assert!(living.state().actions.is_empty());
}
