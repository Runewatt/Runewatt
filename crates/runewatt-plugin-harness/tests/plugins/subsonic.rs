//! The Subsonic plugin against a fake Subsonic server: token and API key sign-in (never the
//! password), form posts, telling wrong sign-ins, unreachable servers and other servers
//! apart, the search page, the sensors, speaker checks, and songs played through the media
//! relay so no speaker sees the sign-in.
use md5::{Digest, Md5};
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const LAN: &str = "192.168.1.20";
const USER: &str = "nick";
const PASSWORD: &str = "hunter2-secret";
const KEY: &str = "key-0123456789-secret";

/// One request: (HTTP method, Subsonic method name, all parameters).
type Seen = (String, String, Vec<(String, String)>);

#[derive(Default)]
struct State {
    /// OpenSubsonic extensions offered (`None`: a plain Subsonic server).
    extensions: Option<Vec<&'static str>>,
    /// Answer everything with this instead.
    fail: Option<Resp>,
    /// Requests as (method, method name, all parameters), and the raw address and body.
    seen: Vec<Seen>,
    raw: Vec<String>,
}

#[derive(Clone)]
struct Server(Arc<Mutex<State>>);

impl Server {
    fn new(extensions: Option<Vec<&'static str>>) -> Self {
        Self(Arc::new(Mutex::new(State { extensions, ..Default::default() })))
    }
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    fn calls(&self) -> Vec<String> {
        self.0.lock().unwrap().seen.iter().map(|(_, m, _)| m.clone()).collect()
    }
    fn signed(&self) -> Vec<Seen> {
        self.0.lock().unwrap().seen.iter().filter(|(_, m, _)| m != "getOpenSubsonicExtensions").cloned().collect()
    }
    fn raw(&self) -> String {
        self.0.lock().unwrap().raw.join("\n")
    }
}

fn md5hex(s: &str) -> String {
    Md5::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn ok(body: Value) -> Resp {
    let mut r = json!({"status": "ok", "version": "1.16.1", "type": "navidrome", "serverVersion": "0.53.3", "openSubsonic": true});
    for (k, v) in body.as_object().unwrap() {
        r[k] = v.clone();
    }
    Resp::json(200, &json!({ "subsonic-response": r }))
}

fn failed(code: u16, message: &str) -> Resp {
    Resp::json(
        200,
        &json!({"subsonic-response": {"status": "failed", "version": "1.16.1", "error": {"code": code, "message": message}}}),
    )
}

fn params(r: &Req) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = r.query.clone();
    if r.method == "POST" {
        let body = String::from_utf8_lossy(&r.body).into_owned();
        for pair in body.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let k = k.to_owned();
            all.push((k.clone(), r.form(&k).unwrap_or_else(|| v.to_owned())));
        }
    }
    all
}

fn get<'a>(p: &'a [(String, String)], k: &str) -> Option<&'a str> {
    p.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

