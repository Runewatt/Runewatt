//! Simulated X-Sense cloud: the app API on api.x-sense-iot.com (MD5-signed requests),
//! Amazon Cognito sign-in on cognito-idp.us-east-1.amazonaws.com (the server half of
//! USER_SRP_AUTH, and REFRESH_TOKEN_AUTH), and AWS IoT named shadows on
//! us-east-1.x-sense-iot.com, checked with SigV4 the way AWS does.
//!
//! Register the one fake for all three hosts:
//! `FakeNet::new().http(API_HOST, x.clone()).http(COGNITO_HOST, x.clone()).http(IOT_HOST, x.clone())`.
//! Live updates (MQTT over a WebSocket) are in [`push`]: `h.host_mut().websockets = x.websockets()`.

pub mod push;

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use md5::Md5;
use num_bigint::BigUint;
use rand::RngCore;
use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, MutexGuard};

pub const API_HOST: &str = "api.x-sense-iot.com";
pub const COGNITO_HOST: &str = "cognito-idp.us-east-1.amazonaws.com";
pub const IOT_HOST: &str = "us-east-1.x-sense-iot.com";
pub const EMAIL: &str = "leaks@example.com";
pub const PASSWORD: &str = "dry-basement-42";
pub const STATION_SN: &str = "1A2B3C4D";
pub const SENSORS: [&str; 3] = ["00A10001", "00A10002", "00A10003"];

const CLIENT_ID: &str = "4fakeclientidxsense0000000";
const POOL_ID: &str = "us-east-1_FakePool9";
/// The usable client secret; the API wraps it in four leading bytes and one trailing byte.
const SECRET: &[u8] = b"fake-client-secret-for-tests-0123456789";
const USER_UUID: &str = "6b1f2c4e-0a9d-4c3e-9f7a-2d5e8c1b0a77";
const USER_ID_CODE: &str = "88123456";
const SALT_HEX: &str = "9c4f1e2d3b5a69788796a5b4c3d2e1f0";
const N_HEX: &str = "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";

#[derive(Debug, Clone)]
pub struct Sensor {
    pub sn: String,
    pub name: String,
    pub alarm: u8,
    pub mute: u8,
    pub battery: u8,
    pub rf: u8,
    pub online: bool,
}

#[derive(Debug, Clone)]
struct Srp {
    a_pub: BigUint,
    b: BigUint,
    b_pub: BigUint,
    secret_block: Vec<u8>,
}

#[derive(Debug, Clone)]
struct Aws {
    key: String,
    secret: String,
    token: String,
}

#[derive(Debug, Clone)]
pub struct State {
    pub password: String,
    pub station_online: bool,
    pub wifi_rssi: i32,
    pub sensors: Vec<Sensor>,
    /// `devs` in the shadow as a list instead of an object keyed by serial number.
    pub devs_as_list: bool,
    /// Every X-Sense and Cognito request fails with HTTP 503.
    pub down: bool,
    srp: Option<Srp>,
    access: Vec<String>,
    refresh: String,
    serial: u32,
    aws: Aws,
    pub sign_ins: u32,
    pub refreshes: u32,
    pub aws_fetches: u32,
    pub shadow_reads: u32,
    /// Requests the fake turned down: (why, url).
    pub refused: Vec<(String, String)>,
    /// Desired-state updates sent to shadows: (shadow name, desired).
    pub desired: Vec<(String, Value)>,
    /// When the temporary AWS keys end, as `101003` reports it.
    pub aws_expiration: String,
    /// The live-update endpoint.
    pub push: push::Broker,
}

#[derive(Clone)]
pub struct XSense(pub Arc<Mutex<State>>);

impl Default for XSense {
    fn default() -> Self {
        Self::new()
    }
}

fn hmac256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).unwrap();
    m.update(data);
    m.finalize().into_bytes().to_vec()
}

