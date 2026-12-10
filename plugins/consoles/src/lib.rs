//! Game consoles and Steam on the local network, as media players.
//!
//! Every poll sends the three discovery requests of `runewatt-consoles` (PlayStation DDP on
//! UDP 987 and 9302, Xbox SmartGlass on 5050, Steam in-home streaming on 27036) to the
//! broadcast address and to any addresses typed in, and reads the answers:
//!
//! - a PlayStation answers when on (`on`, or `playing` with the game's name) and in rest mode
//!   (`standby`);
//! - an Xbox answers while on, with its Live ID, which wakes it from instant-on standby
//!   (`media_player.turn_on`);
//! - every running Steam client answers: a Steam Deck, or a PC (`playing` while a game runs).
//!
//! Something that stops answering is `off` after a few polls. Consoles found once are kept, so
//! they come back as `off` after a restart.

use runewatt_consoles::{self as rc, Console};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

const ANSWER: Duration = Duration::from_millis(1500);
/// Polls in a row something can miss before it shows as off.
const MISSES: u32 = 3;
const STORE: &str = "consoles";
/// The most consoles and PCs kept.
const MAX_KEPT: usize = 64;
/// `media_player` supported features.
const TURN_ON: u32 = 128;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    /// PCs running Steam, not only Steam Decks.
    #[serde(default = "yes")]
    steam_pcs: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    30
}

/// What's kept of a console between restarts.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Kept {
    key: String,
    platform: String,
    model: String,
    name: String,
    address: String,
    /// Xbox: its Live ID, for turning it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    live_id: Option<String>,
}

struct Known {
    kept: Kept,
    entity: Entity,
    misses: u32,
}

struct Consoles {
    sock: UdpSocket,
    cfg: Cfg,
    known: BTreeMap<String, Known>,
}

/// The same console on every poll: PlayStation host id, Xbox Live ID, Steam host name (its
/// instance id changes each time Steam starts), else the address.
fn key_of(c: &Console) -> String {
    let own = match c.platform {
        "steam" => c.name.clone(),
        _ => c.id.clone(),
    };
    let own = own.unwrap_or_else(|| c.address.to_string());
    let safe: String =
        own.chars().map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_lowercase() } else { '_' }).take(64).collect();
    format!("{}_{safe}", c.platform)
}

fn manufacturer(platform: &str, model: &str) -> Option<&'static str> {
    match platform {
        "playstation" => Some("Sony"),
        "xbox" => Some("Microsoft"),
        _ if model == "Steam Deck" => Some("Valve"),
        _ => None,
    }
}

/// The media player's state and attributes for what a console said.
fn state_of(c: &Console) -> (&'static str, Value) {
    let mut a = json!({ "model": c.model, "address": c.address.to_string() });
    if let Some(v) = &c.version {
        a["version"] = json!(v);
    }
    if c.platform == "steam" {
        a["locked"] = json!(c.locked);
        if let Some(u) = c.users {
            a["users"] = json!(u);
        }
    }
    let state = match (c.state, c.in_game) {
        ("standby", _) => "standby",
        (_, true) => "playing",
        _ => "on",
    };
    if state == "playing" {
        a["media_content_type"] = json!("game");
        if let Some(g) = &c.playing {
            a["media_title"] = json!(g);
            a["app_name"] = json!(g);
        }
    }
    (state, a)
}

impl Consoles {
    fn save(&self) {
        let kept: Vec<&Kept> = self.known.values().map(|k| &k.kept).collect();
        if let Err(e) = storage::set_json(STORE, &kept) {
            warn!("couldn't keep the consoles: {e}");
        }
    }

    fn register(kept: &Kept, state: &str, attrs: Value) -> Result<Entity> {
        let mut dev = DeviceInfo::new(format!("consoles:{}", kept.key), &kept.name).model(&kept.model);
        // A PC running Steam is anyone's make.
        if let Some(m) = manufacturer(&kept.platform, &kept.model) {
            dev = dev.manufacturer(m);
        }
        let features = if kept.live_id.is_some() { TURN_ON } else { 0 };
        let icon = match kept.platform.as_str() {
            "playstation" => "mdi:sony-playstation",
            "xbox" => "mdi:microsoft-xbox",
            _ => "mdi:steam",
        };
        Entity::register(
            EntityDescription::new("media_player", &kept.key)
                .name(&kept.name)
                .icon(icon)
                .features(features)
                .device(&dev),
            state,
            attrs,
        )
    }

