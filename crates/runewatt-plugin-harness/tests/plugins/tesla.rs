//! Tesla's Fleet API and a car that speaks the vehicle command protocol, faked: the sign-in
//! with single-use refresh tokens, regions (users/region and 421 answers), a car that sleeps,
//! billed and free reads, waking, the domain registration, signed commands with the car's
//! half of the session handshake (HMAC for VCSEC, detached AES-GCM for infotainment, faults
//! with fresh session state), and the older plain REST commands.
//!
//! The fake follows Tesla's Fleet API reference and the vehicle-command repository's
//! protocol description; it was not recorded from a real car.
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use hmac::{Hmac, Mac};
use runewatt_harness::*;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const AUTH: &str = "fleet-auth.prd.vn.cloud.tesla.com";
const NA: &str = "fleet-api.prd.na.vn.cloud.tesla.com";
const EU: &str = "fleet-api.prd.eu.vn.cloud.tesla.com";
const CLIENT: &str = "3b9a2c1e-8d4f-4e1a-9c2b-5f6a7b8c9d0e";
const SECRET: &str = "ta-secret.f4k3s3cr3t";
const DOMAIN: &str = "home.example.com";
const REDIRECT: &str = "http://localhost:8888/callback";
const VIN: &str = "5YJ3E1EA7KF000001";
const VCSEC: u8 = 2;
const INFOTAINMENT: u8 = 3;
/// The car's clock (seconds into its epoch) in every session state it sends.
const CLOCK: u32 = 4_000;

// ---- protobuf, base64 and the protocol's crypto, written out for the fake ----

#[derive(Default)]
struct Pb(Vec<u8>);

fn varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

impl Pb {
    fn uint(mut self, f: u32, v: u64) -> Self {
        varint(&mut self.0, u64::from(f) << 3);
        varint(&mut self.0, v);
        self
    }
    fn bytes(mut self, f: u32, b: &[u8]) -> Self {
        varint(&mut self.0, u64::from(f) << 3 | 2);
        varint(&mut self.0, b.len() as u64);
        self.0.extend_from_slice(b);
        self
    }
    fn msg(self, f: u32, m: Pb) -> Self {
        self.bytes(f, &m.0)
    }
    fn fixed32(mut self, f: u32, v: u32) -> Self {
        varint(&mut self.0, u64::from(f) << 3 | 5);
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
}

#[derive(Debug, Clone)]
enum V {
    Int(u64),
    Bytes(Vec<u8>),
    Fixed(u32),
}

fn read_varint(b: &[u8], i: &mut usize) -> u64 {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let byte = b[*i];
        *i += 1;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return v;
        }
        shift += 7;
    }
}

fn fields(b: &[u8]) -> Vec<(u32, V)> {
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let key = read_varint(b, &mut i);
        let v = match key & 7 {
            0 => V::Int(read_varint(b, &mut i)),
            2 => {
                let len = read_varint(b, &mut i) as usize;
                i += len;
                V::Bytes(b[i - len..i].to_vec())
            }
            5 => {
                i += 4;
                V::Fixed(u32::from_le_bytes(b[i - 4..i].try_into().unwrap()))
            }
            w => panic!("wire type {w}"),
        };
        out.push(((key >> 3) as u32, v));
    }
    out
}

