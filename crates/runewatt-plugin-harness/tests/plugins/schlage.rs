//! The Schlage plugin against a fake Schlage cloud and a fake Cognito that checks the SRP
//! password proof: signing in, an expired access token, a revoked sign-in, a wrong password,
//! a jammed lock, an offline lock, a lock behind a bridge, a cloud that doesn't answer, the
//! unlock code, and log entries with people's and access codes' names.
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use num_bigint::BigUint;
use rand::RngCore;
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const API_HOST: &str = "api.allegion.yonomi.cloud";
const COGNITO_HOST: &str = "cognito-idp.us-west-2.amazonaws.com";
const API_KEY: &str = "hnuu9jbbJr7MssFDWm5nU2Z7nG5Q5rxsaqWsE7e9";
const CLIENT_ID: &str = "t5836cptp2s1il0u9lki03j5";
const SECRET: &[u8] = b"1kfmt18bgaig51in4j4v1j3jbe7ioqtjhle5o6knqc5dat0tpuvo";
const POOL: &str = "2zhrVs9d4";
const EMAIL: &str = "anna@example.com";
const PASSWORD: &str = "correct-horse-secret";
const USER: &str = "3f1c9a52-7d4e-4b8a-9e21-5c6d7e8f9a0b";
const IDENTITY: &str = "id-anna";
const SALT_HEX: &str = "7a3c5e1f2b4d6a8c9e0f1a2b3c4d5e6f";
const UNLOCK: &str = "2468";
/// An access code on the lock: the fake sends it, the plugin must never show it.
const DOOR_CODE: &str = "908172";
const LOCK: &str = "dev-front";
const BRIDGED: &str = "dev-back";
const N_HEX: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";

struct Lock {
    id: &'static str,
    name: &'static str,
    type_id: &'static str,
    state: i64,
    battery: u64,
    connected: bool,
}

struct State {
    password: String,
    /// The pending SRP exchange: (A, b, B, secret block).
    srp: Option<(BigUint, BigUint, BigUint, Vec<u8>)>,
    access: Vec<String>,
    refresh: String,
    issued: u32,
    sign_ins: u32,
    refreshes: u32,
    /// API requests turned down for a missing or ended token.
    unauthorized: u32,
    locks: Vec<Lock>,
    logs: Vec<Value>,
    /// Answer every API request with this instead.
    fail: Option<fn() -> Resp>,
    seen: Vec<String>,
    commands: Vec<String>,
}

#[derive(Clone)]
struct Cloud(Arc<Mutex<State>>);

fn sha(parts: &[&[u8]]) -> Vec<u8> {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().to_vec()
}

