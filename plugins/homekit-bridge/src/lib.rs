//! HomeKit bridge: shows chosen Runewatt entities in Apple Home (and to Siri).
//!
//! Runewatt acts as a HAP-over-IP *accessory* (a bridge with one accessory per
//! entity). The host owns the listening socket (`lan:listen:hap`) and the
//! mDNS announcement (`lan:advertise:mdns:_hap._tcp.local.`), and the
//! bridge's long-term Ed25519 key stays in the host keystore.
//!
//! ```text
//! iPhone -> pair-setup (setup code, SRP-6a server side) -> pair-verify -> encrypted HTTP:
//!   GET /accessories, GET/PUT /characteristics (reads, writes, "ev" subscriptions),
//!   POST /pairings (add / remove / list controllers)
//! Runewatt state_changed -> EVENT/1.0 to subscribed controllers
//! HomeKit write        -> Runewatt service call (light.turn_on, lock.lock, ...)
//! ```

mod hap;
mod model;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use hap::{Cipher, SrpServer, tlv};
use model::Kind;
use runewatt_plugin_sdk::lan::{KeyAlgorithm, Server, TcpConn, advertise_mdns, keystore};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const KEY: &str = "accessory";
const HAP: &str = "_hap._tcp.local.";
const MAX_FAILED_SETUPS: u32 = 100;
const BACKOFF_AFTER: u32 = 10;

/// One entity in the settings' list: its id, what to show it as (`auto` or left out: worked
/// out from the entity) and its name in Apple Home.
#[derive(Deserialize)]
struct Accessory {
    entity: String,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

/// One entity in the list from 0.1: `"entity_id"`, `"entity_id:type"` or
/// `"entity_id:type:Display Name"`, or the object form written by hand.
#[derive(Deserialize)]
#[serde(untagged)]
enum EntityCfg {
    Id(String),
    Full {
        entity_id: String,
        #[serde(rename = "type")]
        kind: Option<String>,
        name: Option<String>,
    },
}

#[derive(Deserialize)]
struct Cfg {
    #[serde(default = "default_name")]
    name: String,
    #[serde(default)]
    accessories: Vec<Accessory>,
    /// From 0.1, still read: an entity in `accessories` takes the place of its line here.
    #[serde(default)]
    entities: Vec<EntityCfg>,
}

/// An entity to show: its id, the type asked for and the name.
type Exposed = (String, Option<String>, Option<String>);

/// `entity_id[:type[:name]]`; empty parts mean "default".
fn parse_entity_spec(spec: &str) -> Exposed {
    let mut parts = spec.splitn(3, ':');
    let id = parts.next().unwrap_or("").trim().to_string();
    let nonempty = |p: Option<&str>| p.map(str::trim).filter(|p| !p.is_empty()).map(String::from);
    let kind = nonempty(parts.next());
    let name = nonempty(parts.next());
    (id, kind, name)
}

/// The entities to show: the older lines first, in their order, then the list. The list wins
/// for an entity in both.
fn exposed(accessories: Vec<Accessory>, entities: Vec<EntityCfg>) -> Vec<Exposed> {
    let nonempty = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let new: Vec<Exposed> = accessories
        .into_iter()
        .map(|a| (a.entity.trim().to_string(), nonempty(a.kind).filter(|k| k != "auto"), nonempty(a.name)))
        .filter(|(id, ..)| !id.is_empty())
        .collect();
    let mut out: Vec<Exposed> = entities
        .into_iter()
        .map(|e| match e {
            EntityCfg::Id(spec) => parse_entity_spec(&spec),
            EntityCfg::Full { entity_id, kind, name } => (entity_id, kind, name),
        })
        .filter(|(id, ..)| !id.is_empty() && !new.iter().any(|n| n.0 == *id))
        .collect();
    out.extend(new);
    out
}

fn default_name() -> String {
    "Runewatt Bridge".into()
}

#[derive(Serialize, Deserialize, Clone)]
struct Pairing {
    ltpk: String,
    admin: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    accessory_id: String,
    setup_code: String,
    setup_id: String,
    pairings: BTreeMap<String, Pairing>,
    aids: BTreeMap<String, u64>,
    #[serde(default)]
    kinds: BTreeMap<String, String>,
    config_hash: String,
    config_number: u32,
    failed_setups: u32,
}

struct Acc {
    aid: u64,
    entity_id: String,
    name: String,
    kind: Kind,
    state: String,
    attrs: Value,
    last_brightness: i64,
}

enum Phase {
    Plain,
    Secure { cipher: Cipher, controller: String },
}

struct Client {
    id: u64,
    conn: TcpConn,
    peer: String,
    raw: Vec<u8>,
    plain: Vec<u8>,
    phase: Phase,
    setup: Option<SrpServer>,
    verify: Option<([u8; 32], [u8; 32], [u8; 32])>, // (shared, our eph pub, their eph pub)
    subs: BTreeSet<(u64, u64)>,
    closing: bool,
}

struct Bridge {
    name: String,
    server: Server,
    saved: Saved,
    ltpk: Vec<u8>,
    accs: BTreeMap<u64, Acc>,
    clients: Vec<Client>,
    next_client: u64,
    /// characteristic -> last value sent in events (to send only changes)
    sent: BTreeMap<(u64, u64), Value>,
    /// (client, aid, iid, value) of the latest write: that client isn't told about its own change.
    last_write: Option<(u64, u64, u64, Value)>,
    setup_busy: Option<u64>,
    backoff_until: u64,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Setup codes HAP forbids.
fn valid_code(digits: &str) -> bool {
    let bad = ["12345678", "87654321"];
    let first = digits.chars().next().unwrap_or('0');
    !(bad.contains(&digits) || digits.chars().all(|c| c == first))
}

fn new_setup_code() -> Result<String> {
    loop {
        let r = hap::random::<4>()?;
        let d = format!("{:08}", u32::from_le_bytes(r) % 100_000_000);
        if valid_code(&d) {
            return Ok(format!("{}-{}-{}", &d[0..3], &d[3..5], &d[5..8]));
        }
    }
}

fn base36(mut n: u64, width: usize) -> String {
    const D: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut out = vec![];
    while n > 0 {
        out.push(D[(n % 36) as usize]);
        n /= 36;
    }
    while out.len() < width {
        out.push(b'0');
    }
    out.reverse();
    String::from_utf8(out).unwrap()
}

fn verify_sig(ltpk: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    let Ok(k) = <[u8; 32]>::try_from(ltpk) else { return false };
    let (Ok(key), Ok(sig)) = (VerifyingKey::from_bytes(&k), Signature::from_slice(sig)) else {
        return false;
    };
    key.verify(msg, &sig).is_ok()
}

impl Bridge {
    fn save(&self) -> Result<()> {
        storage::set_json("bridge", &self.saved)
    }