fn by(f: &[(u32, V)], n: u32) -> Option<&V> {
    f.iter().find(|(k, _)| *k == n).map(|(_, v)| v)
}
fn bytes_of(f: &[(u32, V)], n: u32) -> Option<&[u8]> {
    match by(f, n) {
        Some(V::Bytes(b)) => Some(b),
        _ => None,
    }
}
fn int_of(f: &[(u32, V)], n: u32) -> Option<u64> {
    match by(f, n) {
        Some(V::Int(v)) => Some(*v),
        _ => None,
    }
}
fn fixed_of(f: &[(u32, V)], n: u32) -> Option<u32> {
    match by(f, n) {
        Some(V::Fixed(v)) => Some(*v),
        _ => None,
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64(d: &[u8]) -> String {
    let mut out = String::new();
    for c in d.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn b64url(d: &[u8]) -> String {
    b64(d).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

fn unb64(s: &str) -> Vec<u8> {
    let (mut out, mut buf, mut bits) = (vec![], 0u32, 0);
    for c in s.bytes().take_while(|c| *c != b'=') {
        let v = B64.iter().position(|x| *x == c).expect("base64") as u32;
        buf = buf << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).unwrap();
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().to_vec()
}

/// Signature metadata: tag, length, value, then the end tag.
fn meta(items: &[(u8, &[u8])]) -> Vec<u8> {
    let mut m = vec![];
    for (tag, v) in items {
        m.push(*tag);
        m.push(v.len() as u8);
        m.extend_from_slice(v);
    }
    m.push(255);
    m
}

fn epoch_of(domain: u8) -> [u8; 16] {
    [0xe0 | domain; 16]
}

fn from(domain: u8) -> Pb {
    Pb::default().uint(1, u64::from(domain))
}

/// What a decoded command did, as the fake records it.
fn command_of(domain: u8, payload: &[u8]) -> String {
    let f = fields(payload);
    if domain == VCSEC {
        return match f.as_slice() {
            [(2, V::Int(1))] => "lock".into(),
            [(2, V::Int(0))] => "unlock".into(),
            [(4, V::Bytes(c))] => match fields(c).as_slice() {
                [(5, V::Int(1))] => "trunk".into(),
                [(6, V::Int(1))] => "frunk".into(),
                other => panic!("closure {other:?}"),
            },
            other => panic!("VCSEC message {other:?}"),
        };
    }
    let [(2, V::Bytes(action))] = f.as_slice() else { panic!("not an Action: {f:?}") };
    let va = fields(action);
    let [(n, V::Bytes(inner))] = va.as_slice() else { panic!("not a VehicleAction: {va:?}") };
    let i = fields(inner);
    match n {
        10 => format!("climate {}", if int_of(&i, 1) == Some(1) { "on" } else { "off" }),
        14 => format!("set_temps {}", f32::from_bits(fixed_of(&i, 6).unwrap())),
        6 if by(&i, 2).is_some() => "charge_start".into(),
        6 => "charge_stop".into(),
        5 => format!("charge_limit {}", int_of(&i, 1).unwrap()),
        43 => format!("charging_amps {}", int_of(&i, 1).unwrap()),
        26 => "flash".into(),
        27 => "honk".into(),
        30 => format!("sentry {}", int_of(&i, 1) == Some(1)),
        62 => "charge_port_open".into(),
        n => panic!("vehicle action {n}"),
    }
}

// ---- the fake ----

struct Car {
    /// "online" or "asleep", as the car list says.
    state: &'static str,
    /// Wakes after this many more state reads once woken.
    waking: u32,
    /// Only takes signed commands (`vehicle_command_protocol_required`).
    signing: bool,
    /// Turns `signed_command` away with 422 (an older car).
    refuses_signed: bool,
    key: p256::SecretKey,
    /// The public keys on the car's key list.
    keys: Vec<Vec<u8>>,
    counters: [u32; 4],
    replies: u32,
    data: Value,
    /// Commands the car carried out ("lock", "rest lock", ...).
    commands: Vec<String>,
    /// The domains sessions were opened with.
    handshakes: Vec<u8>,
    full_reads: u32,
    cached_reads: u32,
    wakes: u32,
    /// The next signed command is answered with this fault (and fresh session state).
    fault_next: Option<u32>,
}

impl Car {
    fn public(&self) -> Vec<u8> {
        self.key.public_key().to_sec1_bytes().to_vec()
    }

    fn session_key(&self, public: &[u8]) -> [u8; 16] {
        let peer = p256::PublicKey::from_sec1_bytes(public).expect("a P-256 point");
        let shared = p256::ecdh::diffie_hellman(self.key.to_nonzero_scalar(), peer.as_affine());
        let raw: &[u8] = shared.raw_secret_bytes().as_ref();
        Sha1::digest(raw)[..16].try_into().unwrap()
    }

    fn read(&self, full: bool) -> Value {
        let mut d = self.data.clone();
        d["vin"] = json!(VIN);
        d["state"] = json!(self.state);
        d["display_name"] = json!("Red Car");
        if !full {
            d.as_object_mut().unwrap().remove("drive_state");
        }
        d
    }

    fn effect(&mut self, cmd: &str) {
        let d = &mut self.data;
        match cmd.split_once(' ').unwrap_or((cmd, "")) {
            ("lock", _) => d["vehicle_state"]["locked"] = json!(true),
            ("unlock", _) => d["vehicle_state"]["locked"] = json!(false),
            ("climate", on) => d["climate_state"]["is_climate_on"] = json!(on == "on"),
            ("charge_limit", p) => d["charge_state"]["charge_limit_soc"] = json!(p.parse::<u64>().unwrap()),
            _ => {}
        }
    }

    /// A message with the car's session state, tagged for the request with `uuid`.
    fn with_info(&self, msg: Pb, domain: u8, uuid: &[u8], k: &[u8; 16]) -> Vec<u8> {
        let info = Pb::default()
            .uint(1, u64::from(self.counters[domain as usize]))
            .bytes(2, &self.public())
            .bytes(3, &epoch_of(domain))
            .fixed32(4, CLOCK)
            .uint(7, u64::from(domain == INFOTAINMENT))
            .0;
        let key = hmac(k, &[b"session info"]);
        let tag = hmac(&key, &[&meta(&[(0, &[6]), (2, VIN.as_bytes()), (6, uuid)]), &info]);
        msg.bytes(15, &info).msg(13, Pb::default().msg(6, Pb::default().bytes(1, &tag))).0
    }

    fn fault(&self, domain: u8, uuid: &[u8], code: u32, k: Option<&[u8; 16]>) -> Vec<u8> {
        let msg = Pb::default()
            .msg(7, from(domain))
            .msg(12, Pb::default().uint(1, 2).uint(2, u64::from(code)))
            .bytes(50, uuid);
        match k {
            Some(k) => self.with_info(msg, domain, uuid, k),
            None => msg.0,
        }
    }

    /// The car's answer to one `RoutableMessage`.
    fn answer(&mut self, msg: &[u8]) -> Vec<u8> {
        let f = fields(msg);
        let domain = int_of(&fields(bytes_of(&f, 6).expect("a destination")), 1).expect("a domain") as u8;
        assert!(domain == VCSEC || domain == INFOTAINMENT, "domain {domain}");
        let uuid = bytes_of(&f, 51).expect("a request uuid").to_vec();
        assert_eq!(uuid.len(), 16);
        if let Some(req) = bytes_of(&f, 14) {
            let public = bytes_of(&fields(req), 1).expect("the app's key").to_vec();
            self.handshakes.push(domain);
            if !self.keys.contains(&public) {
                return self.fault(domain, &uuid, 3, None);
            }
            let k = self.session_key(&public);
            return self.with_info(Pb::default().msg(7, from(domain)).bytes(50, &uuid), domain, &uuid, &k);
        }
        let sig = fields(bytes_of(&f, 13).expect("signature data"));
        let public = bytes_of(&fields(bytes_of(&sig, 1).expect("the signer")), 1).expect("the app's key").to_vec();
        if !self.keys.contains(&public) {
            return self.fault(domain, &uuid, 3, None);
        }
        let k = self.session_key(&public);
        let flags = int_of(&f, 52).unwrap_or(0) as u32;
        assert_eq!(flags, 2, "commands ask for an encrypted answer");
        let body = bytes_of(&f, 10).unwrap_or_default();
        let epoch = epoch_of(domain);
        let (counter, expires, request_hash, command) = if let Some(d) = bytes_of(&sig, 8) {
            let d = fields(d);
            assert_eq!(bytes_of(&d, 1), Some(&epoch[..]), "the session's epoch");
            let (counter, expires, tag) =
                (int_of(&d, 2).unwrap() as u32, fixed_of(&d, 3).unwrap(), bytes_of(&d, 4).unwrap());
            let m = meta(&[
                (0, &[8]),
                (1, &[domain]),
                (2, VIN.as_bytes()),
                (3, &epoch),
                (4, &expires.to_be_bytes()),
                (5, &counter.to_be_bytes()),
                (7, &flags.to_be_bytes()),
            ]);
            if hmac(&hmac(&k, &[b"authenticated command"]), &[&m, body]) != tag {
                return self.fault(domain, &uuid, 5, Some(&k));
            }
            let used = if domain == VCSEC { &tag[..16] } else { tag };
            (counter, expires, [&[8u8][..], used].concat(), command_of(domain, body))
        } else {
            assert_eq!(domain, INFOTAINMENT, "VCSEC's session state didn't offer detached signing");
            let d = fields(bytes_of(&sig, 10).expect("an HMAC or a detached signature"));
            let (nonce, counter, expires, tag, prefix) = (
                bytes_of(&d, 1).unwrap(),
                int_of(&d, 2).unwrap() as u32,
                fixed_of(&d, 3).unwrap(),
                bytes_of(&d, 4).unwrap(),
                bytes_of(&d, 5).unwrap(),
            );
            let m = meta(&[
                (0, &[10]),
                (1, &[domain]),
                (2, VIN.as_bytes()),
                (3, &epoch),
                (4, &expires.to_be_bytes()),
                (5, &counter.to_be_bytes()),
                (7, &flags.to_be_bytes()),
                (10, prefix),
            ]);
            let aad = Sha256::digest(&m);
            let mut sealed = body.to_vec();
            sealed.extend_from_slice(tag);
            let Ok(inner) = Aes128Gcm::new_from_slice(&k)
                .unwrap()
                .decrypt(Nonce::from_slice(nonce), Payload { msg: &sealed, aad: &aad })
            else {
                return self.fault(domain, &uuid, 5, Some(&k));
            };
            // The prefix is the command's nesting with an empty innermost field.
            let outer = fields(prefix);
            let [(a, V::Bytes(rest))] = outer.as_slice() else { panic!("prefix {outer:?}") };
            let nested = fields(rest);
            let [(n, V::Bytes(empty))] = nested.as_slice() else { panic!("prefix {nested:?}") };
            assert!(empty.is_empty());
            let payload = Pb::default().msg(*a, Pb::default().bytes(*n, &inner)).0;
            (counter, expires, [&[10u8][..], tag].concat(), command_of(domain, &payload))
        };
        assert!(expires > CLOCK && expires < CLOCK + 3600, "expires {expires}");
        if counter <= self.counters[domain as usize] {
            return self.fault(domain, &uuid, 6, Some(&k));
        }
        self.counters[domain as usize] = counter;
        if let Some(code) = self.fault_next.take() {
            return self.fault(domain, &uuid, code, Some(&k));
        }
        self.effect(&command);
        self.commands.push(command);
        let plain = Pb::default().msg(if domain == VCSEC { 4 } else { 1 }, Pb::default().uint(1, 0)).0;
        self.replies += 1;
        let rc = self.replies;
        let nonce = [rc as u8; 12];
        let m = meta(&[
            (0, &[9]),
            (1, &[domain]),
            (2, VIN.as_bytes()),
            (5, &rc.to_be_bytes()),
            (7, &0u32.to_be_bytes()),
            (8, &request_hash),
            (9, &0u32.to_be_bytes()),
        ]);
        let aad = Sha256::digest(&m);
        let mut ct = Aes128Gcm::new_from_slice(&k)
            .unwrap()
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: &plain, aad: &aad })
            .unwrap();
        let tag = ct.split_off(ct.len() - 16);
        Pb::default()
            .msg(7, from(domain))
            .bytes(10, &ct)
            .msg(13, Pb::default().msg(9, Pb::default().bytes(1, &nonce).uint(2, u64::from(rc)).bytes(3, &tag)))
            .bytes(50, &uuid)
            .0
    }
}

struct State {
    challenge: String,
    generation: u32,
    access: String,
    refresh: String,
    refreshes: u32,
    /// The next Fleet API request is refused as if its access token had ended.
    expire_access: bool,
    /// Every refresh is refused (the owner took the app's access away).
    revoked: bool,
    /// Access tokens name the account's region (`ou_code`), as Tesla's JWTs do.
    jwt_region: Option<&'static str>,
    /// The Fleet API host the account lives on.
    region: &'static str,
    /// The public key Tesla finds at the domain's well-known address.
    served_key: Vec<u8>,
    /// Domains registered, by host.
    registered: Vec<(&'static str, String)>,
    car: Car,
    /// Fleet API requests: "METHOD na|eu path".
    log: Vec<String>,
}

#[derive(Clone)]
struct Tesla(Arc<Mutex<State>>);

/// Trimmed from the `vehicle_data` example in Tesla's Fleet API reference, set to metric.
fn sample() -> Value {
    json!({
        "charge_state": {
            "battery_level": 42, "battery_range": 133.99, "est_battery_range": 143.88,
            "charge_amps": 48, "charge_current_request": 32, "charge_current_request_max": 48,
            "charge_limit_soc": 90, "charge_limit_soc_max": 100, "charge_limit_soc_min": 50,
            "charge_port_door_open": false, "charger_power": 0, "charging_state": "Disconnected",
            "conn_charge_cable": "<invalid>"
        },
        "climate_state": {
            "driver_temp_setting": 21, "inside_temp": 38.4, "outside_temp": 36.5,
            "is_climate_on": false, "max_avail_temp": 28, "min_avail_temp": 15
        },
        "drive_state": { "heading": 289, "latitude": 37.7765494, "longitude": -122.4195418, "shift_state": null, "speed": null },
        "gui_settings": { "gui_distance_units": "km/hr", "gui_tirepressure_units": "Bar", "gui_temperature_units": "C" },
        "vehicle_state": {
            "car_version": "2024.44.25 7910d26d5c64", "df": 0, "dr": 0, "pf": 0, "pr": 0,
            "fd_window": 0, "fp_window": 0, "rd_window": 0, "rp_window": 0, "ft": 0, "rt": 0,
            "locked": false, "odometer": 15720.074889, "sentry_mode": false,
            "software_update": { "download_perc": 0, "install_perc": 1, "status": "", "version": " " },
            "tpms_pressure_fl": 3.1, "tpms_pressure_fr": 3.1, "tpms_pressure_rl": 3.15, "tpms_pressure_rr": 3
        },
        "vehicle_config": { "car_type": "model3" }
    })
}

impl Tesla {
    fn new() -> Self {
        let car = Car {
            state: "online",
            waking: 0,
            signing: true,
            refuses_signed: false,
            key: p256::SecretKey::from_slice(&[0x5a; 32]).unwrap(),
            keys: vec![],
            counters: [0; 4],
            replies: 0,
            data: sample(),
            commands: vec![],
            handshakes: vec![],
            full_reads: 0,
            cached_reads: 0,
            wakes: 0,
            fault_next: None,
        };
        Self(Arc::new(Mutex::new(State {
            challenge: String::new(),
            generation: 0,
            access: String::new(),
            refresh: String::new(),
            refreshes: 0,
            expire_access: false,
            revoked: false,
            jwt_region: None,
            region: NA,
            served_key: vec![],
            registered: vec![],
            car,
            log: vec![],
        })))
    }
    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }
    fn commands(&self) -> Vec<String> {
        self.with(|s| s.car.commands.clone())
    }
    fn log(&self) -> Vec<String> {
        self.with(|s| s.log.clone())
    }
}

fn host_name(host: &str) -> &'static str {
    if host == NA { "na" } else { "eu" }
}

impl State {
    fn token(&mut self, r: &Req) -> Resp {
        assert!(r.is("POST", "/oauth2/v3/token"), "{} {}", r.method, r.path);
        assert_eq!(r.form("client_id").as_deref(), Some(CLIENT));
        match r.form("grant_type").as_deref() {
            Some("authorization_code") => {
                assert_eq!(r.form("client_secret").as_deref(), Some(SECRET));
                assert_eq!(r.form("redirect_uri").as_deref(), Some(REDIRECT));
                assert_eq!(r.form("audience"), Some(format!("https://{NA}")));
                let verifier = r.form("code_verifier").unwrap_or_default();
                if r.form("code").as_deref() != Some("NA_test-code")
                    || b64url(&Sha256::digest(verifier.as_bytes())) != self.challenge
                {
                    return Resp::json(400, &json!({"error": "invalid_grant"}));
                }
            }
            Some("refresh_token") => {
                if self.revoked || r.form("refresh_token").as_deref() != Some(self.refresh.as_str()) {
                    return Resp::json(
                        401,
                        &json!({"error": "login_required", "error_description": "The refresh_token is invalid"}),
                    );
                }
                self.refreshes += 1;
            }
            Some("client_credentials") => {
                assert_eq!(r.form("client_secret").as_deref(), Some(SECRET));
                assert!(r.form("scope").unwrap().contains("vehicle_cmds"));
                let audience = r.form("audience").unwrap();
                let host = audience.strip_prefix("https://").unwrap();
                assert!(host == NA || host == EU, "{audience}");
                return Resp::json(
                    200,
                    &json!({"access_token": format!("partner-{host}"), "token_type": "Bearer", "expires_in": 28800}),
                );
            }
            other => panic!("grant {other:?}"),
        }
        self.generation += 1;
        self.access = match self.jwt_region {
            Some(ou) => format!(
                "eyJhbGciOiJSUzI1NiJ9.{}.c2lnbmF0dXJl",
                b64url(json!({"ou_code": ou, "n": self.generation}).to_string().as_bytes())
            ),
            None => format!("access-{}", self.generation),
        };
        self.refresh = format!("NA_refresh-{}", self.generation);
        Resp::json(
            200,
            &json!({"access_token": self.access, "refresh_token": self.refresh, "id_token": "x.y.z",
                "expires_in": 28800, "token_type": "Bearer"}),
        )
    }

    fn partner(&mut self, r: &Req, bearer: &str) -> Resp {
        assert_eq!(bearer, format!("partner-{}", r.host), "a partner token for this region");
        match (r.method.as_str(), r.path.as_str()) {
            ("POST", "/api/1/partner_accounts") => {
                let domain = r.json()["domain"].as_str().unwrap().to_owned();
                if self.served_key.is_empty() {
                    return Resp::json(
                        400,
                        &json!({"error": "Public key download failed for url https://home.example.com/.well-known/appspecific/com.tesla.3p.public-key.pem"}),
                    );
                }
                let host = if r.host == NA { NA } else { EU };
                self.registered.retain(|(h, _)| *h != host);
                self.registered.push((host, domain.clone()));
                Resp::json(200, &json!({"response": {"domain": domain, "name": "Runewatt", "client_id": CLIENT}}))
            }
            ("GET", "/api/1/partner_accounts/public_key") => {
                let hex: String = self.served_key.iter().map(|b| format!("{b:02x}")).collect();
                Resp::json(200, &json!({"response": {"public_key": hex, "name": "Runewatt"}}))
            }
            (m, p) => panic!("unexpected partner request {m} {p}"),
        }
    }

    fn listing(&self) -> Value {
        json!({"id": 100021, "vehicle_id": 99999, "vin": VIN, "display_name": "Red Car",
            "state": self.car.state, "in_service": false, "access_type": "OWNER"})
    }

    fn state_read(&mut self) {
        let c = &mut self.car;
        if c.waking > 0 {
            c.waking -= 1;
            if c.waking == 0 {
                c.state = "online";
            }
        }
    }

    fn vehicles(&mut self, r: &Req) -> Resp {
        let path =
            r.path.strip_prefix("/api/1/vehicles").unwrap_or_else(|| panic!("unexpected {} {}", r.method, r.path));
        match (r.method.as_str(), path) {
            ("GET", "") => {
                self.state_read();
                return Resp::json(200, &json!({"response": [self.listing()], "count": 1}));
            }
            ("POST", "/fleet_status") => {
                assert_eq!(r.json()["vins"], json!([VIN]));
                let c = &self.car;
                let paired = !c.keys.is_empty();
                return Resp::json(
                    200,
                    &json!({"response": {
                        "key_paired_vins": if paired { json!([VIN]) } else { json!([]) },
                        "unpaired_vins": if paired { json!([]) } else { json!([VIN]) },
                        "vehicle_info": {VIN: {"firmware_version": "2024.44.25",
                            "vehicle_command_protocol_required": c.signing, "total_number_of_keys": 4}}
                    }}),
                );
            }
            _ => {}
        }
        let rest =
            path.strip_prefix(&format!("/{VIN}")).unwrap_or_else(|| panic!("unexpected {} {}", r.method, r.path));
        let asleep = || {
            Resp::json(408, &json!({"response": null, "error": "vehicle unavailable: vehicle is offline or asleep"}))
        };
        let online = self.car.state == "online";
        match (r.method.as_str(), rest) {
            ("GET", "") => {
                self.state_read();
                Resp::json(200, &json!({"response": self.listing()}))
            }
            ("GET", "/vehicle_data") => {
                let endpoints = r.q("endpoints").unwrap_or_default();
                assert!(endpoints.contains("location_data") && endpoints.contains("charge_state"), "{endpoints}");
                if !online {
                    return asleep();
                }
                self.car.full_reads += 1;
                Resp::json(200, &json!({"response": self.car.read(true)}))
            }
            ("GET", "/vehicle_data_cached") => {
                self.car.cached_reads += 1;
                Resp::json(200, &json!({"response": self.car.read(false)}))
            }
            ("POST", "/wake_up") => {
                self.car.wakes += 1;
                if !online && self.car.waking == 0 {
                    self.car.waking = 2;
                }
                Resp::json(200, &json!({"response": self.listing()}))
            }
            ("POST", "/signed_command") => {
                if !online {
                    return asleep();
                }
                if self.car.refuses_signed {
                    return Resp::json(
                        422,
                        &json!({"response": null, "error": "vehicle does not support signed commands"}),
                    );
                }
                let raw = unb64(r.json()["routable_message"].as_str().unwrap());
                let out = self.car.answer(&raw);
                Resp::json(200, &json!({"response": b64(&out)}))
            }
            ("POST", p) if p.starts_with("/command/") => {
                if !online {
                    return asleep();
                }
                if self.car.signing {
                    return Resp::json(
                        403,
                        &json!({"response": null, "error": "Tesla Vehicle Command Protocol required, please refer to the documentation here: https://developer.tesla.com/docs/fleet-api#2023-10-09-rest-api-vehicle-commands-endpoint-deprecation-warning"}),
                    );
                }
                let body = r.json();
                let cmd = match &p["/command/".len()..] {
                    "door_lock" => "lock".to_owned(),
                    "door_unlock" => "unlock".to_owned(),
                    "flash_lights" => "flash".to_owned(),
                    "honk_horn" => "honk".to_owned(),
                    "auto_conditioning_start" => "climate on".to_owned(),
                    "set_charge_limit" => format!("charge_limit {}", body["percent"]),
                    other => other.to_owned(),
                };
                self.car.effect(&cmd);
                self.car.commands.push(format!("rest {cmd}"));
                Resp::json(200, &json!({"response": {"result": true, "reason": ""}}))
            }
            (m, p) => panic!("unexpected {m} {p}"),
        }
    }
}

impl FakeHttp for Tesla {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if r.host == AUTH {
            return s.token(r);
        }
        assert!(r.host == NA || r.host == EU, "{}", r.host);
        let bearer = r.header("authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or("").to_owned();
        if bearer.starts_with("partner-") {
            return s.partner(r, &bearer);
        }
        s.log.push(format!("{} {} {}", r.method, host_name(&r.host), r.path));
        if bearer != s.access || std::mem::take(&mut s.expire_access) {
            return Resp::json(401, &json!({"error": "token expired (401)"}));
        }
        if r.path == "/api/1/users/region" {
            let region = host_name(s.region);
            return Resp::json(
                200,
                &json!({"response": {"region": region, "fleet_api_base_url": format!("https://{}", s.region)}}),
            );
        }
        if r.host != s.region {
            return Resp::json(
                421,
                &json!({"error": format!("user out of region, use base URL: https://{}", s.region)}),
            );
        }
        s.vehicles(r)
    }
}

// ---- the plugin ----

fn config() -> Value {
    json!({"client_id": CLIENT, "client_secret": SECRET, "domain": DOMAIN})
}

fn start(t: &Tesla) -> Harness {
    let mut h = Harness::new("tesla")
        .config(config())
        .net(FakeNet::new().http(AUTH, t.clone()).http(NA, t.clone()).http(EU, t.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn query(url: &str, key: &str) -> String {
    url.split(['?', '&']).find_map(|p| p.strip_prefix(&format!("{key}="))).unwrap_or_default().to_owned()
}

fn public_point(h: &Harness) -> Vec<u8> {
    let p = h.host().storage["fleet_public_point"].clone();
    assert_eq!((p.len(), p[0]), (65, 4), "an uncompressed P-256 point");
    p
}

fn signed_in(t: &Tesla) -> Harness {
    let mut h = start(t);
    sign_in(&mut h, t);
    h
}

/// Signed in to a car that already has Runewatt's key.
fn signed_in_with_key(t: &Tesla) -> Harness {
    let mut h = start(t);
    pair(&h, t);
    sign_in(&mut h, t);
    h
}

/// The owner adds Runewatt's key to the car (in the Tesla app, then at the car).
fn pair(h: &Harness, t: &Tesla) {
    let key = public_point(h);
    t.with(|s| s.car.keys.push(key));
}

/// Sign in the way an owner does, then let the first poll run.
fn sign_in(h: &mut Harness, t: &Tesla) {
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "needs_setup");
    let v = h.call("tesla_fleet.authorize", &[], json!({})).unwrap().unwrap();
    let url = v["url"].as_str().unwrap().to_owned();
    assert!(url.starts_with("https://auth.tesla.com/oauth2/v3/authorize?"), "{url}");
    assert_eq!(query(&url, "client_id"), CLIENT);
    assert_eq!(query(&url, "response_type"), "code");
    assert_eq!(query(&url, "code_challenge_method"), "S256");
    assert!(query(&url, "scope").contains("vehicle_cmds"));
    assert!(query(&url, "scope").contains("offline_access"));
    t.with(|s| s.challenge = query(&url, "code_challenge"));
    assert_eq!(h.state(&conn).state, "needs_pairing");
    assert_eq!(h.attr(&conn, "authorization_url"), json!(url));
    let mut cfg = config();
    cfg["callback_url"] = json!(format!(
        "{REDIRECT}?locale=en-US&code=NA_test-code&state={}&issuer=https%3A%2F%2Fauth.tesla.com%2Foauth2%2Fv3",
        query(&url, "state")
    ));
    h.reconfigure(cfg).unwrap();
    h.call("tesla_fleet.finish", &[], json!({})).unwrap();
    assert!(!h.host().storage.contains_key("pending"), "a callback is used once");
    h.advance(Duration::from_secs(2)).unwrap();
}

fn car(h: &Harness, key: &str) -> String {
    let platform = match key {
        "lock" => "lock",
        "climate" => "climate",
        "charging" | "sentry_mode" => "switch",
        "charge_limit" | "charging_amps" => "number",
        "honk" | "flash_lights" | "wake_up" | "refresh" | "open_trunk" | "open_frunk" | "open_charge_port" => "button",
        "location" => "device_tracker",
        "software_update" => "update",
        "plugged_in" | "doors" | "windows" | "trunk" | "frunk" | "charge_port" => "binary_sensor",
        _ => "sensor",
    };
    h.find(platform, &format!("{VIN}-{key}"))
}

/// Run the command queue until the car's last command settles.
fn settle(h: &mut Harness) -> String {
    let last = car(h, "last_command");
    for _ in 0..60 {
        h.advance(Duration::from_secs(1)).unwrap();
        let s = h.state(&last).state.clone();
        if s == "done" || s == "failed" {
            return s;
        }
    }
    panic!("the command never settled: {:?}", h.state(&last));
}

#[test]
fn signs_in_finds_the_region_and_reads_an_awake_car() {
    let t = Tesla::new();
    t.with(|s| s.region = EU);
    let h = signed_in_with_key(&t);
    let log = t.log();
    assert_eq!(log[0], "GET na /api/1/users/region", "{log:?}");
    assert!(log[1..].iter().all(|l| l.contains(" eu ")), "everything else goes to the account's region: {log:?}");
    assert!(log.contains(&"POST eu /api/1/vehicles/fleet_status".to_owned()));
    assert!(!log.iter().any(|l| l.contains("wake_up")), "{log:?}");
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "connected", "{:?}", h.state(&conn));
    assert_eq!(h.attr(&conn, "config_choices")["vehicles"][0]["value"], VIN);
    assert_eq!(h.attr(&conn, "billed_today")["data"], 1);
    assert_eq!(h.attr(&conn, "billed_today")["wakes"], 0);
    assert_eq!(h.attr(&conn, "pairing_url"), "https://tesla.com/_ak/home.example.com");
    assert_eq!(h.state(&car(&h, "battery")).state, "42");
    assert_eq!(h.state(&car(&h, "range")).state, "215.6", "miles from the API, kilometers as the car shows");
    assert_eq!(h.state(&car(&h, "inside_temperature")).state, "38.4");
    assert_eq!(h.state(&car(&h, "lock")).state, "unlocked");
    assert_eq!(h.state(&car(&h, "charge_limit")).state, "90");
    assert_eq!(h.state(&car(&h, "vehicle_state")).state, "online");
    assert_eq!(h.state(&car(&h, "doors")).state, "off");
    let loc = car(&h, "location");
    assert_eq!(h.attr(&loc, "latitude"), json!(37.7765494));
    assert_eq!(h.attr(&car(&h, "software_update"), "installed_version"), "2024.44.25");
    let stored = String::from_utf8_lossy(&h.host().storage["tokens"]).into_owned();
    assert!(stored.contains("NA_refresh-1") && stored.contains(EU), "{stored}");
    assert_eq!(t.with(|s| s.car.full_reads), 1);
}

#[test]
fn follows_a_421_to_the_accounts_region() {
    let t = Tesla::new();
    t.with(|s| {
        s.region = EU;
        s.jwt_region = Some("NA");
    });
    let mut h = signed_in(&t);
    let log = t.log();
    assert_eq!(log[..2], ["GET na /api/1/vehicles", "GET eu /api/1/vehicles"], "{log:?}");
    assert!(!log.iter().any(|l| l.contains("users/region")), "the token named a region: {log:?}");
    h.advance(Duration::from_secs(120)).unwrap();
    assert!(t.log()[1..].iter().all(|l| l.contains(" eu ")), "the new region is kept");
    assert_eq!(h.state(&car(&h, "battery")).state, "42");
}

#[test]
fn a_sleeping_car_is_read_from_the_cache_and_never_woken_by_polling() {
    let t = Tesla::new();
    t.with(|s| s.car.state = "asleep");
    let mut h = signed_in(&t);
    assert_eq!(h.state(&car(&h, "vehicle_state")).state, "asleep");
    assert_eq!(h.state(&car(&h, "battery")).state, "42", "from the free cached read");
    h.advance(Duration::from_secs(3 * 3600)).unwrap();
    let (full, cached, wakes) = t.with(|s| (s.car.full_reads, s.car.cached_reads, s.car.wakes));
    assert_eq!((full, wakes), (0, 0), "polling neither wakes nor pays for a read of a sleeping car");
    assert!((10..=14).contains(&cached), "a cached read every 15 minutes: {cached}");
    assert!(!t.log().iter().any(|l| l.contains("wake_up") || l.ends_with("/vehicle_data")));
    assert_eq!(h.attr(&h.find("sensor", "connection"), "billed_today")["usd"], 0.0);

    // The owner drives off: the car is read within a minute, then every 5 minutes.
    t.with(|s| {
        s.car.state = "online";
        s.car.data["drive_state"]["shift_state"] = json!("D");
    });
    h.advance(Duration::from_secs(61)).unwrap();
    assert_eq!(t.with(|s| s.car.full_reads), 1);
    assert_eq!(h.state(&car(&h, "vehicle_state")).state, "online");
    h.advance(Duration::from_secs(30 * 60)).unwrap();
    let driving = t.with(|s| s.car.full_reads);
    assert!((6..=8).contains(&driving), "{driving}");

    // Parked and idle: every half hour.
    t.with(|s| s.car.data["drive_state"]["shift_state"] = json!("P"));
    h.advance(Duration::from_secs(6 * 60)).unwrap();
    let parked = t.with(|s| s.car.full_reads);
    h.advance(Duration::from_secs(3600)).unwrap();
    assert!(t.with(|s| s.car.full_reads) - parked <= 2);
    assert_eq!(t.with(|s| s.car.wakes), 0);
}

#[test]
fn refreshes_the_single_use_token_and_retries_once_after_a_401() {
    let t = Tesla::new();
    let mut h = signed_in_with_key(&t);
    let conn = h.find("sensor", "connection");
    t.with(|s| s.expire_access = true);
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(t.with(|s| s.refreshes), 1);
    assert_eq!(h.state(&conn).state, "connected", "{:?}", h.state(&conn));
    let stored = String::from_utf8_lossy(&h.host().storage["tokens"]).into_owned();
    assert!(stored.contains("NA_refresh-2"), "the new refresh token is kept: {stored}");

    // Before the 8-hour token ends, refreshed again with the newest refresh token (an old one
    // would be refused and end the sign-in).
    h.advance(Duration::from_secs(8 * 3600)).unwrap();
    assert!(t.with(|s| s.refreshes) >= 2);
    assert_eq!(h.state(&conn).state, "connected", "{:?}", h.state(&conn));

    // The owner took the app's access away.
    t.with(|s| {
        s.revoked = true;
        s.expire_access = true;
    });
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&conn).state, "needs_setup");
    assert!(h.attr(&conn, "error").as_str().unwrap().contains("Start sign-in again"), "{:?}", h.attr(&conn, "error"));
    assert!(!h.host().storage.contains_key("tokens"));
    assert_eq!(h.state(&car(&h, "battery")).state, "unavailable");
}