fn hmac256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).unwrap();
    m.update(data);
    m.finalize().into_bytes().to_vec()
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            out.push(if i <= chunk.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn padded(v: &BigUint) -> Vec<u8> {
    let mut b = v.to_bytes_be();
    if b[0] & 0x80 != 0 {
        b.insert(0, 0);
    }
    b
}

fn n() -> BigUint {
    BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap()
}

fn verifier(password: &str) -> BigUint {
    let inner = sha(&[format!("{POOL}{USER}:{password}").as_bytes()]);
    let salt = BigUint::parse_bytes(SALT_HEX.as_bytes(), 16).unwrap();
    let x = BigUint::from_bytes_be(&sha(&[&padded(&salt), &inner]));
    BigUint::from(2u32).modpow(&x, &n())
}

fn cognito_error(kind: &str, message: &str) -> Resp {
    Resp::json(400, &json!({ "__type": kind, "message": message }))
}

fn log(minute: u64, code: i64, accessor: &str, keypad: &str) -> Value {
    json!({ "createdAt": format!("2026-01-01T00:{minute:02}:00.000Z"), "message": {
        "eventCode": code, "accessorUuid": accessor, "keypadUuid": keypad } })
}

const NOBODY: &str = "ffffffff-ffff-ffff-ffff-ffffffffffff";

impl Cloud {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            password: PASSWORD.into(),
            srp: None,
            access: vec![],
            refresh: String::new(),
            issued: 0,
            sign_ins: 0,
            refreshes: 0,
            unauthorized: 0,
            locks: vec![Lock {
                id: LOCK,
                name: "Front door",
                type_id: "be499wb",
                state: 1,
                battery: 87,
                connected: true,
            }],
            logs: vec![log(0, 7, IDENTITY, NOBODY)],
            fail: None,
            seen: vec![],
            commands: vec![],
        })))
    }
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    fn get<T>(&self, f: impl FnOnce(&State) -> T) -> T {
        f(&self.0.lock().unwrap())
    }
    fn count(&self, what: &str) -> usize {
        self.get(|s| s.seen.iter().filter(|x| x.contains(what)).count())
    }

    fn issue(s: &mut State, with_refresh: bool) -> Value {
        s.issued += 1;
        let access = format!("access-token-{}", s.issued);
        s.access.push(access.clone());
        let mut result =
            json!({ "AccessToken": access, "IdToken": "id-token", "ExpiresIn": 3600, "TokenType": "Bearer" });
        if with_refresh {
            s.refresh = format!("refresh-token-{}", s.issued);
            result["RefreshToken"] = json!(s.refresh);
        }
        json!({ "AuthenticationResult": result, "ChallengeParameters": {} })
    }

    fn cognito(s: &mut State, r: &Req) -> Resp {
        s.seen.push(format!("cognito {}", r.header("x-amz-target").unwrap_or("")));
        assert_eq!(r.header("content-type"), Some("application/x-amz-json-1.1"));
        let body = r.json();
        assert_eq!(body["ClientId"], CLIENT_ID);
        let secret_hash = |user: &str| b64(&hmac256(SECRET, format!("{user}{CLIENT_ID}").as_bytes()));
        let target = r.header("x-amz-target").unwrap_or("");
        match (target, body["AuthFlow"].as_str()) {
            ("AWSCognitoIdentityProviderService.InitiateAuth", Some("USER_SRP_AUTH")) => {
                let p = &body["AuthParameters"];
                if p["USERNAME"] != EMAIL {
                    return cognito_error("UserNotFoundException", "User does not exist.");
                }
                assert_eq!(p["SECRET_HASH"], secret_hash(EMAIL));
                let a_pub = BigUint::parse_bytes(p["SRP_A"].as_str().unwrap().as_bytes(), 16).unwrap();
                let g = BigUint::from(2u32);
                let k = BigUint::from_bytes_be(&sha(&[&padded(&n()), &padded(&g)]));
                let mut raw = [0u8; 64];
                rand::thread_rng().fill_bytes(&mut raw);
                let b = BigUint::from_bytes_be(&raw);
                let b_pub = (&k * verifier(&s.password) + g.modpow(&b, &n())) % n();
                let mut block = vec![0u8; 48];
                rand::thread_rng().fill_bytes(&mut block);
                let reply = json!({ "ChallengeName": "PASSWORD_VERIFIER", "ChallengeParameters": {
                    "SALT": SALT_HEX, "SRP_B": b_pub.to_str_radix(16), "SECRET_BLOCK": b64(&block),
                    "USERNAME": USER, "USER_ID_FOR_SRP": USER } });
                s.srp = Some((a_pub, b, b_pub, block));
                Resp::json(200, &reply)
            }
            ("AWSCognitoIdentityProviderService.RespondToAuthChallenge", _) => {
                let (a_pub, b, b_pub, block) = s.srp.take().expect("a started sign-in");
                let c = &body["ChallengeResponses"];
                assert_eq!(c["USERNAME"], USER);
                assert_eq!(c["SECRET_HASH"], secret_hash(USER));
                assert_eq!(c["PASSWORD_CLAIM_SECRET_BLOCK"], b64(&block));
                let timestamp = c["TIMESTAMP"].as_str().unwrap();
                let u = BigUint::from_bytes_be(&sha(&[&padded(&a_pub), &padded(&b_pub)]));
                let premaster = (&a_pub * verifier(&s.password).modpow(&u, &n())).modpow(&b, &n());
                let mut key = [0u8; 16];
                Hkdf::<Sha256>::new(Some(&padded(&u)), &padded(&premaster))
                    .expand(b"Caldera Derived Key", &mut key)
                    .unwrap();
                let expected =
                    b64(&hmac256(&key, &[POOL.as_bytes(), USER.as_bytes(), &block, timestamp.as_bytes()].concat()));
                if c["PASSWORD_CLAIM_SIGNATURE"] != expected {
                    return cognito_error("NotAuthorizedException", "Incorrect username or password.");
                }
                s.sign_ins += 1;
                Resp::json(200, &Self::issue(s, true))
            }
            ("AWSCognitoIdentityProviderService.InitiateAuth", Some("REFRESH_TOKEN_AUTH")) => {
                let p = &body["AuthParameters"];
                if s.refresh.is_empty() || p["REFRESH_TOKEN"] != s.refresh.as_str() {
                    return cognito_error("NotAuthorizedException", "Invalid Refresh Token");
                }
                assert_eq!(p["SECRET_HASH"], secret_hash(USER));
                s.refreshes += 1;
                Resp::json(200, &Self::issue(s, false))
            }
            (t, f) => panic!("unexpected Cognito call {t} {f:?}"),
        }
    }

    fn device(l: &Lock) -> Value {
        json!({ "deviceId": l.id, "name": l.name, "modelName": "Encode Plus", "devicetypeId": l.type_id,
            "connected": l.connected, "CAT": format!("cat-{}", l.id), "serialNumber": "SN-1",
            "mainFirmwareVersion": "10.00.00264232",
            "attributes": { "lockState": l.state, "batteryLevel": l.battery, "maxUserCodes": 100 },
            "users": [ { "identityId": IDENTITY, "friendlyName": "Anna", "email": EMAIL, "role": "owner" },
                       { "identityId": "id-bob", "friendlyName": "Bob", "email": "bob@example.com", "role": "guest" } ] })
    }

    fn api(s: &mut State, r: &Req) -> Resp {
        s.seen.push(format!("{} {}", r.method, r.path));
        if let Some(f) = s.fail {
            return f();
        }
        assert_eq!(r.header("x-api-key"), Some(API_KEY));
        let token = r.header("authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or("");
        if !s.access.iter().any(|t| t == token) {
            s.unauthorized += 1;
            return Resp::json(401, &json!({ "message": "Unauthorized" }));
        }
        let path = r.path.strip_prefix("/v1/").expect("under /v1").to_owned();
        let parts: Vec<&str> = path.split('/').collect();
        match (r.method.as_str(), parts.as_slice()) {
            ("GET", ["devices"]) => {
                assert_eq!(r.q("archetype"), Some("lock"));
                Resp::json(200, &Value::Array(s.locks.iter().map(Self::device).collect()))
            }
            ("GET", ["users", me]) if *me == "@me" || *me == "%40me" => {
                Resp::json(200, &json!({ "identityId": IDENTITY, "email": EMAIL }))
            }
            ("GET", [_, id, "logs"]) => {
                assert_eq!((r.q("limit"), r.q("sort")), (Some("20"), Some("desc")));
                let logs = if *id == LOCK { s.logs.clone() } else { vec![] };
                Resp::json(200, &Value::Array(logs))
            }
            ("GET", [_, _, "storage", "accesscode"]) => Resp::json(
                200,
                &json!([{ "accesscodeId": "code-walker", "friendlyName": "Dog walker", "accessCode": DOOR_CODE.parse::<u64>().unwrap() }]),
            ),
            ("PUT", ["devices", id]) => {
                let want = r.json()["attributes"]["lockState"].as_i64().unwrap();
                s.commands.push(format!("{id} {}", if want == 1 { "lock" } else { "unlock" }));
                let l = s.locks.iter_mut().find(|l| l.id == *id).unwrap();
                assert!(l.type_id.starts_with("be499"), "only Wi-Fi locks take their state directly");
                l.state = want;
                Resp::json(200, &Self::device(l))
            }
            ("POST", ["devices", id, "commands"]) => {
                let b = r.json();
                assert_eq!(b["name"], "changelockstate");
                assert_eq!(b["data"]["CAT"], format!("cat-{id}"));
                assert_eq!(b["data"]["userId"], IDENTITY);
                assert_eq!(b["data"]["deviceId"], *id);
                let want = b["data"]["state"].as_i64().unwrap();
                s.commands.push(format!("{id} {}", if want == 1 { "lock" } else { "unlock" }));
                let l = s.locks.iter_mut().find(|l| l.id == *id).unwrap();
                l.state = want;
                Resp::json(200, &json!({ "result": { "state": want, "batteryLevel": l.battery } }))
            }
            (m, p) => panic!("unexpected {m} {p:?}"),
        }
    }
}

impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if r.host == COGNITO_HOST { Self::cognito(&mut s, r) } else { Self::api(&mut s, r) }
    }
}

fn config(extra: Value) -> Value {
    let mut c = json!({ "email": EMAIL, "password": PASSWORD });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

fn start(cloud: &Cloud, cfg: Value) -> Harness {
    let net = FakeNet::new().http(API_HOST, cloud.clone()).http(COGNITO_HOST, cloud.clone());
    let mut h = Harness::new("schlage").config(cfg).net(net).build().unwrap();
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
    h.host().fired.iter().filter(|(t, _)| t == "schlage_activity").map(|(_, v)| v.clone()).collect()
}

/// Nothing the plugin shows or logs holds a secret: the password, a token, an access code or
/// the unlock code.
fn no_secrets(h: &Harness) {
    let mut shown = String::new();
    for e in h.host().entities.values() {
        shown += &format!("{} {}\n", e.state, e.attributes);
    }
    for (_, line) in &h.host().logs {
        shown += line;
    }
    for secret in [PASSWORD, DOOR_CODE, UNLOCK, "access-token-", "refresh-token-", EMAIL, "bob@example.com"] {
        assert!(!shown.contains(secret), "{secret} leaked:\n{shown}");
    }
}

#[test]
fn signs_in_with_srp_and_reads_the_locks() {
    let cloud = Cloud::new();
    let mut h = start(&cloud, config(json!({})));
    assert_eq!(status(&h).0, "connected", "{:?}", status(&h));
    assert_eq!(cloud.get(|s| s.sign_ins), 1, "one SRP sign-in, checked by the fake's verifier");
    assert_eq!(state(&h, "lock", LOCK), "locked");
    assert_eq!(state(&h, "sensor", &format!("{LOCK}-battery")), "87");
    assert_eq!(state(&h, "sensor", &format!("{LOCK}-activity")), "Unlocked by Anna (app)");
    let lock = h.find("lock", LOCK);
    assert_eq!(h.attr(&lock, "changed_by"), json!("Anna"));
    assert!(fired(&h).is_empty(), "history from before isn't announced");
    assert_eq!(cloud.count("accesscode"), 0, "access codes are read only to name a keypad entry");

    // A restart keeps the sign-in.
    h.restart().unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(cloud.get(|s| s.sign_ins), 1);
    no_secrets(&h);
}

#[test]
fn new_log_entries_name_people_and_access_codes() {
    let cloud = Cloud::new();
    let mut h = start(&cloud, config(json!({})));
    let lock = h.find("lock", LOCK);
    cloud.set(|s| {
        s.logs.insert(0, log(1, 1, NOBODY, NOBODY));
        s.logs.insert(0, log(2, 2, NOBODY, "code-walker"));
    });
    h.advance(Duration::from_secs(60)).unwrap();
    let events = fired(&h);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0]["text"], json!("Locked (keypad)"));
    assert_eq!(events[1]["person"], json!("Dog walker"));
    assert_eq!(events[1]["method"], json!("keypad"));
    assert_eq!(events[1]["action"], json!("unlocked"));
    assert_eq!(events[1]["entity_id"], json!(lock));
    assert_eq!(state(&h, "sensor", &format!("{LOCK}-activity")), "Unlocked by Dog walker (keypad)");
    assert_eq!(h.attr(&lock, "changed_by"), json!("Dog walker"));
    assert_eq!(cloud.count("accesscode"), 1);
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(fired(&h).len(), 2, "nothing new, nothing fired");
    assert_eq!(cloud.count("accesscode"), 1, "a known code isn't read again");
    no_secrets(&h);
}

