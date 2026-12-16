//! The Nuki plugin against a fake Nuki Bridge (HTTP API 1.13): hashed-token signing (the
//! token never sent, no time and number used twice), Smart Locks and Openers, lock, unlock
//! and unlatch with `nowait`, a jammed lock, a refused token, a bridge that stops answering,
//! the unlock code, and the bridge's callback pushing changes.
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BRIDGE: &str = "192.168.1.50";
const RUNEWATT: &str = "192.168.1.2";
const TOKEN: &str = "abc123-secret-token";
const CODE: &str = "4321";
const LOCK: u64 = 111;
const OPENER: u64 = 222;

struct State {
    token: String,
    locks: Vec<Value>,
    /// Answer everything with this instead.
    fail: Option<fn() -> Resp>,
    /// (path, query) of each request.
    seen: Vec<(String, Vec<(String, String)>)>,
    signatures: HashSet<(String, String)>,
    callbacks: Vec<(u64, String)>,
    next_callback: u64,
}

#[derive(Clone)]
struct Bridge(Arc<Mutex<State>>);

fn lock_state(state: u8, name: &str) -> Value {
    json!({"mode": 2, "state": state, "stateName": name, "batteryCritical": false, "batteryCharging": false,
        "batteryChargeState": 85, "keypadBatteryCritical": false, "doorsensorState": 2,
        "doorsensorStateName": "door closed", "timestamp": "2026-12-01T10:00:00+00:00"})
}

fn opener_state(state: u8, ring: &str) -> Value {
    json!({"mode": 2, "state": state, "stateName": "online", "batteryCritical": false,
        "ringactionTimestamp": ring, "ringactionState": false, "timestamp": "2026-12-01T10:00:00+00:00"})
}

impl Bridge {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            token: TOKEN.into(),
            locks: vec![
                json!({"nukiId": LOCK, "deviceType": 4, "name": "Front Door", "firmwareVersion": "3.4.2",
                    "lastKnownState": lock_state(1, "locked")}),
                json!({"nukiId": OPENER, "deviceType": 2, "name": "Building Door", "firmwareVersion": "1.8.1",
                    "lastKnownState": opener_state(1, "2026-12-01T09:00:00+00:00")}),
            ],
            fail: None,
            seen: vec![],
            signatures: HashSet::new(),
            callbacks: vec![],
            next_callback: 0,
        })))
    }
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    fn set_lock(&self, id: u64, last: Value) {
        self.set(|s| {
            for l in &mut s.locks {
                if l["nukiId"] == id {
                    l["lastKnownState"] = last.clone();
                }
            }
        });
    }
    fn calls(&self, path: &str) -> Vec<Vec<(String, String)>> {
        self.0.lock().unwrap().seen.iter().filter(|(p, _)| p == path).map(|(_, q)| q.clone()).collect()
    }
    fn count(&self) -> usize {
        self.0.lock().unwrap().seen.len()
    }
}

fn sha(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn param<'a>(q: &'a [(String, String)], k: &str) -> Option<&'a str> {
    q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

