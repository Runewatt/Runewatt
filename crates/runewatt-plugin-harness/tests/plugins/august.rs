//! The August / Yale Access plugin against a fake August cloud: signing in with a code sent
//! by email, trusted installs signing in again without one, an expired token, token renewal,
//! a jammed lock, an offline bridge, a cloud that doesn't answer, rate limits, the unlock code,
//! and activity with people's names as sensor states and events.
use runewatt_harness::host::EPOCH_MS;
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HOST: &str = "api-production.august.com";
const EMAIL: &str = "anna@example.com";
const PASSWORD: &str = "correct-horse-secret";
const CODE: &str = "123456";
const UNLOCK: &str = "2468";
const LOCK: &str = "A1B2C3D4E5F6";

struct State {
    password: String,
    /// Install ids confirmed with a code; `trust_all` skips the code.
    trusted: HashSet<String>,
    trust_all: bool,
    /// Live tokens and the install id each was issued to.
    tokens: BTreeMap<String, String>,
    issued: u32,
    /// Tokens expire this long after the fake clock's start (their `expiresAt`).
    expires: &'static str,
    code_sent_to: Vec<String>,
    status: String,
    door: String,
    activities: Vec<Value>,
    /// Answer `/remoteoperate` with this instead.
    command_fail: Option<fn() -> Resp>,
    /// Answer everything with this instead.
    fail: Option<fn() -> Resp>,
    seen: Vec<String>,
    commands: Vec<String>,
}

#[derive(Clone)]
struct Cloud(Arc<Mutex<State>>);

fn b64url(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

impl Cloud {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            password: PASSWORD.into(),
            trusted: HashSet::new(),
            trust_all: false,
            tokens: BTreeMap::new(),
            issued: 0,
            expires: "2099-01-01T00:00:00.000Z",
            code_sent_to: vec![],
            status: "kAugLockState_Locked".into(),
            door: "kAugDoorState_Closed".into(),
            activities: vec![activity("unlock", 1_000, "Anna", "Smith", "u1", json!({"keypad": true}))],
            command_fail: None,
            fail: None,
            seen: vec![],
            commands: vec![],
        })))
    }
    fn trusted() -> Self {
        let c = Self::new();
        c.set(|s| s.trust_all = true);
        c
    }
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    fn count(&self, what: &str) -> usize {
        self.0.lock().unwrap().seen.iter().filter(|s| s.contains(what)).count()
    }
    fn all(&self) -> usize {
        self.0.lock().unwrap().seen.len()
    }
    fn commands(&self) -> Vec<String> {
        self.0.lock().unwrap().commands.clone()
    }
}

fn activity(action: &str, time: u64, first: &str, last: &str, user: &str, info: Value) -> Value {
    json!({"action": action, "dateTime": EPOCH_MS + time, "deviceID": LOCK, "deviceType": "lock",
        "entities": {"activity": format!("act-{time}"), "house": "H1"},
        "callingUser": {"FirstName": first, "LastName": last, "UserID": user}, "info": info})
}

fn with_token(token: &str) -> Vec<(String, String)> {
    vec![("content-type".into(), "application/json".into()), ("x-august-access-token".into(), token.into())]
}

impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.seen.push(format!("{} {}", r.method, r.path));
        if let Some(f) = s.fail {
            return f();
        }
        assert_eq!(r.header("x-august-api-key"), Some("d9984f29-07a6-816e-e1c9-44ec9d1be431"));
        assert_eq!(r.header("x-august-branding"), Some("august"));
        if r.is("POST", "/session") {
            let b = r.json();
            if b["identifier"] != format!("email:{EMAIL}") {
                return Resp::json(401, &json!({"message": "unknown user"}));
            }
            let install = b["installId"].as_str().unwrap().to_owned();
            assert_eq!(install.len(), 36);
            s.issued += 1;
            let payload = json!({"installId": install, "expiresAt": s.expires, "n": s.issued});
            let token = format!("eyJhbGciOiJIUzI1NiJ9.{}.sig{}", b64url(payload.to_string().as_bytes()), s.issued);
            s.tokens.insert(token.clone(), install.clone());
            let ok = b["password"] == s.password.as_str();
            let trusted = s.trust_all || s.trusted.contains(&install);
            let body = json!({"userId": "u1", "vPassword": ok, "vInstallId": ok && trusted, "hasInstallId": true});
            return Resp { status: 200, headers: with_token(&token), body: body.to_string().into_bytes() };
        }
        let token = r.header("x-august-access-token").unwrap_or_default().to_owned();
        let Some(install) = s.tokens.get(&token).cloned() else {
            return Resp::json(401, &json!({"message": "invalid token"}));
        };
        match (r.method.as_str(), r.path.as_str()) {
            ("POST", "/validation/email") => {
                assert_eq!(r.json()["value"], EMAIL);
                s.code_sent_to.push(EMAIL.into());
                return Resp::json(200, &json!({"code": 200}));
            }
            ("POST", "/validate/email") => {
                let b = r.json();
                assert_eq!(b["email"], EMAIL);
                if b["code"] != CODE || s.code_sent_to.is_empty() {
                    return Resp::json(400, &json!({"message": "invalid code"}));
                }
                s.trusted.insert(install);
                return Resp::json(200, &json!({}));
            }
            _ => {}
        }
        // Everything else needs a trusted install.
        if !(s.trust_all || s.trusted.contains(&install)) {
            return Resp::json(401, &json!({"message": "unverified"}));
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/users/houses/mine") => {
                // Renewal: a fresh token, the old one stops working.
                s.issued += 1;
                let payload = json!({"installId": install, "expiresAt": "2099-01-01T00:00:00.000Z", "n": s.issued});
                let fresh = format!("eyJhbGciOiJIUzI1NiJ9.{}.sig{}", b64url(payload.to_string().as_bytes()), s.issued);
                s.tokens.remove(&token);
                s.tokens.insert(fresh.clone(), install);
                Resp { status: 200, headers: with_token(&fresh), body: b"[]".to_vec() }
            }
            ("GET", "/users/locks/mine") => Resp::json(
                200,
                &json!({ LOCK: {"LockName": "Front Door", "UserType": "superuser", "HouseID": "H1", "HouseName": "Home"} }),
            ),
            ("GET", p) if p == format!("/locks/{LOCK}") => Resp::json(
                200,
                &json!({"LockName": "Front Door", "LockID": LOCK, "HouseID": "H1", "SerialNumber": "L3FREE",
                    "battery": 0.876, "LockStatus": {"status": s.status, "doorState": s.door},
                    "Bridge": {"status": {"current": "online"}}}),
            ),
            ("GET", "/houses/H1/activities") => {
                assert_eq!(r.header("Accept-Version"), Some("4.0.0"));
                Resp::json(200, &Value::Array(s.activities.clone()))
            }
            ("PUT", p) if p.starts_with(&format!("/remoteoperate/{LOCK}/")) => {
                assert_eq!(r.q("v"), Some("2.3.1"));
                assert_eq!(r.q("type"), Some("async"));
                let op = p.rsplit('/').next().unwrap().to_owned();
                s.commands.push(op.clone());
                if let Some(f) = s.command_fail {
                    return f();
                }
                s.status = if op == "lock" { "kAugLockState_Locked" } else { "kAugLockState_Unlocked" }.into();
                Resp::json(200, &json!({"status": "kAugLockState_Locking"}))
            }
            (m, p) => panic!("unexpected {m} {p}"),
        }
    }
}

