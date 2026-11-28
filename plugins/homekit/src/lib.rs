//! HomeKit controller: pairs with HAP-over-IP accessories directly (no Apple
//! hub) and exposes them as Runewatt entities.
//!
//! ```text
//! discover  mDNS _hap._tcp: TXT id (pairing id), md (model), ci (category),
//!           sf (bit 0 = unpaired), c# (config number: bumps on changes).
//! pair      homekit.pair {id, setup_code}  (pair-setup, once per accessory)
//!   M1/M2   -> State=1 Method=0           <- Salt, SRP B
//!   M3/M4   -> SRP A + proof M1           <- proof M2 (we verify the accessory knew the code)
//!   M5/M6   -> encrypted {our pairing id, our Ed25519 LTPK, signature}
//!           <- encrypted {accessory id, accessory LTPK, signature} (verified, stored)
//!           Our long-term key lives in the host keystore ("controller"): the plugin
//!           asks the host to sign, it never holds the key.
//! session   pair-verify (X25519 ephemeral, both sides sign), then every byte is
//!           ChaCha20-Poly1305 framed: [len u16 LE][ciphertext+tag], len as AAD,
//!           nonce = counter. Plain HTTP/1.1 inside: GET /accessories,
//!           GET/PUT /characteristics, and EVENT/1.0 pushes after "ev": true.
//! ```

mod hap;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use hap::{Session, SrpClient, hkdf, open_label, post_tlv, seal_label, tlv};
use runewatt_plugin_sdk::lan::{KeyAlgorithm, TcpConn, browse_mdns, keystore};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const SERVICE: &str = "_hap._tcp.local.";
const KEY: &str = "controller";
const IO: Duration = Duration::from_secs(10);
const RETRY_MS: u64 = 30_000;

#[derive(Deserialize, Default)]
struct Cfg {
    #[serde(default = "default_rescan")]
    rescan_seconds: u64,
}
fn default_rescan() -> u64 {
    300
}

#[derive(Clone, Debug)]
struct Found {
    id: String,
    name: String,
    host: String,
    port: u16,
    model: String,
    category: u32,
    unpaired: bool,
    config: u32,
}

#[derive(Serialize, Deserialize, Clone)]
struct Pairing {
    /// The accessory's long-term Ed25519 public key (hex).
    ltpk: String,
    name: String,
    model: String,
}

// ---------------------------------------------------------- entities ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Thermostat,
    Temperature,
    Humidity,
    Occupancy,
    Motion,
    Contact,
    Light,
    Switch,
    Outlet,
    Lock,
    Cover,
    Garage,
    Fan,
}

impl Kind {
    fn from_service(t: &str) -> Option<Self> {
        Some(match t {
            "4A" => Kind::Thermostat,
            "8A" => Kind::Temperature,
            "82" => Kind::Humidity,
            "86" => Kind::Occupancy,
            "85" => Kind::Motion,
            "80" => Kind::Contact,
            "43" => Kind::Light,
            "49" => Kind::Switch,
            "47" => Kind::Outlet,
            "45" => Kind::Lock,
            "8C" => Kind::Cover,
            "41" => Kind::Garage,
            "B7" => Kind::Fan,
            _ => return None,
        })
    }
    fn domain(self) -> &'static str {
        match self {
            Kind::Thermostat => "climate",
            Kind::Temperature | Kind::Humidity => "sensor",
            Kind::Occupancy | Kind::Motion | Kind::Contact => "binary_sensor",
            Kind::Light => "light",
            Kind::Switch | Kind::Outlet => "switch",
            Kind::Lock => "lock",
            Kind::Cover | Kind::Garage => "cover",
            Kind::Fan => "fan",
        }
    }
}

/// "0000004A-0000-1000-8000-0026BB765291" -> "4A"; custom UUIDs stay as-is.
fn short_type(t: &str) -> String {
    let t = t.to_ascii_uppercase();
    match t.strip_suffix("-0000-1000-8000-0026BB765291") {
        Some(p) => p.trim_start_matches('0').to_string(),
        None => t.trim_start_matches('0').to_string(),
    }
}

struct Bound {
    uid: String,
    kind: Kind,
    aid: u64,
    /// short characteristic type -> iid
    chars: BTreeMap<String, u64>,
    entity: Entity,
}

struct Link {
    session: Session,
    bound: Vec<Bound>,
    values: BTreeMap<(u64, u64), Value>,
}

impl Link {
    fn val(&self, b: &Bound, ty: &str) -> Option<&Value> {
        b.chars.get(ty).and_then(|iid| self.values.get(&(b.aid, *iid)))
    }
    fn num(&self, b: &Bound, ty: &str) -> Option<f64> {
        self.val(b, ty).and_then(|v| v.as_f64().or_else(|| v.as_bool().map(|x| x as u8 as f64)))
    }