impl FakeHttp for Bridge {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.seen.push((r.path.clone(), r.query.clone()));
        if let Some(f) = s.fail {
            return f();
        }
        assert!(r.q("token").is_none(), "the token itself is never sent");
        let (Some(ts), Some(rnr), Some(hash)) = (r.q("ts"), r.q("rnr"), r.q("hash")) else {
            return Resp::text(401, "");
        };
        assert!(ts.ends_with('Z') && ts.len() == 20, "{ts}");
        assert!(s.signatures.insert((ts.to_owned(), rnr.to_owned())), "{ts},{rnr} used twice");
        if hash != sha(&format!("{ts},{rnr},{}", s.token)) {
            return Resp::text(401, "");
        }
        match r.path.as_str() {
            "/info" => Resp::json(
                200,
                &json!({"bridgeType": 1, "ids": {"hardwareId": 1, "serverId": 2},
                "versions": {"firmwareVersion": "2.16.1", "wifiFirmwareVersion": "2.3.0"}}),
            ),
            "/list" => Resp::json(200, &Value::Array(s.locks.clone())),
            "/lockAction" => {
                assert_eq!(r.q("nowait"), Some("1"));
                let id: u64 = r.q("nukiId").unwrap().parse().unwrap();
                match s.locks.iter().find(|l| l["nukiId"] == id) {
                    Some(l) => {
                        assert_eq!(r.q("deviceType").unwrap(), l["deviceType"].to_string());
                        Resp::json(200, &json!({"success": true, "batteryCritical": false}))
                    }
                    None => Resp::text(404, ""),
                }
            }
            "/callback/list" => {
                let list: Vec<Value> = s.callbacks.iter().map(|(id, url)| json!({"id": id, "url": url})).collect();
                Resp::json(200, &json!({ "callbacks": list }))
            }
            "/callback/add" => {
                if s.callbacks.len() >= 3 {
                    return Resp::json(200, &json!({"success": false, "message": "too many callbacks registered"}));
                }
                let id = s.next_callback;
                s.next_callback += 1;
                let url = r.q("url").unwrap().to_owned();
                s.callbacks.push((id, url));
                Resp::json(200, &json!({"success": true}))
            }
            "/callback/remove" => {
                let id: u64 = r.q("id").unwrap().parse().unwrap();
                s.callbacks.retain(|(i, _)| *i != id);
                Resp::json(200, &json!({"success": true}))
            }
            p => panic!("unexpected {p}"),
        }
    }
}

fn config(extra: Value) -> Value {
    let mut c = json!({"bridges": [{"address": BRIDGE, "port": 8080, "token": TOKEN}], "discover": false});
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

fn start(bridge: &Bridge, cfg: Value) -> Harness {
    let mut h = Harness::new("nuki").config(cfg).net(FakeNet::new().http(BRIDGE, bridge.clone())).build().unwrap();
    h.init().unwrap();
    h
}

fn status(h: &Harness) -> (String, String) {
    let s = h.find("sensor", "connection");
    (h.state(&s).state.clone(), h.attr(&s, "error").as_str().unwrap_or_default().to_owned())
}

fn state(h: &Harness, domain: &str, uid: &str) -> String {
    h.state(&h.find(domain, uid)).state.clone()
}

/// Nothing the plugin shows or logs holds a secret.
fn no_secrets(h: &Harness, secrets: &[&str]) {
    let mut shown = String::new();
    for e in h.host().entities.values() {
        shown += &format!("{} {}\n", e.state, e.attributes);
    }
    for (_, line) in &h.host().logs {
        shown += line;
    }
    for secret in secrets {
        assert!(!shown.contains(secret), "{secret} leaked:\n{shown}");
    }
}

#[test]
fn reads_locks_and_openers_with_signed_requests() {
    let bridge = Bridge::new();
    let h = start(&bridge, config(json!({})));
    assert_eq!(status(&h).0, "connected", "{:?}", status(&h));
    assert_eq!(state(&h, "lock", "lock-111"), "locked");
    assert_eq!(state(&h, "binary_sensor", "lock-111-door"), "off");
    assert_eq!(state(&h, "sensor", "lock-111-battery"), "85");
    assert_eq!(state(&h, "binary_sensor", "lock-111-battery_low"), "off");
    assert_eq!(state(&h, "binary_sensor", "lock-111-charging"), "off");
    assert_eq!(state(&h, "lock", "opener-222"), "locked");
    assert_eq!(state(&h, "sensor", "opener-222-last_ring"), "2026-12-01T09:00:00Z");
    let lock = h.find("lock", "lock-111");
    assert_eq!(h.state(&lock).supported_features, 1, "open (unlatch) is offered");
    assert_eq!(h.attr(&lock, "code_format"), Value::Null, "no unlock code set");
    assert_eq!(h.attr(&lock, "nuki_state"), json!("locked"));
    // Only the saved states are read: never /lockState, which wakes each lock.
    assert!(bridge.calls("/lockState").is_empty());
    assert_eq!(bridge.calls("/info").len(), 1);
    no_secrets(&h, &[TOKEN]);
}

#[test]
fn lock_unlock_and_unlatch_are_sent_once_with_nowait() {
    let bridge = Bridge::new();
    let mut h = start(&bridge, config(json!({})));
    let lock = h.find("lock", "lock-111");
    h.call("lock.unlock", &[&lock], json!({})).unwrap();
    let sent = bridge.calls("/lockAction");
    assert_eq!(sent.len(), 1);
    assert_eq!(param(&sent[0], "action"), Some("1"));
    assert_eq!(param(&sent[0], "deviceType"), Some("4"));
    assert_eq!(h.state(&lock).state, "unlocking", "shown moving until the bridge reports the end");
    // The bridge still has the old state for a moment: the lock stays "unlocking".
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(h.state(&lock).state, "unlocking");
    bridge.set_lock(LOCK, lock_state(3, "unlocked"));
    h.advance(Duration::from_secs(7)).unwrap();
    assert_eq!(h.state(&lock).state, "unlocked");

    h.call("lock.open", &[&lock], json!({})).unwrap();
    assert_eq!(param(&bridge.calls("/lockAction")[1], "action"), Some("3"), "unlatch");
    assert_eq!(h.state(&lock).state, "opening");
    bridge.set_lock(LOCK, lock_state(5, "unlatched"));
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&lock).state, "open");

    h.call("lock.lock", &[&lock], json!({})).unwrap();
    assert_eq!(param(&bridge.calls("/lockAction")[2], "action"), Some("2"));
    assert_eq!(h.state(&lock).state, "locking");

    // The Opener: open is the electric strike.
    let opener = h.find("lock", "opener-222");
    h.call("lock.open", &[&opener], json!({})).unwrap();
    let last = bridge.calls("/lockAction").pop().unwrap();
    assert_eq!(param(&last, "deviceType"), Some("2"));
    assert_eq!(param(&last, "action"), Some("3"));
    assert_eq!(bridge.calls("/lockAction").len(), 4, "nothing is retried");
}