fn config(extra: Value) -> Value {
    let mut c = json!({"brand": "august", "login_method": "email", "username": EMAIL, "password": PASSWORD});
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

fn start(cloud: &Cloud, cfg: Value) -> Harness {
    let mut h = Harness::new("august").config(cfg).net(FakeNet::new().http(HOST, cloud.clone())).build().unwrap();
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

fn fired(h: &Harness) -> Vec<Value> {
    h.host().fired.iter().filter(|(t, _)| t == "august_activity").map(|(_, v)| v.clone()).collect()
}

/// Nothing the plugin shows or logs holds a secret: password, codes or any token.
fn no_secrets(h: &Harness, cloud: &Cloud) {
    let mut shown = String::new();
    for e in h.host().entities.values() {
        shown += &format!("{} {}\n", e.state, e.attributes);
    }
    for (_, line) in &h.host().logs {
        shown += line;
    }
    for secret in [PASSWORD, CODE, UNLOCK, "eyJhbGciOiJIUzI1NiJ9"] {
        assert!(!shown.contains(secret), "{secret} leaked:\n{shown}");
    }
    for token in cloud.0.lock().unwrap().tokens.keys() {
        assert!(!shown.contains(token.as_str()));
    }
}

#[test]
fn signs_in_with_a_code_sent_by_email() {
    let cloud = Cloud::new();
    let mut h = start(&cloud, config(json!({})));
    let (st, err) = status(&h);
    assert_eq!(st, "needs_pairing");
    assert!(err.contains("Choose Send code"), "{err}");
    assert!(cloud.0.lock().unwrap().code_sent_to.is_empty(), "no code is sent without asking");

    let r = h.call("august.send_code", &[], json!({})).unwrap().unwrap();
    assert!(r["result"].as_str().unwrap().contains("Code sent by email"), "{r}");
    assert_eq!(cloud.0.lock().unwrap().code_sent_to.len(), 1);
    assert!(status(&h).1.contains("Enter it under Verification code"));

    // A wrong code is refused and can be fixed.
    h.reconfigure(config(json!({ "verification_code": "000000" }))).unwrap();
    let e = h.call("august.verify_code", &[], json!({})).unwrap_err();
    assert!(e.contains("didn't accept that code"), "{e}");
    assert_eq!(status(&h).0, "needs_pairing");

    h.reconfigure(config(json!({ "verification_code": CODE }))).unwrap();
    assert_eq!(status(&h).0, "needs_pairing", "saving the code doesn't use it by itself");
    let r = h.call("august.verify_code", &[], json!({})).unwrap().unwrap();
    assert!(r["result"].as_str().unwrap().contains("Signed in"), "{r}");
    assert_eq!(status(&h).0, "connected", "{:?}", status(&h));
    assert_eq!(state(&h, "lock", LOCK), "locked");
    assert_eq!(state(&h, "binary_sensor", &format!("{LOCK}-door")), "off");
    assert_eq!(state(&h, "sensor", &format!("{LOCK}-battery")), "88");
    assert_eq!(state(&h, "sensor", &format!("{LOCK}-activity")), "Unlocked by Anna Smith (keypad)");
    let lock = h.find("lock", LOCK);
    assert_eq!(h.attr(&lock, "changed_by"), json!("Anna Smith"));
    assert!(fired(&h).is_empty(), "history from before isn't announced");

    // A restart keeps the trusted session: no new sign-in, no code.
    let sessions = cloud.count("POST /session");
    h.restart().unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(cloud.count("POST /session"), sessions);
    no_secrets(&h, &cloud);
}

#[test]
fn new_activity_names_the_person_and_fires_events() {
    let cloud = Cloud::trusted();
    let mut h = start(&cloud, config(json!({})));
    assert_eq!(status(&h).0, "connected");
    let lock = h.find("lock", LOCK);
    cloud.set(|s| {
        s.activities.insert(0, activity("lock", 60_000, "Bob", "Jones", "u2", json!({"remote": true})));
        s.activities.insert(0, activity("lock", 90_000, "Auto", "Relock", "automaticrelock", json!({})));
    });
    h.advance(Duration::from_secs(120)).unwrap();
    let events = fired(&h);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0]["person"], json!("Bob Jones"));
    assert_eq!(events[0]["method"], json!("remote"));
    assert_eq!(events[0]["entity_id"], json!(lock));
    assert_eq!(events[1]["text"], json!("Locked (auto-lock)"));
    assert_eq!(state(&h, "sensor", &format!("{LOCK}-activity")), "Locked (auto-lock)");
    assert_eq!(h.attr(&lock, "changed_by"), Value::Null, "auto-lock is nobody");
    // Nothing new: nothing fired again.
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(fired(&h).len(), 2);
}

#[test]
fn an_expired_token_signs_in_again_without_a_code() {
    let cloud = Cloud::trusted();
    let mut h = start(&cloud, config(json!({})));
    assert_eq!(cloud.count("POST /session"), 1);
    // The token runs out (or is revoked) on August's side.
    cloud.set(|s| s.tokens.clear());
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(cloud.count("POST /session"), 2);
    assert_eq!(status(&h).0, "connected", "{:?}", status(&h));
    assert_eq!(state(&h, "lock", LOCK), "locked");

    // The password changed in the app too: needs setup, and the plugin stops trying.
    cloud.set(|s| {
        s.tokens.clear();
        s.password = "a-new-password".into();
    });
    h.advance(Duration::from_secs(120)).unwrap();
    let (st, err) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(err.contains("didn't accept that password"), "{err}");
    assert_eq!(state(&h, "lock", LOCK), "unavailable");
    let before = cloud.all();
    h.advance(Duration::from_secs(3600)).unwrap();
    assert_eq!(cloud.all(), before, "no tries until the settings change");
    h.reconfigure(json!({"username": EMAIL, "password": "a-new-password"})).unwrap();
    assert_eq!(status(&h).0, "connected");
    no_secrets(&h, &cloud);
}