#[test]
fn a_command_wakes_the_car_signs_it_and_opens_the_answer() {
    let t = Tesla::new();
    t.with(|s| s.car.state = "asleep");
    let mut h = start(&t);
    pair(&h, &t);
    sign_in(&mut h, &t);
    let lock = car(&h, "lock");
    assert_eq!(h.state(&lock).state, "unlocked");

    let v = h.call("lock.lock", &[&lock], json!({})).unwrap().unwrap();
    assert_eq!(v["commands"][0]["result"], "queued", "the call returns before the car answers");
    assert_eq!(settle(&mut h), "done", "{:?}", h.state(&car(&h, "last_command")));
    assert_eq!(t.commands(), ["lock"]);
    assert_eq!(t.with(|s| (s.car.wakes, s.car.handshakes.clone())), (1, vec![VCSEC]));
    assert_eq!(h.state(&lock).state, "locked");

    // Infotainment: its own session, with detached encryption.
    let limit = car(&h, "charge_limit");
    h.call("number.set_value", &[&limit], json!({"value": 80})).unwrap();
    assert_eq!(settle(&mut h), "done");
    assert_eq!(t.with(|s| s.car.handshakes.clone()), [VCSEC, INFOTAINMENT]);
    assert_eq!(t.commands(), ["lock", "charge_limit 80"]);
    assert_eq!(h.state(&limit).state, "80");

    // A busy car: the plugin takes the fresh session state and sends it once more.
    t.with(|s| s.car.fault_next = Some(1));
    h.call("climate.turn_on", &[&car(&h, "climate")], json!({})).unwrap();
    assert_eq!(settle(&mut h), "done");
    assert_eq!(t.commands(), ["lock", "charge_limit 80", "climate on"]);
    assert_eq!(t.with(|s| s.car.handshakes.len()), 2, "the session was resynced, not opened again");

    // Out of range values never reach the car.
    assert!(h.call("number.set_value", &[&limit], json!({"value": 20})).is_err());
    let conn = h.find("sensor", "connection");
    assert_eq!(h.attr(&conn, "billed_today")["wakes"], 1);
    assert_eq!(t.with(|s| s.car.wakes), 1, "an awake car isn't woken again");
}