#[test]
fn a_jammed_lock_shows_as_jammed() {
    let bridge = Bridge::new();
    bridge.set_lock(LOCK, lock_state(254, "motor blocked"));
    let mut h = start(&bridge, config(json!({})));
    assert_eq!(state(&h, "lock", "lock-111"), "jammed");
    // Freed again by hand: the next read shows it.
    bridge.set_lock(LOCK, lock_state(1, "locked"));
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(state(&h, "lock", "lock-111"), "locked");
}

#[test]
fn a_refused_token_needs_setup_and_is_not_hammered() {
    let bridge = Bridge::new();
    let mut h = start(&bridge, config(json!({})));
    assert_eq!(state(&h, "lock", "lock-111"), "locked");
    // The token is reset in the Nuki app: the old one no longer works.
    bridge.set(|s| s.token = "a-new-token".into());
    h.advance(Duration::from_secs(30)).unwrap();
    let (st, err) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(err.contains("refused the API token"), "{err}");
    assert_eq!(state(&h, "lock", "lock-111"), "unavailable");
    let lock = h.find("lock", "lock-111");
    let e = h.call("lock.unlock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("token"), "{e}");
    // Tried again only every 30 minutes until the settings change.
    let before = bridge.count();
    h.advance(Duration::from_secs(20 * 60)).unwrap();
    assert_eq!(bridge.count(), before);
    h.advance(Duration::from_secs(11 * 60)).unwrap();
    assert_eq!(bridge.count(), before + 1);
    // The new token entered: back at once.
    h.reconfigure(json!({"bridges": [{"address": BRIDGE, "token": "a-new-token"}], "discover": false})).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(state(&h, "lock", "lock-111"), "locked");
    no_secrets(&h, &[TOKEN, "a-new-token"]);
}

#[test]
fn a_bridge_that_stops_answering_backs_off_and_shows_unavailable() {
    let bridge = Bridge::new();
    let mut h = start(&bridge, config(json!({})));
    let lock = h.find("lock", "lock-111");
    bridge.set(|s| s.fail = Some(Resp::timeout));
    h.advance(Duration::from_secs(30)).unwrap();
    // One missed read isn't enough to call the lock unavailable.
    assert_eq!(h.state(&lock).state, "locked");
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&lock).state, "unavailable");
    let (st, err) = status(&h);
    assert_eq!(st, "unavailable");
    assert!(err.contains("didn't answer in time"), "{err}");
    // A command now is sent once and says the lock may have moved anyway.
    let sent = bridge.calls("/lockAction").len();
    let e = h.call("lock.lock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("may still have moved"), "{e}");
    assert_eq!(bridge.calls("/lockAction").len(), sent + 1);
    // Backing off: far fewer reads than one every 30 seconds over the next ten minutes.
    h.advance(Duration::from_secs(60)).unwrap();
    let before = bridge.count();
    h.advance(Duration::from_secs(600)).unwrap();
    let tries = bridge.count() - before;
    assert!((1..=4).contains(&tries), "{tries} tries in ten minutes");
    // Back again.
    bridge.set(|s| s.fail = None);
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(h.state(&lock).state, "locked");
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn a_device_out_of_reach_is_reported_plainly() {
    let bridge = Bridge::new();
    let mut h = start(&bridge, config(json!({})));
    let lock = h.find("lock", "lock-111");
    bridge.set(|s| s.fail = Some(|| Resp::text(503, "")));
    let e = h.call("lock.unlock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("can't reach Front Door"), "{e}");
}

#[test]
fn the_unlock_code_guards_unlock_and_open_but_not_lock() {
    let bridge = Bridge::new();
    let mut h = start(&bridge, config(json!({ "unlock_code": CODE })));
    let lock = h.find("lock", "lock-111");
    assert_eq!(h.attr(&lock, "code_format"), json!("^\\d{4,12}$"));
    let e = h.call("lock.unlock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("needs its unlock code"), "{e}");
    let e = h.call("lock.open", &[&lock], json!({"code": "0000"})).unwrap_err();
    assert!(e.contains("Wrong code"), "{e}");
    assert!(bridge.calls("/lockAction").is_empty(), "nothing sent without the right code");
    h.call("lock.lock", &[&lock], json!({})).unwrap();
    h.call("lock.unlock", &[&lock], json!({ "code": CODE })).unwrap();
    assert_eq!(bridge.calls("/lockAction").len(), 2);
    // Five wrong codes pause unlocking, even with the right code.
    for _ in 0..5 {
        let _ = h.call("lock.unlock", &[&lock], json!({"code": "9999"}));
    }
    let e = h.call("lock.unlock", &[&lock], json!({ "code": CODE })).unwrap_err();
    assert!(e.contains("paused"), "{e}");
    assert_eq!(bridge.calls("/lockAction").len(), 2);
    h.advance(Duration::from_secs(301)).unwrap();
    h.call("lock.unlock", &[&lock], json!({ "code": CODE })).unwrap();
    assert_eq!(bridge.calls("/lockAction").len(), 3);
    no_secrets(&h, &[TOKEN, CODE, "9999"]);
}

fn post(path: &str, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    format!("POST {path} HTTP/1.1\r\nHost: {RUNEWATT}:21070\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        .into_bytes()
}

#[test]
fn the_bridge_pushes_changes_to_a_secret_callback() {
    let bridge = Bridge::new();
    // Something else already registered one callback; an old one of ours is left over.
    bridge.set(|s| {
        s.callbacks = vec![
            (0, "http://192.168.1.9:8123/other".into()),
            (1, format!("http://{RUNEWATT}:21070/runewatt-nuki/0123456789abcdef0123456789abcdef")),
        ];
        s.next_callback = 2;
    });
    let net = FakeNet::new().http(BRIDGE, bridge.clone());
    let inbound = net.inbound();
    let mut h = Harness::new("nuki").config(config(json!({ "callback_address": RUNEWATT }))).net(net).build().unwrap();
    h.init().unwrap();
    assert_eq!(inbound.listening(), vec![21070]);
    let urls: Vec<String> = bridge.0.lock().unwrap().callbacks.iter().map(|(_, u)| u.clone()).collect();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert_eq!(urls[0], "http://192.168.1.9:8123/other", "someone else's callback is kept");
    let ours = urls[1].clone();
    let path = ours.strip_prefix(&format!("http://{RUNEWATT}:21070")).unwrap().to_owned();
    assert!(path.starts_with("/runewatt-nuki/") && path.len() == "/runewatt-nuki/".len() + 32, "{path}");
    let s = h.find("sensor", "connection");
    assert_eq!(h.attr(&s, "bridges")[0]["push"], json!(true));

    // A change arrives by callback.
    let pushed = json!({"nukiId": LOCK, "deviceType": 4, "mode": 2, "state": 3, "stateName": "unlocked",
        "batteryCritical": false, "batteryChargeState": 80, "doorsensorState": 3});
    let c = inbound.connect(21070, BRIDGE).unwrap();
    c.write(&post(&path, &pushed));
    h.poll_network().unwrap();
    assert!(String::from_utf8_lossy(&c.read()).starts_with("HTTP/1.1 200"));
    assert_eq!(state(&h, "lock", "lock-111"), "unlocked");
    assert_eq!(state(&h, "binary_sensor", "lock-111-door"), "on");
    assert_eq!(state(&h, "sensor", "lock-111-battery"), "80");

    // The wrong path, or another machine, is refused and changes nothing.
    let locked = json!({"nukiId": LOCK, "deviceType": 4, "mode": 2, "state": 1, "stateName": "locked"});
    let wrong = inbound.connect(21070, BRIDGE).unwrap();
    wrong.write(&post("/runewatt-nuki/0123456789abcdef0123456789abcdef", &locked));
    let stranger = inbound.connect(21070, "192.168.1.77").unwrap();
    stranger.write(&post(&path, &locked));
    h.poll_network().unwrap();
    assert!(String::from_utf8_lossy(&wrong.read()).starts_with("HTTP/1.1 403"));
    assert!(String::from_utf8_lossy(&stranger.read()).starts_with("HTTP/1.1 403"));
    assert_eq!(state(&h, "lock", "lock-111"), "unlocked");

    // An Opener ring arrives: the last ring moves and an event fires.
    let ring = json!({"nukiId": OPENER, "deviceType": 2, "mode": 2, "state": 1, "stateName": "online",
        "ringactionTimestamp": "2026-12-01T11:30:00+00:00", "ringactionState": true});
    let c = inbound.connect(21070, BRIDGE).unwrap();
    c.write(&post(&path, &ring));
    h.poll_network().unwrap();
    assert_eq!(state(&h, "sensor", "opener-222-last_ring"), "2026-12-01T11:30:00Z");
    let rings: Vec<&Value> = h.host().fired.iter().filter(|(t, _)| t == "nuki_ring").map(|(_, v)| v).collect();
    assert_eq!(rings.len(), 1, "{rings:?}");
    assert_eq!(rings[0]["entity_id"], json!(h.find("lock", "opener-222")));

    // With pushes working, /list is read only every five minutes.
    let before = bridge.calls("/list").len();
    h.advance(Duration::from_secs(240)).unwrap();
    assert_eq!(bridge.calls("/list").len(), before);
    h.advance(Duration::from_secs(90)).unwrap();
    assert_eq!(bridge.calls("/list").len(), before + 1);

    // The callback address is a secret: never shown or logged.
    no_secrets(&h, &[TOKEN, &path[15..]]);

    // Clearing the address takes the callback off the bridge.
    h.reconfigure(config(json!({}))).unwrap();
    let urls: Vec<String> = bridge.0.lock().unwrap().callbacks.iter().map(|(_, u)| u.clone()).collect();
    assert_eq!(urls, vec!["http://192.168.1.9:8123/other".to_owned()]);
}

#[test]
fn without_the_listen_permission_it_polls_and_says_why() {
    let bridge = Bridge::new();
    let mut h = Harness::new("nuki")
        .config(config(json!({ "callback_address": RUNEWATT })))
        .net(FakeNet::new().http(BRIDGE, bridge.clone()))
        .revoke("lan:listen:callback")
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(status(&h).0, "connected");
    assert!(bridge.calls("/callback/add").is_empty());
    let s = h.find("sensor", "connection");
    assert_eq!(h.attr(&s, "bridges")[0]["push"], json!(false));
    let text = h.state(&s).attributes.to_string();
    assert!(text.contains("allow the plugin's permission"), "{text}");
    let before = bridge.calls("/list").len();
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(bridge.calls("/list").len(), before + 1);
}

#[test]
fn no_bridges_needs_setup() {
    let bridge = Bridge::new();
    let h = start(&bridge, json!({ "discover": false }));
    assert_eq!(status(&h).0, "needs_setup");
    assert_eq!(bridge.count(), 0);
}