impl FakeHttp for Server {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        let p = params(r);
        // The API is under the server's own path, if any: `/navidrome/rest/<method>.view`.
        let method =
            r.path.rsplit_once("/rest/").and_then(|(_, m)| m.strip_suffix(".view")).unwrap_or(&r.path).to_owned();
        s.raw.push(format!("{} {}\n{}", r.method, r.url, String::from_utf8_lossy(&r.body)));
        s.seen.push((r.method.clone(), method.clone(), p.clone()));
        if let Some(f) = &s.fail {
            return Resp { status: f.status, headers: f.headers.clone(), body: f.body.clone() };
        }
        assert_eq!(get(&p, "f"), Some("json"));
        assert_eq!(get(&p, "c"), Some("Runewatt"));
        assert_eq!(get(&p, "v"), Some("1.13.0"));
        if method == "getOpenSubsonicExtensions" {
            return match &s.extensions {
                Some(ext) => {
                    let list: Vec<Value> = ext.iter().map(|n| json!({"name": n, "versions": [1]})).collect();
                    ok(json!({ "openSubsonicExtensions": list }))
                }
                None => Resp::text(404, "404 page not found"),
            };
        }
        assert!(get(&p, "p").is_none(), "the password is never sent");
        if let Some(key) = get(&p, "apiKey") {
            assert!(get(&p, "u").is_none() && get(&p, "t").is_none() && get(&p, "s").is_none());
            if key != KEY {
                return failed(44, "Invalid API key");
            }
        } else {
            let (Some(u), Some(t), Some(salt)) = (get(&p, "u"), get(&p, "t"), get(&p, "s")) else {
                return failed(10, "Required parameter is missing");
            };
            if u != USER || t != md5hex(&format!("{PASSWORD}{salt}")) {
                return failed(40, "Wrong username or password");
            }
        }
        match method.as_str() {
            "ping" => ok(json!({})),
            "getNowPlaying" => ok(json!({"nowPlaying": {"entry": [
                {"id": "s9", "title": "Blue in Green", "artist": "Miles Davis", "album": "Kind of Blue",
                 "username": "anna", "playerName": "phone", "minutesAgo": 1}
            ]}})),
            "getArtists" => ok(json!({"artists": {"index": [
                {"name": "B", "artist": [{"id": "ar1", "name": "Bill Evans", "albumCount": 3}]},
                {"name": "M", "artist": {"id": "ar2", "name": "Miles Davis", "albumCount": 7}}
            ]}})),
            "getScanStatus" => ok(json!({"scanStatus": {"scanning": false, "count": 1234}})),
            "getPlaylists" => ok(json!({"playlists": {"playlist": [
                {"id": "pl1", "name": "Sunday jazz", "owner": "nick", "songCount": 12},
                {"id": "pl2", "name": "Running", "owner": "nick", "songCount": 40}
            ]}})),
            "getAlbumList2" => {
                let kind = get(&p, "type").unwrap_or_default();
                assert!(matches!(kind, "newest" | "random"), "{kind}");
                ok(json!({"albumList2": {"album": [
                    {"id": format!("al-{kind}"), "name": format!("{kind} album"), "artist": "Bill Evans", "year": 1961, "songCount": 6}
                ]}}))
            }
            "search3" => {
                assert_eq!(get(&p, "query"), Some("jazz"));
                ok(json!({"searchResult3": {
                    "artist": {"id": "ar9", "name": "Jazz Messengers", "albumCount": 2},
                    "album": [{"id": "al9", "name": "Jazz Album", "artist": "Jazz Messengers"}],
                    "song": [{"id": "so9", "title": "Jazz Song", "artist": "Jazz Messengers", "duration": 125}]
                }}))
            }
            "getAlbum" => {
                ok(json!({"album": {"id": "al9", "song": [{"id": "so9", "title": "Jazz Song", "suffix": "flac"}]}}))
            }
            m => panic!("unexpected {m}"),
        }
    }
}

fn config(url: &str) -> Value {
    json!({"url": url, "username": USER, "password": PASSWORD,
        "speakers": ["media_player.kitchen", "media_player.tv", "media_player.gone"]})
}

fn start(server: &Server, cfg: Value, host: &str) -> Harness {
    let mut h = Harness::new("subsonic").config(cfg).net(FakeNet::new().http(host, server.clone())).build().unwrap();
    h.init().unwrap();
    h
}

fn status(h: &Harness) -> (String, String) {
    let s = h.find("sensor", "connection");
    (h.state(&s).state.clone(), h.attr(&s, "error").as_str().unwrap_or_default().to_owned())
}

/// Nothing the plugin keeps or shows holds a secret.
fn no_secrets(h: &Harness) {
    let mut shown = String::new();
    for e in h.host().entities.values() {
        shown += &format!("{} {}\n", e.state, e.attributes);
    }
    for (_, line) in &h.host().logs {
        shown += line;
    }
    for v in h.host().storage.values() {
        shown += &String::from_utf8_lossy(v);
    }
    for secret in [PASSWORD, KEY] {
        assert!(!shown.contains(secret), "{secret} leaked:\n{shown}");
    }
}

