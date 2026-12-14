use runewatt_harness::fakes::plex::{Plex, PlexTv};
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

/// The server, found by GDM, and plex.tv for signing in.
fn with_plex_tv(p: &Plex, tv: &PlexTv) -> FakeNet {
    found(p).http("plex.tv", tv.clone())
}

fn status(h: &Harness) -> String {
    h.state(&h.find("sensor", "connection")).state.clone()
}

fn shown(h: &Harness) -> Value {
    h.attr(&h.find("sensor", "connection"), "sign_in")
}

fn pins(tv: &PlexTv) -> usize {
    tv.state().pins.len()
}

#[test]
fn a_server_that_wants_a_token_shows_a_sign_in_code_and_connects_once_it_is_entered() {
    let p = Plex::new("Den").token("tok").episode_on_tv();
    let tv = PlexTv::new();
    let mut h = started(with_plex_tv(&p, &tv), json!({})).unwrap();
    assert_eq!(status(&h), "needs_setup");
    let code = {
        let s = tv.state();
        assert_eq!(s.pins.len(), 1);
        assert_eq!(s.bad_requests, 0);
        s.pins[0].code.clone()
    };
    let sign_in = shown(&h);
    assert_eq!(sign_in["url"], json!("https://plex.tv/link"));
    assert_eq!(sign_in["code"], json!(code));
    assert!(sign_in["expires_at"].as_u64().is_some());
    let error = h.attr(&h.find("sensor", "connection"), "error");
    assert!(error.as_str().unwrap().contains(&code), "{error}");
    assert!(h.entity_ids().iter().all(|e| !e.starts_with("media_player.")));

    // Not entered yet: it keeps asking, every couple of seconds.
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(status(&h), "needs_setup");
    assert!(tv.state().checks >= 4);

    assert_eq!(tv.link("tok"), Some(code));
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(shown(&h), Value::Null);
    let player = h.find("media_player", &format!("plex-{KEY}-tv_7d3e"));
    assert_eq!(h.state(&player).state, "playing");
    h.call("plex.test_connection", &[], json!({})).unwrap();
    assert!(h.call("plex.sign_in", &[], json!({})).is_err(), "nothing asks for a sign-in");

    // The token is kept: a restart connects without a new code.
    h.restart().unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(pins(&tv), 1);
}

#[test]
fn a_code_survives_a_restart_and_runs_out_into_a_new_one_a_few_times() {
    let p = Plex::new("Den").token("tok");
    let tv = PlexTv::new();
    let mut h = started(with_plex_tv(&p, &tv), json!({})).unwrap();
    let first = shown(&h)["code"].clone();
    h.restart().unwrap();
    assert_eq!(shown(&h)["code"], first, "the same code after a restart");
    assert_eq!(pins(&tv), 1);
    h.advance(Duration::from_secs(901)).unwrap();
    assert_eq!(pins(&tv), 2);
    assert_ne!(shown(&h)["code"], first);
    // Nobody is entering them: it stops after four, until asked for a new one.
    h.advance(Duration::from_secs(3 * 901 + 20)).unwrap();
    assert_eq!(pins(&tv), 4);
    let error = h.attr(&h.find("sensor", "connection"), "error");
    assert!(error.as_str().unwrap().contains("ran out"), "{error}");
    assert_eq!(shown(&h), Value::Null);
    h.call("plex.sign_in", &[], json!({})).unwrap();
    assert_eq!(pins(&tv), 5);
    assert_eq!(status(&h), "needs_setup");
    tv.link("tok");
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(status(&h), "connected");
}

#[test]
fn a_wrong_token_in_the_settings_asks_for_a_sign_in_and_a_right_one_needs_none() {
    let p = Plex::new("Den").token("tok");
    let tv = PlexTv::new();
    let mut h = started(with_plex_tv(&p, &tv), json!({ "token": "nope" })).unwrap();
    assert_eq!(status(&h), "needs_setup");
    tv.link("tok");
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(status(&h), "connected");
    // The settings' token is still wrong; the one from signing in works.
    h.restart().unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(pins(&tv), 1);

    let p = Plex::new("Den").token("tok");
    let tv = PlexTv::new();
    let h = started(with_plex_tv(&p, &tv), json!({ "token": "tok" })).unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(pins(&tv), 0);
}

#[test]
fn a_refused_sign_in_asks_again() {
    let p = Plex::new("Den").token("tok").episode_on_tv();
    let tv = PlexTv::new();
    let mut h = started(with_plex_tv(&p, &tv), json!({})).unwrap();
    tv.link("tok");
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(status(&h), "connected");
    let player = h.find("media_player", &format!("plex-{KEY}-tv_7d3e"));
    // Signed out everywhere: the server wants another token now.
    p.state().token = Some("tok2".into());
    h.advance(Duration::from_secs(6)).unwrap();
    assert_eq!(status(&h), "needs_setup");
    assert_eq!(h.state(&player).state, "unavailable");
    assert_eq!(pins(&tv), 2);
    tv.link("tok2");
    h.advance(Duration::from_secs(8)).unwrap();
    assert_eq!(status(&h), "connected");
    assert_eq!(h.state(&player).state, "playing");
}

#[test]
fn without_plex_tv_it_waits_for_a_token_in_the_settings() {
    let p = Plex::new("Den").token("tok");
    let tv = PlexTv::new();
    let e = Harness::new("plex")
        .config(json!({}))
        .net(with_plex_tv(&p, &tv))
        .revoke("network:http")
        .build()
        .unwrap()
        .init()
        .err()
        .unwrap();
    assert!(e.contains("not set up yet: Plex at http://"), "{e}");
    assert!(e.contains("wants a token") && e.contains("plex.tv"), "{e}");
    assert_eq!(pins(&tv), 0);
    // A wrong token in the settings, and no plex.tv: the same.
    let e = Harness::new("plex")
        .config(json!({ "hosts": [A], "discover": false, "token": "nope" }))
        .net(FakeNet::new().http(A, p.clone()))
        .revoke("network:http")
        .build()
        .unwrap()
        .init()
        .err()
        .unwrap();
    assert!(e.contains("not set up yet") && e.contains("wants a token"), "{e}");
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