    fn paired(&self) -> bool {
        !self.saved.pairings.is_empty()
    }

    /// X-HM:// setup payload for the QR code (version 0, category 2 = bridge, IP flag).
    fn setup_uri(&self) -> String {
        let code: u64 = self.saved.setup_code.replace('-', "").parse().unwrap_or(0);
        // bits: version(3) reserved(4) category(8) flags(4) setup code(27)
        let (category, flags_ip) = (2u64, 2u64);
        let p: u64 = (category << 31) | (flags_ip << 27) | (code & 0x7FF_FFFF);
        format!("X-HM://{}{}", base36(p, 9), self.saved.setup_id)
    }

    fn announce(&self) -> Result<()> {
        let sh = hap::sha512(&[self.saved.setup_id.as_bytes(), self.saved.accessory_id.as_bytes()]);
        let sh = runewatt_plugin_sdk::util::base64_encode(&sh[..4]);
        let suffix: String = self.saved.accessory_id.replace(':', "")[8..].to_string();
        advertise_mdns(
            HAP,
            &format!("{} {suffix}", self.name),
            self.server.port(),
            &[
                ("c#", self.saved.config_number.to_string()),
                ("ff", "0".into()),
                ("id", self.saved.accessory_id.clone()),
                ("md", "Runewatt Bridge".into()),
                ("pv", "1.1".into()),
                ("s#", "1".into()),
                ("sf", if self.paired() { "0" } else { "1" }.into()),
                ("ci", "2".into()),
                ("sh", sh),
            ],
        )
    }

    fn refresh(&mut self, aid: u64) {
        let Some(a) = self.accs.get_mut(&aid) else { return };
        if let Ok(Some(s)) = runewatt_plugin_sdk::entity::get_state(&a.entity_id) {
            a.state = s.state;
            a.attrs = runewatt_plugin_sdk::serde_json::from_str(&s.attributes).unwrap_or(json!({}));
            if let Some(b) = a.attrs["brightness"].as_f64() {
                a.last_brightness = (b / 255.0 * 100.0).round() as i64;
            }
        }
    }

    fn char_value(&self, aid: u64, iid: u64) -> Option<Value> {
        if aid == 1 {
            return match iid {
                3 => Some(json!("Runewatt")),
                4 => Some(json!("Runewatt Bridge")),
                5 => Some(json!(self.name)),
                6 => Some(json!(self.saved.accessory_id)),
                7 => Some(json!("0.1.0")),
                9 => Some(json!("1.1.0")),
                _ => None,
            };
        }
        let a = self.accs.get(&aid)?;
        match iid {
            3 => Some(json!("Runewatt")),
            4 => Some(json!(a.entity_id.split('.').next().unwrap_or(""))),
            5 => Some(json!(a.name)),
            6 => Some(json!(a.entity_id)),
            7 => Some(json!("0.1.0")),
            _ if a.kind.chars().iter().any(|c| c.0 == iid) => {
                Some(model::value(a.kind, iid, &a.state, &a.attrs, a.last_brightness))
            }
            _ => None,
        }
    }

    fn info_service(&self, _aid: u64, name: &str, serial: &str, model: &str) -> Value {
        let s = |iid: u64, ty: &str, v: &str| json!({ "iid": iid, "type": ty, "perms": ["pr"], "format": "string", "value": v });
        json!({ "iid": 1, "type": "3E", "characteristics": [
            { "iid": 2, "type": "14", "perms": ["pw"], "format": "bool" },
            s(3, "20", "Runewatt"), s(4, "21", model), s(5, "23", name), s(6, "30", serial), s(7, "52", "0.1.0"),
        ] })
    }