#[test]
fn signs_in_by_token_and_reads_the_server() {
    let server = Server::new(None);
    let h = start(&server, config(&format!("http://{LAN}:4533")), LAN);
    let (state, text) = status(&h);
    assert_eq!(state, "connected", "{text}");
    assert!(text.contains("Navidrome 0.53.3") && text.contains("as nick") && text.contains("by token"), "{text}");
    let s = h.find("sensor", "connection");
    assert_eq!(h.attr(&s, "auth"), "token");
    assert_eq!(h.attr(&s, "network"), "local");
    assert_eq!(h.attr(&s, "server_type"), "navidrome");

    let signed = server.signed();
    assert!(signed.len() >= 4, "{signed:?}");
    let mut salts = std::collections::BTreeSet::new();
    for (method, _, p) in &signed {
        assert_eq!(method, "GET", "no formPost extension: parameters in the address");
        assert!(salts.insert(get(p, "s").unwrap().to_owned()), "a new salt for every request");
    }
    assert!(!server.raw().contains(PASSWORD));

    let np = h.find("sensor", "now_playing");
    assert_eq!(h.state(&np).state, "1");
    assert_eq!(h.attr(&np, "entries")[0]["title"], "Blue in Green");
    assert_eq!(h.attr(&np, "entries")[0]["user"], "anna");
    assert_eq!(h.state(&h.find("sensor", "artists")).state, "2");
    assert_eq!(h.state(&h.find("sensor", "albums")).state, "10");
    assert_eq!(h.state(&h.find("sensor", "songs")).state, "1234");
    assert_eq!(h.state(&h.find("sensor", "playlists")).state, "2");
    no_secrets(&h);
}

#[test]
fn an_api_key_goes_in_a_form_post() {
    let server = Server::new(Some(vec!["apiKeyAuthentication", "formPost", "transcodeOffset"]));
    let cfg = json!({"url": "https://music.example.com/navidrome/", "api_key": KEY, "speakers": []});
    let h = start(&server, cfg, "music.example.com");
    let (state, text) = status(&h);
    assert_eq!(state, "connected", "{text}");
    assert!(text.contains("API key") && text.contains("Add the speakers"), "{text}");
    let s = h.find("sensor", "connection");
    assert_eq!(h.attr(&s, "auth"), "api_key");
    assert_eq!(h.attr(&s, "network"), "internet");
    let raw = server.raw();
    assert!(raw.contains("https://music.example.com/navidrome/rest/ping.view"), "{raw}");
    for (method, name, p) in server.signed() {
        assert_eq!(method, "POST", "{name}");
        assert_eq!(get(&p, "apiKey"), Some(KEY));
    }
    for line in raw.lines().filter(|l| l.starts_with("POST ")) {
        assert!(!line.contains("apiKey") && !line.contains(KEY), "sign-in stays out of the address: {line}");
    }
    no_secrets(&h);
}

#[test]
fn a_key_the_server_cannot_take_needs_the_password() {
    let server = Server::new(Some(vec!["formPost"]));
    let cfg = json!({"url": format!("http://{LAN}:4533"), "api_key": KEY});
    let mut h = start(&server, cfg, LAN);
    let (state, text) = status(&h);
    assert_eq!(state, "needs_setup");
    assert!(text.contains("password"), "{text}");
    assert_eq!(server.calls(), ["getOpenSubsonicExtensions"], "nothing signed is sent");
    // With a password as well, token sign-in is used instead.
    h.reconfigure(json!({"url": format!("http://{LAN}:4533"), "api_key": KEY, "username": USER, "password": PASSWORD}))
        .unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "auth"), "token");
    no_secrets(&h);
}

#[test]
fn a_wrong_password_needs_setup_and_is_not_hammered() {
    let server = Server::new(None);
    let mut cfg = config(&format!("http://{LAN}:4533"));
    cfg["password"] = json!("wrong");
    let mut h = start(&server, cfg, LAN);
    let (state, text) = status(&h);
    assert_eq!(state, "needs_setup");
    assert!(text.contains("Wrong user name or password"), "{text}");
    assert_eq!(h.state(&h.find("sensor", "now_playing")).state, "unavailable");
    let tries = server.signed().len();
    h.advance(Duration::from_secs(20 * 60)).unwrap();
    assert_eq!(server.signed().len(), tries, "a refused sign-in waits half an hour");
    h.advance(Duration::from_secs(11 * 60)).unwrap();
    assert!(server.signed().len() > tries);
    assert!(h.call("subsonic.test_connection", &[], json!({})).is_err());
    no_secrets(&h);
}