fn sha(parts: &[&[u8]]) -> Vec<u8> {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().to_vec()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::new();
    for c in s.bytes().filter(|c| *c != b'=') {
        let v = B64.iter().position(|x| *x == c)? as u32;
        bits = bits << 6 | v;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

/// Cognito's padding for hashed numbers: a `00` byte when the top bit is set.
fn padded(v: &BigUint) -> Vec<u8> {
    let mut b = v.to_bytes_be();
    if b[0] & 0x80 != 0 {
        b.insert(0, 0);
    }
    b
}

fn random(len: usize) -> Vec<u8> {
    let mut b = vec![0u8; len];
    rand::thread_rng().fill_bytes(&mut b);
    b
}

fn jwt(claims: Value) -> String {
    let part = |v: &Value| b64(v.to_string().as_bytes()).trim_end_matches('=').replace('+', "-").replace('/', "_");
    format!("{}.{}.{}", part(&json!({"alg": "RS256"})), part(&claims), "c2ln")
}

fn cognito_error(kind: &str, message: &str) -> Resp {
    Resp::json(400, &json!({ "__type": kind, "message": message }))
}

fn app_error(code: &str, msg: &str) -> Resp {
    Resp::json(200, &json!({ "reCode": 500, "errCode": code, "reMsg": msg }))
}

fn ok(data: Value) -> Resp {
    Resp::json(200, &json!({ "reCode": 200, "reMsg": "success !", "reData": data }))
}

impl XSense {
    pub fn new() -> Self {
        let sensors = SENSORS
            .iter()
            .zip(["Water heater", "Kitchen sink", "Laundry"])
            .map(|(sn, name)| Sensor {
                sn: sn.to_string(),
                name: name.to_string(),
                alarm: 0,
                mute: 1,
                battery: 3,
                rf: 3,
                online: true,
            })
            .collect();
        XSense(Arc::new(Mutex::new(State {
            password: PASSWORD.into(),
            station_online: true,
            wifi_rssi: -52,
            sensors,
            devs_as_list: false,
            down: false,
            srp: None,
            access: vec![],
            refresh: String::new(),
            serial: 0,
            aws: Aws { key: "ASIAFAKE0".into(), secret: "fake-aws-secret-0".into(), token: "fake-session-0".into() },
            sign_ins: 0,
            refreshes: 0,
            aws_fetches: 0,
            shadow_reads: 0,
            refused: vec![],
            desired: vec![],
            aws_expiration: "2099-01-01 00:00:00+0000".into(),
            push: push::Broker::default(),
        })))
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn sensor(&self, sn: &str, f: impl FnOnce(&mut Sensor)) {
        let mut s = self.state();
        f(s.sensors.iter_mut().find(|d| d.sn == sn).expect("a known sensor"));
    }

    /// Pair another leak sensor with the base station.
    pub fn add_sensor(&self, sn: &str, name: &str) {
        self.state().sensors.push(Sensor {
            sn: sn.into(),
            name: name.into(),
            alarm: 0,
            mute: 1,
            battery: 2,
            rf: 2,
            online: true,
        });
    }

    /// End every access token now, as Cognito does after an hour (the refresh token stays good).
    pub fn expire_access_tokens(&self) {
        self.state().access.clear();
    }

    /// End every sign-in, refresh tokens included (as after a password change).
    pub fn revoke_sign_ins(&self) {
        let mut s = self.state();
        s.access.clear();
        s.refresh.clear();
    }

    /// End the temporary AWS keys, so shadow requests are refused until new ones are fetched.
    pub fn rotate_aws_keys(&self) {
        let mut s = self.state();
        s.serial += 1;
        let g = s.serial;
        s.aws = Aws {
            key: format!("ASIAFAKE{g}"),
            secret: format!("fake-aws-secret-{g}"),
            token: format!("fake-session-{g}"),
        };
    }

    fn verifier(password: &str) -> BigUint {
        let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap();
        let pool = POOL_ID.split_once('_').unwrap().1;
        let inner = sha(&[format!("{pool}{USER_UUID}:{password}").as_bytes()]);
        let salt = BigUint::parse_bytes(SALT_HEX.as_bytes(), 16).unwrap();
        let x = BigUint::from_bytes_be(&sha(&[&padded(&salt), &inner]));
        BigUint::from(2u32).modpow(&x, &n)
    }

    fn issue(s: &mut State, with_refresh: bool) -> Value {
        s.serial += 1;
        let access = jwt(json!({ "sub": USER_UUID, "username": USER_UUID, "token_use": "access", "n": s.serial }));
        s.access.push(access.clone());
        let mut result = json!({
            "AccessToken": access,
            "IdToken": jwt(json!({ "sub": USER_UUID, "email": EMAIL, "user_id_code": USER_ID_CODE })),
            "ExpiresIn": 3600,
            "TokenType": "Bearer",
        });
        if with_refresh {
            s.refresh = format!("refresh-{}", s.serial);
            result["RefreshToken"] = json!(s.refresh);
        }
        json!({ "AuthenticationResult": result, "ChallengeParameters": {} })
    }

    fn cognito(&self, r: &Req) -> Resp {
        let mut s = self.state();
        if r.header("content-type") != Some("application/x-amz-json-1.1") {
            return cognito_error("SerializationException", "wrong content type");
        }
        let body = r.json();
        if body["ClientId"] != CLIENT_ID {
            return cognito_error("ResourceNotFoundException", "User pool client does not exist.");
        }
        let target = r.header("x-amz-target").unwrap_or("");
        let secret_hash = |user: &str| b64(&hmac256(SECRET, format!("{user}{CLIENT_ID}").as_bytes()));
        match (target, body["AuthFlow"].as_str(), body["ChallengeName"].as_str()) {
            ("AWSCognitoIdentityProviderService.InitiateAuth", Some("USER_SRP_AUTH"), _) => {
                let p = &body["AuthParameters"];
                if p["USERNAME"] != EMAIL {
                    return cognito_error("UserNotFoundException", "User does not exist.");
                }
                if p["SECRET_HASH"] != secret_hash(EMAIL) {
                    return cognito_error("NotAuthorizedException", "Unable to verify secret hash for client");
                }
                let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap();
                let g = BigUint::from(2u32);
                let Some(a_pub) = p["SRP_A"].as_str().and_then(|a| BigUint::parse_bytes(a.as_bytes(), 16)) else {
                    return cognito_error("InvalidParameterException", "SRP_A");
                };
                if &a_pub % &n == BigUint::ZERO {
                    return cognito_error("InvalidParameterException", "SRP_A");
                }
                let k = BigUint::from_bytes_be(&sha(&[&padded(&n), &padded(&g)]));
                let b = BigUint::from_bytes_be(&random(64));
                let b_pub = (&k * Self::verifier(&s.password) + g.modpow(&b, &n)) % &n;
                let secret_block = random(48);
                let reply = json!({
                    "ChallengeName": "PASSWORD_VERIFIER",
                    "ChallengeParameters": {
                        "SALT": SALT_HEX, "SRP_B": b_pub.to_str_radix(16), "SECRET_BLOCK": b64(&secret_block),
                        "USERNAME": USER_UUID, "USER_ID_FOR_SRP": USER_UUID,
                    },
                });
                s.srp = Some(Srp { a_pub, b, b_pub, secret_block });
                Resp::json(200, &reply)
            }
            ("AWSCognitoIdentityProviderService.RespondToAuthChallenge", _, Some("PASSWORD_VERIFIER")) => {
                let Some(srp) = s.srp.take() else {
                    return cognito_error("NotAuthorizedException", "Invalid session for the user.");
                };
                let c = &body["ChallengeResponses"];
                if c["USERNAME"] != USER_UUID || c["SECRET_HASH"] != secret_hash(USER_UUID) {
                    return cognito_error("NotAuthorizedException", "Unable to verify secret hash for client");
                }
                let (a_pub, block) = (&srp.a_pub, srp.secret_block.as_slice());
                if c["PASSWORD_CLAIM_SECRET_BLOCK"].as_str().and_then(unb64).as_deref() != Some(block) {
                    return cognito_error("NotAuthorizedException", "Incorrect username or password.");
                }
                let timestamp = c["TIMESTAMP"].as_str().unwrap_or("");
                // Cognito wants e.g. "Thu Jan 1 00:00:00 UTC 2026": day of month not zero-padded.
                let words: Vec<&str> = timestamp.split(' ').collect();
                if words.len() != 6 || words[4] != "UTC" || words[2].starts_with('0') {
                    return cognito_error("InvalidParameterException", "TIMESTAMP");
                }
                let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap();
                let u = BigUint::from_bytes_be(&sha(&[&padded(a_pub), &padded(&srp.b_pub)]));
                let v = Self::verifier(&s.password);
                let premaster = (a_pub * v.modpow(&u, &n)).modpow(&srp.b, &n);
                let mut key = [0u8; 16];
                Hkdf::<Sha256>::new(Some(&padded(&u)), &padded(&premaster))
                    .expand(b"Caldera Derived Key", &mut key)
                    .unwrap();
                let pool = POOL_ID.split_once('_').unwrap().1;
                let expected =
                    b64(&hmac256(&key, &[pool.as_bytes(), USER_UUID.as_bytes(), block, timestamp.as_bytes()].concat()));
                if c["PASSWORD_CLAIM_SIGNATURE"] != expected {
                    return cognito_error("NotAuthorizedException", "Incorrect username or password.");
                }
                s.sign_ins += 1;
                Resp::json(200, &Self::issue(&mut s, true))
            }
            ("AWSCognitoIdentityProviderService.InitiateAuth", Some("REFRESH_TOKEN_AUTH"), _) => {
                let p = &body["AuthParameters"];
                if s.refresh.is_empty() || p["REFRESH_TOKEN"] != s.refresh {
                    return cognito_error("NotAuthorizedException", "Invalid Refresh Token");
                }
                if p["SECRET_HASH"] != secret_hash(USER_UUID) {
                    return cognito_error("NotAuthorizedException", "Unable to verify secret hash for client");
                }
                s.refreshes += 1;
                Resp::json(200, &Self::issue(&mut s, false))
            }
            _ => cognito_error("InvalidParameterException", "unexpected request"),
        }
    }

    fn api(&self, r: &Req) -> Resp {
        let mut s = self.state();
        let body = r.json();
        if r.method != "POST" || r.path != "/app" || body["appCode"].as_str().is_none() || body["clientType"] != "1" {
            return Resp::not_found();
        }
        let biz = body["bizCode"].as_str().unwrap_or("");
        if biz == "101001" {
            if body["mac"] != "abcdefg" {
                return app_error("10000998", "mac check failed");
            }
            let wrapped = [b"\x01\x02\x03\x04".as_slice(), SECRET, b"\x09"].concat();
            return ok(json!({
                "clientId": CLIENT_ID, "clientSecret": b64(&wrapped), "cgtRegion": "us-east-1", "userPoolId": POOL_ID,
            }));
        }
        let token = r.header("authorization").unwrap_or("");
        if !s.access.iter().any(|t| t == token) {
            s.refused.push(("access token".into(), r.url.clone()));
            return app_error("10000008", "token expired");
        }
        // The server's own order for each request's signed values.
        let order: &[&str] = match biz {
            "101003" => &["userName"],
            "102007" => &["utctimestamp"],
            "103007" => &["houseId", "utctimestamp"],
            _ => return app_error("10000001", "unknown bizCode"),
        };
        let mut h = Md5::new();
        for k in order {
            h.update(body[*k].as_str().unwrap_or("").as_bytes());
        }
        h.update(SECRET);
        if body["mac"] != hex(&h.finalize()) {
            s.refused.push(("mac".into(), r.url.clone()));
            return app_error("10000998", "mac check failed");
        }
        match biz {
            "101003" => {
                if body["userName"] != EMAIL {
                    return app_error("10000003", "user mismatch");
                }
                s.aws_fetches += 1;
                ok(json!({
                    "accessKeyId": s.aws.key, "secretAccessKey": s.aws.secret, "sessionToken": s.aws.token,
                    "expiration": s.aws_expiration,
                }))
            }
            "102007" => ok(json!([{
                "houseId": "H100", "houseName": "Home", "houseRegion": "us-east-1", "mqttRegion": "us-east-1",
                "mqttServer": "us-east-1.x-sense-iot.com",
            }])),
            _ => {
                if body["houseId"] != "H100" {
                    return app_error("10000004", "no such house");
                }
                let devices: Vec<Value> = s
                    .sensors
                    .iter()
                    .enumerate()
                    .map(|(i, d)| {
                        json!({"deviceId": format!("D{i}"), "deviceSn": d.sn, "deviceName": d.name,
                               "deviceType": "SWS51", "roomId": "R1"})
                    })
                    .collect();
                ok(json!({ "stations": [{
                    "stationId": "S100", "stationSn": STATION_SN, "stationName": "Basement base station",
                    "category": "SBS50", "onLine": if s.station_online { 1 } else { 0 }, "safeMode": 0,
                    "devices": devices,
                }]}))
            }
        }
    }

    /// Check a SigV4 signature from the request itself, as AWS does.
    fn sigv4_ok(s: &State, r: &Req) -> bool {
        let Some(auth) = r.header("authorization").and_then(|a| a.strip_prefix("AWS4-HMAC-SHA256 ")) else {
            return false;
        };
        let field = |name: &str| {
            auth.split(", ").find_map(|p| p.strip_prefix(name).and_then(|v| v.strip_prefix('='))).unwrap_or("")
        };
        let credential: Vec<&str> = field("Credential").split('/').collect();
        if credential.len() != 5
            || credential[0] != s.aws.key
            || credential[2..] != ["us-east-1", "iotdata", "aws4_request"]
        {
            return false;
        }
        if r.header("x-amz-security-token") != Some(s.aws.token.as_str()) {
            return false;
        }
        let date = r.header("x-amz-date").unwrap_or("");
        if date.len() != 16 || !date.starts_with(credential[1]) {
            return false;
        }
        let signed = field("SignedHeaders");
        let mut canonical_headers = String::new();
        for h in signed.split(';') {
            let value = if h == "host" { Some(r.host.as_str()) } else { r.header(h) };
            let Some(value) = value else { return false };
            canonical_headers.push_str(&format!("{h}:{}\n", value.trim()));
        }
        let mut query = r.query.clone();
        query.sort();
        let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let canonical = format!(
            "{}\n{}\n{}\n{canonical_headers}\n{signed}\n{}",
            r.method,
            r.path,
            query.join("&"),
            hex(&sha(&[&r.body]))
        );
        let scope = credential[1..].join("/");
        let to_sign = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{}", hex(&sha(&[canonical.as_bytes()])));
        let mut key = hmac256(format!("AWS4{}", s.aws.secret).as_bytes(), credential[1].as_bytes());
        for part in &credential[2..] {
            key = hmac256(&key, part.as_bytes());
        }
        field("Signature") == hex(&hmac256(&key, to_sign.as_bytes()))
    }

    fn iot(&self, r: &Req) -> Resp {
        let mut s = self.state();
        if !Self::sigv4_ok(&s, r) {
            s.refused.push(("signature".into(), r.url.clone()));
            return Resp::json(403, &json!({ "message": "The security token included in the request is invalid." }));
        }
        let thing = format!("SBS50{STATION_SN}");
        if r.path != format!("/things/{thing}/shadow") {
            return Resp::json(404, &json!({ "message": "No shadow exists with name" }));
        }
        let name = r.q("name").unwrap_or("");
        if r.method == "POST" {
            let desired = r.json()["state"]["desired"].clone();
            if !(name == "2nd_appwater" || name.starts_with("2nd_selftest_")) || desired.is_null() {
                return Resp::json(400, &json!({ "message": "bad update" }));
            }
            s.desired.push((name.to_string(), desired.clone()));
            let sn = desired["deviceSN"].as_str().unwrap_or("").to_string();
            if name == "2nd_appwater"
                && let Some(d) = s.sensors.iter_mut().find(|d| d.sn == sn && d.alarm > 0)
            {
                d.mute = 0;
            }
            return Resp::json(200, &json!({ "state": { "desired": desired }, "version": 7 }));
        }
        if name != "2nd_mainpage" {
            return Resp::json(404, &json!({ "message": "No shadow exists with name" }));
        }
        s.shadow_reads += 1;
        let entry = |d: &Sensor| {
            json!({
                "type": "SWS51", "alarmStatus": d.alarm.to_string(), "muteStatus": d.mute.to_string(),
                "batInfo": d.battery.to_string(), "rfLevel": d.rf.to_string(),
                "online": if d.online { "1" } else { "0" }, "isLifeEnd": "0",
            })
        };
        let devs = if s.devs_as_list {
            Value::Array(
                s.sensors
                    .iter()
                    .map(|d| {
                        let mut e = entry(d);
                        e["deviceSn"] = json!(d.sn);
                        e
                    })
                    .collect(),
            )
        } else {
            Value::Object(s.sensors.iter().map(|d| (d.sn.clone(), entry(d))).collect())
        };
        Resp::json(
            200,
            &json!({
                "state": { "reported": {
                    // Written by the station, so it goes stale (still "1") once the station is offline.
                    "wifiRSSI": s.wifi_rssi.to_string(), "onLine": "1",
                    "sw": "v1.6.3", "devs": devs,
                }},
                "version": 42,
            }),
        )
    }
}

impl FakeHttp for XSense {
    fn handle(&mut self, r: &Req) -> Resp {
        if self.state().down {
            return Resp::text(503, "Service Unavailable");
        }
        match r.host.as_str() {
            API_HOST => self.api(r),
            COGNITO_HOST => self.cognito(r),
            IOT_HOST => self.iot(r),
            _ => Resp::not_found(),
        }
    }
}