    fn render(&mut self, i: usize) -> Result<()> {
        let b = &self.bound[i];
        let n = |ty: &str| self.num(b, ty);
        let on = |ty: &str| n(ty).is_some_and(|v| v > 0.0);
        let round1 = |v: f64| (v * 10.0).round() / 10.0;
        let (state, attrs): (String, Value) = match b.kind {
            Kind::Thermostat => {
                let mode = match n("33").unwrap_or(0.0) as i64 {
                    1 => "heat",
                    2 => "cool",
                    3 => "heat_cool",
                    _ => "off",
                };
                let action = match (mode, n("F").unwrap_or(0.0) as i64) {
                    ("off", _) => "off",
                    (_, 1) => "heating",
                    (_, 2) => "cooling",
                    _ => "idle",
                };
                let mut a = json!({
                    "hvac_modes": ["off", "heat", "cool", "heat_cool"],
                    "hvac_action": action,
                    "current_temperature": n("11").map(round1),
                    "min_temp": 10, "max_temp": 35, "target_temp_step": 0.5,
                    "temperature_unit": "°C",
                });
                if let Some(h) = n("10") {
                    a["current_humidity"] = json!(h.round());
                }
                match mode {
                    "heat" | "cool" => a["temperature"] = json!(n("35").map(round1)),
                    "heat_cool" => {
                        a["target_temp_low"] = json!(n("12").or(n("35")).map(round1));
                        a["target_temp_high"] = json!(n("D").or(n("35")).map(round1));
                    }
                    _ => {}
                }
                (mode.into(), a)
            }
            Kind::Temperature => {
                (fmt_num(n("11").map(round1)), json!({ "unit_of_measurement": "°C", "state_class": "measurement" }))
            }
            Kind::Humidity => {
                (fmt_num(n("10").map(f64::round)), json!({ "unit_of_measurement": "%", "state_class": "measurement" }))
            }
            Kind::Occupancy => (on_off(n("71").map(|v| v > 0.0)), json!({})),
            Kind::Motion => (on_off(n("22").map(|v| v > 0.0)), json!({})),
            // 0 = contact detected (closed), 1 = not detected (open)
            Kind::Contact => (on_off(n("6A").map(|v| v > 0.0)), json!({})),
            Kind::Light => {
                let mut modes = vec![];
                if b.chars.contains_key("CE") {
                    modes.push("color_temp");
                }
                if b.chars.contains_key("8") && modes.is_empty() {
                    modes.push("brightness");
                }
                if modes.is_empty() {
                    modes.push("onoff");
                }
                let mut a = json!({ "supported_color_modes": modes });
                if on("25") {
                    a["color_mode"] = json!(modes[0]);
                    if let Some(br) = n("8") {
                        a["brightness"] = json!((br * 255.0 / 100.0).round() as i64);
                    }
                    if let Some(m) = n("CE").filter(|m| *m > 0.0) {
                        a["color_temp_kelvin"] = json!((1_000_000.0 / m).round() as i64);
                    }
                }
                (on_off(n("25").map(|v| v > 0.0)), a)
            }
            Kind::Switch | Kind::Outlet => (on_off(n("25").map(|v| v > 0.0)), json!({})),
            Kind::Lock => {
                let cur = n("1D").map(|v| v as i64);
                let tgt = n("1E").map(|v| v as i64);
                let s = match (cur, tgt) {
                    (Some(0), Some(1)) => "locking",
                    (Some(1), Some(0)) => "unlocking",
                    (Some(1), _) => "locked",
                    (Some(0), _) => "unlocked",
                    (Some(2), _) => "jammed",
                    _ => "unknown",
                };
                (s.into(), json!({}))
            }
            Kind::Cover => {
                let pos = n("6D").unwrap_or(0.0).round() as i64;
                let s = match n("72").map(|v| v as i64) {
                    Some(0) => "closing",
                    Some(1) => "opening",
                    _ if pos > 0 => "open",
                    _ => "closed",
                };
                (s.into(), json!({ "current_position": pos }))
            }
            Kind::Garage => {
                let s = match n("E").map(|v| v as i64) {
                    Some(0) => "open",
                    Some(1) => "closed",
                    Some(2) => "opening",
                    Some(3) => "closing",
                    Some(4) => "open",
                    _ => "unknown",
                };
                (s.into(), json!({ "obstruction": on("24") }))
            }
            Kind::Fan => {
                let active = on("B0");
                let pct = n("29").unwrap_or(if active { 100.0 } else { 0.0 }).round() as i64;
                (on_off(Some(active)), json!({ "percentage": if active { pct } else { 0 } }))
            }
        };
        self.bound[i].entity.set(&state, attrs)?;
        Ok(())
    }