#[test]
fn an_expired_token_is_renewed_and_a_revoked_sign_in_signs_in_again() {
    let cloud = Cloud::new();
    let mut h = start(&cloud, config(json!({})));
    // The access token ends on the cloud's side: renewed with the refresh token, no password.
    cloud.set(|s| s.access.clear());
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(cloud.get(|s| (s.refreshes, s.sign_ins)), (1, 1));
    assert_eq!(status(&h).0, "connected", "{:?}", status(&h));
    assert_eq!(state(&h, "lock", LOCK), "locked");

    // An hour later the token is renewed before it runs out.
    h.advance(Duration::from_secs(3600)).unwrap();
    assert!(cloud.get(|s| s.refreshes) >= 2);
    assert_eq!(cloud.get(|s| s.unauthorized), 1, "renewed before the cloud turned it down");

    // The whole sign-in is revoked: a new SRP sign-in with the saved password.
    cloud.set(|s| {
        s.access.clear();
        s.refresh.clear();
    });
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(cloud.get(|s| s.sign_ins), 2);
    assert_eq!(status(&h).0, "connected");

    // The password changed in the app too: needs setup, and the plugin stops trying.
    cloud.set(|s| {
        s.access.clear();
        s.refresh.clear();
        s.password = "a-new-password".into();
    });
    h.advance(Duration::from_secs(60)).unwrap();
    let (st, err) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(err.contains("didn't accept that email address and password"), "{err}");
    assert_eq!(state(&h, "lock", LOCK), "unavailable");
    let before = cloud.get(|s| s.seen.len());
    h.advance(Duration::from_secs(3600)).unwrap();
    assert_eq!(cloud.get(|s| s.seen.len()), before, "no tries until the settings change");
    h.reconfigure(json!({ "email": EMAIL, "password": "a-new-password" })).unwrap();
    assert_eq!(status(&h).0, "connected");
    no_secrets(&h);
}

