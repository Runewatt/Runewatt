use runewatt_harness::fakes::google_cast::{Cast, NS_HEARTBEAT, NS_RECEIVER};
use runewatt_harness::*;
use std::time::Duration;

const TV_IP: &str = "192.168.1.50";
const TV_ID: &str = "4f1c2a9e7b3d4c5e8f9a0b1c2d3e4f50";
const SPEAKER_IP: &str = "192.168.1.51";
const SPEAKER_ID: &str = "77aa01bc23de45f6a7b8c9d0e1f2a3b4";
const GROUP_PORT: u16 = 32187;
const GROUP_ID: &str = "0be1c2d3e4f5a6b7c8d9e0f1a2b3c4d5";
/// Pause, seek, volume set and mute, turn off, play media, volume step, stop, play.
const FEATURES: u32 = 22287;

fn tv_on(net: FakeNet, tv: &Cast) -> FakeNet {
    tv.register(net, TV_IP, 8009).mdns(Cast::mdns(TV_IP, 8009, TV_ID, "Living Room TV", "Chromecast", 4101))
}

fn speaker_on(net: FakeNet, speaker: &Cast) -> FakeNet {
    speaker.register(net, SPEAKER_IP, 8009).mdns(Cast::mdns(
        SPEAKER_IP,
        8009,
        SPEAKER_ID,
        "Kitchen speaker",
        "Google Nest Mini",
        2052,
    ))
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("google-cast").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn tv_id(h: &Harness) -> String {
    h.find("media_player", &format!("cast-{TV_ID}"))
}

#[test]
fn finds_the_devices_and_follows_them() {
    let (tv, speaker) = (Cast::playing(), Cast::new());
    let mut h = started(speaker_on(tv_on(FakeNet::new(), &tv), &speaker), json!({}));
    let lr = tv_id(&h);
    let kitchen = h.find("media_player", &format!("cast-{SPEAKER_ID}"));
    assert_eq!(lr, "media_player.living_room_tv");
    assert_eq!(h.state(&lr).state, "playing");
    assert_eq!(h.state(&lr).supported_features, FEATURES);
    assert_eq!(h.attr(&lr, "device_class"), json!("tv"));
    assert_eq!(h.attr(&lr, "app_name"), json!("Default Media Receiver"));
    assert_eq!(h.attr(&lr, "media_title"), json!("Blue in Green"));
    assert_eq!(h.attr(&lr, "media_artist"), json!("Miles Davis"));
    assert_eq!(h.attr(&lr, "media_album_name"), json!("Kind of Blue"));
    assert_eq!(h.attr(&lr, "media_image_url"), json!("http://music.example/kind-of-blue.jpg"));
    assert_eq!(h.attr(&lr, "media_content_type"), json!("music"));
    assert_eq!(h.attr(&lr, "media_duration"), json!(338.0));
    assert_eq!(h.attr(&lr, "media_position"), json!(42.0));
    assert!(h.attr(&lr, "media_position_updated_at").as_str().is_some_and(|t| t.ends_with('Z')));
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.4));
    assert_eq!(h.attr(&lr, "is_volume_muted"), json!(false));
    // The speaker shows its idle screen: nothing is cast to it.
    assert_eq!(h.state(&kitchen).state, "off");
    assert_eq!(h.attr(&kitchen, "device_class"), json!("speaker"));
    assert_eq!(h.attr(&kitchen, "volume_level"), json!(0.4));
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "connected");
    assert_eq!(h.attr(&conn, "error"), json!("Connected to 2 of 2 Cast devices."));

    // Changes made elsewhere arrive by themselves; nothing is polled.
    let asked = tv.received(NS_RECEIVER).len();
    tv.change(|s| {
        s.level = 0.7;
        s.app.as_mut().unwrap().media.as_mut().unwrap().state = "PAUSED".into();
    });
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.7));
    assert_eq!(h.state(&lr).state, "paused");
    assert_eq!(tv.received(NS_RECEIVER).len(), asked);

    // The heartbeat goes both ways and keeps the connection open.
    tv.ping();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(tv.received(NS_HEARTBEAT).contains(&"PONG".to_string()));
    h.advance(Duration::from_secs(60)).unwrap();
    assert!(tv.received(NS_HEARTBEAT).iter().filter(|t| *t == "PING").count() >= 10);
    assert_eq!(tv.state().connections, 1);
    assert_eq!(speaker.state().connections, 1);
}