#[test]
fn a_token_close_to_running_out_is_renewed() {
    let cloud = Cloud::trusted();
    // Issued tokens run out two days after the harness clock starts.
    cloud.set(|s| s.expires = "2026-01-03T00:00:00.000Z");
    let mut h = start(&cloud, config(json!({})));
    assert_eq!(cloud.count("GET /users/houses/mine"), 1, "renewed at once");
    h.advance(Duration::from_secs(240)).unwrap();
    assert_eq!(cloud.count("GET /users/houses/mine"), 1, "the renewed token lasts");
    assert_eq!(cloud.count("POST /session"), 1, "renewing needs no new sign-in");
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn a_jammed_lock_shows_as_jammed() {
    let cloud = Cloud::trusted();
    cloud.set(|s| s.status = "kAugLockState_UnknownStaticPosition".into());
    let h = start(&cloud, config(json!({})));
    assert_eq!(state(&h, "lock", LOCK), "jammed");
}

#[test]
fn lock_and_unlock_are_sent_once() {
    let cloud = Cloud::trusted();
    let mut h = start(&cloud, config(json!({})));
    let lock = h.find("lock", LOCK);
    h.call("lock.unlock", &[&lock], json!({})).unwrap();
    assert_eq!(cloud.commands(), vec!["unlock"]);
    assert_eq!(h.state(&lock).state, "unlocking");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&lock).state, "unlocked");
    h.call("lock.lock", &[&lock], json!({})).unwrap();
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&lock).state, "locked");
    let e = h.call("lock.open", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("lock and unlock only"), "{e}");
    assert_eq!(cloud.commands(), vec!["unlock", "lock"]);
}

#[test]
fn an_offline_bridge_and_a_silent_cloud_are_reported_and_not_retried() {
    let cloud = Cloud::trusted();
    let mut h = start(&cloud, config(json!({})));
    let lock = h.find("lock", LOCK);
    cloud.set(|s| s.command_fail = Some(|| Resp::json(422, &json!({"message": "bridge offline"}))));
    let e = h.call("lock.unlock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("Wi-Fi bridge is offline"), "{e}");
    cloud.set(|s| s.command_fail = Some(Resp::timeout));
    let e = h.call("lock.lock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("may still have moved"), "{e}");
    assert_eq!(cloud.commands(), vec!["unlock", "lock"], "nothing repeated");

    // The whole cloud goes quiet: unavailable after two missed reads, with backoff.
    cloud.set(|s| s.fail = Some(Resp::timeout));
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(h.state(&lock).state, "locked");
    h.advance(Duration::from_secs(120)).unwrap();
    h.advance(Duration::from_secs(240)).unwrap();
    assert_eq!(h.state(&lock).state, "unavailable");
    let (st, err) = status(&h);
    assert_eq!(st, "unavailable");
    assert!(err.contains("didn't answer in time"), "{err}");
    cloud.set(|s| s.fail = None);
    h.advance(Duration::from_secs(1800)).unwrap();
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn rate_limits_back_off() {
    let cloud = Cloud::trusted();
    let mut h = start(&cloud, config(json!({})));
    cloud.set(|s| s.fail = Some(|| Resp::json(429, &json!({"message": "slow down"}))));
    h.advance(Duration::from_secs(120)).unwrap();
    let before = cloud.all();
    h.advance(Duration::from_secs(9 * 60)).unwrap();
    assert_eq!(cloud.all(), before, "at least ten minutes after a rate limit");
}

#[test]
fn the_unlock_code_guards_unlocking() {
    let cloud = Cloud::trusted();
    let mut h = start(&cloud, config(json!({ "unlock_code": UNLOCK })));
    let lock = h.find("lock", LOCK);
    assert_eq!(h.attr(&lock, "code_format"), json!("^\\d{4,12}$"));
    let e = h.call("lock.unlock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("needs its unlock code"), "{e}");
    let e = h.call("lock.unlock", &[&lock], json!({"code": "1111"})).unwrap_err();
    assert!(e.contains("Wrong code"), "{e}");
    assert!(cloud.commands().is_empty());
    h.call("lock.unlock", &[&lock], json!({ "code": UNLOCK })).unwrap();
    h.call("lock.lock", &[&lock], json!({})).unwrap();
    assert_eq!(cloud.commands(), vec!["unlock", "lock"]);
    no_secrets(&h, &cloud);
}

#[test]
fn a_wrong_email_needs_setup() {
    let cloud = Cloud::new();
    let h = start(&cloud, json!({"username": "nobody@example.com", "password": PASSWORD}));
    let (st, err) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(err.contains("didn't accept that email address and password"), "{err}");
}
