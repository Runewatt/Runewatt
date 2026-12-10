//! Infrared blasters on the network: Global Caché iTach and GC-100 (TCP 4998,
//! `sendir`) and Broadlink RM (UDP 80, encrypted packets).
//!
//! Codes come from the `codes` setting, a section per device:
//!
//! ```text
//! [Living room TV] 192.168.1.90 1:3
//! power = NEC:0x04:0x08
//! volume_up = 0000 006D 0022 0002 0157 00AC ...
//! ```
//!
//! in any spelling `runewatt-ir` reads (Pronto hex, `sendir` lines, Broadlink
//! base64, protocol codes like `NEC:4:8`, raw timings). Broadlink blasters can
//! also learn codes; learned ones are kept in the plugin's storage.
//!
//! Entities: a remote per blaster, with `send_command`, `learn_command` and
//! `delete_command`, and a button per known command. Services:
//! `ir.send_code` (any code, nothing to set up first), `ir.convert` (a code in
//! every spelling, without sending) and `ir.list_commands`.
//!
//! A catalog of about 1,400 remotes (Flipper-IRDB, CC0) is built in: `ir.search_catalog`
//! finds one by brand, model or kind of device, `ir.try_catalog` sends its power code to see
//! whether it's the right one, and `ir.add_from_catalog` makes a button for each of its
//! commands. The plugin's page does the same with a search box.
//!
//! Air conditioners send their whole state in each code, so they get a climate entity instead:
//! `ir.search_ac` finds one in SmartIR's list (MIT), `ir.try_ac` turns it on cooling, and
//! `ir.add_ac` fetches its codes and adds it. See [`climate`].

mod ac;
mod broadlink;
mod catalog;
mod climate;
mod codes;
mod itach;
mod uc;

use codes::{same, slug};
use runewatt_ir::Signal;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const LEARNED_KEY: &str = "learned";
const CATALOG_KEY: &str = "catalog";
/// Most results one search returns.
const SEARCH_LIMIT: usize = 50;
const LEARN_POLL: Duration = Duration::from_secs(1);
const LEARN_TIMEOUT_MS: u64 = 30_000;
/// The pause between commands in one `send_command` call.
const DEFAULT_DELAY: f64 = 0.4;
/// Most an entity-service call may spend pausing; the host stops waiting at 10 s.
const MAX_PAUSES: f64 = 6.0;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    itach_hosts: Vec<String>,
    #[serde(default)]
    broadlink_hosts: Vec<String>,
    #[serde(default)]
    unfolded_circle_hosts: Vec<String>,
    /// The web configurator PIN, or an API key.
    #[serde(default)]
    unfolded_circle_key: String,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default)]
    codes: String,
}
fn yes() -> bool {
    true
}

enum Kind {
    Itach {
        connectors: Vec<String>,
    },
    Broadlink(broadlink::Device),
    /// An IR emitter of an Unfolded Circle remote, reached through the remote's API at `base`.
    Uc {
        base: String,
        emitter: String,
        ports: Vec<String>,
    },
}

struct Blaster {
    /// The MAC (Broadlink) or the address (iTach).
    key: String,
    name: String,
    host: String,
    kind: Kind,
    model: String,
    entity: Entity,
    on: bool,
}

impl Blaster {
    fn kind_name(&self) -> &'static str {
        match self.kind {
            Kind::Itach { .. } => "itach",
            Kind::Broadlink(_) => "broadlink",
            Kind::Uc { .. } => "unfolded_circle",
        }
    }

    fn matches(&self, want: &str) -> bool {
        let w = want.trim();
        w.eq_ignore_ascii_case(&self.key)
            || w.eq_ignore_ascii_case(&self.host)
            || w == self.entity.id
            || same(w, &self.name)
            || matches!(&self.kind, Kind::Uc { emitter, .. } if w.eq_ignore_ascii_case(emitter))
    }
}

/// Codes learned by a Broadlink blaster, kept in storage.
#[derive(Serialize, Deserialize, Default, Clone)]
struct LearnedDevice {
    /// The key of the blaster that learned them.
    blaster: String,
    /// Command name to Broadlink base64.
    commands: BTreeMap<String, String>,
}

/// A device added from the catalog, kept in storage.
#[derive(Serialize, Deserialize, Clone)]
struct Picked {
    /// The catalog remote's id.
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blaster: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    connector: Option<String>,
}

struct Learning {
    blaster: usize,
    device: String,
    queue: Vec<String>,
    started_ms: u64,
}

/// A command and where it comes from.
#[derive(Clone)]
struct Found {
    device: String,
    command: String,
    code: String,
    blaster: Option<String>,
    connector: Option<String>,
}

struct Ir {
    sock: Option<UdpSocket>,
    cfg: Cfg,
    blasters: Vec<Blaster>,
    devices: Vec<codes::Device>,
    learned: BTreeMap<String, LearnedDevice>,
    /// Device name to the catalog remote it was added from.
    picked: BTreeMap<String, Picked>,
    /// (device, command) to its button.
    buttons: BTreeMap<(String, String), Entity>,
    learning: Option<Learning>,
    next_id: u16,
    acs: Vec<climate::Ac>,
    /// The codes of the air conditioner tried last, so adding it fetches nothing more.
    fetched: Option<(String, ac::Codes)>,
}