#[test]
fn a_wrong_api_key_needs_setup() {
    let server = Server::new(Some(vec!["apiKeyAuthentication"]));
    let h = start(&server, json!({"url": format!("http://{LAN}:4533"), "api_key": "nope"}), LAN);
    let (state, text) = status(&h);
    assert_eq!(state, "needs_setup");
    assert!(text.contains("API key"), "{text}");
}

#[test]
fn a_server_that_is_down_is_retried_with_backoff() {
    let server = Server::new(None);
    server.set(|s| s.fail = Some(Resp::text(503, "maintenance")));
    let mut h = start(&server, config(&format!("http://{LAN}:4533")), LAN);
    let (state, text) = status(&h);
    assert_eq!(state, "unavailable");
    assert!(text.contains("503"), "{text}");
    let tries = server.calls().len();
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(server.calls().len(), tries, "the first retry is after 10 seconds");
    server.set(|s| s.fail = None);
    h.advance(Duration::from_secs(6)).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.state(&h.find("sensor", "now_playing")).state, "1");
}

#[test]
fn an_unreachable_server_is_unavailable_and_says_where() {
    let h = Harness::new("subsonic").config(config(&format!("http://{LAN}:4533"))).build().unwrap();
    let mut h = h;
    h.init().unwrap();
    let (state, text) = status(&h);
    assert_eq!(state, "unavailable");
    assert!(text.contains(LAN), "{text}");
    assert!(!text.contains("rest/") && !text.contains("t="), "no request address in errors: {text}");
    no_secrets(&h);
}

#[test]
fn other_servers_are_told_apart() {
    for (resp, words) in [
        (Resp::text(200, "<html><body>Log in</body></html>"), "not like a Subsonic server"),
        (Resp::xml("<subsonic-response status=\"ok\" version=\"1.10.2\"/>"), "XML"),
        (failed(30, "Incompatible Subsonic REST protocol version. Server must upgrade."), "older than Subsonic 1.13.0"),
    ] {
        let server = Server::new(None);
        server.set(|s| s.fail = Some(resp));
        let h = start(&server, config(&format!("http://{LAN}:4533")), LAN);
        let (state, text) = status(&h);
        assert_eq!(state, "needs_setup");
        assert!(text.contains(words), "{text}");
    }
}

#[test]
fn settings_that_cannot_work_are_refused_before_sending() {
    let server = Server::new(None);
    let h = start(&server, config("http://music.example.com"), "music.example.com");
    let (state, text) = status(&h);
    assert_eq!(state, "needs_setup");
    assert!(text.contains("https://"), "{text}");
    assert!(server.calls().is_empty());
    let h = start(&server, json!({"url": format!("http://{LAN}:4533"), "username": USER}), LAN);
    assert!(status(&h).1.contains("API key"));
    assert!(server.calls().is_empty());
}

