use runewatt_harness::fakes::jellyfin::{Jellyfin, Session};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.5";
const KEY: &str = "192_168_1_5_8096";

fn started(j: &Jellyfin) -> Harness {
    let mut h = Harness::new("jellyfin")
        .config(json!({ "host": IP, "api_key": "k3y" }))
        .net(FakeNet::new().http(IP, j.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn sent(j: &Jellyfin) -> Vec<String> {
    j.state().sent.iter().map(|(s, w)| format!("{s} {w}")).collect()
}

#[test]
fn shows_what_each_app_is_playing() {
    let j = Jellyfin::new("k3y");
    j.state().sessions[0].position_s = 600;
    let h = started(&j);
    let tv = h.find("media_player", &format!("{KEY}_tv_1"));
    assert_eq!(h.state(&tv).state, "playing");
    assert_eq!(h.attr(&tv, "media_title"), json!("Pilot"));
    assert_eq!(h.attr(&tv, "media_series_title"), json!("The Show"));
    assert_eq!(h.attr(&tv, "media_content_type"), json!("episode"));
    assert_eq!(h.attr(&tv, "media_position"), json!(600.0));
    assert_eq!(h.attr(&tv, "media_duration"), json!(2600.0));
    assert_eq!(h.attr(&tv, "app_name"), json!("Jellyfin Android TV"));
    assert_eq!(
        h.attr(&tv, "entity_picture"),
        json!("http://192.168.1.5:8096/Items/ep1/Images/Primary?maxHeight=400&tag=tag1")
    );
    let web = h.find("media_player", &format!("{KEY}_web_1"));
    assert_eq!(h.state(&web).state, "idle");
    assert!(
        !h.host().entities.values().any(|e| e.unique_id.contains("runewatt")),
        "the plugin's own session isn't a player"
    );
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_streams"))).state, "1");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_movies"))).state, "412");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_series"))).state, "38");
    assert!(!h.host().entities.values().any(|e| e.unique_id == format!("{KEY}_songs")), "empty libraries are left out");
}

#[test]
fn controls_an_app() {
    let j = Jellyfin::new("k3y");
    let mut h = started(&j);
    let tv = h.find("media_player", &format!("{KEY}_tv_1"));
    h.call("media_player.media_pause", &[&tv], json!({})).unwrap();
    assert_eq!(h.state(&tv).state, "paused");
    h.call("media_player.media_play", &[&tv], json!({})).unwrap();
    h.call("media_player.media_seek", &[&tv], json!({ "seek_position": 90 })).unwrap();
    assert_eq!(h.attr(&tv, "media_position"), json!(90.0));
    h.call("media_player.volume_set", &[&tv], json!({ "volume_level": 0.35 })).unwrap();
    assert_eq!(h.attr(&tv, "volume_level"), json!(0.35));
    h.call("media_player.volume_mute", &[&tv], json!({ "is_volume_muted": true })).unwrap();
    assert_eq!(h.attr(&tv, "is_volume_muted"), json!(true));
    h.call("jellyfin.message", &[&tv], json!({ "title": "Dinner", "message": "Food's ready", "seconds": 8 })).unwrap();
    h.call("media_player.media_stop", &[&tv], json!({})).unwrap();
    assert_eq!(h.state(&tv).state, "idle");
    assert_eq!(
        sent(&j),
        [
            "s1 Pause",
            "s1 Unpause",
            "s1 Seek 90",
            "s1 SetVolume 35",
            "s1 Mute",
            "s1 Message \"Dinner\": \"Food's ready\" (8000)",
            "s1 Stop"
        ]
    );
}

#[test]
fn apps_come_and_go() {
    let j = Jellyfin::new("k3y");
    let mut h = started(&j);
    let web = h.find("media_player", &format!("{KEY}_web_1"));
    j.state().sessions.retain(|s| s.id != "s2");
    j.state().sessions.push(Session::new("s9", "phone-7", "Pixel", "Finamp").playing("song1", "Track", "Audio"));
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&web).state, "off", "a closed app is off, not gone");
    let phone = h.find("media_player", &format!("{KEY}_phone_7"));
    assert_eq!(h.state(&phone).state, "playing");
    assert_eq!(h.attr(&phone, "media_content_type"), json!("music"));
    assert!(h.call("media_player.media_pause", &[&web], json!({})).unwrap_err().contains("isn't open right now"));

    // An app that can't be controlled says so.
    j.state().sessions[0].remote = false;
    h.advance(Duration::from_secs(10)).unwrap();
    let tv = h.find("media_player", &format!("{KEY}_tv_1"));
    assert!(h.call("media_player.media_pause", &[&tv], json!({})).unwrap_err().contains("can't be controlled"));
}

#[test]
fn says_what_is_wrong_and_works_with_emby() {
    let j = Jellyfin::new("k3y");
    let mut h = Harness::new("jellyfin")
        .config(json!({ "host": IP, "api_key": "wrong" }))
        .net(FakeNet::new().http(IP, j.clone()))
        .build()
        .unwrap();
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: ") && e.contains("turned the API key down"), "{e}");

    let j = Jellyfin::new("k3y");
    j.state().emby = true;
    let h = started(&j);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("Emby Basement")), "{:?}", h.host().logs);
}

#[test]
fn goes_unavailable_and_comes_back() {
    let j = Jellyfin::new("k3y");
    let mut h = started(&j);
    let tv = h.find("media_player", &format!("{KEY}_tv_1"));
    j.state().offline = true;
    h.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(h.state(&tv).state, "playing");
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&tv).state, "unavailable");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_movies"))).state, "unavailable");
    j.state().offline = false;
    j.state().movies = 413;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&tv).state, "playing");
    assert_eq!(h.state(&h.find("sensor", &format!("{KEY}_movies"))).state, "413");
}