#[test]
fn sets_the_volume_and_controls_playback() {
    let tv = Cast::playing();
    let mut h = started(tv_on(FakeNet::new(), &tv), json!({}));
    let lr = tv_id(&h);

    h.call("media_player.volume_set", &[&lr], json!({ "volume_level": 0.33 })).unwrap();
    assert_eq!(tv.state().level, 0.33);
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.33));
    h.call("media_player.volume_up", &[&lr], json!({})).unwrap();
    assert_eq!(h.attr(&lr, "volume_level"), json!(0.38));
    h.call("media_player.volume_mute", &[&lr], json!({ "is_volume_muted": true })).unwrap();
    assert!(tv.state().muted);
    assert_eq!(h.attr(&lr, "is_volume_muted"), json!(true));

    h.call("media_player.media_pause", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "paused");
    h.call("media_player.media_play", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "playing");
    h.call("media_player.media_seek", &[&lr], json!({ "seek_position": 120 })).unwrap();
    assert_eq!(h.attr(&lr, "media_position"), json!(120.0));
    h.call("media_player.media_play_pause", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "paused");

    // Stopped, the app stays open with nothing loaded.
    h.call("media_player.media_stop", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "idle");
    assert_eq!(h.attr(&lr, "media_title"), Value::Null);
    let err = h.call("media_player.media_pause", &[&lr], json!({})).unwrap_err();
    assert!(err.contains("nothing is playing"), "{err}");

    // Turning off closes the app.
    h.call("media_player.turn_off", &[&lr], json!({})).unwrap();
    assert!(tv.received(NS_RECEIVER).contains(&"STOP".to_string()));
    assert_eq!(h.state(&lr).state, "off");
    assert_eq!(h.attr(&lr, "app_name"), Value::Null);

    // A device whose volume is set on the amplifier says so.
    tv.change(|s| s.control = "fixed".into());
    h.advance(Duration::from_secs(1)).unwrap();
    let err = h.call("media_player.volume_set", &[&lr], json!({ "volume_level": 0.5 })).unwrap_err();
    assert!(err.contains("volume is fixed"), "{err}");
}

#[test]
fn plays_urls_and_spoken_announcements() {
    let speaker = Cast::new();
    let mut h = started(speaker_on(FakeNet::new(), &speaker), json!({}));
    let kitchen = h.find("media_player", &format!("cast-{SPEAKER_ID}"));
    assert_eq!(h.state(&kitchen).state, "off");

    // What tts.speak sends: a WAV from Runewatt's TTS proxy, as music.
    let tts = "http://192.168.1.10:8123/api/tts_proxy/5f2c9a.wav";
    h.call("media_player.play_media", &[&kitchen], json!({ "media_content_id": tts, "media_content_type": "music" }))
        .unwrap();
    assert_eq!(speaker.received(NS_RECEIVER).iter().filter(|t| *t == "LAUNCH").count(), 1);
    assert_eq!(speaker.state().loads, vec![(tts.into(), "audio/wav".into(), "BUFFERED".into(), None)]);
    assert_eq!(h.state(&kitchen).state, "playing");
    assert_eq!(h.attr(&kitchen, "app_name"), json!("Default Media Receiver"));
    assert_eq!(h.attr(&kitchen, "media_content_id"), json!(tts));

    // With the media receiver running already, it is not started again.
    let radio = "https://radio.example/live";
    h.call(
        "media_player.play_media",
        &[&kitchen],
        json!({ "media_content_id": radio, "media_content_type": "audio/aac",
                "extra": { "title": "Jazz FM", "stream_type": "live" } }),
    )
    .unwrap();
    assert_eq!(speaker.received(NS_RECEIVER).iter().filter(|t| *t == "LAUNCH").count(), 1);
    assert_eq!(speaker.state().loads[1], (radio.into(), "audio/aac".into(), "LIVE".into(), Some("Jazz FM".into())));
    assert_eq!(h.attr(&kitchen, "media_title"), json!("Jazz FM"));
    assert_eq!(h.attr(&kitchen, "media_position"), Value::Null, "a live stream has no position");

    let err = h
        .call(
            "media_player.play_media",
            &[&kitchen],
            json!({ "media_content_id": "media-source://tts/x", "media_content_type": "music" }),
        )
        .unwrap_err();
    assert!(err.contains("http(s) URL"), "{err}");
    let err = h
        .call("media_player.play_media", &[&kitchen], json!({ "media_content_id": "http://x.example/broken.mp3" }))
        .unwrap_err();
    assert!(err.contains("refused LOAD: MEDIA_ERROR"), "{err}");
    // Refused, the connection stays up.
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(speaker.state().connections, 1);
}