#[test]
fn a_car_without_the_key_shows_the_pairing_link_until_it_is_added() {
    let t = Tesla::new();
    let mut h = signed_in(&t);
    let conn = h.find("sensor", "connection");
    assert_eq!(h.state(&conn).state, "needs_pairing");
    assert_eq!(h.attr(&conn, "authorization_url"), "https://tesla.com/_ak/home.example.com");

    h.call("button.press", &[&car(&h, "honk")], json!({})).unwrap();
    assert_eq!(settle(&mut h), "failed");
    let detail = h.attr(&car(&h, "last_command"), "detail");
    assert!(detail.as_str().unwrap().contains("tesla.com/_ak/home.example.com"), "{detail:?}");
    assert!(!t.log().iter().any(|l| l.contains("signed_command")), "nothing is sent the car can't verify");

    // The owner approves the key in the Tesla app.
    pair(&h, &t);
    h.advance(Duration::from_secs(61)).unwrap();
    h.call("button.press", &[&car(&h, "honk")], json!({})).unwrap();
    assert_eq!(settle(&mut h), "done");
    assert_eq!(t.commands(), ["honk"]);
    assert_eq!(h.state(&conn).state, "connected", "{:?}", h.attr(&conn, "error"));
}

#[test]
fn a_key_removed_in_the_car_brings_the_pairing_link_back() {
    let t = Tesla::new();
    let mut h = start(&t);
    pair(&h, &t);
    sign_in(&mut h, &t);
    // Tesla still lists a key, but the owner removed Runewatt's in the car.
    t.with(|s| s.car.keys = vec![vec![4; 65]]);
    h.call("button.press", &[&car(&h, "flash_lights")], json!({})).unwrap();
    assert_eq!(settle(&mut h), "failed");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_pairing");
    assert!(t.commands().is_empty());
}