impl Ir {
    // ----- blasters -----

    fn add_itach(&mut self, host: &str) -> Result<()> {
        if self.blasters.iter().any(|b| b.host == host) {
            return Ok(());
        }
        let (connectors, version) = itach::describe(host)?;
        if connectors.is_empty() {
            bail!("the Global Caché device at {host} has no IR connectors");
        }
        let name = format!("iTach {host}");
        let mut dev = DeviceInfo::new(format!("itach:{host}"), &name).manufacturer("Global Caché").model("iTach");
        if let Some(v) = &version {
            dev = dev.sw_version(v);
        }
        let entity = Entity::register(
            EntityDescription::new("remote", format!("itach-{}", slug(host)))
                .name(&name)
                .device(&dev)
                .icon("mdi:remote"),
            "on",
            json!({}),
        )?;
        info!("found a Global Caché device at {host}: {} IR connectors", connectors.len());
        self.blasters.push(Blaster {
            key: host.to_string(),
            name,
            host: host.to_string(),
            kind: Kind::Itach { connectors },
            model: "iTach".into(),
            entity,
            on: true,
        });
        Ok(())
    }

    fn add_broadlink(&mut self, host: &str, hello: broadlink::Hello) -> Result<()> {
        let mac = hello.mac();
        if let Some(b) = self.blasters.iter_mut().find(|b| b.key == mac) {
            if b.host != host {
                // It moved to a new address: log in there.
                let sock = self.sock.as_ref().ok_or("no UDP socket")?;
                b.kind = Kind::Broadlink(broadlink::Device::open(sock, host, hello)?);
                b.host = host.to_string();
            }
            return Ok(());
        }
        let sock = self.sock.as_ref().ok_or("no UDP socket")?;
        let device = broadlink::Device::open(sock, host, hello)?;
        let model = device.model();
        let name = if device.hello.name.is_empty() || !device.hello.name.is_ascii() {
            format!("Broadlink {}", &mac[mac.len() - 5..])
        } else {
            device.hello.name.clone()
        };
        let dev = DeviceInfo::new(format!("broadlink:{mac}"), &name).manufacturer("Broadlink").model(&model).mac(&mac);
        let entity = Entity::register(
            EntityDescription::new("remote", format!("broadlink-{}", mac.replace(':', ""))).name(&name).device(&dev),
            "on",
            json!({}),
        )?;
        info!("found Broadlink {model} {mac} at {host}");
        self.blasters.push(Blaster {
            key: mac,
            name,
            host: host.to_string(),
            kind: Kind::Broadlink(device),
            model,
            entity,
            on: true,
        });
        Ok(())
    }

    /// Adds the IR emitters of the Unfolded Circle remote at `host`.
    fn add_uc(&mut self, host: &str) -> Result<()> {
        let base = uc::base_url(host)
            .ok_or_else(|| Error::invalid(format!("{host:?} isn't an Unfolded Circle remote's address")))?;
        let key = self.cfg.unfolded_circle_key.trim().to_string();
        if key.is_empty() {
            bail!("add the remote's web configurator PIN (or an API key) to use its IR emitters");
        }
        let found = uc::emitters(&base, &key)?;
        if found.is_empty() {
            warn!("the Unfolded Circle remote at {host} has no IR emitters; pair a dock with it first");
        }
        for e in found {
            let key = format!("{}:{}", slug(host), e.device_id);
            if let Some(b) = self.blasters.iter_mut().find(|b| b.key == key) {
                b.kind = Kind::Uc { base: base.clone(), emitter: e.device_id, ports: e.ports };
                continue;
            }
            let name = e.title();
            let dev = DeviceInfo::new(format!("unfolded_circle:{key}"), &name)
                .manufacturer("Unfolded Circle")
                .model(e.model());
            let entity = Entity::register(
                EntityDescription::new("remote", format!("uc-{}-{}", slug(host), slug(&e.device_id)))
                    .name(&name)
                    .device(&dev)
                    .icon("mdi:remote"),
                "on",
                json!({}),
            )?;
            info!("found {name} ({}) on the Unfolded Circle remote at {host}", e.model());
            self.blasters.push(Blaster {
                key,
                name,
                host: host.to_string(),
                model: e.model().to_string(),
                kind: Kind::Uc { base: base.clone(), emitter: e.device_id, ports: e.ports },
                entity,
                on: true,
            });
        }
        Ok(())
    }