    fn database(&self) -> Value {
        let mut accs = vec![json!({ "aid": 1, "services": [
            self.info_service(1, &self.name, &self.saved.accessory_id, "Runewatt Bridge"),
            { "iid": 8, "type": "A2", "characteristics": [{ "iid": 9, "type": "37", "perms": ["pr"], "format": "string", "value": "1.1.0" }] },
        ]})];
        for a in self.accs.values() {
            let chars: Vec<Value> = a
                .kind
                .chars()
                .into_iter()
                .map(|(iid, ty, perms, format, meta)| {
                    let mut c = json!({ "iid": iid, "type": ty, "perms": perms, "format": format, "value": model::value(a.kind, iid, &a.state, &a.attrs, a.last_brightness) });
                    for (k, v) in meta.as_object().into_iter().flatten() {
                        c[k] = v.clone();
                    }
                    c
                })
                .collect();
            accs.push(json!({ "aid": a.aid, "services": [
                self.info_service(a.aid, &a.name, &a.entity_id, a.entity_id.split('.').next().unwrap_or("")),
                { "iid": 8, "type": a.kind.service(), "primary": true, "characteristics": chars },
            ]}));
        }
        json!({ "accessories": accs })
    }

    // ---- pairing -----------------------------------------------------------

    fn pair_setup(&mut self, ci: usize, body: &[u8]) -> Result<Vec<u8>> {
        let req = tlv::decode(body);
        let st = tlv::state(&req);
        let now = timers::now_ms();
        let cid = self.clients[ci].id;
        match st {
            1 => {
                if self.paired() {
                    return Ok(hap::tlv_response(&[(tlv::STATE, &[2]), (tlv::ERROR, &[tlv::ERR_UNAVAILABLE])]));
                }
                if self.saved.failed_setups >= MAX_FAILED_SETUPS {
                    return Ok(hap::tlv_response(&[(tlv::STATE, &[2]), (tlv::ERROR, &[tlv::ERR_MAX_TRIES])]));
                }
                if now < self.backoff_until {
                    return Ok(hap::tlv_response(&[(tlv::STATE, &[2]), (tlv::ERROR, &[tlv::ERR_BACKOFF])]));
                }
                if self.setup_busy.is_some_and(|b| b != cid && self.clients.iter().any(|c| c.id == b)) {
                    return Ok(hap::tlv_response(&[(tlv::STATE, &[2]), (tlv::ERROR, &[tlv::ERR_BUSY])]));
                }
                let srp = SrpServer::new(&self.saved.setup_code)?;
                let resp =
                    hap::tlv_response(&[(tlv::STATE, &[2]), (tlv::SALT, srp.salt()), (tlv::PUBLIC_KEY, &srp.b_pub)]);
                self.clients[ci].setup = Some(srp);
                self.setup_busy = Some(cid);
                Ok(resp)
            }
            3 => {
                let (Some(a), Some(m1)) = (tlv::get(&req, tlv::PUBLIC_KEY), tlv::get(&req, tlv::PROOF)) else {
                    return Ok(hap::tlv_response(&[(tlv::STATE, &[4]), (tlv::ERROR, &[tlv::ERR_AUTH])]));
                };
                let Some(srp) = self.clients[ci].setup.as_mut() else {
                    return Ok(hap::tlv_response(&[(tlv::STATE, &[4]), (tlv::ERROR, &[tlv::ERR_AUTH])]));
                };
                match srp.verify(a, m1) {
                    Some(m2) => Ok(hap::tlv_response(&[(tlv::STATE, &[4]), (tlv::PROOF, &m2)])),
                    None => {
                        self.saved.failed_setups += 1;
                        if self.saved.failed_setups.is_multiple_of(BACKOFF_AFTER) {
                            self.backoff_until = now + 60_000;
                        }
                        self.save()?;
                        self.clients[ci].setup = None;
                        self.setup_busy = None;
                        warn!(
                            "HomeKit pairing attempt from {} with a wrong setup code ({} failed)",
                            self.clients[ci].peer, self.saved.failed_setups
                        );
                        Ok(hap::tlv_response(&[(tlv::STATE, &[4]), (tlv::ERROR, &[tlv::ERR_AUTH])]))
                    }
                }
            }
            5 => {
                let fail = || hap::tlv_response(&[(tlv::STATE, &[6]), (tlv::ERROR, &[tlv::ERR_AUTH])]);
                let Some(k) = self.clients[ci].setup.as_ref().and_then(|s| s.key.clone()) else {
                    return Ok(fail());
                };
                let enc = hap::hkdf(&k, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
                let Some(plain) = tlv::get(&req, tlv::ENCRYPTED).and_then(|e| hap::open_label(&enc, "PS-Msg05", e))
                else {
                    return Ok(fail());
                };
                let sub = tlv::decode(&plain);
                let (Some(id), Some(ltpk), Some(sig)) =
                    (tlv::get(&sub, tlv::IDENTIFIER), tlv::get(&sub, tlv::PUBLIC_KEY), tlv::get(&sub, tlv::SIGNATURE))
                else {
                    return Ok(fail());
                };
                let mut info =
                    hap::hkdf(&k, "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info").to_vec();
                info.extend(id);
                info.extend(ltpk);
                if !verify_sig(ltpk, &info, sig) {
                    return Ok(fail());
                }
                let controller = String::from_utf8_lossy(id).to_string();
                self.saved.pairings.insert(controller.clone(), Pairing { ltpk: hex(ltpk), admin: true });
                self.saved.failed_setups = 0;
                self.save()?;
                let mut info =
                    hap::hkdf(&k, "Pair-Setup-Accessory-Sign-Salt", "Pair-Setup-Accessory-Sign-Info").to_vec();
                info.extend(self.saved.accessory_id.as_bytes());
                info.extend(&self.ltpk);
                let sig = keystore::sign(KEY, &info)?;
                let sub = tlv::encode(&[
                    (tlv::IDENTIFIER, self.saved.accessory_id.as_bytes()),
                    (tlv::PUBLIC_KEY, &self.ltpk),
                    (tlv::SIGNATURE, &sig),
                ]);
                let sealed = hap::seal_label(&enc, "PS-Msg06", &sub)?;
                self.clients[ci].setup = None;
                self.setup_busy = None;
                info!("paired with HomeKit controller {controller} from {}", self.clients[ci].peer);
                events::fire("homekit_bridge_paired", &json!({ "controller": controller }))?;
                self.announce()?;
                Ok(hap::tlv_response(&[(tlv::STATE, &[6]), (tlv::ENCRYPTED, &sealed)]))
            }
            _ => Ok(hap::tlv_response(&[(tlv::STATE, &[st.wrapping_add(1)]), (tlv::ERROR, &[tlv::ERR_AUTH])])),
        }
    }

    fn pair_verify(&mut self, ci: usize, body: &[u8]) -> Result<Vec<u8>> {
        let req = tlv::decode(body);
        match tlv::state(&req) {
            1 => {
                let Some(theirs) = tlv::get(&req, tlv::PUBLIC_KEY).and_then(|k| <[u8; 32]>::try_from(k).ok()) else {
                    return Ok(hap::tlv_response(&[(tlv::STATE, &[2]), (tlv::ERROR, &[tlv::ERR_AUTH])]));
                };
                let secret = x25519_dalek::StaticSecret::from(hap::random::<32>()?);
                let ours = x25519_dalek::PublicKey::from(&secret).to_bytes();
                let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(theirs)).to_bytes();
                let mut info = ours.to_vec();
                info.extend(self.saved.accessory_id.as_bytes());
                info.extend(theirs);
                let sig = keystore::sign(KEY, &info)?;
                let key = hap::hkdf(&shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
                let sub = tlv::encode(&[(tlv::IDENTIFIER, self.saved.accessory_id.as_bytes()), (tlv::SIGNATURE, &sig)]);
                let sealed = hap::seal_label(&key, "PV-Msg02", &sub)?;
                self.clients[ci].verify = Some((shared, ours, theirs));
                Ok(hap::tlv_response(&[(tlv::STATE, &[2]), (tlv::PUBLIC_KEY, &ours), (tlv::ENCRYPTED, &sealed)]))
            }
            3 => {
                let fail = || hap::tlv_response(&[(tlv::STATE, &[4]), (tlv::ERROR, &[tlv::ERR_AUTH])]);
                let Some((shared, ours, theirs)) = self.clients[ci].verify.take() else {
                    return Ok(fail());
                };
                let key = hap::hkdf(&shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
                let Some(plain) = tlv::get(&req, tlv::ENCRYPTED).and_then(|e| hap::open_label(&key, "PV-Msg03", e))
                else {
                    return Ok(fail());
                };
                let sub = tlv::decode(&plain);
                let (Some(id), Some(sig)) = (tlv::get(&sub, tlv::IDENTIFIER), tlv::get(&sub, tlv::SIGNATURE)) else {
                    return Ok(fail());
                };
                let controller = String::from_utf8_lossy(id).to_string();
                let Some(ltpk) = self.saved.pairings.get(&controller).and_then(|p| unhex(&p.ltpk)) else {
                    warn!("pair-verify from {} by an unknown controller", self.clients[ci].peer);
                    return Ok(fail());
                };
                let mut info = theirs.to_vec();
                info.extend(id);
                info.extend(ours);
                if !verify_sig(&ltpk, &info, sig) {
                    return Ok(fail());
                }
                // The M4 reply goes out in plaintext; everything after is encrypted.
                self.clients[ci].phase = Phase::Secure { cipher: Cipher::new(&shared), controller };
                Ok(hap::tlv_response(&[(tlv::STATE, &[4])]))
            }
            s => Ok(hap::tlv_response(&[(tlv::STATE, &[s.wrapping_add(1)]), (tlv::ERROR, &[tlv::ERR_AUTH])])),
        }
    }

    fn pairings(&mut self, ci: usize, body: &[u8]) -> Result<Vec<u8>> {
        let Phase::Secure { controller, .. } = &self.clients[ci].phase else { unreachable!() };
        let me = controller.clone();
        let req = tlv::decode(body);
        let err = |e: u8| hap::tlv_response(&[(tlv::STATE, &[2]), (tlv::ERROR, &[e])]);
        if !self.saved.pairings.get(&me).is_some_and(|p| p.admin) {
            return Ok(err(tlv::ERR_AUTH));
        }
        match tlv::get(&req, tlv::METHOD).and_then(|m| m.first().copied()) {
            Some(3) => {
                let (Some(id), Some(ltpk)) = (tlv::get(&req, tlv::IDENTIFIER), tlv::get(&req, tlv::PUBLIC_KEY)) else {
                    return Ok(err(tlv::ERR_AUTH));
                };
                let admin = tlv::get(&req, tlv::PERMISSIONS).and_then(|p| p.first().copied()) == Some(1);
                let id = String::from_utf8_lossy(id).to_string();
                if !self.saved.pairings.contains_key(&id) && self.saved.pairings.len() >= 16 {
                    return Ok(err(tlv::ERR_MAX_PEERS));
                }
                info!("HomeKit controller {me} added controller {id}{}", if admin { " (admin)" } else { "" });
                self.saved.pairings.insert(id, Pairing { ltpk: hex(ltpk), admin });
                self.save()?;
                Ok(hap::tlv_response(&[(tlv::STATE, &[2])]))
            }
            Some(4) => {
                let Some(id) = tlv::get(&req, tlv::IDENTIFIER) else {
                    return Ok(err(tlv::ERR_AUTH));
                };
                let id = String::from_utf8_lossy(id).to_string();
                self.saved.pairings.remove(&id);
                // No admin left: forget everyone and become pairable again.
                if !self.saved.pairings.values().any(|p| p.admin) {
                    self.saved.pairings.clear();
                }
                self.save()?;
                info!("HomeKit pairing {id} removed");
                let mine = self.clients[ci].id;
                let pairings = &self.saved.pairings;
                for c in &mut self.clients {
                    if let Phase::Secure { controller, .. } = &c.phase
                        && !pairings.contains_key(controller)
                        && c.id != mine
                    {
                        c.closing = true;
                    }
                }
                if !self.paired() {
                    self.clients[ci].closing = true;
                    events::fire("homekit_bridge_unpaired", &json!({}))?;
                }
                self.announce()?;
                Ok(hap::tlv_response(&[(tlv::STATE, &[2])]))
            }
            Some(5) => {
                let mut items: Vec<(u8, Vec<u8>)> = vec![(tlv::STATE, vec![2])];
                for (i, (id, p)) in self.saved.pairings.iter().enumerate() {
                    if i > 0 {
                        items.push((tlv::SEPARATOR, vec![]));
                    }
                    items.push((tlv::IDENTIFIER, id.as_bytes().to_vec()));
                    items.push((tlv::PUBLIC_KEY, unhex(&p.ltpk).unwrap_or_default()));
                    items.push((tlv::PERMISSIONS, vec![p.admin as u8]));
                }
                let refs: Vec<(u8, &[u8])> = items.iter().map(|(t, v)| (*t, v.as_slice())).collect();
                Ok(hap::tlv_response(&refs))
            }
            _ => Ok(err(tlv::ERR_AUTH)),
        }
    }

    // ---- characteristics ---------------------------------------------------

    fn get_characteristics(&self, query: &str) -> Vec<u8> {
        let ids = query.split('&').find_map(|p| p.strip_prefix("id=")).unwrap_or("");
        let mut out = vec![];
        let mut ok = true;
        for pair in ids.split(',') {
            let Some((a, i)) = pair.split_once('.') else { continue };
            let (aid, iid) = (a.parse().unwrap_or(0), i.parse().unwrap_or(0));
            match self.char_value(aid, iid) {
                Some(v) => out.push(json!({ "aid": aid, "iid": iid, "value": v })),
                None => {
                    ok = false;
                    out.push(json!({ "aid": aid, "iid": iid, "status": -70409 }));
                }
            }
        }
        let body = json!({ "characteristics": out }).to_string();
        hap::response(if ok { "200 OK" } else { "207 Multi-Status" }, "application/hap+json", body.as_bytes())
    }

    fn put_characteristics(&mut self, ci: usize, body: &[u8]) -> Result<Vec<u8>> {
        let v: Value = runewatt_plugin_sdk::serde_json::from_slice(body).unwrap_or(Value::Null);
        let cid = self.clients[ci].id;
        let mut statuses = vec![];
        let mut writes: BTreeMap<u64, Vec<(u64, Value)>> = BTreeMap::new();
        for c in v["characteristics"].as_array().into_iter().flatten() {
            let (aid, iid) = (c["aid"].as_u64().unwrap_or(0), c["iid"].as_u64().unwrap_or(0));
            if self.char_value(aid, iid).is_none() && iid != 2 {
                statuses.push((aid, iid, -70409));
                continue;
            }
            if let Some(ev) = c["ev"].as_bool() {
                let notifiable = self
                    .accs
                    .get(&aid)
                    .is_some_and(|a| a.kind.chars().iter().any(|x| x.0 == iid && x.2.contains(&"ev")));
                if !notifiable {
                    statuses.push((aid, iid, -70406));
                    continue;
                }
                let subs = &mut self.clients[ci].subs;
                if ev {
                    subs.insert((aid, iid));
                } else {
                    subs.remove(&(aid, iid));
                }
            }
            if let Some(val) = c.get("value") {
                if iid == 2 {
                    info!("HomeKit identify for accessory {aid}");
                    continue;
                }
                writes.entry(aid).or_default().push((iid, val.clone()));
            }
            statuses.push((aid, iid, 0));
        }
        for (aid, ws) in writes {
            let Some(a) = self.accs.get(&aid) else { continue };
            match model::calls(a.kind, &a.entity_id, &a.attrs, &ws) {
                Ok(calls) => {
                    let target = a.entity_id.clone();
                    for (domain, service, data) in calls {
                        if let Err(e) = services::call(&domain, &service, &[&target], &data, false) {
                            warn!("{domain}.{service} for {target} failed: {e}");
                            for s in statuses.iter_mut().filter(|s| s.0 == aid) {
                                s.2 = -70402;
                            }
                        }
                    }
                    if let Some((iid, val)) = ws.last() {
                        self.last_write = Some((cid, aid, *iid, val.clone()));
                    }
                }
                Err(iid) => {
                    for s in statuses.iter_mut().filter(|s| s.0 == aid && s.1 == iid) {
                        s.2 = -70404;
                    }
                }
            }
        }
        if statuses.iter().all(|s| s.2 == 0) {
            return Ok(hap::response("204 No Content", "", &[]));
        }
        let list: Vec<Value> = statuses.iter().map(|(a, i, s)| json!({ "aid": a, "iid": i, "status": s })).collect();
        Ok(hap::response(
            "207 Multi-Status",
            "application/hap+json",
            json!({ "characteristics": list }).to_string().as_bytes(),
        ))
    }

    // ---- connections -------------------------------------------------------

    fn handle(&mut self, ci: usize, r: hap::Request) -> Result<Vec<u8>> {
        let secure = matches!(self.clients[ci].phase, Phase::Secure { .. });
        Ok(match (r.method.as_str(), r.path.as_str(), secure) {
            ("POST", "/pair-setup", false) => self.pair_setup(ci, &r.body)?,
            ("POST", "/pair-verify", false) => self.pair_verify(ci, &r.body)?,
            ("GET", "/accessories", true) => {
                for aid in self.accs.keys().copied().collect::<Vec<_>>() {
                    self.refresh(aid);
                }
                hap::response("200 OK", "application/hap+json", self.database().to_string().as_bytes())
            }
            ("GET", "/characteristics", true) => self.get_characteristics(&r.query),
            ("PUT", "/characteristics", true) => self.put_characteristics(ci, &r.body)?,
            ("POST", "/pairings", true) => self.pairings(ci, &r.body)?,
            (_, _, false) => {
                hap::response("470 Connection Authorization Required", "application/hap+json", b"{\"status\":-70401}")
            }
            _ => hap::response("404 Not Found", "application/hap+json", b"{}"),
        })
    }

    fn send(&mut self, ci: usize, bytes: &[u8]) {
        let c = &mut self.clients[ci];
        let out = match &mut c.phase {
            Phase::Secure { cipher, .. } => cipher.seal(bytes),
            Phase::Plain => bytes.to_vec(),
        };
        if c.conn.write(&out).is_err() {
            c.closing = true;
        }
    }

    fn service_client(&mut self, ci: usize) {
        loop {
            match self.clients[ci].conn.read(64 * 1024, Duration::from_millis(0)) {
                Ok(b) if b.is_empty() => break,
                Ok(b) => self.clients[ci].raw.extend(b),
                Err(_) => {
                    self.clients[ci].closing = true;
                    break;
                }
            }
        }
        loop {
            // Plaintext until pair-verify finishes; then decrypt frames first.
            let c = &mut self.clients[ci];
            if let Phase::Secure { cipher, .. } = &mut c.phase {
                match cipher.open(&mut c.raw) {
                    Ok(p) => c.plain.extend(p),
                    Err(()) => {
                        c.closing = true;
                        return;
                    }
                }
            } else {
                let raw = std::mem::take(&mut c.raw);
                c.plain.extend(raw);
            }
            let req = match hap::take_request(&mut self.clients[ci].plain) {
                Ok(Some(r)) => r,
                Ok(None) => break,
                Err(()) => {
                    self.clients[ci].closing = true;
                    return;
                }
            };
            let was_plain = matches!(self.clients[ci].phase, Phase::Plain);
            let resp = match self.handle(ci, req) {
                Ok(r) => r,
                Err(e) => {
                    warn!("HomeKit request failed: {e}");
                    hap::response("500 Internal Server Error", "application/hap+json", b"{}")
                }
            };
            if was_plain && matches!(self.clients[ci].phase, Phase::Secure { .. }) {
                // pair-verify M4: plaintext, then switch; leftover bytes are ciphertext.
                let c = &mut self.clients[ci];
                if c.conn.write(&resp).is_err() {
                    c.closing = true;
                }
                let rest = std::mem::take(&mut c.plain);
                c.raw.splice(0..0, rest);
            } else {
                self.send(ci, &resp);
            }
        }
    }

    fn notify(&mut self, aid: u64) {
        let Some(a) = self.accs.get(&aid) else { return };
        let mut changed = vec![];
        for (iid, _, perms, _, _) in a.kind.chars() {
            if !perms.contains(&"ev") {
                continue;
            }
            let v = model::value(a.kind, iid, &a.state, &a.attrs, a.last_brightness);
            if self.sent.get(&(aid, iid)) != Some(&v) {
                self.sent.insert((aid, iid), v.clone());
                changed.push((iid, v));
            }
        }
        for ci in 0..self.clients.len() {
            let list: Vec<Value> = changed
                .iter()
                .filter(|(iid, v)| {
                    self.clients[ci].subs.contains(&(aid, *iid))
                        && self.last_write.as_ref() != Some(&(self.clients[ci].id, aid, *iid, v.clone()))
                })
                .map(|(iid, v)| json!({ "aid": aid, "iid": iid, "value": v }))
                .collect();
            if !list.is_empty() {
                let body = json!({ "characteristics": list }).to_string();
                self.send(ci, &hap::event(body.as_bytes()));
            }
        }
    }
}

impl Plugin for Bridge {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("homekit_bridge", "pairing_info")
            .description("The setup code and QR payload to add Runewatt in the Home app.")
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("homekit_bridge", "reset_pairings")
            .description("Forget every paired Apple device and become pairable again.")
            .register()?;

        let mut saved: Saved = storage::get_json("bridge")?.unwrap_or_default();
        if saved.accessory_id.is_empty() || keystore::public_key(KEY).is_err() {
            keystore::generate(KEY, KeyAlgorithm::Ed25519)?;
            let id = hap::random::<6>()?;
            saved.accessory_id = id.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
            saved.setup_code = new_setup_code()?;
            let sid = hap::random::<4>()?;
            saved.setup_id = sid.iter().map(|b| (b'A' + b % 26) as char).collect();
            saved.pairings.clear();
            saved.config_number = 1;
        }
        let ltpk = keystore::public_key(KEY)?;

        // Accessories: stable aids per entity (Apple Home keeps rooms/scenes by aid).
        let mut accs = BTreeMap::new();
        let mut next_aid = saved.aids.values().copied().max().unwrap_or(1).max(1) + 1;
        let mut ids = vec![];
        for (entity_id, kind, name) in exposed(cfg.accessories, cfg.entities) {
            let st = runewatt_plugin_sdk::entity::get_state(&entity_id)?;
            let attrs: Value = st
                .as_ref()
                .map(|s| runewatt_plugin_sdk::serde_json::from_str(&s.attributes).unwrap_or(json!({})))
                .unwrap_or(json!({}));
            let kind = match kind.as_deref().map(Kind::parse) {
                Some(Some(k)) => Some(k),
                Some(None) => {
                    warn!("{entity_id}: unknown type, guessing");
                    Kind::guess(&entity_id, &attrs)
                }
                None => {
                    Kind::guess(&entity_id, &attrs).or_else(|| saved.kinds.get(&entity_id).and_then(|k| Kind::parse(k)))
                }
            };
            if st.is_none() {
                warn!("{entity_id} doesn't exist (yet); showing it as unavailable");
            }
            let Some(kind) = kind else {
                warn!("{entity_id}: no HomeKit equivalent; set \"type\" to expose it");
                continue;
            };
            let aid = *saved.aids.entry(entity_id.clone()).or_insert_with(|| {
                next_aid += 1;
                next_aid - 1
            });
            let name = name
                .or_else(|| attrs["friendly_name"].as_str().map(String::from))
                .unwrap_or_else(|| entity_id.split('.').nth(1).unwrap_or(&entity_id).replace('_', " "));
            let name = name
                .split_whitespace()
                .map(|w| {
                    let mut c = w.chars();
                    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" ");
            ids.push(format!("{entity_id}:{kind:?}"));
            saved.kinds.insert(entity_id.clone(), kind.name().to_string());
            accs.insert(
                aid,
                Acc {
                    aid,
                    entity_id,
                    name,
                    kind,
                    state: st.as_ref().map(|s| s.state.clone()).unwrap_or_else(|| "unavailable".into()),
                    attrs,
                    last_brightness: 100,
                },
            );
        }
        if accs.len() > 149 {
            bail!("HomeKit bridges hold at most 149 accessories");
        }
        // Bump c# when the accessory set changes so iOS refetches it.
        let hash = hex(&hap::sha512(&[ids.join(",").as_bytes()])[..8]);
        if saved.config_hash != hash {
            if !saved.config_hash.is_empty() {
                saved.config_number = saved.config_number % 65535 + 1;
            }
            saved.config_hash = hash;
        }
        let server = Server::open("hap")?;
        events::subscribe("state_changed")?;
        let me = Bridge {
            name: cfg.name,
            server,
            saved,
            ltpk,
            accs,
            clients: vec![],
            next_client: 1,
            sent: BTreeMap::new(),
            last_write: None,
            setup_busy: None,
            backoff_until: 0,
        };
        me.save()?;
        me.announce()?;
        info!(
            "HomeKit bridge \"{}\" on port {} with {} accessories; {}",
            me.name,
            me.server.port(),
            me.accs.len(),
            if me.paired() {
                format!("paired with {} controller(s)", me.saved.pairings.len())
            } else {
                format!("not paired yet: setup code {}", me.saved.setup_code)
            }
        );
        // Readiness events answer requests immediately; the timer is a fallback.
        timers::every("poll", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.serve()
    }

    fn on_event(&mut self, ev: Event) -> Result<()> {
        if ev.event_type == runewatt_plugin_sdk::lan::READY_EVENT {
            return self.serve();
        }
        self.on_state_changed(ev)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        self.service_call(call)
    }
}

impl Bridge {
    /// Accept new connections and answer whatever requests have arrived.
    fn serve(&mut self) -> Result<()> {
        while let Some((conn, peer)) = self.server.accept(Duration::from_millis(0))? {
            if self.clients.len() >= 16 {
                warn!("too many HomeKit connections; refusing {peer}");
                continue;
            }
            let id = self.next_client;
            self.next_client += 1;
            self.clients.push(Client {
                id,
                conn,
                peer,
                raw: vec![],
                plain: vec![],
                phase: Phase::Plain,
                setup: None,
                verify: None,
                subs: BTreeSet::new(),
                closing: false,
            });
        }
        for ci in 0..self.clients.len() {
            self.service_client(ci);
        }
        if let Some(b) = self.setup_busy
            && self.clients.iter().any(|c| c.id == b && c.closing)
        {
            self.setup_busy = None;
        }
        self.clients.retain(|c| !c.closing);
        Ok(())
    }

    fn on_state_changed(&mut self, ev: Event) -> Result<()> {
        if ev.event_type != "state_changed" {
            return Ok(());
        }
        let Some(id) = ev.data["entity_id"].as_str() else { return Ok(()) };
        let Some(aid) = self.accs.values().find(|a| a.entity_id == id).map(|a| a.aid) else {
            return Ok(());
        };
        let new = &ev.data["new_state"];
        if let Some(a) = self.accs.get_mut(&aid) {
            a.state = new["state"].as_str().unwrap_or("unavailable").to_string();
            a.attrs = new["attributes"].clone();
            if let Some(b) = a.attrs["brightness"].as_f64() {
                a.last_brightness = (b / 255.0 * 100.0).round() as i64;
            }
        }
        self.notify(aid);
        Ok(())
    }

    fn service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("homekit_bridge", "pairing_info") {
            return Ok(Some(json!({
                "setup_code": self.saved.setup_code,
                "setup_uri": self.setup_uri(),
                "accessory_id": self.saved.accessory_id,
                "paired": self.paired(),
                "controllers": self.saved.pairings.len(),
                "port": self.server.port(),
                "accessories": self.accs.len(),
            })));
        }
        if call.is("homekit_bridge", "reset_pairings") {
            self.saved.pairings.clear();
            self.saved.failed_setups = 0;
            self.save()?;
            for c in &mut self.clients {
                c.closing = true;
            }
            self.announce()?;
            info!("HomeKit pairings reset; setup code {}", self.saved.setup_code);
            return Ok(None);
        }
        Err(call.unsupported())
    }
}

export_plugin!(Bridge);

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(v: Value) -> Cfg {
        runewatt_plugin_sdk::serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_list_and_the_older_lines_together() {
        let c = cfg(json!({
            "accessories": [
                { "entity": "switch.coffee", "type": "switch", "name": "Espresso" },
                { "entity": "light.porch", "type": "auto" },
                { "entity": "fan.attic", "name": " " }
            ],
            "entities": ["lock.front_door", "switch.coffee:outlet:Coffee Maker", "cover.garage::Garage"]
        }));
        let s = |x: &str| Some(x.to_string());
        assert_eq!(
            exposed(c.accessories, c.entities),
            vec![
                ("lock.front_door".into(), None, None),
                ("cover.garage".into(), None, s("Garage")),
                ("switch.coffee".into(), s("switch"), s("Espresso")),
                ("light.porch".into(), None, None),
                ("fan.attic".into(), None, None),
            ]
        );
        // Settings from 0.1 alone read as they did.
        let c = cfg(json!({ "entities": ["switch.coffee:outlet:Coffee Maker", "light.kitchen"] }));
        assert_eq!(
            exposed(c.accessories, c.entities),
            vec![("switch.coffee".into(), s("outlet"), s("Coffee Maker")), ("light.kitchen".into(), None, None)]
        );
        assert!(exposed(cfg(json!({})).accessories, vec![]).is_empty());
    }
}
