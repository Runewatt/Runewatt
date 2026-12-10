use runewatt_harness::fakes::kodi::Kodi;
use runewatt_harness::*;
use std::time::Duration;

const A: &str = "192.168.1.70";
const B: &str = "192.168.1.71";

fn started(net: FakeNet, config: Value) -> Result<Harness, String> {
    let mut h = Harness::new("kodi").config(config).net(net).build().unwrap();
    h.init()?;
    Ok(h)
}

fn player(h: &Harness, ip: &str) -> String {
    h.find("media_player", &format!("kodi-{}_8080", ip.replace('.', "_")))
}

#[test]
fn finds_kodi_by_mdns_and_shows_what_plays() {
    let k = Kodi::new("Living room").episode("Show", "Pilot", 1, 2);
    let mut h = started(FakeNet::new().http(A, k.clone()).mdns(k.mdns(A)), json!({})).unwrap();
    let p = player(&h, A);
    assert_eq!(h.state(&p).state, "playing");
    assert_eq!(h.attr(&p, "friendly_name"), json!("Living room"));
    assert_eq!(h.attr(&p, "media_content_type"), json!("episode"));
    assert_eq!(h.attr(&p, "media_title"), json!("Pilot"));
    assert_eq!(h.attr(&p, "media_series_title"), json!("Show"));
    assert_eq!(h.attr(&p, "media_season"), json!("1"));
    assert_eq!(h.attr(&p, "media_episode"), json!("2"));
    assert_eq!(h.attr(&p, "media_position"), json!(600.0));
    assert_eq!(h.attr(&p, "media_duration"), json!(2600.0));
    assert_eq!(h.attr(&p, "volume_level"), json!(0.8));
    // Scraped art: the address it came from.
    assert_eq!(h.attr(&p, "entity_picture"), json!("https://image.tmdb.org/t/p/w500/ep.jpg"));

    h.call("media_player.media_pause", &[&p], json!({})).unwrap();
    assert_eq!(k.state().speed, 0);
    assert_eq!(h.state(&p).state, "paused");
    h.call("media_player.media_play", &[&p], json!({})).unwrap();
    assert_eq!(h.state(&p).state, "playing");
    h.call("media_player.media_seek", &[&p], json!({ "seek_position": 1234 })).unwrap();
    assert_eq!(k.state().time_s, 1234);
    h.call("media_player.volume_set", &[&p], json!({ "volume_level": 0.35 })).unwrap();
    assert_eq!(k.state().volume, 35);
    h.call("media_player.volume_mute", &[&p], json!({ "is_volume_muted": true })).unwrap();
    assert_eq!(h.attr(&p, "is_volume_muted"), json!(true));
    h.call("media_player.shuffle_set", &[&p], json!({ "shuffle": true })).unwrap();
    h.call("media_player.repeat_set", &[&p], json!({ "repeat": "all" })).unwrap();
    assert_eq!(h.attr(&p, "shuffle"), json!(true));
    assert_eq!(h.attr(&p, "repeat"), json!("all"));
    h.call("media_player.media_next_track", &[&p], json!({})).unwrap();
    assert!(k.commands().iter().any(|(m, a)| m == "Player.GoTo" && a["to"] == "next"));
    h.call("media_player.media_stop", &[&p], json!({})).unwrap();
    assert_eq!(h.state(&p).state, "idle");
    assert!(h.call("media_player.media_pause", &[&p], json!({})).is_err());

    // Started from the couch: seen on the next poll.
    let _ = k.clone().song("Song", "Band");
    h.advance(Duration::from_secs(6)).unwrap();
    assert_eq!(h.attr(&p, "media_content_type"), json!("music"));
    assert_eq!(h.attr(&p, "media_artist"), json!("Band"));
}