    /// Finds the configured blasters (and, with discovery on, Broadlink ones).
    fn scan(&mut self) -> Result<()> {
        let mut errors = Vec::new();
        for host in self.cfg.itach_hosts.clone().iter().map(|h| h.trim()).filter(|h| !h.is_empty()) {
            if let Err(e) = self.add_itach(host) {
                errors.push(format!("{host}: {e}"));
            }
        }
        for host in self.cfg.unfolded_circle_hosts.clone().iter().map(|h| h.trim()).filter(|h| !h.is_empty()) {
            if let Err(e) = self.add_uc(host) {
                errors.push(format!("{host}: {e}"));
            }
        }
        let mut broadlinks: Vec<(String, Option<broadlink::Hello>)> = self
            .cfg
            .broadlink_hosts
            .iter()
            .map(|h| h.trim())
            .filter(|h| !h.is_empty())
            .map(|h| (h.to_string(), None))
            .collect();
        if let Some(sock) = &self.sock {
            if self.cfg.discover {
                match broadlink::discover(sock) {
                    Ok(found) => {
                        for (address, hello) in found {
                            broadlinks.retain(|(h, _)| *h != address);
                            broadlinks.push((address, Some(hello)));
                        }
                    }
                    Err(e) => warn!("couldn't look for Broadlink devices: {e}"),
                }
            }
            for (host, hello) in broadlinks {
                let sock = self.sock.as_ref().expect("socket");
                let hello = match hello {
                    Some(h) => h,
                    None if self.blasters.iter().any(|b| b.host == host) => continue,
                    None => match broadlink::greet(sock, &host) {
                        Ok(h) => h,
                        Err(e) => {
                            errors.push(format!("{host}: {e}"));
                            continue;
                        }
                    },
                };
                if let Err(e) = self.add_broadlink(&host, hello) {
                    errors.push(format!("{host}: {e}"));
                }
            }
        }
        for e in &errors {
            warn!("{e}");
        }
        self.refresh_buttons()?;
        self.show()?;
        Ok(())
    }

    fn pick(&self, want: Option<&str>) -> Result<usize> {
        match want.filter(|w| !w.trim().is_empty()) {
            Some(w) => self
                .blasters
                .iter()
                .position(|b| b.matches(w))
                .ok_or_else(|| Error::not_found(format!("no IR blaster called {w}"))),
            None if self.blasters.is_empty() => Err(Error::unavailable("no IR blaster has been found yet")),
            None => Ok(0),
        }
    }

    fn next_id(&mut self) -> u16 {
        self.next_id = self.next_id % 65000 + 1;
        self.next_id
    }

    /// Sends one code `times` times (1 or more).
    fn send(&mut self, idx: usize, signal: &Signal, connector: Option<&str>, times: u8) -> Result<()> {
        let id = self.next_id();
        let times = times.max(1);
        let Ir { sock, blasters, cfg, .. } = self;
        let b = &mut blasters[idx];
        if !b.on {
            bail!("{} is turned off; turn its remote on to send", b.name);
        }
        match &mut b.kind {
            Kind::Itach { connectors } => {
                let c = connector
                    .map(str::to_string)
                    .or_else(|| connectors.first().cloned())
                    .unwrap_or_else(|| "1:1".into());
                itach::send(&b.host, &signal.to_sendir(&c, id, times.min(50)))
            }
            Kind::Broadlink(dev) => {
                let sock = sock.as_ref().ok_or("no UDP socket")?;
                dev.send(sock, &signal.to_broadlink(times - 1))
            }
            Kind::Uc { base, emitter, ports } => {
                let port = connector.map(str::to_string).or_else(|| (ports.len() > 1).then(|| ports[0].clone()));
                uc::send_pronto(base, &cfg.unfolded_circle_key, emitter, &signal.to_pronto(), times, port.as_deref())
            }
        }
    }

    // ----- commands -----

    /// Every known command: from the settings, then devices added from the catalog, then
    /// learned ones.
    fn commands(&self) -> Vec<Found> {
        let mut out = Vec::new();
        for d in &self.devices {
            for (command, code) in &d.commands {
                out.push(Found {
                    device: d.name.clone(),
                    command: command.clone(),
                    code: code.clone(),
                    blaster: d.blaster.clone(),
                    connector: d.connector.clone(),
                });
            }
        }
        for (device, p) in &self.picked {
            let Some(remote) = catalog::get(&p.id) else { continue };
            for (command, code) in remote.commands() {
                if out.iter().any(|f| same(&f.device, device) && same(&f.command, &command)) {
                    continue;
                }
                out.push(Found {
                    device: device.clone(),
                    command,
                    code,
                    blaster: p.blaster.clone(),
                    connector: p.connector.clone(),
                });
            }
        }
        for (device, l) in &self.learned {
            for (command, code) in &l.commands {
                if out.iter().any(|f| same(&f.device, device) && same(&f.command, command)) {
                    continue;
                }
                out.push(Found {
                    device: device.clone(),
                    command: command.clone(),
                    code: code.clone(),
                    blaster: Some(l.blaster.clone()),
                    connector: None,
                });
            }
        }
        out
    }

    /// A command by name (within `device`, or the only one with that name),
    /// or else a code written out (`b64:` Broadlink, or any spelling).
    fn resolve(&self, device: Option<&str>, command: &str) -> Result<(Signal, Option<Found>)> {
        let all = self.commands();
        let named: Vec<&Found> =
            all.iter().filter(|f| same(&f.command, command) && device.is_none_or(|d| same(&f.device, d))).collect();
        match named.as_slice() {
            [f] => {
                let signal = Signal::parse(&f.code).map_err(|e| Error::invalid(e.to_string()))?;
                return Ok((signal, Some((*f).clone())));
            }
            [_, _, ..] => {
                let devices: Vec<&str> = named.iter().map(|f| f.device.as_str()).collect();
                return Err(Error::invalid(format!(
                    "more than one device has {command} ({}); say which device",
                    devices.join(", ")
                )));
            }
            [] => {}
        }
        if let Some(d) = device {
            return Err(Error::not_found(format!("{d} has no command called {command}")));
        }
        let code = command.strip_prefix("b64:").unwrap_or(command);
        Signal::parse(code)
            .map(|s| (s, None))
            .map_err(|e| Error::not_found(format!("{command} isn't a known command, nor a code: {e}")))
    }