#[test]
fn goes_unavailable_and_comes_back() {
    let tv = Cast::playing();
    let mut h = started(tv_on(FakeNet::new(), &tv), json!({}));
    let lr = tv_id(&h);
    let conn = h.find("sensor", "connection");

    tv.state().offline = true;
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(h.state(&lr).state, "unavailable");
    assert_eq!(h.state(&conn).state, "unavailable");
    assert!(h.attr(&conn, "error").as_str().unwrap().starts_with("The Cast device isn't answering. Living Room TV:"));
    let err = h.call("media_player.volume_set", &[&lr], json!({ "volume_level": 0.5 })).unwrap_err();
    assert!(err.contains("can't reach Living Room TV"), "{err}");
    // Retried with a growing delay, and warned about once.
    h.advance(Duration::from_secs(120)).unwrap();
    let warned = h.host().logs.iter().filter(|(_, m)| m.contains("can't reach Living Room TV")).count();
    assert_eq!(warned, 1);

    tv.state().offline = false;
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(h.state(&lr).state, "playing");
    assert_eq!(h.state(&conn).state, "connected");
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("reaching Living Room TV again")));
}

#[test]
fn uses_typed_addresses() {
    let tv = Cast::playing();
    let net = tv.register(FakeNet::new(), TV_IP, 8009);
    let mut h = started(net, json!({ "hosts": [TV_IP], "discover": false }));
    let lr = h.find("media_player", "cast-host-192-168-1-50");
    assert_eq!(h.state(&lr).state, "playing");
    assert_eq!(h.attr(&lr, "device_class"), Value::Null);
    h.call("media_player.media_pause", &[&lr], json!({})).unwrap();
    assert_eq!(h.state(&lr).state, "paused");

    // Found on the network as well, it is kept once.
    let net = tv_on(FakeNet::new(), &tv);
    let h = started(net, json!({ "hosts": [TV_IP] }));
    let players: Vec<String> = h.entity_ids().into_iter().filter(|e| e.starts_with("media_player.")).collect();
    assert_eq!(players, vec!["media_player.living_room_tv".to_string()]);

    let mut bad = Harness::new("google-cast").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
    let mut bad = Harness::new("google-cast")
        .config(json!({ "hosts": ["192.168.1.50:8008"] }))
        .net(FakeNet::new())
        .build()
        .unwrap();
    assert!(bad.init().unwrap_err().contains("port 8009"));
}

#[test]
fn says_when_nothing_is_found() {
    let mut h = started(FakeNet::new(), json!({}));
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "needs_setup");
    let tv = Cast::playing();
    h.host_mut().lan.net = Box::new(tv_on(FakeNet::new(), &tv));
    let found = h.call("google_cast.discover", &[], json!({})).unwrap().unwrap();
    assert_eq!(found, json!({ "found": 1, "devices": 1, "reachable": 1 }));
    assert_eq!(h.state(&conn).state, "connected");
    assert_eq!(h.state(&tv_id(&h)).state, "playing");
}

/// Restarts the TV with a new certificate, as Cast devices do every few days, and gives the
/// plugin time to reconnect.
fn new_certificate(h: &mut Harness, tv: &Cast, target: &str) {
    tv.state().offline = true;
    h.advance(Duration::from_secs(2)).unwrap();
    h.host_mut().lan.net = Box::new(tv_on(FakeNet::new(), tv).cert(target, &"bb".repeat(32)));
    tv.state().offline = false;
    h.advance(Duration::from_secs(400)).unwrap();
}