    fn apply(&mut self, changes: &Value) -> Result<()> {
        let mut touched = vec![];
        for c in changes["characteristics"].as_array().into_iter().flatten() {
            let (Some(aid), Some(iid)) = (c["aid"].as_u64(), c["iid"].as_u64()) else {
                continue;
            };
            if c.get("value").is_none() {
                continue;
            }
            self.values.insert((aid, iid), c["value"].clone());
            for (i, b) in self.bound.iter().enumerate() {
                if b.aid == aid && b.chars.values().any(|x| *x == iid) && !touched.contains(&i) {
                    touched.push(i);
                }
            }
        }
        for i in touched {
            self.render(i)?;
        }
        Ok(())
    }

    fn write(&mut self, i: usize, writes: &[(&str, Value)]) -> Result<()> {
        let b = &self.bound[i];
        let mut list = vec![];
        for (ty, v) in writes {
            let iid =
                *b.chars.get(*ty).ok_or_else(|| Error::msg(format!("{} has no characteristic {ty}", b.entity.id)))?;
            list.push(json!({ "aid": b.aid, "iid": iid, "value": v }));
        }
        let body = json!({ "characteristics": list });
        let r = self.session.request(
            "PUT",
            "/characteristics",
            Some(body.to_string().as_bytes()),
            "application/hap+json",
        )?;
        if r.status == 207 {
            let v: Value = runewatt_plugin_sdk::serde_json::from_slice(&r.body).unwrap_or(Value::Null);
            let bad: Vec<String> = v["characteristics"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["status"].as_i64().unwrap_or(0) != 0)
                .map(|c| format!("{}.{}: HAP status {}", c["aid"], c["iid"], c["status"]))
                .collect();
            if !bad.is_empty() {
                bail!("accessory rejected the write ({})", bad.join(", "));
            }
        } else if r.status >= 300 {
            bail!("accessory rejected the write: HTTP {}", r.status);
        }
        // HAP doesn't echo our own writes as events; apply locally.
        self.apply(&body)
    }
}

fn on_off(v: Option<bool>) -> String {
    match v {
        Some(true) => "on".into(),
        Some(false) => "off".into(),
        None => "unknown".into(),
    }
}

fn fmt_num(v: Option<f64>) -> String {
    v.map(|x| if x.fract() == 0.0 { format!("{x:.0}") } else { format!("{x}") }).unwrap_or_else(|| "unknown".into())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn setup_code(raw: &str) -> Result<String> {
    let d: String = raw.chars().filter(char::is_ascii_digit).collect();
    if d.len() != 8 {
        bail!("setup_code must be the 8-digit HomeKit code (XXX-XX-XXX)");
    }
    Ok(format!("{}-{}-{}", &d[0..3], &d[3..5], &d[5..8]))
}

fn uuid4() -> Result<String> {
    let mut b = hap::random::<16>()?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b).to_ascii_uppercase();
    Ok(format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32]))
}

fn check_error(items: &[(u8, Vec<u8>)], step: &str) -> Result<()> {
    if let Some(e) = tlv::get(items, tlv::ERROR) {
        let code = e.first().copied().unwrap_or(1);
        bail!("{step}: {}", hap::error_text(code));
    }
    Ok(())
}

fn verify_sig(ltpk: &[u8], msg: &[u8], sig: &[u8]) -> Result<()> {
    let key = VerifyingKey::from_bytes(ltpk.try_into().map_err(|_| Error::msg("bad accessory key length"))?)
        .map_err(|_| Error::msg("bad accessory key"))?;
    let sig = Signature::from_slice(sig).map_err(|_| Error::msg("bad signature length"))?;
    key.verify(msg, &sig).map_err(|_| Error::msg("accessory signature did not verify"))
}

// ------------------------------------------------------------ plugin ----

struct HomeKit {
    controller_id: String,
    ltpk: Vec<u8>,
    found: BTreeMap<String, Found>,
    pairings: BTreeMap<String, Pairing>,
    links: BTreeMap<String, Link>,
    /// Entities of accessories that are offline, kept so a reconnect reuses them.
    parked: BTreeMap<String, Vec<Bound>>,
    retry_at: BTreeMap<String, u64>,
    rescan_ms: u64,
    last_scan: u64,
}

