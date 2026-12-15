//! Spotify's Web API shapes, the PKCE sign-in handoff, playback commands, Premium-only
//! control, rate limiting and the search page, against a fake Spotify.
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const CLIENT: &str = "0123456789abcdef0123456789abcdef";
const REDIRECT: &str = "http://127.0.0.1:8888/callback";
const PLAYLIST: &str = "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M";
const TRACK: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";

fn b64url(d: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

#[derive(Default)]
struct State {
    challenge: String,
    generation: u32,
    refreshes: u32,
    playing: bool,
    idle: bool,
    premium: bool,
    limited: Option<u64>,
    reads: u32,
    /// Commands as "METHOD path?query body".
    commands: Vec<String>,
}

#[derive(Clone)]
struct Spotify(Arc<Mutex<State>>);

impl Spotify {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(State { playing: true, premium: true, ..Default::default() })))
    }
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    fn commands(&self) -> Vec<String> {
        self.0.lock().unwrap().commands.clone()
    }
    fn reads(&self) -> u32 {
        self.0.lock().unwrap().reads
    }
}

fn error(status: u16, reason: &str) -> Resp {
    Resp::json(status, &json!({"error": {"status": status, "message": "No", "reason": reason}}))
}

fn device() -> Value {
    json!({"id": "dev-kitchen", "name": "Kitchen", "type": "Speaker", "is_active": true, "is_restricted": false,
        "volume_percent": 40, "supports_volume": true})
}

impl FakeHttp for Spotify {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if r.host == "accounts.spotify.com" {
            assert!(r.is("POST", "/api/token"), "{} {}", r.method, r.path);
            assert_eq!(r.form("client_id").as_deref(), Some(CLIENT));
            assert!(r.header("authorization").is_none(), "PKCE sends no client secret");
            match r.form("grant_type").as_deref() {
                Some("authorization_code") => {
                    assert_eq!(r.form("redirect_uri").as_deref(), Some(REDIRECT));
                    let verifier = r.form("code_verifier").unwrap();
                    if r.form("code").as_deref() != Some("test-code")
                        || b64url(&Sha256::digest(verifier.as_bytes())) != s.challenge
                    {
                        return Resp::json(400, &json!({"error": "invalid_grant"}));
                    }
                }
                Some("refresh_token") => {
                    assert_eq!(r.form("refresh_token"), Some(format!("refresh-{}", s.generation)));
                    s.refreshes += 1;
                }
                other => panic!("grant {other:?}"),
            }
            s.generation += 1;
            return Resp::json(
                200,
                &json!({"access_token": format!("access-{}", s.generation), "token_type": "Bearer",
                    "expires_in": 3600, "refresh_token": format!("refresh-{}", s.generation)}),
            );
        }
        assert_eq!(r.host, "api.spotify.com");
        if r.header("authorization") != Some(format!("Bearer access-{}", s.generation).as_str()) {
            return error(401, "");
        }
        if let Some(after) = s.limited {
            let mut resp = error(429, "");
            resp.headers.push(("Retry-After".into(), after.to_string()));
            return resp;
        }
        let path = r.path.strip_prefix("/v1").expect("versioned path");
        match (r.method.as_str(), path) {
            ("GET", "/me/player/devices") => Resp::json(200, &json!({"devices": [device()]})),
            ("GET", "/me/player") => {
                s.reads += 1;
                assert_eq!(r.q("additional_types"), Some("track,episode"));
                if s.idle {
                    return Resp { status: 204, headers: vec![], body: vec![] };
                }
                Resp::json(
                    200,
                    &json!({
                        "device": device(), "shuffle_state": false, "repeat_state": "context",
                        "timestamp": 0, "progress_ms": 61_000, "is_playing": s.playing,
                        "currently_playing_type": "track",
                        "context": {"type": "playlist", "uri": PLAYLIST},
                        "actions": {"disallows": {"resuming": s.playing}},
                        "item": {
                            "type": "track", "uri": TRACK, "name": "Song Title", "duration_ms": 200_000,
                            "artists": [{"name": "First Artist"}, {"name": "Second Artist"}],
                            "album": {"name": "The Album", "images": [
                                {"url": "https://i.scdn.co/image/large", "width": 640, "height": 640},
                                {"url": "https://i.scdn.co/image/medium", "width": 300, "height": 300},
                                {"url": "https://i.scdn.co/image/small", "width": 64, "height": 64}
                            ]}
                        }
                    }),
                )
            }
            ("GET", "/playlists/37i9dQZF1DXcBWIGoYBM5M") => {
                assert_eq!(r.q("fields"), Some("name"));
                Resp::json(200, &json!({"name": "Today's Top Hits"}))
            }
            ("GET", "/me/playlists") => Resp::json(
                200,
                &json!({"next": null, "items": [
                    {"uri": "spotify:playlist:0000000000000000000001", "name": "Dinner", "owner": {"display_name": "Me"}, "items": {"total": 25}},
                    {"uri": "spotify:playlist:0000000000000000000002", "name": "Running", "owner": {"display_name": "Me"}, "tracks": {"total": 40}}
                ]}),
            ),
            ("GET", "/search") => {
                assert_eq!(r.q("limit"), Some("10"));
                Resp::json(
                    200,
                    &json!({"tracks": {"items": [{"uri": TRACK, "name": "Dinner Song", "artists": [{"name": "Band"}]}]},
                        "albums": {"items": []}, "artists": {"items": [null]}, "playlists": {"items": [null]}}),
                )
            }
            (m @ ("PUT" | "POST"), p) if p.starts_with("/me/player") => {
                let q: Vec<String> = r.query.iter().map(|(k, v)| format!("{k}={v}")).collect();
                s.commands.push(format!("{m} {p}?{} {}", q.join("&"), String::from_utf8_lossy(&r.body)));
                if !s.premium {
                    return error(403, "PREMIUM_REQUIRED");
                }
                if p == "/me/player/pause" {
                    s.playing = false;
                }
                Resp { status: 204, headers: vec![], body: vec![] }
            }
            (m, p) => panic!("unexpected {m} {p}"),
        }
    }
}