#[test]
fn follows_a_changed_certificate() {
    let tv = Cast::playing();
    let target = format!("{TV_IP}:8009");
    let mut h = started(tv_on(FakeNet::new(), &tv).cert(&target, &"aa".repeat(32)), json!({}));
    let lr = tv_id(&h);
    assert_eq!(h.state(&lr).state, "playing");
    assert_eq!(h.host().lan.pins[&target], "aa".repeat(32));

    // With lan:tls:repin the host moves the pin and the TV comes back.
    new_certificate(&mut h, &tv, &target);
    assert_eq!(h.state(&lr).state, "playing");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    assert_eq!(h.host().lan.pins[&target], "bb".repeat(32));
    let repinned = format!("{target} presented a new certificate; re-pinned bbbbbbbbbbbb...");
    assert!(h.host().logs.iter().any(|(_, m)| m.contains(&repinned)), "{:?}", h.host().logs);
}

#[test]
fn explains_a_changed_certificate_when_repinning_is_declined() {
    let tv = Cast::playing();
    let target = format!("{TV_IP}:8009");
    let net = tv_on(FakeNet::new(), &tv).cert(&target, &"aa".repeat(32));
    let mut h = Harness::new("google-cast").net(net).revoke("lan:tls:repin:{discovered}").build().unwrap();
    h.init().unwrap();
    let lr = tv_id(&h);
    assert_eq!(h.state(&lr).state, "playing");

    new_certificate(&mut h, &tv, &target);
    assert_eq!(h.state(&lr).state, "unavailable");
    assert_eq!(h.host().lan.pins[&target], "aa".repeat(32));
    let conn = h.find("sensor", "connection");
    let why = h.attr(&conn, "error");
    assert!(why.as_str().unwrap().contains("different TLS certificate"), "{why}");
    assert!(why.as_str().unwrap().contains("accept a device's new certificate"), "{why}");
}

#[test]
fn includes_speaker_groups_unless_told_not_to() {
    let (speaker, group) = (Cast::new(), Cast::new());
    let net = || {
        group.register(speaker_on(FakeNet::new(), &speaker), SPEAKER_IP, GROUP_PORT).mdns(Cast::mdns(
            SPEAKER_IP,
            GROUP_PORT,
            GROUP_ID,
            "Downstairs",
            "Google Cast Group",
            2052,
        ))
    };
    let mut h = started(net(), json!({}));
    let downstairs = h.find("media_player", &format!("cast-{GROUP_ID}"));
    assert_eq!(h.state(&downstairs).state, "off");
    assert_eq!(h.attr(&downstairs, "device_class"), json!("speaker"));
    h.call("media_player.play_media", &[&downstairs], json!({ "media_content_id": "http://x.example/a.mp3" })).unwrap();
    assert_eq!(group.state().loads.len(), 1);
    assert!(speaker.state().loads.is_empty());

    let h = started(net(), json!({ "groups": false }));
    assert!(!h.entity_ids().iter().any(|e| e.contains("downstairs")));
}

#[test]
fn visits_devices_past_the_connection_limit() {
    let devices: Vec<Cast> = (0..9).map(|_| Cast::new()).collect();
    let mut net = FakeNet::new();
    for (i, d) in devices.iter().enumerate() {
        let ip = format!("192.168.1.{}", 60 + i);
        let id = format!("dev{i}");
        net = d.register(net, &ip, 8009).mdns(Cast::mdns(&ip, 8009, &id, &format!("Speaker {i}"), "Google Home", 2052));
    }
    let mut h = started(net, json!({}));
    h.advance(Duration::from_secs(120)).unwrap();
    for i in 0..9 {
        let p = h.find("media_player", &format!("cast-dev{i}"));
        assert_eq!(h.state(&p).state, "off", "{p}");
    }
    let kept: Vec<usize> = (0..9).filter(|&i| devices[i].state().connections == 1).collect();
    assert_eq!(kept.len(), 7, "seven stay connected");
    let visited: Vec<usize> = (0..9).filter(|&i| devices[i].state().connections > 1).collect();
    assert_eq!(visited.len(), 2, "the others are visited in turn");

    // A command to a visited device opens a connection for it.
    let v = visited[0];
    let p = h.find("media_player", &format!("cast-dev{v}"));
    h.call("media_player.volume_set", &[&p], json!({ "volume_level": 0.6 })).unwrap();
    assert_eq!(devices[v].state().level, 0.6);
    assert_eq!(h.attr(&p, "volume_level"), json!(0.6));
}