    fn refresh_buttons(&mut self) -> Result<()> {
        let all = self.commands();
        let keys: Vec<(String, String)> = all.iter().map(|f| (f.device.clone(), f.command.clone())).collect();
        // Buttons for commands that went away.
        let gone: Vec<(String, String)> = self.buttons.keys().filter(|k| !keys.contains(k)).cloned().collect();
        for k in gone {
            if let Some(e) = self.buttons.remove(&k) {
                runewatt_plugin_sdk::entity::remove(&e.id)?;
            }
        }
        for f in all {
            let key = (f.device.clone(), f.command.clone());
            if self.buttons.contains_key(&key) {
                continue;
            }
            let dev = DeviceInfo::new(format!("ir:{}", slug(&f.device)), &f.device);
            let entity = Entity::register(
                EntityDescription::new("button", format!("ir-{}-{}", slug(&f.device), slug(&f.command)))
                    .name(format!("{} {}", f.device, f.command.replace('_', " ")))
                    .device(&dev)
                    .icon("mdi:remote"),
                "unknown",
                json!({ "device": f.device, "command": f.command }),
            )?;
            self.buttons.insert(key, entity);
        }
        Ok(())
    }

    /// Updates each remote's state and attributes.
    fn show(&mut self) -> Result<()> {
        let all = self.commands();
        let learning = self.learning.as_ref().map(|l| (l.blaster, l.device.clone(), l.queue.first().cloned()));
        for i in 0..self.blasters.len() {
            let mut devices: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for f in &all {
                let goes_here = match &f.blaster {
                    Some(w) => self.blasters[i].matches(w),
                    None => i == 0,
                };
                if goes_here {
                    devices.entry(f.device.clone()).or_default().push(f.command.clone());
                }
            }
            let b = &mut self.blasters[i];
            let mut attrs = json!({
                "kind": b.kind_name(),
                "host": b.host,
                "model": b.model,
                "devices": devices,
            });
            match &b.kind {
                Kind::Itach { connectors } => attrs["connectors"] = json!(connectors),
                Kind::Uc { ports, .. } if ports.len() > 1 => attrs["connectors"] = json!(ports),
                _ => {}
            }
            if let Some((li, device, Some(command))) = &learning
                && *li == i
            {
                attrs["learning"] = json!(format!("{device} {command}"));
            }
            b.entity.set(if b.on { "on" } else { "off" }, attrs)?;
        }
        Ok(())
    }

    fn save_learned(&self) -> Result<()> {
        storage::set_json(LEARNED_KEY, &self.learned)
    }

    // ----- services -----

