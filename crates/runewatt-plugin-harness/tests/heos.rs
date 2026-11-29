use runewatt_harness::fakes::heos::{Heos, Player};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.80";
const LR: i64 = -1_465_850_739;
const KITCHEN: i64 = 845_123_456;

fn net(sys: &Heos) -> FakeNet {
    sys.register(FakeNet::new(), IP).ssdp(Heos::ssdp(IP))
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("heos").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn signed_in() -> Value {
    json!({ "username": "me@example.com", "password": "secret&=pw" })
}

#[test]
fn finds_the_players_and_follows_their_events() {
    let sys = Heos::new();
    let mut h = started(net(&sys), json!({}));
    let lr = h.find("media_player", &format!("heos-{LR}"));
    let kitchen = h.find("media_player", &format!("heos-{KITCHEN}"));
    assert_eq!(lr, "media_player.living_room");
    assert_eq!(h.state(&lr).state, "playing");
    assert_eq!(h.state(&lr).supported_features, 319037);
    assert_eq!(h.attr(&lr, "device_class"), json!("speaker"));
    assert_eq!(h.attr(&lr, "media_title"), json!("Blue in Green"));
    assert_eq!(h.attr(&lr, "media_artist"), json!("Miles Davis"));
    assert_eq!(h.attr(&lr, "media_album_name"), json!("Kind of Blue"));
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.25));
    assert_eq!(h.attr(&lr, "repeat"), json!("off"));
    assert_eq!(h.attr(&lr, "source_list"), json!([]));
    assert_eq!(h.state(&kitchen).state, "idle");
    assert_eq!(h.attr(&kitchen, "media_title"), Value::Null);

    // Changes made elsewhere arrive as events; nothing is polled.
    let asked = sys.state().commands.len();
    sys.change(LR, |p| p.volume = 40, "player_volume_changed", &format!("pid={LR}&level=40&mute=off"));
    sys.event("player_now_playing_progress", &format!("pid={LR}&cur_pos=65000&duration=200000"));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.4));
    assert_eq!(h.attr(&lr, "media_position"), json!(65));
    assert_eq!(h.attr(&lr, "media_duration"), json!(200));
    sys.change(LR, |p| p.state = "pause".into(), "player_state_changed", &format!("pid={LR}&state=pause"));
    sys.change(KITCHEN, |p| p.shuffle = true, "shuffle_mode_changed", &format!("pid={KITCHEN}&shuffle=on"));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&lr).state, "paused");
    assert_eq!(h.attr(&kitchen, "shuffle"), json!(true));
    assert_eq!(sys.state().commands.len(), asked);

    // A new player joins.
    sys.state().players.push(Player::new(77, "Office", "HEOS 1"));
    sys.event("players_changed", "");
    h.advance(Duration::from_secs(1)).unwrap();
    let office = h.find("media_player", "heos-77");
    assert_eq!(h.state(&office).state, "idle");

    // The heartbeat keeps the connection open.
    h.advance(Duration::from_secs(30)).unwrap();
    assert!(sys.state().commands.iter().any(|c| c == "system/heart_beat"));
    assert_eq!(sys.state().connections, 1);
}