#[test]
fn a_wrong_password_needs_setup() {
    let cloud = Cloud::new();
    let h = start(&cloud, config(json!({ "password": "wrong" })));
    let (st, err) = status(&h);
    assert_eq!(st, "needs_setup");
    assert!(err.contains("didn't accept"), "{err}");
    assert_eq!(cloud.count("GET"), 0);
}

#[test]
fn a_jammed_lock_shows_as_jammed() {
    let cloud = Cloud::new();
    cloud.set(|s| {
        s.locks[0].state = 4;
        s.logs.insert(0, log(3, 56, NOBODY, NOBODY));
    });
    let h = start(&cloud, config(json!({})));
    assert_eq!(state(&h, "lock", LOCK), "jammed");
    assert_eq!(state(&h, "sensor", &format!("{LOCK}-activity")), "Jammed");
    let lock = h.find("lock", LOCK);
    assert_eq!(h.attr(&lock, "changed_by"), json!("Anna"), "the last person to lock or unlock it");
}

#[test]
fn lock_and_unlock_are_sent_once() {
    let cloud = Cloud::new();
    let mut h = start(&cloud, config(json!({})));
    let lock = h.find("lock", LOCK);
    h.call("lock.unlock", &[&lock], json!({})).unwrap();
    assert_eq!(h.state(&lock).state, "unlocked", "the reply is the lock as it is now");
    h.call("lock.lock", &[&lock], json!({})).unwrap();
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&lock).state, "locked");
    let e = h.call("lock.open", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("lock and unlock only"), "{e}");
    assert_eq!(cloud.get(|s| s.commands.clone()), vec![format!("{LOCK} unlock"), format!("{LOCK} lock")]);
}