impl HomeKit {
    fn scan(&mut self) -> Result<()> {
        self.last_scan = timers::now_ms();
        for s in browse_mdns(SERVICE, Duration::from_secs(3))? {
            let txt = |k: &str| s.txt.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone());
            let Some(id) = txt("id").map(|i| i.to_ascii_uppercase()) else {
                continue;
            };
            let Some(host) = s.addresses.iter().find(|a| !a.contains(':')).or(s.addresses.first()).cloned() else {
                continue;
            };
            let name = s.instance_name.split("._hap").next().unwrap_or(&s.instance_name).to_string();
            let sf: u32 = txt("sf").and_then(|v| v.parse().ok()).unwrap_or(0);
            let config: u32 = txt("c#").and_then(|v| v.parse().ok()).unwrap_or(0);
            if let Some(old) = self.found.get(&id)
                && old.config != config
                && self.links.contains_key(&id)
            {
                info!("{name}: configuration changed (c# {} -> {config}); reloading", old.config);
                self.drop_link(&id, "configuration changed");
                self.retry_at.insert(id.clone(), 0);
            }
            self.found.insert(
                id.clone(),
                Found {
                    id,
                    name,
                    host,
                    port: s.port,
                    model: txt("md").unwrap_or_default(),
                    category: txt("ci").and_then(|v| v.parse().ok()).unwrap_or(1),
                    unpaired: sf & 1 == 1,
                    config,
                },
            );
        }
        Ok(())
    }

    fn located(&self, id: &str) -> Result<Found> {
        self.found
            .get(id)
            .cloned()
            .ok_or_else(|| Error::msg(format!("accessory {id} not found on the network (try homekit.discover)")))
    }

    // ---- pair-setup ------------------------------------------------------

    fn pair(&mut self, id: &str, code: &str) -> Result<Value> {
        let id = id.to_ascii_uppercase();
        let f = self.located(&id)?;
        if self.pairings.contains_key(&id) {
            bail!("{} is already paired with Runewatt", f.name);
        }
        let code = setup_code(code)?;
        let conn = TcpConn::connect(&f.host, f.port, IO)?;
        let mut buf = vec![];

        let m2 = post_tlv(&conn, &mut buf, "/pair-setup", &tlv::encode(&[(tlv::STATE, &[1]), (tlv::METHOD, &[0])]))?;
        check_error(&m2, "pair-setup")?;
        let salt = tlv::get(&m2, tlv::SALT).ok_or("pair-setup: no salt")?;
        let b_pub = tlv::get(&m2, tlv::PUBLIC_KEY).ok_or("pair-setup: no SRP key")?;
        let srp = SrpClient::new("Pair-Setup", &code, salt, b_pub)?;

        let m4 = post_tlv(
            &conn,
            &mut buf,
            "/pair-setup",
            &tlv::encode(&[(tlv::STATE, &[3]), (tlv::PUBLIC_KEY, &srp.a_pub), (tlv::PROOF, &srp.m1)]),
        )?;
        check_error(&m4, "pair-setup")?;
        if !srp.verify_server(tlv::get(&m4, tlv::PROOF).ok_or("pair-setup: no proof")?) {
            bail!("pair-setup: the accessory's proof was wrong (not the device you think it is?)");
        }

        let enc = hkdf(&srp.k, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
        let x = hkdf(&srp.k, "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info");
        let mut info = x.to_vec();
        info.extend(self.controller_id.as_bytes());
        info.extend(&self.ltpk);
        let sig = keystore::sign(KEY, &info)?;
        let sub = tlv::encode(&[
            (tlv::IDENTIFIER, self.controller_id.as_bytes()),
            (tlv::PUBLIC_KEY, &self.ltpk),
            (tlv::SIGNATURE, &sig),
        ]);
        let m6 = post_tlv(
            &conn,
            &mut buf,
            "/pair-setup",
            &tlv::encode(&[(tlv::STATE, &[5]), (tlv::ENCRYPTED, &seal_label(&enc, "PS-Msg05", &sub)?)]),
        )?;
        check_error(&m6, "pair-setup")?;
        let sub = tlv::decode(&open_label(
            &enc,
            "PS-Msg06",
            tlv::get(&m6, tlv::ENCRYPTED).ok_or("pair-setup: no M6 payload")?,
        )?);
        let acc_id = tlv::get(&sub, tlv::IDENTIFIER).ok_or("pair-setup: no accessory id")?;
        let acc_ltpk = tlv::get(&sub, tlv::PUBLIC_KEY).ok_or("pair-setup: no accessory key")?;
        let acc_sig = tlv::get(&sub, tlv::SIGNATURE).ok_or("pair-setup: no accessory signature")?;
        let mut info = hkdf(&srp.k, "Pair-Setup-Accessory-Sign-Salt", "Pair-Setup-Accessory-Sign-Info").to_vec();
        info.extend(acc_id);
        info.extend(acc_ltpk);
        verify_sig(acc_ltpk, &info, acc_sig)?;
        if !String::from_utf8_lossy(acc_id).eq_ignore_ascii_case(&id) {
            bail!("pair-setup: accessory identified as {} but advertised {id}", String::from_utf8_lossy(acc_id));
        }

        self.pairings.insert(id.clone(), Pairing { ltpk: hex(acc_ltpk), name: f.name.clone(), model: f.model.clone() });
        storage::set_json("pairings", &self.pairings)?;
        info!("paired with {} ({})", f.name, f.model);
        self.connect(&id)?;
        let n = self.links.get(&id).map(|l| l.bound.len()).unwrap_or(0);
        Ok(json!({ "paired": id, "name": f.name, "entities": n }))
    }

    // ---- pair-verify + session -------------------------------------------

    fn verify(&self, id: &str) -> Result<Session> {
        let f = self.located(id)?;
        let p = self.pairings.get(id).ok_or("not paired")?;
        let acc_ltpk = unhex(&p.ltpk).ok_or("corrupt pairing record")?;
        let conn = TcpConn::connect(&f.host, f.port, IO)?;
        let mut buf = vec![];
        let secret = x25519_dalek::StaticSecret::from(hap::random::<32>()?);
        let ours = x25519_dalek::PublicKey::from(&secret);

        let m2 = post_tlv(
            &conn,
            &mut buf,
            "/pair-verify",
            &tlv::encode(&[(tlv::STATE, &[1]), (tlv::PUBLIC_KEY, ours.as_bytes())]),
        )?;
        check_error(&m2, "pair-verify")?;
        let theirs: [u8; 32] =
            tlv::get(&m2, tlv::PUBLIC_KEY).and_then(|k| k.try_into().ok()).ok_or("pair-verify: bad accessory key")?;
        let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(theirs));
        let key = hkdf(shared.as_bytes(), "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
        let sub = tlv::decode(&open_label(
            &key,
            "PV-Msg02",
            tlv::get(&m2, tlv::ENCRYPTED).ok_or("pair-verify: no payload")?,
        )?);
        let acc_id = tlv::get(&sub, tlv::IDENTIFIER).ok_or("pair-verify: no accessory id")?;
        if !String::from_utf8_lossy(acc_id).eq_ignore_ascii_case(id) {
            bail!("pair-verify: a different accessory answered ({})", String::from_utf8_lossy(acc_id));
        }
        let mut info = theirs.to_vec();
        info.extend(acc_id);
        info.extend(ours.as_bytes());
        verify_sig(&acc_ltpk, &info, tlv::get(&sub, tlv::SIGNATURE).ok_or("pair-verify: no signature")?)?;

        let mut info = ours.as_bytes().to_vec();
        info.extend(self.controller_id.as_bytes());
        info.extend(theirs);
        let sig = keystore::sign(KEY, &info)?;
        let sub = tlv::encode(&[(tlv::IDENTIFIER, self.controller_id.as_bytes()), (tlv::SIGNATURE, &sig)]);
        let m4 = post_tlv(
            &conn,
            &mut buf,
            "/pair-verify",
            &tlv::encode(&[(tlv::STATE, &[3]), (tlv::ENCRYPTED, &seal_label(&key, "PV-Msg03", &sub)?)]),
        )?;
        check_error(&m4, "pair-verify")?;
        Ok(Session::new(conn, shared.as_bytes()))
    }

    fn connect(&mut self, id: &str) -> Result<()> {
        let session = self.verify(id)?;
        let mut link = Link { session, bound: vec![], values: BTreeMap::new() };
        let mut parked = self.parked.remove(id).unwrap_or_default();
        match self.build(id, &mut link, &mut parked) {
            Ok(()) => {
                // Services that disappeared (accessory reconfigured) go away.
                for b in parked {
                    let _ = runewatt_plugin_sdk::entity::remove(&b.entity.id);
                }
                info!(
                    "connected to {}: {} entities",
                    self.pairings.get(id).map(|p| p.name.as_str()).unwrap_or(id),
                    link.bound.len()
                );
                self.links.insert(id.to_string(), link);
                self.retry_at.remove(id);
                Ok(())
            }
            Err(e) => {
                parked.extend(link.bound);
                self.parked.insert(id.to_string(), parked);
                Err(e)
            }
        }
    }

    fn build(&mut self, id: &str, link: &mut Link, parked: &mut Vec<Bound>) -> Result<()> {
        let r = link.session.request("GET", "/accessories", None, "")?;
        if r.status != 200 {
            bail!("GET /accessories returned HTTP {}", r.status);
        }
        let db: Value = runewatt_plugin_sdk::serde_json::from_slice(&r.body)?;
        let mut subscribe = vec![];
        for acc in db["accessories"].as_array().into_iter().flatten() {
            let aid = acc["aid"].as_u64().unwrap_or(1);
            let services = acc["services"].as_array().cloned().unwrap_or_default();
            let mut name = self.pairings.get(id).map(|p| p.name.clone()).unwrap_or_default();
            let (mut maker, mut model) = (String::new(), String::new());
            for s in &services {
                if short_type(s["type"].as_str().unwrap_or("")) != "3E" {
                    continue;
                }
                for c in s["characteristics"].as_array().into_iter().flatten() {
                    let v = c["value"].as_str().unwrap_or("").to_string();
                    match short_type(c["type"].as_str().unwrap_or("")).as_str() {
                        "23" if !v.is_empty() => name = v,
                        "20" => maker = v,
                        "21" => model = v,
                        _ => {}
                    }
                }
            }
            let mut dev = DeviceInfo::new(format!("homekit:{id}:{aid}"), &name).manufacturer(&maker).model(&model);
            if aid != 1 {
                dev = dev.via(format!("homekit:{id}:1"));
            }
            for s in &services {
                let Some(kind) = Kind::from_service(&short_type(s["type"].as_str().unwrap_or(""))) else {
                    continue;
                };
                let siid = s["iid"].as_u64().unwrap_or(0);
                let mut chars = BTreeMap::new();
                let mut label = None;
                for c in s["characteristics"].as_array().into_iter().flatten() {
                    let (Some(iid), ty) = (c["iid"].as_u64(), short_type(c["type"].as_str().unwrap_or(""))) else {
                        continue;
                    };
                    if ty == "23" {
                        label = c["value"].as_str().map(String::from);
                    }
                    if let Some(v) = c.get("value") {
                        link.values.insert((aid, iid), v.clone());
                    }
                    if c["perms"].as_array().is_some_and(|p| p.iter().any(|x| x == "ev")) {
                        subscribe.push(json!({ "aid": aid, "iid": iid, "ev": true }));
                    }
                    chars.insert(ty, iid);
                }
                let ename = match (&label, kind) {
                    (Some(l), _) if l != &name => format!("{name} {l}"),
                    (_, Kind::Temperature)
                        if aid == 1
                            && services.iter().any(|x| short_type(x["type"].as_str().unwrap_or("")) == "4A") =>
                    {
                        format!("{name} Temperature")
                    }
                    (_, Kind::Humidity) => format!("{name} Humidity"),
                    (_, Kind::Occupancy) => format!("{name} Occupancy"),
                    (_, Kind::Motion) => format!("{name} Motion"),
                    _ => name.clone(),
                };
                let uid = format!("{id}-{aid}-{siid}");
                if let Some(pos) = parked.iter().position(|b| b.uid == uid && b.kind == kind) {
                    let entity = parked.remove(pos).entity;
                    link.bound.push(Bound { uid, kind, aid, chars, entity });
                    continue;
                }
                let mut desc = EntityDescription::new(kind.domain(), &uid).name(ename).device(&dev);
                desc = match kind {
                    Kind::Thermostat => desc.features(1 | 2 | 128 | 256),
                    Kind::Temperature => desc.device_class("temperature").unit("°C"),
                    Kind::Humidity => desc.device_class("humidity").unit("%"),
                    Kind::Occupancy => desc.device_class("occupancy"),
                    Kind::Motion => desc.device_class("motion"),
                    Kind::Contact => desc.device_class("door"),
                    Kind::Outlet => desc.device_class("outlet"),
                    Kind::Light if chars.contains_key("8") => desc.features(32),
                    Kind::Cover => desc.features(1 | 2 | 4 | if chars.contains_key("6F") { 8 } else { 0 }),
                    Kind::Garage => desc.features(1 | 2).device_class("garage"),
                    Kind::Fan => desc.features(if chars.contains_key("29") { 1 } else { 0 } | 16 | 32),
                    _ => desc,
                };
                let entity = Entity::register(desc, "unknown", json!({}))?;
                link.bound.push(Bound { uid, kind, aid, chars, entity });
            }
        }
        for i in 0..link.bound.len() {
            link.render(i)?;
        }
        if !subscribe.is_empty() {
            let body = json!({ "characteristics": subscribe }).to_string();
            let r = link.session.request("PUT", "/characteristics", Some(body.as_bytes()), "application/hap+json")?;
            if r.status >= 300 && r.status != 207 {
                warn!("{id}: event subscription refused (HTTP {}); states refresh only on reconnect", r.status);
            }
        }
        Ok(())
    }

    fn drop_link(&mut self, id: &str, why: &str) {
        let name = self.pairings.get(id).map(|p| p.name.clone()).unwrap_or_else(|| id.to_string());
        match self.links.remove(id) {
            Some(mut l) => {
                warn!("lost {name}: {why}; retrying in 30 s");
                for b in &mut l.bound {
                    let _ = b.entity.unavailable();
                }
                self.parked.entry(id.to_string()).or_default().extend(l.bound);
            }
            None => warn!("couldn't connect to {name}: {why}; retrying in 30 s"),
        }
        self.retry_at.insert(id.to_string(), timers::now_ms() + RETRY_MS);
    }

    fn poll(&mut self) -> Result<()> {
        let now = timers::now_ms();
        if now.saturating_sub(self.last_scan) >= self.rescan_ms {
            let _ = self.scan();
        }
        for id in self.links.keys().cloned().collect::<Vec<_>>() {
            let link = self.links.get_mut(&id).unwrap();
            let r = (|| -> Result<()> {
                while link.session.pump(Duration::from_millis(0))? {}
                for ev in std::mem::take(&mut link.session.events) {
                    let v: Value = runewatt_plugin_sdk::serde_json::from_slice(&ev)?;
                    link.apply(&v)?;
                }
                Ok(())
            })();
            if let Err(e) = r {
                self.drop_link(&id, &e.to_string());
            }
        }
        let due: Vec<String> = self.retry_at.iter().filter(|(_, t)| now >= **t).map(|(k, _)| k.clone()).collect();
        for id in due {
            if !self.found.contains_key(&id) {
                let _ = self.scan();
            }
            if let Err(e) = self.connect(&id) {
                self.drop_link(&id, &e.to_string());
            }
        }
        Ok(())
    }

    fn unpair(&mut self, id: &str) -> Result<Value> {
        let id = id.to_ascii_uppercase();
        if let Some(link) = self.links.get_mut(&id) {
            let body = tlv::encode(&[
                (tlv::STATE, &[1]),
                (tlv::METHOD, &[4]),
                (tlv::IDENTIFIER, self.controller_id.as_bytes()),
            ]);
            let r = link.session.request("POST", "/pairings", Some(&body), "application/pairing+tlv8")?;
            check_error(&tlv::decode(&r.body), "remove pairing")?;
        } else {
            warn!("{id} isn't connected; forgetting it locally only (reset the accessory to free it)");
        }
        let gone = self.links.remove(&id).map(|l| l.bound).unwrap_or_default();
        for b in gone.iter().chain(self.parked.remove(&id).unwrap_or_default().iter()) {
            let _ = runewatt_plugin_sdk::entity::remove(&b.entity.id);
        }
        self.pairings.remove(&id);
        self.retry_at.remove(&id);
        storage::set_json("pairings", &self.pairings)?;
        Ok(json!({ "unpaired": id }))
    }
}