    /// Ask everything around once and gather what answered.
    fn ask(&self) -> Vec<Console> {
        let ps = rc::ps_search();
        let xbox = rc::xbox_search();
        let steam = rc::steam_search(u64::from(timers::now_ms() as u32) | 1);
        let packets: [(&[u8], u16); 4] =
            [(&ps, rc::PS_PORTS[0]), (&ps, rc::PS_PORTS[1]), (&xbox, rc::XBOX_PORT), (&steam, rc::STEAM_PORT)];
        for (data, port) in packets {
            if self.cfg.discover
                && let Err(e) = self.sock.broadcast(port, data)
            {
                warn!("couldn't ask on port {port}: {e}");
            }
            for h in self.cfg.hosts.iter().filter(|h| !h.trim().is_empty()) {
                let _ = self.sock.send_to(h.trim(), port, data);
            }
        }
        let mut out: Vec<Console> = Vec::new();
        for d in self.sock.collect(ANSWER, 4096) {
            let Ok(ip) = d.address.parse::<Ipv4Addr>() else { continue };
            let Some(c) = rc::parse(ip, d.port, &d.data) else { continue };
            if c.platform == "steam" && c.model != "Steam Deck" && !self.cfg.steam_pcs {
                continue;
            }
            if !out.iter().any(|o| o.address == c.address && o.platform == c.platform) {
                out.push(c);
            }
        }
        out
    }

    fn poll(&mut self) -> Result<()> {
        let heard = self.ask();
        let mut seen = Vec::new();
        let mut changed = false;
        for c in heard {
            let key = key_of(&c);
            let (state, attrs) = state_of(&c);
            let name = c.name.clone().unwrap_or_else(|| c.model.clone());
            let room = self.known.len() < MAX_KEPT;
            match self.known.get_mut(&key) {
                Some(k) => {
                    k.misses = 0;
                    let addr = c.address.to_string();
                    let live_id = if c.platform == "xbox" { c.id.clone().or(k.kept.live_id.clone()) } else { None };
                    if k.kept.address != addr || k.kept.model != c.model || k.kept.live_id != live_id {
                        (k.kept.address, k.kept.model, k.kept.live_id) = (addr, c.model.clone(), live_id);
                        changed = true;
                    }
                    k.entity.set(state, attrs)?;
                }
                None if room => {
                    let kept = Kept {
                        key: key.clone(),
                        platform: c.platform.into(),
                        model: c.model.clone(),
                        name,
                        address: c.address.to_string(),
                        live_id: if c.platform == "xbox" { c.id.clone() } else { None },
                    };
                    let entity = Self::register(&kept, state, attrs)?;
                    info!("found {} \"{}\" at {}", kept.model, kept.name, kept.address);
                    self.known.insert(key.clone(), Known { kept, entity, misses: 0 });
                    changed = true;
                }
                None => {}
            }
            seen.push(key);
        }
        for (key, k) in &mut self.known {
            if seen.contains(key) {
                continue;
            }
            k.misses = k.misses.saturating_add(1);
            if k.misses >= MISSES && k.entity.state() != Some("off") {
                let attrs = json!({ "model": k.kept.model, "address": k.kept.address });
                k.entity.set("off", attrs)?;
            }
        }
        if changed {
            self.save();
        }
        Ok(())
    }

    fn turn_on(&mut self, entity_id: &str) -> Result<()> {
        let k = self
            .known
            .values()
            .find(|k| k.entity.id == entity_id)
            .ok_or_else(|| Error::not_found("no such console"))?;
        let Some(live_id) = &k.kept.live_id else {
            return Err(Error::unsupported(match k.kept.platform.as_str() {
                "playstation" => {
                    "a PlayStation can't be woken without Sony's remote play pairing, which isn't supported"
                }
                _ => "this can't be turned on over the network",
            }));
        };
        let packet = rc::xbox_power_on(live_id);
        let mut sent = false;
        for _ in 0..5 {
            sent |= self.sock.send_to(&k.kept.address, rc::XBOX_PORT, &packet).is_ok();
            sent |= self.sock.broadcast(rc::XBOX_PORT, &packet).is_ok();
        }
        if !sent {
            bail!("couldn't send the power-on request");
        }
        info!("asked \"{}\" to turn on", k.kept.name);
        // Look again soon, to show it on.
        timers::after("soon", Duration::from_secs(8))?;
        Ok(())
    }
}

impl Plugin for Consoles {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("consoles", "scan").description("Look for game consoles and Steam now.").register()?;
        let poll = Duration::from_secs(cfg.poll_seconds.max(10));
        let mut me = Consoles { sock: UdpSocket::open()?, cfg, known: BTreeMap::new() };
        let kept: Vec<Kept> = storage::get_json(STORE)?.unwrap_or_default();
        for k in kept.into_iter().take(MAX_KEPT) {
            let attrs = json!({ "model": k.model, "address": k.address });
            match Self::register(&k, "off", attrs) {
                Ok(entity) => {
                    me.known.insert(k.key.clone(), Known { kept: k, entity, misses: MISSES });
                }
                Err(e) => warn!("couldn't bring back \"{}\": {e}", k.name),
            }
        }
        me.poll()?;
        info!("{} consoles and Steam machines", me.known.len());
        timers::every("poll", poll)?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("consoles", "scan") {
            let before = self.known.len();
            self.poll()?;
            let on = self.known.values().filter(|k| k.misses == 0).count();
            return Ok(Some(json!({ "found": self.known.len() - before, "answering": on, "known": self.known.len() })));
        }
        for eid in call.entity_ids.clone() {
            match call.service.as_str() {
                "turn_on" => self.turn_on(&eid)?,
                _ => return Err(call.unsupported()),
            }
        }
        Ok(None)
    }
}

export_plugin!(Consoles);