    fn send_command(&mut self, idx: usize, call: &ServiceCall) -> Result<()> {
        let commands: Vec<String> = match call.data.get("command") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
            _ => return Err(Error::invalid("send_command needs `command`")),
        };
        if commands.is_empty() {
            return Err(Error::invalid("send_command needs `command`"));
        }
        let device = call.str("device").filter(|d| !d.trim().is_empty());
        let repeats = call.f64("num_repeats").unwrap_or(1.0).clamp(1.0, 255.0) as u8;
        let delay = call.f64("delay_secs").unwrap_or(DEFAULT_DELAY).clamp(0.0, 60.0);
        let hold = call.f64("hold_secs").unwrap_or(0.0).clamp(0.0, 60.0);
        if delay * (commands.len() as f64 * f64::from(repeats) - 1.0) > MAX_PAUSES {
            return Err(Error::invalid(format!(
                "that's more than {MAX_PAUSES} seconds of pauses; send fewer commands or a shorter delay_secs"
            )));
        }
        let mut first = true;
        for command in &commands {
            let (signal, found) = self.resolve(device, command)?;
            let connector = found.as_ref().and_then(|f| f.connector.clone());
            let times = if hold > 0.0 {
                // Repeat for as long as the button would be held.
                let one = signal.duration().max(1) as f64 / 1e6;
                ((hold / one).ceil() as u32).clamp(1, 255) as u8
            } else {
                1
            };
            for _ in 0..repeats {
                if !first && delay > 0.0 {
                    std::thread::sleep(Duration::from_secs_f64(delay));
                }
                first = false;
                self.send(idx, &signal, connector.as_deref(), times)?;
            }
        }
        Ok(())
    }

    fn learn_command(&mut self, idx: usize, call: &ServiceCall) -> Result<()> {
        let Kind::Broadlink(_) = self.blasters[idx].kind else {
            return Err(Error::unsupported(
                "only Broadlink blasters can learn codes; add codes for an iTach in the settings",
            ));
        };
        if call.str("command_type") == Some("rf") {
            return Err(Error::unsupported("learning radio (RF) codes isn't supported yet"));
        }
        let device = call
            .str("device")
            .filter(|d| !d.trim().is_empty())
            .ok_or_else(|| Error::invalid("learn_command needs `device`"))?
            .trim()
            .to_string();
        let queue: Vec<String> = match call.data.get("command") {
            Some(Value::String(s)) => vec![s.trim().to_string()],
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(|s| s.trim().to_string())).collect(),
            _ => vec![],
        };
        if queue.is_empty() || queue.iter().any(String::is_empty) {
            return Err(Error::invalid("learn_command needs `command`"));
        }
        if self.learning.is_some() {
            return Err(Error::unavailable("already learning a code; finish or wait 30 seconds"));
        }
        self.start_learning(idx)?;
        info!("learning {device} {}: point the remote at {} and press the button", queue[0], self.blasters[idx].name);
        self.learning = Some(Learning { blaster: idx, device, queue, started_ms: timers::now_ms() });
        timers::every("learn", LEARN_POLL)?;
        self.show()
    }

    fn start_learning(&mut self, idx: usize) -> Result<()> {
        let Ir { sock, blasters, .. } = self;
        let sock = sock.as_ref().ok_or("no UDP socket")?;
        match &mut blasters[idx].kind {
            Kind::Broadlink(dev) => dev.start_learning(sock),
            Kind::Itach { .. } | Kind::Uc { .. } => Err(Error::unsupported("only Broadlink blasters can learn codes")),
        }
    }

    fn poll_learning(&mut self) -> Result<()> {
        let Some(l) = self.learning.as_ref() else {
            return timers::cancel("learn");
        };
        let idx = l.blaster;
        let got = {
            let Ir { sock, blasters, .. } = self;
            let sock = sock.as_ref().ok_or("no UDP socket")?;
            match &mut blasters[idx].kind {
                Kind::Broadlink(dev) => dev.learned(sock),
                Kind::Itach { .. } | Kind::Uc { .. } => Ok(None),
            }
        };
        let l = self.learning.as_mut().expect("learning");
        match got {
            Ok(Some(packet)) => {
                let command = l.queue.remove(0);
                let device = l.device.clone();
                let code = runewatt_ir::base64_encode(&packet);
                let key = self.blasters[idx].key.clone();
                let entry = self.learned.entry(device.clone()).or_default();
                entry.blaster = key;
                entry.commands.insert(command.clone(), code.clone());
                self.save_learned()?;
                info!("learned {device} {command}");
                events::fire("ir_command_learned", &json!({ "device": device, "command": command, "code": code }))?;
                if self.learning.as_ref().is_some_and(|l| l.queue.is_empty()) {
                    self.learning = None;
                    timers::cancel("learn")?;
                } else {
                    self.start_learning(idx)?;
                    if let Some(l) = self.learning.as_mut() {
                        l.started_ms = timers::now_ms();
                    }
                }
                self.refresh_buttons()?;
                self.show()
            }
            Ok(None) if timers::now_ms().saturating_sub(l.started_ms) > LEARN_TIMEOUT_MS => {
                let command = l.queue.first().cloned().unwrap_or_default();
                let device = l.device.clone();
                self.learning = None;
                timers::cancel("learn")?;
                warn!("no code arrived for {device} {command} within 30 seconds; learning stopped");
                events::fire(
                    "ir_command_learned",
                    &json!({ "device": device, "command": command, "error": "timed out" }),
                )?;
                self.show()
            }
            Ok(None) => Ok(()),
            Err(e) => {
                self.learning = None;
                timers::cancel("learn")?;
                self.show()?;
                Err(e)
            }
        }
    }

    fn delete_command(&mut self, call: &ServiceCall) -> Result<()> {
        let device = call
            .str("device")
            .filter(|d| !d.trim().is_empty())
            .ok_or_else(|| Error::invalid("delete_command needs `device`"))?;
        let commands: Vec<String> = match call.data.get("command") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
            _ => return Err(Error::invalid("delete_command needs `command`")),
        };
        let Some(dkey) = self.learned.keys().find(|k| same(k, device)).cloned() else {
            return Err(Error::not_found(format!(
                "nothing was learned for {device}; codes in the settings are removed there"
            )));
        };
        let entry = self.learned.get_mut(&dkey).expect("device");
        for c in &commands {
            let Some(ckey) = entry.commands.keys().find(|k| same(k, c)).cloned() else {
                return Err(Error::not_found(format!("{device} has no learned command called {c}")));
            };
            entry.commands.remove(&ckey);
        }
        if entry.commands.is_empty() {
            self.learned.remove(&dkey);
        }
        self.save_learned()?;
        self.refresh_buttons()?;
        self.show()
    }

    // ----- the catalog -----

    fn catalog_remote(call: &ServiceCall) -> Result<catalog::Remote> {
        let id = call.str("id").filter(|s| !s.trim().is_empty()).ok_or_else(|| Error::invalid("needs `id`"))?;
        catalog::get(id).ok_or_else(|| Error::not_found(format!("the catalog has no remote {id}")))
    }

    /// Sends one command of a catalog remote (its power button unless told otherwise).
    fn try_catalog(&mut self, call: &ServiceCall) -> Result<Value> {
        let remote = Self::catalog_remote(call)?;
        let (command, code) = match call.str("command").filter(|c| !c.trim().is_empty()) {
            Some(want) => remote
                .commands()
                .into_iter()
                .find(|(n, _)| same(n, want))
                .ok_or_else(|| Error::not_found(format!("{} has no command called {want}", remote.title())))?,
            None => remote.power().ok_or_else(|| {
                Error::not_found(format!("{} has no power command; name one with `command`", remote.title()))
            })?,
        };
        let signal = Signal::parse(&code).map_err(|e| Error::invalid(e.to_string()))?;
        let idx = self.pick(call.str("blaster"))?;
        self.send(idx, &signal, call.str("connector"), 1)?;
        info!("sent {} {command} through {}", remote.title(), self.blasters[idx].name);
        Ok(json!({ "sent": command, "code": code, "blaster": self.blasters[idx].name }))
    }

    fn add_from_catalog(&mut self, call: &ServiceCall) -> Result<Value> {
        let remote = Self::catalog_remote(call)?;
        let name =
            call.str("name").map(str::trim).filter(|s| !s.is_empty()).map_or_else(|| remote.title(), String::from);
        if let Some(p) = self.picked.iter().find(|(n, _)| same(n, &name)).map(|(_, p)| p)
            && p.id == remote.id
        {
            return Ok(json!({ "device": name, "commands": remote.commands().len() }));
        }
        if self.name_taken(&name) {
            return Err(Error::invalid(format!(
                "there's already a device called {name}; give this one another `name`"
            )));
        }
        let blaster = call.str("blaster").map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        if let Some(b) = &blaster {
            self.pick(Some(b))?;
        }
        let connector = call.str("connector").map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        self.picked.insert(name.clone(), Picked { id: remote.id.clone(), blaster, connector });
        storage::set_json(CATALOG_KEY, &self.picked)?;
        info!("added {name} from the catalog ({})", remote.id);
        self.refresh_buttons()?;
        self.show()?;
        Ok(json!({ "device": name, "commands": remote.commands().len() }))
    }

    /// Whether a device (codes, catalog, learned or air conditioner) is called `name`.
    fn name_taken(&self, name: &str) -> bool {
        self.devices.iter().any(|d| same(&d.name, name))
            || self.picked.keys().any(|n| same(n, name))
            || self.learned.keys().any(|n| same(n, name))
            || self.acs.iter().any(|a| same(&a.name, name))
    }

    /// Removes a device added from the catalog, an air conditioner, or every code learned for one.
    fn remove_device(&mut self, call: &ServiceCall) -> Result<()> {
        let device =
            call.str("device").filter(|d| !d.trim().is_empty()).ok_or_else(|| Error::invalid("needs `device`"))?;
        if self.remove_ac(device)? {
            return Ok(());
        }
        if let Some(name) = self.picked.keys().find(|n| same(n, device)).cloned() {
            self.picked.remove(&name);
            storage::set_json(CATALOG_KEY, &self.picked)?;
        } else if let Some(name) = self.learned.keys().find(|n| same(n, device)).cloned() {
            self.learned.remove(&name);
            self.save_learned()?;
        } else if self.devices.iter().any(|d| same(&d.name, device)) {
            return Err(Error::invalid(format!("{device} comes from the codes setting; remove it there")));
        } else {
            return Err(Error::not_found(format!("no device called {device}")));
        }
        self.refresh_buttons()?;
        self.show()
    }

    fn list(&self) -> Value {
        let mut devices = serde_json::Map::new();
        for f in self.commands() {
            let d = devices.entry(f.device.clone()).or_insert_with(|| json!({ "commands": {} }));
            if let Some(b) = &f.blaster {
                d["blaster"] = json!(b);
            }
            d["commands"][&f.command] = json!(f.code);
        }
        let blasters: Vec<Value> = self
            .blasters
            .iter()
            .map(|b| json!({ "name": b.name, "kind": b.kind_name(), "host": b.host, "model": b.model, "entity_id": b.entity.id }))
            .collect();
        let acs: Vec<Value> = self
            .acs
            .iter()
            .map(|a| json!({ "name": a.name, "entity_id": a.entity.id, "smartir": a.saved.id, "mode": a.saved.setting.mode }))
            .collect();
        json!({ "devices": devices, "blasters": blasters, "air_conditioners": acs })
    }
}