#[test]
fn a_lock_behind_a_bridge_gets_the_lock_command() {
    let cloud = Cloud::new();
    cloud.set(|s| {
        s.locks.push(Lock { id: BRIDGED, name: "Back door", type_id: "be479", state: 1, battery: 40, connected: true });
    });
    let mut h = start(&cloud, config(json!({})));
    let back = h.find("lock", BRIDGED);
    h.call("lock.unlock", &[&back], json!({})).unwrap();
    assert_eq!(h.state(&back).state, "unlocking");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&back).state, "unlocked");
    h.call("lock.lock", &[&back], json!({})).unwrap();
    assert_eq!(cloud.count("users/"), 1, "the account id is read once");
    assert_eq!(cloud.get(|s| s.commands.clone()), vec![format!("{BRIDGED} unlock"), format!("{BRIDGED} lock")]);
}

#[test]
fn an_offline_lock_is_unavailable_and_gets_no_commands() {
    let cloud = Cloud::new();
    cloud.set(|s| s.locks[0].connected = false);
    let mut h = start(&cloud, config(json!({})));
    let lock = h.find("lock", LOCK);
    assert_eq!(h.state(&lock).state, "unavailable");
    let e = h.call("lock.unlock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("offline"), "{e}");
    assert!(cloud.get(|s| s.commands.is_empty()));
}

#[test]
fn a_cloud_that_stops_answering_is_reported_and_not_retried() {
    let cloud = Cloud::new();
    let mut h = start(&cloud, config(json!({})));
    let lock = h.find("lock", LOCK);
    cloud.set(|s| s.fail = Some(Resp::timeout));
    let e = h.call("lock.unlock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("may still have moved"), "{e}");
    assert_eq!(cloud.count("PUT"), 1, "a command with no answer isn't sent again");

    // Unavailable after two missed reads, then the reads space out.
    h.advance(Duration::from_secs(60)).unwrap();
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(h.state(&lock).state, "unavailable");
    let (st, err) = status(&h);
    assert_eq!(st, "unavailable");
    assert!(err.contains("didn't answer in time"), "{err}");
    let before = cloud.count("GET /v1/devices");
    h.advance(Duration::from_secs(120)).unwrap();
    assert!(cloud.count("GET /v1/devices") <= before + 1, "backing off");
    cloud.set(|s| s.fail = None);
    h.advance(Duration::from_secs(1800)).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.state(&lock).state, "locked");
}

#[test]
fn the_unlock_code_guards_unlocking() {
    let cloud = Cloud::new();
    let mut h = start(&cloud, config(json!({ "unlock_code": UNLOCK })));
    let lock = h.find("lock", LOCK);
    assert_eq!(h.attr(&lock, "code_format"), json!("^\\d{4,12}$"));
    let e = h.call("lock.unlock", &[&lock], json!({})).unwrap_err();
    assert!(e.contains("needs its unlock code"), "{e}");
    let e = h.call("lock.unlock", &[&lock], json!({ "code": "1111" })).unwrap_err();
    assert!(e.contains("Wrong code"), "{e}");
    assert!(cloud.get(|s| s.commands.is_empty()));
    h.call("lock.unlock", &[&lock], json!({ "code": UNLOCK })).unwrap();
    h.call("lock.lock", &[&lock], json!({})).unwrap();
    assert_eq!(cloud.get(|s| s.commands.len()), 2);
    no_secrets(&h);
}