#[test]
fn plays_pauses_skips_and_sets_the_volume() {
    let sys = Heos::new();
    let mut h = started(net(&sys), json!({}));
    let lr = h.find("media_player", &format!("heos-{LR}"));

    h.call("media_player.volume_set", &[&lr], json!({ "volume_level": 0.33 })).unwrap();
    assert_eq!(sys.player(LR).volume, 33);
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.33));
    h.call("media_player.volume_up", &[&lr], json!({})).unwrap();
    assert_eq!(sys.player(LR).volume, 38);
    h.call("media_player.volume_mute", &[&lr], json!({ "is_volume_muted": true })).unwrap();
    assert!(sys.player(LR).mute);
    assert_eq!(h.attr(&lr, "is_volume_muted"), json!(true));

    h.call("media_player.media_play_pause", &[&lr], json!({})).unwrap();
    assert_eq!(sys.player(LR).state, "pause");
    assert_eq!(h.state(&lr).state, "paused");
    h.call("media_player.media_next_track", &[&lr], json!({})).unwrap();
    assert_eq!(h.attr(&lr, "media_title"), json!("So What"));
    h.call("media_player.media_previous_track", &[&lr], json!({})).unwrap();
    assert_eq!(h.attr(&lr, "media_title"), json!("Blue in Green"));
    h.call("media_player.media_play", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "playing");

    h.call("media_player.shuffle_set", &[&lr], json!({ "shuffle": true })).unwrap();
    h.call("media_player.repeat_set", &[&lr], json!({ "repeat": "all" })).unwrap();
    assert!(sys.player(LR).shuffle);
    assert_eq!(sys.player(LR).repeat, "on_all");
    assert_eq!(h.attr(&lr, "repeat"), json!("all"));

    let url = "http://radio.example/stream.mp3?bitrate=128&format=mp3";
    h.call("media_player.play_media", &[&lr], json!({ "media_content_id": url, "media_content_type": "music" }))
        .unwrap();
    assert_eq!(sys.state().streams, vec![(LR, url.to_string())]);
    let err = h
        .call(
            "media_player.play_media",
            &[&lr],
            json!({ "media_content_id": "spotify:track:1", "media_content_type": "music" }),
        )
        .unwrap_err();
    assert!(err.contains("http(s) URL"), "{err}");
    // Signed out, there are no favorites to choose from.
    let err = h.call("media_player.select_source", &[&lr], json!({ "source": "Jazz FM" })).unwrap_err();
    assert!(err.contains("no HEOS favorite \"Jazz FM\""), "{err}");

    h.call("media_player.media_stop", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "idle");
    assert_eq!(h.attr(&lr, "media_title"), Value::Null);
}

#[test]
fn signs_in_for_the_favorites() {
    let sys = Heos::new();
    let mut h = started(net(&sys), signed_in());
    assert!(sys.state().signed_in);
    let kitchen = h.find("media_player", &format!("heos-{KITCHEN}"));
    assert_eq!(h.attr(&kitchen, "source_list"), json!(["Jazz FM", "Morning Mix"]));
    h.call("media_player.select_source", &[&kitchen], json!({ "source": "jazz fm" })).unwrap();
    assert_eq!(sys.player(KITCHEN).station.as_deref(), Some("Jazz FM"));
    assert_eq!(h.state(&kitchen).state, "playing");
    assert_eq!(h.attr(&kitchen, "source"), json!("Jazz FM"));
    assert_eq!(h.attr(&kitchen, "media_title"), json!("Live on Jazz FM"));

    // A new favorite shows up when the device says the sources changed.
    sys.state().favorites.push("Evening Chill".into());
    sys.event("sources_changed", "");
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&kitchen, "source_list"), json!(["Jazz FM", "Morning Mix", "Evening Chill"]));

    let sys = Heos::new();
    let h = started(net(&sys), json!({ "username": "me@example.com", "password": "wrong" }));
    assert!(!sys.state().signed_in);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("couldn't sign in")), "{:?}", h.host().logs);
    let kitchen = h.find("media_player", &format!("heos-{KITCHEN}"));
    assert_eq!(h.attr(&kitchen, "source_list"), json!([]));
}

#[test]
fn reconnects_after_an_outage() {
    let sys = Heos::new();
    let mut h = started(net(&sys), json!({}));
    let lr = h.find("media_player", &format!("heos-{LR}"));
    sys.state().offline = true;
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(h.state(&lr).state, "unavailable");
    h.advance(Duration::from_secs(10)).unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("can't reach a HEOS device")), "{:?}", h.host().logs);
    assert_eq!(h.state(&lr).state, "unavailable");

    sys.state().offline = false;
    sys.state().players[0].volume = 55;
    h.advance(Duration::from_secs(31)).unwrap();
    assert_eq!(h.state(&lr).state, "playing");
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.55));
    assert_eq!(sys.state().connections, 2);
}

#[test]
fn uses_a_typed_address() {
    let sys = Heos::new();
    let net = sys.register(FakeNet::new(), "192.168.1.81");
    let h = started(net, json!({ "hosts": ["192.168.1.81"], "discover": false }));
    assert_eq!(h.entity_ids().len(), 2);

    let mut bad = Harness::new("heos").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
}