#[test]
fn cars_that_take_plain_commands_get_them_and_the_plugin_switches_when_told() {
    let t = Tesla::new();
    t.with(|s| s.car.signing = false);
    let mut h = signed_in(&t);
    h.call("button.press", &[&car(&h, "flash_lights")], json!({})).unwrap();
    assert_eq!(settle(&mut h), "done");
    assert_eq!(t.commands(), ["rest flash"]);
    assert!(!t.log().iter().any(|l| l.contains("signed_command")));

    // A software update made the car want signed commands: Tesla's 403 says so.
    pair(&h, &t);
    t.with(|s| s.car.signing = true);
    h.call("lock.unlock", &[&car(&h, "lock")], json!({})).unwrap();
    assert_eq!(settle(&mut h), "done");
    assert_eq!(t.commands(), ["rest flash", "unlock"]);

    // And a car that turns signed commands away (422) gets the plain one.
    t.with(|s| {
        s.car.signing = false;
        s.car.refuses_signed = true;
    });
    h.call("button.press", &[&car(&h, "honk")], json!({})).unwrap();
    assert_eq!(settle(&mut h), "done");
    assert_eq!(t.commands(), ["rest flash", "unlock", "rest honk"]);
}

#[test]
fn registers_the_domain_in_each_region_and_checks_the_key() {
    let t = Tesla::new();
    let mut h = start(&t);
    let key = public_point(&h);
    let v = h.call("tesla_fleet.show_public_key", &[], json!({})).unwrap().unwrap();
    let pem = v["pem"].as_str().unwrap();
    assert!(pem.starts_with("-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE"), "{pem}");
    let der: Vec<u8> = unb64(&pem.lines().filter(|l| !l.starts_with("-----")).collect::<String>());
    assert_eq!(der[26..], key[..], "the PEM holds the stored key");
    assert_eq!(v["url"], "https://home.example.com/.well-known/appspecific/com.tesla.3p.public-key.pem");

    t.with(|s| s.served_key = key.clone());
    h.call("tesla_fleet.register", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(4)).unwrap();
    let conn = h.find("sensor", "connection");
    assert_eq!(h.attr(&conn, "registration"), json!({"na": "registered", "eu": "registered"}));
    assert_eq!(t.with(|s| s.registered.clone()), [(NA, DOMAIN.to_owned()), (EU, DOMAIN.to_owned())]);

    // Tesla holds another key for the domain (an old install's): said so.
    t.with(|s| s.served_key = vec![4; 65]);
    h.call("tesla_fleet.register", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(4)).unwrap();
    let reg = h.attr(&conn, "registration");
    assert!(reg["na"].as_str().unwrap().contains("another public key"), "{reg:?}");
}