/// A code in every spelling, for `ir.convert`.
fn convert(code: &str) -> Result<Value> {
    let format = runewatt_ir::detect(code).ok_or_else(|| Error::invalid("that isn't a code this knows"))?;
    let code = code.trim();
    let signal = Signal::parse(code.strip_prefix("b64:").unwrap_or(code)).map_err(|e| Error::invalid(e.to_string()))?;
    Ok(json!({
        "format": format.label(),
        "frequency": signal.frequency,
        "duration_ms": signal.duration() as f64 / 1000.0,
        "pronto": signal.to_pronto(),
        "broadlink": signal.to_broadlink_base64(0),
        "sendir": signal.to_sendir("1:1", 1, 1),
        "raw": signal.to_raw(),
    }))
}

impl Plugin for Ir {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let any_host = cfg
            .itach_hosts
            .iter()
            .chain(&cfg.broadlink_hosts)
            .chain(&cfg.unfolded_circle_hosts)
            .any(|h| !h.trim().is_empty());
        if !cfg.discover && !any_host {
            bail!("discovery is off and no blaster addresses are set: turn discovery on or add an address");
        }
        let (devices, notes) = codes::parse(&cfg.codes);
        for n in &notes {
            warn!("codes: {n}");
        }
        let learned: BTreeMap<String, LearnedDevice> = storage::get_json(LEARNED_KEY)?.unwrap_or_default();
        let picked: BTreeMap<String, Picked> = storage::get_json(CATALOG_KEY)?.unwrap_or_default();
        let wants_udp = cfg.discover || cfg.broadlink_hosts.iter().any(|h| !h.trim().is_empty());
        let sock = if wants_udp { Some(UdpSocket::open()?) } else { None };

