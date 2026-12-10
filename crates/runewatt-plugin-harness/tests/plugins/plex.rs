use runewatt_harness::fakes::plex::Plex;
use runewatt_harness::*;
use std::time::Duration;

const A: &str = "192.168.1.80";
const KEY: &str = "4f8a2c1d77e0";

fn started(net: FakeNet, config: Value) -> Result<Harness, String> {
    let mut h = Harness::new("plex").config(config).net(net).build().unwrap();
    h.init()?;
    Ok(h)
}

fn found(p: &Plex) -> FakeNet {
    FakeNet::new().http(A, p.clone()).udp(A, 32414, p.gdm())
}

#[test]
fn finds_plex_by_gdm_and_shows_what_plays() {
    let p = Plex::new("Den").token("tok").episode_on_tv();
    let mut h = started(found(&p), json!({ "token": "tok" })).unwrap();
    let tv = h.find("media_player", &format!("plex-{KEY}-tv_7d3e"));
    assert_eq!(h.state(&tv).state, "playing");
    assert_eq!(h.attr(&tv, "media_content_type"), json!("episode"));
    assert_eq!(h.attr(&tv, "media_title"), json!("Pilot"));
    assert_eq!(h.attr(&tv, "media_series_title"), json!("Show"));
    assert_eq!(h.attr(&tv, "media_season"), json!("1"));
    assert_eq!(h.attr(&tv, "media_episode"), json!("2"));
    assert_eq!(h.attr(&tv, "media_position"), json!(600.0));
    assert_eq!(h.attr(&tv, "media_duration"), json!(2600.0));
    assert_eq!(h.attr(&tv, "user"), json!("sam"));
    // Pictures need the token here, and it never goes in an address.
    assert_eq!(h.attr(&tv, "entity_picture"), Value::Null);

    let watching = h.find("sensor", &format!("plex-{KEY}-watching"));
    assert_eq!(h.state(&watching).state, "1");
    assert_eq!(h.attr(&watching, "playing"), json!(["sam: Show: Pilot on Living Room TV"]));
    let movies = h.find("sensor", &format!("plex-{KEY}-library-1"));
    assert_eq!(h.state(&movies).state, "412");
    assert_eq!(h.attr(&movies, "unit_of_measurement"), json!("items"));

    h.call("media_player.media_pause", &[&tv], json!({})).unwrap();
    assert_eq!(h.state(&tv).state, "paused");
    h.call("media_player.media_play_pause", &[&tv], json!({})).unwrap();
    assert_eq!(h.state(&tv).state, "playing");
    h.call("media_player.media_seek", &[&tv], json!({ "seek_position": 1234 })).unwrap();
    assert_eq!(h.attr(&tv, "media_position"), json!(1234.0));
    h.call("media_player.media_next_track", &[&tv], json!({})).unwrap();
    {
        let s = p.state();
        let cmds: Vec<&str> = s.commands.iter().map(|(_, c, _)| c.as_str()).collect();
        assert_eq!(cmds, ["pause", "play", "seekTo", "skipNext"]);
        assert!(
            s.commands.iter().all(|(t, _, q)| t == "tv-7d3e" && q.iter().any(|(k, v)| k == "type" && v == "video"))
        );
        let ids: Vec<&str> = s
            .commands
            .iter()
            .filter_map(|(_, _, q)| q.iter().find(|(k, _)| k == "commandID"))
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(ids, ["1", "2", "3", "4"]);
    }
    h.call("media_player.media_stop", &[&tv], json!({})).unwrap();
    assert_eq!(h.state(&tv).state, "idle");
    assert_eq!(h.state(&watching).state, "0");
    assert!(h.call("media_player.media_pause", &[&tv], json!({})).is_err());

    let scan = h.find("button", &format!("plex-{KEY}-scan"));
    h.call("button.press", &[&scan], json!({})).unwrap();
    h.call("plex.scan_libraries", &[], json!({ "library": "tv shows" })).unwrap();
    assert!(h.call("plex.scan_libraries", &[], json!({ "library": "Books" })).is_err());
    assert_eq!(p.state().scanned, ["all", "2"]);
}

#[test]
fn asks_for_the_token() {
    let p = Plex::new("Den").token("tok");
    let e = started(found(&p), json!({})).err().unwrap();
    assert!(e.contains("wants a token"), "{e}");
    let e = started(FakeNet::new().http(A, p.clone()), json!({ "hosts": [A], "discover": false, "token": "nope" }))
        .err()
        .unwrap();
    assert!(e.contains("wants a token"), "{e}");
}

#[test]
fn an_open_lan_shows_pictures_and_watch_only_apps() {
    let p = Plex::new("Den").token("tok").open_lan().song_in_browser();
    let h = started(FakeNet::new().http(A, p.clone()), json!({ "hosts": [A], "discover": false })).unwrap();
    let web = h.find("media_player", &format!("plex-{KEY}-web_91aa"));
    assert_eq!(h.state(&web).state, "playing");
    assert_eq!(h.attr(&web, "media_artist"), json!("Band"));
    assert_eq!(h.attr(&web, "media_album_name"), json!("Album"));
    assert_eq!(h.attr(&web, "entity_picture"), json!(format!("http://{A}:32400/library/metadata/42/thumb/1700000000")));
    // A browser tab doesn't take commands: nothing to press, and saying so if asked.
    assert_eq!(h.state(&web).supported_features, 0);
    let mut h = h;
    let e = h.call("media_player.media_pause", &[&web], json!({})).err().unwrap();
    assert!(e.contains("doesn't take commands"), "{e}");
    assert!(p.state().commands.is_empty());
}

#[test]
fn unavailable_while_the_server_is_down_then_back() {
    let p = Plex::new("Den").episode_on_tv();
    let mut h = started(FakeNet::new().http(A, p.clone()), json!({ "hosts": [A], "discover": false })).unwrap();
    let tv = h.find("media_player", &format!("plex-{KEY}-tv_7d3e"));
    let watching = h.find("sensor", &format!("plex-{KEY}-watching"));
    p.state().offline = true;
    h.advance(Duration::from_secs(16)).unwrap();
    assert_eq!(h.state(&tv).state, "unavailable");
    assert_eq!(h.state(&watching).state, "unavailable");
    {
        let mut s = p.state();
        s.offline = false;
        s.sessions[0].state = "paused".into();
    }
    h.advance(Duration::from_secs(6)).unwrap();
    assert_eq!(h.state(&tv).state, "paused");
    assert_eq!(h.state(&watching).state, "1");
}

#[test]
fn a_server_down_at_startup_is_added_when_it_answers() {
    let p = Plex::new("Den").episode_on_tv();
    p.state().offline = true;
    let mut h = started(FakeNet::new().http(A, p.clone()), json!({ "hosts": [A], "discover": false })).unwrap();
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("media_player.")));
    p.state().offline = false;
    h.advance(Duration::from_secs(61)).unwrap();
    let tv = h.find("media_player", &format!("plex-{KEY}-tv_7d3e"));
    assert_eq!(h.state(&tv).state, "playing");
}