impl Plugin for HomeKit {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de().unwrap_or_default();
        ServiceDef::new("hap_controller", "discover")
            .description("List HomeKit accessories on the network.")
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("hap_controller", "pair")
            .description("Pair with an accessory using its 8-digit setup code (remove it from Apple Home first).")
            .schema(json!({ "type": "object", "required": ["id", "setup_code"], "properties": { "id": { "type": "string" }, "setup_code": { "type": "string" } } }))
            .response(ResponseSupport::Optional)
            .register()?;
        ServiceDef::new("hap_controller", "unpair")
            .description("Remove Runewatt's pairing from an accessory.")
            .schema(json!({ "type": "object", "required": ["id"], "properties": { "id": { "type": "string" } } }))
            .register()?;

        let controller_id = match storage::get_string("controller_id")? {
            Some(c) if keystore::public_key(KEY).is_ok() => c,
            _ => {
                keystore::generate(KEY, KeyAlgorithm::Ed25519)?;
                let c = uuid4()?;
                storage::set_string("controller_id", &c)?;
                c
            }
        };
        let ltpk = keystore::public_key(KEY)?;
        let pairings: BTreeMap<String, Pairing> = storage::get_json("pairings")?.unwrap_or_default();
        let mut me = HomeKit {
            controller_id,
            ltpk,
            found: BTreeMap::new(),
            pairings,
            links: BTreeMap::new(),
            parked: BTreeMap::new(),
            retry_at: BTreeMap::new(),
            rescan_ms: cfg.rescan_seconds.max(60) * 1000,
            last_scan: 0,
        };
        me.scan()?;
        for id in me.pairings.keys().cloned().collect::<Vec<_>>() {
            if let Err(e) = me.connect(&id) {
                me.drop_link(&id, &e.to_string());
            }
        }
        if me.pairings.is_empty() {
            info!("no accessories paired yet: call homekit.discover, then homekit.pair {{id, setup_code}}");
        }
        timers::every("poll", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("hap_controller", "discover") {
            self.scan()?;
            let list: Vec<Value> = self
                .found
                .values()
                .map(|f| {
                    json!({
                        "id": f.id, "name": f.name, "model": f.model, "category": f.category,
                        "paired_with_runewatt": self.pairings.contains_key(&f.id),
                        "available_to_pair": f.unpaired,
                    })
                })
                .collect();
            return Ok(Some(json!({ "accessories": list })));
        }
        if call.is("hap_controller", "pair") {
            let id = call.str("id").ok_or("hap_controller.pair needs id")?.to_string();
            let code = call.str("setup_code").ok_or("hap_controller.pair needs setup_code")?.to_string();
            return self.pair(&id, &code).map(Some);
        }
        if call.is("hap_controller", "unpair") {
            let id = call.str("id").ok_or("hap_controller.unpair needs id")?.to_string();
            return self.unpair(&id).map(Some);
        }

        let mut targets = vec![];
        for (dev, l) in &self.links {
            for (i, b) in l.bound.iter().enumerate() {
                if call.entity_ids.contains(&b.entity.id) {
                    targets.push((dev.clone(), i, b.kind));
                }
            }
        }
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        for (dev, i, kind) in targets {
            let link = self.links.get_mut(&dev).unwrap();
            let b = &link.bound[i];
            let s = call.service.as_str();
            let writes: Vec<(&str, Value)> = match (kind, s) {
                (Kind::Light, "turn_on") => {
                    let mut w = vec![("25", json!(true))];
                    if let Some(br) = call.f64("brightness").map(|b| b / 255.0 * 100.0).or(call.f64("brightness_pct")) {
                        w.push(("8", json!(br.round().clamp(0.0, 100.0) as i64)));
                    }
                    if let Some(k) = call.f64("color_temp_kelvin").filter(|k| *k > 0.0) {
                        w.push(("CE", json!((1_000_000.0 / k).round() as i64)));
                    }
                    w
                }
                (Kind::Light | Kind::Switch | Kind::Outlet, "turn_off") => vec![("25", json!(false))],
                (Kind::Switch | Kind::Outlet, "turn_on") => vec![("25", json!(true))],
                (Kind::Lock, "lock") => vec![("1E", json!(1))],
                (Kind::Lock, "unlock") => vec![("1E", json!(0))],
                (Kind::Garage, "open_cover") => vec![("32", json!(0))],
                (Kind::Garage, "close_cover") => vec![("32", json!(1))],
                (Kind::Cover, "open_cover") => vec![("7C", json!(100))],
                (Kind::Cover, "close_cover") => vec![("7C", json!(0))],
                (Kind::Cover, "set_cover_position") => vec![(
                    "7C",
                    json!(call.f64("position").ok_or("set_cover_position needs position")?.round().clamp(0.0, 100.0)
                        as i64),
                )],
                (Kind::Cover, "stop_cover") if b.chars.contains_key("6F") => vec![("6F", json!(true))],
                (Kind::Cover, "stop_cover") => vec![("7C", json!(link.num(b, "6D").unwrap_or(0.0).round() as i64))],
                (Kind::Fan, "turn_on") => {
                    let mut w = vec![("B0", json!(1))];
                    if let Some(p) = call.f64("percentage") {
                        w.push(("29", json!(p.round().clamp(0.0, 100.0))));
                    }
                    w
                }
                (Kind::Fan, "set_percentage") => {
                    let p = call.f64("percentage").ok_or("set_percentage needs percentage")?;
                    if p <= 0.0 {
                        vec![("B0", json!(0))]
                    } else {
                        vec![("B0", json!(1)), ("29", json!(p.round().clamp(0.0, 100.0)))]
                    }
                }
                (Kind::Fan, "turn_off") => vec![("B0", json!(0))],
                (Kind::Thermostat, "set_hvac_mode") => {
                    let m = match call.str("hvac_mode").ok_or("set_hvac_mode needs hvac_mode")? {
                        "off" => 0,
                        "heat" => 1,
                        "cool" => 2,
                        "heat_cool" | "auto" => 3,
                        other => bail!("unsupported hvac_mode {other}"),
                    };
                    vec![("33", json!(m))]
                }
                (Kind::Thermostat, "turn_off") => vec![("33", json!(0))],
                (Kind::Thermostat, "set_temperature") => {
                    let mut w = vec![];
                    if let Some(m) = call.str("hvac_mode") {
                        let m = match m {
                            "off" => 0,
                            "heat" => 1,
                            "cool" => 2,
                            _ => 3,
                        };
                        w.push(("33", json!(m)));
                    }
                    if let Some(t) = call.f64("temperature") {
                        w.push(("35", json!(t)));
                    }
                    if let (Some(lo), Some(hi)) = (call.f64("target_temp_low"), call.f64("target_temp_high")) {
                        if hi <= lo {
                            bail!("target_temp_high must be above target_temp_low");
                        }
                        w.push(("12", json!(lo)));
                        w.push(("D", json!(hi)));
                    }
                    if w.is_empty() {
                        bail!("set_temperature needs temperature or target_temp_low/high");
                    }
                    w
                }
                _ => return Err(call.unsupported()),
            };
            link.write(i, &writes)?;
        }
        Ok(None)
    }
}

export_plugin!(HomeKit);