        ServiceDef::new("ir", "send_code")
            .description("Send any IR code (Pronto, sendir, Broadlink, NEC:4:8, raw timings) without setting it up first.")
            .schema(json!({"type": "object", "required": ["code"], "properties": {
                "code": {"type": "string"},
                "blaster": {"type": "string", "description": "Name, address, MAC or remote entity id; the first blaster when left out."},
                "connector": {"type": "string", "description": "iTach connector, like 1:3."},
                "num_repeats": {"type": "integer", "minimum": 1, "maximum": 50}
            }}))
            .register()?;
        ServiceDef::new("ir", "convert")
            .description(
                "Read an IR code and give it back as Pronto, Broadlink, sendir and raw timings. Sends nothing.",
            )
            .schema(json!({"type": "object", "required": ["code"], "properties": {"code": {"type": "string"}}}))
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("ir", "list_commands")
            .description("Every device and command this knows, with its code, and the blasters found.")
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("ir", "scan").description("Look for IR blasters again.").register()?;
        ServiceDef::new("ir", "search_catalog")
            .description("Find remotes in the built-in catalog by brand, model or kind of device (\"samsung tv\", \"denon receiver\").")
            .schema(json!({"type": "object", "properties": {"query": {"type": "string"}}}))
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("ir", "catalog_commands")
            .description("Every command of a catalog remote, with its code.")
            .schema(json!({"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}}}))
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("ir", "try_catalog")
            .description(
                "Send a catalog remote's power code (or another command), to see whether it's the one for your device.",
            )
            .schema(json!({"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string"},
                "command": {"type": "string"},
                "blaster": {"type": "string"},
                "connector": {"type": "string"}
            }}))
            .response(ResponseSupport::Optional)
            .register()?;
        ServiceDef::new("ir", "add_from_catalog")
            .description("Add a device from the catalog: a button for each of its commands, sent through the blaster named (or the first).")
            .schema(json!({"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string"},
                "name": {"type": "string", "description": "What to call the device; the remote's model when left out."},
                "blaster": {"type": "string"},
                "connector": {"type": "string"}
            }}))
            .response(ResponseSupport::Optional)
            .register()?;
        ServiceDef::new("ir", "search_ac")
            .description(
                "Find air conditioners in SmartIR's list by manufacturer or model (\"daikin\", \"gree gwh12\").",
            )
            .schema(json!({"type": "object", "properties": {"query": {"type": "string"}}}))
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("ir", "try_ac")
            .description("Send an air conditioner's code for cooling at 24° (or off), to see whether it's the one for yours. Fetches its codes from SmartIR on GitHub.")
            .schema(json!({"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string", "description": "The SmartIR file number, from ir.search_ac."},
                "off": {"type": "boolean", "description": "Send the off code instead."},
                "blaster": {"type": "string"},
                "connector": {"type": "string"}
            }}))
            .response(ResponseSupport::Optional)
            .register()?;
        ServiceDef::new("ir", "add_ac")
            .description("Add an air conditioner from SmartIR's list as a climate entity (modes, fan, swing, temperature), sent through the blaster named (or the first).")
            .schema(json!({"type": "object", "required": ["id"], "properties": {
                "id": {"type": "string", "description": "The SmartIR file number, from ir.search_ac."},
                "name": {"type": "string", "description": "What to call it; the manufacturer and model when left out."},
                "blaster": {"type": "string"},
                "connector": {"type": "string"},
                "temperature_sensor": {"type": "string", "description": "A temperature sensor in the room, like sensor.bedroom_temperature, shown as the current temperature."}
            }}))
            .response(ResponseSupport::Optional)
            .register()?;
        ServiceDef::new("ir", "set_ac_sensor")
            .description("Show a room temperature sensor's reading on an air conditioner (or stop, with none given).")
            .schema(json!({"type": "object", "required": ["device"], "properties": {
                "device": {"type": "string", "description": "The air conditioner's name or climate entity id."},
                "temperature_sensor": {"type": "string", "description": "A sensor entity id; leave out to clear."}
            }}))
            .register()?;
        ServiceDef::new("ir", "remove_device")
            .description("Remove a device added from the catalog, an air conditioner, or every code learned for one.")
            .schema(json!({"type": "object", "required": ["device"], "properties": {"device": {"type": "string"}}}))
            .register()?;

        let mut me = Ir {
            sock,
            cfg,
            blasters: Vec::new(),
            devices,
            learned,
            picked,
            buttons: BTreeMap::new(),
            learning: None,
            next_id: 0,
            acs: Vec::new(),
            fetched: None,
        };
        me.scan()?;
        me.load_acs()?;
        me.follow_sensors();
        info!("{} IR blasters, {} commands, {} air conditioners", me.blasters.len(), me.buttons.len(), me.acs.len());
        timers::every("scan", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_event(&mut self, event: Event) -> Result<()> {
        self.sensor_changed(&event)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "learn" => self.poll_learning(),
            _ => self.scan(),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("ir", "convert") => {
                let code = call.str("code").ok_or_else(|| Error::invalid("convert needs `code`"))?;
                return convert(code).map(Some);
            }
            ("ir", "list_commands") => return Ok(Some(self.list())),
            ("ir", "search_catalog") => {
                let (found, total) = catalog::search(call.str("query").unwrap_or_default(), SEARCH_LIMIT);
                let items: Vec<Value> = found
                    .iter()
                    .map(|r| {
                        let commands = r.commands();
                        let names: Vec<String> = commands.iter().take(8).map(|(n, _)| n.replace('_', " ")).collect();
                        let more = if commands.len() > 8 { ", …" } else { "" };
                        json!({
                            "id": r.id,
                            "title": r.title(),
                            "subtitle": format!("{} · {}", r.kind(), if r.brand.is_empty() { "Other" } else { &r.brand }),
                            "detail": format!("{} commands: {}{more}", commands.len(), names.join(", ")),
                        })
                    })
                    .collect();
                return Ok(Some(json!({ "items": items, "total": total })));
            }
            ("ir", "catalog_commands") => {
                let remote = Self::catalog_remote(&call)?;
                let commands: serde_json::Map<String, Value> =
                    remote.commands().into_iter().map(|(n, c)| (n, Value::String(c))).collect();
                return Ok(Some(
                    json!({ "id": remote.id, "title": remote.title(), "kind": remote.kind(), "commands": commands }),
                ));
            }
            ("ir", "try_catalog") => return self.try_catalog(&call).map(Some),
            ("ir", "search_ac") => return Ok(Some(Self::search_ac(call.str("query").unwrap_or_default()))),
            ("ir", "try_ac") => return self.try_ac(&call).map(Some),
            ("ir", "add_ac") => return self.add_ac(&call).map(Some),
            ("ir", "set_ac_sensor") => {
                self.set_ac_sensor(&call)?;
                return Ok(None);
            }
            ("climate", _) => {
                self.climate_call(&call)?;
                return Ok(None);
            }
            ("ir", "add_from_catalog") => return self.add_from_catalog(&call).map(Some),
            ("ir", "remove_device") => {
                self.remove_device(&call)?;
                return Ok(None);
            }
            ("ir", "scan") => {
                self.scan()?;
                return Ok(Some(json!({ "blasters": self.blasters.len() })));
            }
            ("ir", "send_code") => {
                let code = call.str("code").ok_or_else(|| Error::invalid("send_code needs `code`"))?;
                let code = code.trim();
                let signal = Signal::parse(code.strip_prefix("b64:").unwrap_or(code))
                    .map_err(|e| Error::invalid(e.to_string()))?;
                let idx = self.pick(call.str("blaster"))?;
                let times = call.f64("num_repeats").unwrap_or(1.0).clamp(1.0, 50.0) as u8;
                self.send(idx, &signal, call.str("connector"), times)?;
                return Ok(None);
            }
            ("button", "press") => {
                for eid in call.entity_ids.clone() {
                    let Some((device, command)) =
                        self.buttons.iter().find(|(_, e)| e.id == eid).map(|(k, _)| k.clone())
                    else {
                        continue;
                    };
                    let (signal, found) = self.resolve(Some(&device), &command)?;
                    let found = found.ok_or("command")?;
                    let idx = self.pick(found.blaster.as_deref())?;
                    self.send(idx, &signal, found.connector.as_deref(), 1)?;
                }
                return Ok(None);
            }
            ("remote", _) => {}
            _ => return Err(call.unsupported()),
        }
        let targets: Vec<usize> =
            call.entity_ids.iter().filter_map(|eid| self.blasters.iter().position(|b| b.entity.id == *eid)).collect();
        for idx in targets {
            match call.service.as_str() {
                "turn_on" => self.blasters[idx].on = true,
                "turn_off" => self.blasters[idx].on = false,
                "toggle" => self.blasters[idx].on = !self.blasters[idx].on,
                "send_command" => self.send_command(idx, &call)?,
                "learn_command" => self.learn_command(idx, &call)?,
                "delete_command" => self.delete_command(&call)?,
                _ => return Err(call.unsupported()),
            }
        }
        self.show()?;
        Ok(None)
    }
}

export_plugin!(Ir);