fn config() -> Value {
    json!({"client_id": CLIENT, "redirect_uri": REDIRECT})
}

fn start(c: &Spotify) -> Harness {
    let mut h = Harness::new("spotify")
        .config(config())
        .net(FakeNet::new().http("accounts.spotify.com", c.clone()).http("api.spotify.com", c.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn query(url: &str, key: &str) -> String {
    url.split(['?', '&']).find_map(|p| p.strip_prefix(&format!("{key}="))).unwrap_or_default().to_owned()
}

/// Start sign-in, record the PKCE challenge Spotify would see, and return the callback.
fn callback(h: &mut Harness, c: &Spotify) -> String {
    let value = h.call("spotify.authorize", &[], json!({})).unwrap().unwrap();
    let url = value["url"].as_str().unwrap().to_owned();
    assert!(url.starts_with("https://accounts.spotify.com/authorize?"), "{url}");
    assert_eq!(query(&url, "client_id"), CLIENT);
    assert_eq!(query(&url, "code_challenge_method"), "S256");
    assert_eq!(query(&url, "response_type"), "code");
    assert!(query(&url, "scope").contains("user-modify-playback-state"));
    c.set(|s| s.challenge = query(&url, "code_challenge"));
    let sensor = h.find("sensor", "connection");
    assert_eq!(h.state(&sensor).state, "needs_pairing");
    assert_eq!(h.attr(&sensor, "authorization_url"), json!(url));
    format!("{REDIRECT}?code=test-code&state={}", query(&url, "state"))
}

fn signed_in(c: &Spotify) -> Harness {
    let mut h = start(c);
    let mut cfg = config();
    cfg["callback_url"] = json!(callback(&mut h, c));
    h.reconfigure(cfg).unwrap();
    h.call("spotify.finish", &[], json!({})).unwrap();
    h
}

#[test]
fn signs_in_with_pkce_and_shows_what_plays() {
    let c = Spotify::new();
    let h = signed_in(&c);
    let sensor = h.find("sensor", "connection");
    assert_eq!(h.state(&sensor).state, "connected");
    assert!(h.attr(&sensor, "error").as_str().unwrap().contains("Kitchen"));
    assert_eq!(h.attr(&sensor, "config_choices")["default_device"][0]["value"], "Kitchen");
    let p = h.find("media_player", "player");
    assert_eq!(h.state(&p).state, "playing");
    assert_eq!(h.attr(&p, "media_title"), "Song Title");
    assert_eq!(h.attr(&p, "media_artist"), "First Artist, Second Artist");
    assert_eq!(h.attr(&p, "media_album_name"), "The Album");
    assert_eq!(h.attr(&p, "entity_picture"), "https://i.scdn.co/image/medium");
    assert_eq!(h.attr(&p, "media_content_id"), TRACK);
    assert_eq!(h.attr(&p, "media_duration"), 200);
    assert_eq!(h.attr(&p, "media_position"), 61);
    assert_eq!(h.attr(&p, "media_playlist"), "Today's Top Hits");
    assert_eq!(h.attr(&p, "source"), "Kitchen");
    assert_eq!(h.attr(&p, "volume_level"), 0.4);
    assert_eq!(h.attr(&p, "repeat"), "all");
    assert_eq!(h.attr(&p, "shuffle"), false);
    assert!(h.attr(&p, "supported_features").as_u64().unwrap() > 0);
    let stored = String::from_utf8_lossy(&h.host().storage["tokens"]).into_owned();
    assert!(stored.contains("refresh-1"));
    assert!(!h.host().storage.contains_key("pending"), "a callback is used once");
}

#[test]
fn a_callback_for_another_sign_in_is_refused() {
    let c = Spotify::new();
    let mut h = start(&c);
    let good = callback(&mut h, &c);
    let mut cfg = config();
    cfg["callback_url"] = json!(good.replace("state=", "state=0"));
    h.reconfigure(cfg).unwrap();
    assert!(h.call("spotify.finish", &[], json!({})).is_err());
    assert_eq!(c.0.lock().unwrap().generation, 0, "no code is exchanged");
    let mut cfg = config();
    cfg["callback_url"] = json!(good.replace(REDIRECT, "http://127.0.0.1:9999/callback"));
    h.reconfigure(cfg).unwrap();
    assert!(h.call("spotify.finish", &[], json!({})).is_err());
    assert_eq!(c.0.lock().unwrap().generation, 0);
}

#[test]
fn commands_reach_spotify_and_a_free_account_turns_read_only() {
    let c = Spotify::new();
    let mut h = signed_in(&c);
    let p = h.find("media_player", "player");
    h.call("media_player.media_pause", &[&p], json!({})).unwrap();
    h.call("media_player.volume_set", &[&p], json!({"volume_level": 0.25})).unwrap();
    h.call("media_player.media_seek", &[&p], json!({"seek_position": 90})).unwrap();
    h.call("media_player.repeat_set", &[&p], json!({"repeat": "one"})).unwrap();
    h.call("media_player.play_media", &[&p], json!({"media_content_id": "https://open.spotify.com/intl-de/album/1DFixLWuPkv3KT3TnV35m3", "media_content_type": "music"})).unwrap();
    h.call("media_player.play_media", &[&p], json!({"media_content_id": TRACK, "enqueue": "add"})).unwrap();
    assert_eq!(
        c.commands(),
        [
            "PUT /me/player/pause? ",
            "PUT /me/player/volume?volume_percent=25 ",
            "PUT /me/player/seek?position_ms=90000 ",
            "PUT /me/player/repeat?state=track ",
            "PUT /me/player/play? {\"context_uri\":\"spotify:album:1DFixLWuPkv3KT3TnV35m3\"}",
            &format!("POST /me/player/queue?uri={TRACK} "),
        ]
    );
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(h.state(&p).state, "paused");

    c.set(|s| s.premium = false);
    let e = h.call("media_player.media_next_track", &[&p], json!({})).unwrap_err();
    assert!(e.contains("Premium"), "{e}");
    assert_eq!(h.attr(&p, "supported_features"), 0);
    assert!(h.attr(&h.find("sensor", "connection"), "error").as_str().unwrap().contains("Premium"));
    let sent = c.commands().len();
    assert!(h.call("media_player.media_play", &[&p], json!({})).is_err());
    assert_eq!(c.commands().len(), sent, "a read-only account isn't sent commands");
    assert_eq!(h.state(&p).state, "paused", "what plays is still shown");
}

#[test]
fn waits_out_retry_after() {
    let c = Spotify::new();
    let mut h = signed_in(&c);
    c.set(|s| s.limited = Some(30));
    h.advance(Duration::from_secs(11)).unwrap();
    let p = h.find("media_player", "player");
    assert_eq!(h.state(&p).state, "playing", "a rate limit isn't an outage");
    c.set(|s| s.limited = None);
    let reads = c.reads();
    h.advance(Duration::from_secs(25)).unwrap();
    assert_eq!(c.reads(), reads, "nothing is sent before Retry-After ends");
    h.advance(Duration::from_secs(10)).unwrap();
    assert!(c.reads() > reads);
}

#[test]
fn refreshes_the_token_before_it_ends() {
    let c = Spotify::new();
    let mut h = signed_in(&c);
    c.set(|s| s.playing = false);
    h.advance(Duration::from_secs(3600)).unwrap();
    assert!(c.0.lock().unwrap().refreshes >= 1);
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

#[test]
fn the_search_page_lists_playlists_and_plays_them() {
    let c = Spotify::new();
    let mut h = signed_in(&c);
    let own = h.call("spotify.search", &[], json!({"query": ""})).unwrap().unwrap();
    let items = own["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["title"], "Dinner");
    let found = h.call("spotify.search", &[], json!({"query": "dinner"})).unwrap().unwrap();
    let ids: Vec<&str> = found["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["spotify:playlist:0000000000000000000001", TRACK]);
    h.call("spotify.play", &[], json!({"id": "spotify:playlist:0000000000000000000002"})).unwrap();
    assert_eq!(
        c.commands().last().unwrap(),
        "PUT /me/player/play? {\"context_uri\":\"spotify:playlist:0000000000000000000002\"}"
    );
    assert!(h.call("spotify.play", &[], json!({"id": "https://example.com/x"})).is_err());
}

#[test]
fn starts_on_the_default_device_when_nothing_plays() {
    let c = Spotify::new();
    c.set(|s| s.idle = true);
    let mut h = signed_in(&c);
    let mut cfg = config();
    cfg["default_device"] = json!("kitchen");
    h.reconfigure(cfg).unwrap();
    let p = h.find("media_player", "player");
    assert_eq!(h.state(&p).state, "idle");
    h.call("media_player.play_media", &[&p], json!({"media_content_id": PLAYLIST})).unwrap();
    assert_eq!(
        c.commands().last().unwrap(),
        &format!("PUT /me/player/play?device_id=dev-kitchen {{\"context_uri\":\"{PLAYLIST}\"}}")
    );
}