#[test]
fn asks_for_the_password_and_hides_local_art_behind_it() {
    let k = Kodi::new("Bedroom").password("kodi", "secret").song("Song", "Band");
    let net = || FakeNet::new().http(B, k.clone());
    let e = started(net(), json!({ "hosts": [B], "discover": false })).err().unwrap();
    assert!(e.contains("username and password"), "{e}");
    let e = started(net(), json!({ "hosts": [B], "discover": false, "password": "wrong" })).err().unwrap();
    assert!(e.contains("username and password"), "{e}");

    let h = started(net(), json!({ "hosts": [B], "discover": false, "password": "secret" })).unwrap();
    let p = player(&h, B);
    assert_eq!(h.state(&p).state, "playing");
    // Art on the box's own disk needs the password, which a browser can't send.
    assert_eq!(h.attr(&p, "entity_picture"), Value::Null);

    let open = Kodi::new("Den").song("Song", "Band");
    let h = started(FakeNet::new().http(B, open.clone()), json!({ "hosts": [B], "discover": false })).unwrap();
    assert_eq!(
        h.attr(&player(&h, B), "entity_picture"),
        json!(format!("http://{B}:8080/image/image%3A%2F%2F%252fstorage%252fmusic%252fcover.jpg%2F"))
    );
}

#[test]
fn keys_notifications_methods_and_media() {
    let k = Kodi::new("Living room");
    let mut h = started(FakeNet::new().http(A, k.clone()), json!({ "hosts": [A], "discover": false })).unwrap();
    let p = player(&h, A);
    assert_eq!(h.state(&p).state, "idle");

    h.call("kodi.send_key", &[&p], json!({ "key": "Up" })).unwrap();
    h.call("kodi.send_key", &[&p], json!({ "key": "menu" })).unwrap();
    assert!(h.call("kodi.send_key", &[&p], json!({ "key": "eject" })).is_err());
    h.call("kodi.notify", &[&p], json!({ "message": "Doorbell", "seconds": 8 })).unwrap();
    h.call(
        "media_player.play_media",
        &[&p],
        json!({ "media_content_id": "http://cam/stream.m3u8", "media_content_type": "video" }),
    )
    .unwrap();
    h.call("media_player.play_media", &[&p], json!({ "media_content_id": "7", "media_content_type": "channel" }))
        .unwrap();
    let out = h.call("kodi.call_method", &[&p], json!({ "method": "VideoLibrary.Scan", "params": {} })).unwrap();
    assert_eq!(out, Some(json!({ p.clone(): "OK" })));
    assert!(
        h.call("kodi.call_method", &[&p], json!({ "method": "Nope.Nothing" }))
            .unwrap_err()
            .contains("Method not found")
    );

    let c = k.commands();
    let methods: Vec<&str> = c.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(
        methods,
        [
            "Input.Up",
            "Input.ContextMenu",
            "GUI.ShowNotification",
            "Player.Open",
            "Player.Open",
            "VideoLibrary.Scan",
            "Nope.Nothing"
        ]
    );
    assert_eq!(c[2].1, json!({ "title": "Runewatt", "message": "Doorbell", "displaytime": 8000 }));
    assert_eq!(c[3].1, json!({ "item": { "file": "http://cam/stream.m3u8" } }));
    assert_eq!(c[4].1, json!({ "item": { "channelid": 7 } }));
}

#[test]
fn off_while_closed_then_back() {
    let k = Kodi::new("Living room").episode("Show", "Pilot", 1, 2);
    let mut h = started(FakeNet::new().http(A, k.clone()), json!({ "hosts": [A], "discover": false })).unwrap();
    let p = player(&h, A);
    k.state().offline = true;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&p).state, "playing");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&p).state, "off");
    k.state().offline = false;
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&p).state, "playing");
}

#[test]
fn a_box_closed_at_startup_is_added_when_it_answers() {
    let k = Kodi::new("Garage");
    k.state().offline = true;
    let mut h = started(FakeNet::new().http(A, k.clone()), json!({ "hosts": [A], "discover": false })).unwrap();
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("media_player.")), "{:?}", h.entity_ids());
    k.state().offline = false;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&player(&h, A)).state, "idle");
}