#[test]
fn the_page_searches_and_browses() {
    let server = Server::new(None);
    let mut h = start(&server, config(&format!("http://{LAN}:4533")), LAN);
    let v = h.call("subsonic.search", &[], json!({"query": ""})).unwrap().unwrap();
    let ids: Vec<&str> = v["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["pl:pl1", "pl:pl2", "al:al-newest", "al:al-random"]);
    assert_eq!(v["items"][2]["subtitle"], "Album · Bill Evans · 1961 · 6 songs");
    let v = h.call("subsonic.search", &[], json!({"query": "  jazz "})).unwrap().unwrap();
    let ids: Vec<&str> = v["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["pl:pl1", "ar:ar9", "al:al9", "so:so9"]);
    assert_eq!(v["items"][3]["subtitle"], "Song · Jazz Messengers · 2:05");
    let v = h.call("subsonic.artists", &[], json!({"query": "miles"})).unwrap().unwrap();
    assert_eq!(v["items"], json!([{"id": "ar:ar2", "title": "Miles Davis", "subtitle": "Artist · 7 albums"}]));
    no_secrets(&h);
}

#[test]
fn the_speaker_is_checked_and_songs_play_through_the_relay() {
    let server = Server::new(None);
    let mut h = start(&server, config(&format!("http://{LAN}:4533")), LAN);
    h.set_foreign(
        "media_player.kitchen",
        "idle",
        json!({"friendly_name": "Kitchen", "supported_features": 512 | 2_097_152}),
    )
    .unwrap();
    h.set_foreign("media_player.tv", "on", json!({"friendly_name": "TV", "supported_features": 1})).unwrap();
    let speaker = h.find("select", "speaker");
    h.call("select.select_option", &[&speaker], json!({"option": "TV"})).unwrap();
    assert_eq!(h.state(&speaker).state, "TV");
    assert_eq!(h.attr(&speaker, "options"), json!(["Kitchen", "TV", "media_player.gone"]));
    let err = h.call("subsonic.play", &[], json!({"id": "al:al9"})).unwrap_err();
    assert!(err.contains("can't play music from an address"), "{err}");

    h.call("select.select_option", &[&speaker], json!({"option": "media_player.gone"})).unwrap();
    let err = h.call("subsonic.play", &[], json!({"id": "al:al9"})).unwrap_err();
    assert!(err.contains("doesn't exist"), "{err}");
    assert!(h.host().relay.is_empty(), "nothing is published for a speaker that can't play");

    h.call("select.select_option", &[&speaker], json!({"option": "Kitchen"})).unwrap();
    assert_eq!(h.host().storage.get("speaker").map(Vec::as_slice), Some(&b"media_player.kitchen"[..]));
    let v = h.call("subsonic.play", &[], json!({"id": "al:al9"})).unwrap().unwrap();
    assert_eq!(v["result"], "Playing Jazz Song on Kitchen");

    // The stream address, with its sign-in, goes only to the relay, over the LAN grant.
    let relay = h.host().relay.clone();
    assert_eq!(relay.len(), 1);
    let r = &relay[0];
    assert!(r.url.starts_with(&format!("http://{LAN}:4533/rest/stream.view?")), "{}", r.url);
    assert!(r.url.contains("&t=") && r.url.ends_with("&id=so9"), "{}", r.url);
    assert!(r.local && r.headers.is_empty());
    assert_eq!(r.suffix, "flac");
    assert!((3 * 3600..=86_400).contains(&r.ttl_s), "{}", r.ttl_s);

    // The speaker gets the relay's address and nothing of the server or its sign-in.
    let calls = h.outbound_calls();
    assert_eq!(calls.len(), 1);
    let (service, targets, data) = &calls[0];
    assert_eq!(
        (service.as_str(), targets.as_slice()),
        ("media_player.play_media", &["media_player.kitchen".to_owned()][..])
    );
    assert_eq!(data["media_content_id"], json!(r.address));
    assert_eq!(data["enqueue"], "replace");
    assert_eq!(data["extra"]["content_type"], "audio/flac");
    let sent = data.to_string();
    for leak in [LAN, "stream.view", "t=", USER, PASSWORD] {
        assert!(!sent.contains(leak), "{leak} reached the speaker: {sent}");
    }

    // Adding keeps the queue's addresses; playing again replaces them.
    h.call("subsonic.add", &[], json!({"id": "al:al9"})).unwrap();
    assert!(h.host().relay_revoked.is_empty());
    let added = h.host().relay[1].clone();
    assert!(added.ttl_s > r.ttl_s, "songs added to a queue live longer");
    h.call("subsonic.play", &[], json!({"id": "al:al9"})).unwrap();
    assert_eq!(h.host().relay_revoked, vec![r.address.clone(), added.address]);
    assert_eq!(h.outbound_calls().len(), 3);

    assert!(h.call("subsonic.play", &[], json!({"id": "bogus"})).is_err());
    assert!(h.call("select.select_option", &[&speaker], json!({"option": "Garage"})).is_err());
    no_secrets(&h);
}

#[test]
fn library_sensors_can_be_turned_off() {
    let server = Server::new(None);
    let mut cfg = config(&format!("http://{LAN}:4533"));
    cfg["library_sensors"] = json!(false);
    let mut h = start(&server, cfg.clone(), LAN);
    assert!(!h.entity_ids().iter().any(|e| e.contains("artists")));
    assert!(!server.calls().contains(&"getArtists".to_owned()));
    cfg["library_sensors"] = json!(true);
    h.reconfigure(cfg).unwrap();
    assert_eq!(h.state(&h.find("sensor", "artists")).state, "2");
}
