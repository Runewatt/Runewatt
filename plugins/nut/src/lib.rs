//! UPSes through Network UPS Tools: the `upsd` server (TCP 3493) on a NAS, a Raspberry Pi or
//! the machine the UPS is plugged into.
//!
//! Each poll opens a connection, lists the server's UPSes and reads every variable of each
//! (`LIST UPS`, `LIST VAR`). A UPS becomes a device with a status sensor, power and battery
//! binary sensors, and a sensor for each reading it reports. With a user name and password
//! (an `upsd.users` entry with `instcmds`), its instant commands (battery tests, the beeper)
//! become buttons, and `nut.command` runs any of them.

mod proto;

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const IO: Duration = Duration::from_secs(5);
/// The longest line read.
const MAX_LINE: usize = 8 * 1024;
/// The most lines in one list.
const MAX_LIST: usize = 2048;
/// The most UPSes kept.
const MAX_UPS: usize = 32;
/// Polls in a row the server can miss before everything shows as unavailable.
const MISSES: u32 = 3;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default = "default_port")]
    port: u16,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_port() -> u16 {
    3493
}
fn default_poll() -> u64 {
    15
}

/// A reading (power is apart: [`Reads::watts`]): the variable, unique-id suffix, name, device class, unit, divisor, decimals,
/// and whether it's a diagnostic.
type Reading = (&'static str, &'static str, &'static str, &'static str, &'static str, f64, usize, bool);

const READINGS: [Reading; 12] = [
    ("battery.charge", "battery", "Battery", "battery", "%", 1.0, 0, false),
    ("battery.runtime", "runtime", "Runtime", "duration", "min", 60.0, 1, false),
    ("ups.load", "load", "Load", "", "%", 1.0, 0, false),
    ("ups.power", "apparent_power", "Apparent power", "apparent_power", "VA", 1.0, 0, false),
    ("input.voltage", "input_voltage", "Input voltage", "voltage", "V", 1.0, 1, false),
    ("output.voltage", "output_voltage", "Output voltage", "voltage", "V", 1.0, 1, true),
    ("battery.voltage", "battery_voltage", "Battery voltage", "voltage", "V", 1.0, 1, true),
    ("input.frequency", "input_frequency", "Input frequency", "frequency", "Hz", 1.0, 1, true),
    ("ups.temperature", "temperature", "Temperature", "temperature", "°C", 1.0, 1, true),
    ("battery.temperature", "battery_temperature", "Battery temperature", "temperature", "°C", 1.0, 1, true),
    ("input.current", "input_current", "Input current", "current", "A", 1.0, 2, true),
    ("output.current", "output_current", "Output current", "current", "A", 1.0, 2, true),
];

/// Instant commands offered as buttons when the UPS has them: command, unique-id suffix, name.
const BUTTONS: [(&str, &str, &str); 6] = [
    ("test.battery.start.quick", "test_quick", "Quick battery test"),
    ("test.battery.start.deep", "test_deep", "Deep battery test"),
    ("test.battery.stop", "test_stop", "Stop battery test"),
    ("beeper.mute", "beeper_mute", "Mute beeper"),
    ("beeper.enable", "beeper_on", "Turn beeper on"),
    ("beeper.disable", "beeper_off", "Turn beeper off"),
];

/// Why a request failed: the connection, or upsd's `ERR <reason>`.
enum Fail {
    Io(Error),
    Nut(String),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        Fail::Io(e)
    }
}

impl Fail {
    fn into_error(self) -> Error {
        match self {
            Fail::Io(e) => e,
            Fail::Nut(code) => Error::msg(proto::reason(&code)),
        }
    }
}

struct Conn {
    conn: TcpConn,
    buf: Vec<u8>,
}

impl Conn {
    fn open(cfg: &Cfg) -> Result<Conn> {
        Ok(Conn { conn: TcpConn::connect(cfg.host.trim(), cfg.port, IO)?, buf: vec![] })
    }

    fn line(&mut self) -> Result<Vec<String>> {
        loop {
            if let Some(i) = self.buf.iter().position(|b| *b == b'\n') {
                let raw: Vec<u8> = self.buf.drain(..=i).collect();
                return Ok(proto::words(&String::from_utf8_lossy(&raw)));
            }
            if self.buf.len() > MAX_LINE {
                bail!("the server sent a line too long to read");
            }
            let chunk = self.conn.read(4096, IO)?;
            if chunk.is_empty() {
                bail!("the server didn't answer");
            }
            self.buf.extend_from_slice(&chunk);
        }
    }

    /// Send a request whose answer is one line.
    fn one(&mut self, request: &str) -> std::result::Result<Vec<String>, Fail> {
        self.conn.write(format!("{request}\n").as_bytes())?;
        let w = self.line()?;
        match w.first().map(String::as_str) {
            Some("ERR") => Err(Fail::Nut(w.get(1).cloned().unwrap_or_default())),
            _ => Ok(w),
        }
    }

    /// `LIST <what>`: the words of each line between `BEGIN LIST` and `END LIST`, without the
    /// leading `<KIND> <ups>` they repeat.
    fn list(&mut self, what: &str) -> std::result::Result<Vec<Vec<String>>, Fail> {
        let first = self.one(&format!("LIST {what}"))?;
        if first.first().map(String::as_str) != Some("BEGIN") {
            return Err(Fail::Io(Error::msg("the server answered something else")));
        }
        let skip = what.split(' ').count();
        let mut out = vec![];
        loop {
            let w = self.line()?;
            if w.first().map(String::as_str) == Some("END") {
                return Ok(out);
            }
            if out.len() >= MAX_LIST {
                return Err(Fail::Io(Error::msg("the server's list was too long")));
            }
            out.push(w.into_iter().skip(skip).collect());
        }
    }

    fn login(&mut self, cfg: &Cfg) -> Result<()> {
        if cfg.username.trim().is_empty() {
            bail!("commands need a user name and password from the server's upsd.users");
        }
        self.one(&format!("USERNAME {}", proto::quote(cfg.username.trim()))).map_err(Fail::into_error)?;
        self.one(&format!("PASSWORD {}", proto::quote(&cfg.password))).map_err(Fail::into_error)?;
        Ok(())
    }
}

/// One UPS as last read.
#[derive(Clone, Default)]
struct Reads {
    description: String,
    vars: BTreeMap<String, String>,
}

impl Reads {
    fn get(&self, k: &str) -> Option<&str> {
        self.vars.get(k).map(String::as_str).filter(|v| !v.trim().is_empty())
    }
    fn num(&self, k: &str) -> Option<f64> {
        self.get(k)?.trim().parse().ok().filter(|v: &f64| v.is_finite())
    }
    fn flags(&self) -> Vec<&str> {
        self.get("ups.status").map(|s| s.split_whitespace().collect()).unwrap_or_default()
    }
    /// Watts drawn: reported, or the load times the rated power.
    fn watts(&self) -> Option<(f64, bool)> {
        if let Some(w) = self.num("ups.realpower") {
            return Some((w, false));
        }
        Some((self.num("ups.load")? / 100.0 * self.num("ups.realpower.nominal")?, true))
    }
    fn name(&self, ups: &str) -> String {
        let d = self.description.trim();
        if !d.is_empty() && !d.eq_ignore_ascii_case("Description unavailable") && !d.eq_ignore_ascii_case("Unavailable")
        {
            return d.to_string();
        }
        match (self.get("ups.mfr").or(self.get("device.mfr")), self.get("ups.model").or(self.get("device.model"))) {
            (_, Some(m)) if !m.trim().is_empty() => m.trim().to_string(),
            _ => ups.to_string(),
        }
    }
}

struct Ups {
    name: String,
    status: Entity,
    power: Entity,
    low: Entity,
    replace: Entity,
    readings: Vec<(Reading, Entity)>,
    watts: Option<Entity>,
    buttons: Vec<(&'static str, Entity)>,
    commands: Vec<String>,
}

struct Nut {
    cfg: Cfg,
    ups: BTreeMap<String, Ups>,
    misses: u32,
}

fn fmt(v: f64, decimals: usize) -> String {
    format!("{v:.decimals$}")
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').chars().take(64).collect()
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

impl Nut {
    fn key(&self, ups: &str, r: &Reads) -> String {
        match r.get("device.serial").or(r.get("ups.serial")).map(slug).filter(|s| s.len() >= 4) {
            Some(serial) => serial,
            None => slug(&format!("{} {ups}", self.cfg.host.trim())),
        }
    }

    /// Every UPS on the server and its variables.
    fn read_all(&self) -> Result<Vec<(String, std::result::Result<Reads, String>)>> {
        let mut c = Conn::open(&self.cfg)?;
        let list = c.list("UPS").map_err(Fail::into_error)?;
        let mut out = vec![];
        for w in list.into_iter().take(MAX_UPS) {
            let Some(ups) = w.first().cloned() else { continue };
            let description = w.get(1).cloned().unwrap_or_default();
            let vars = match c.list(&format!("VAR {}", proto::quote(&ups))) {
                Ok(lines) => {
                    Ok(lines.into_iter().filter_map(|l| Some((l.first()?.clone(), l.get(1)?.clone()))).collect())
                }
                Err(Fail::Nut(code)) => Err(proto::reason(&code)),
                Err(Fail::Io(e)) => return Err(e),
            };
            out.push((ups, vars.map(|vars| Reads { description, vars })));
        }
        let _ = c.conn.write(b"LOGOUT\n");
        Ok(out)
    }

    fn commands(&self, ups: &str) -> Vec<String> {
        let Ok(mut c) = Conn::open(&self.cfg) else { return vec![] };
        let cmds = c
            .list(&format!("CMD {}", proto::quote(ups)))
            .map(|l| l.into_iter().filter_map(|w| w.first().cloned()).collect())
            .unwrap_or_default();
        let _ = c.conn.write(b"LOGOUT\n");
        cmds
    }

    fn add(&mut self, ups: &str, r: &Reads) -> Result<()> {
        let key = self.key(ups, r);
        let mut info = DeviceInfo::new(format!("nut:{key}"), r.name(ups));
        if let Some(m) = r.get("ups.mfr").or(r.get("device.mfr")) {
            info = info.manufacturer(m.trim());
        }
        if let Some(m) = r.get("ups.model").or(r.get("device.model")) {
            info = info.model(m.trim());
        }
        if let Some(s) = r.get("device.serial").or(r.get("ups.serial")) {
            info = info.serial_number(s.trim());
        }
        if let Some(fw) = r.get("ups.firmware") {
            info = info.sw_version(fw.trim());
        }
        let flags = r.flags();
        let status = Entity::register(
            EntityDescription::new("sensor", format!("{key}_status")).name("Status").device(&info).device_class("enum"),
            proto::status(&flags),
            json!({ "options": proto::STATES, "flags": flags.join(" ") }),
        )?;
        let power = Entity::register(
            EntityDescription::new("binary_sensor", format!("{key}_power"))
                .name("Power")
                .device(&info)
                .device_class("power"),
            on_off(!flags.contains(&"OB")),
            json!({}),
        )?;
        let low = Entity::register(
            EntityDescription::new("binary_sensor", format!("{key}_battery_low"))
                .name("Battery low")
                .device(&info)
                .device_class("battery"),
            on_off(flags.contains(&"LB")),
            json!({}),
        )?;
        let replace = Entity::register(
            EntityDescription::new("binary_sensor", format!("{key}_replace_battery"))
                .name("Replace battery")
                .device(&info)
                .device_class("problem")
                .diagnostic(),
            on_off(flags.contains(&"RB")),
            json!({}),
        )?;
        let mut readings = vec![];
        for spec in READINGS {
            let (var, suffix, label, class, unit, div, dp, diag) = spec;
            let Some(v) = r.num(var) else { continue };
            let mut desc = EntityDescription::new("sensor", format!("{key}_{suffix}"))
                .name(label)
                .device(&info)
                .unit(unit)
                .state_class("measurement");
            if !class.is_empty() {
                desc = desc.device_class(class);
            }
            if diag {
                desc = desc.diagnostic();
            }
            readings.push((spec, Entity::register(desc, &fmt(v / div, dp), json!({}))?));
        }
        let watts = match r.watts() {
            Some((w, estimated)) => Some(Entity::register(
                EntityDescription::new("sensor", format!("{key}_power"))
                    .name("Power")
                    .device(&info)
                    .device_class("power")
                    .unit("W")
                    .state_class("measurement"),
                &fmt(w, 0),
                json!({ "estimated": estimated }),
            )?),
            None => None,
        };
        let commands = self.commands(ups);
        let mut buttons = vec![];
        if !self.cfg.username.trim().is_empty() {
            for (cmd, suffix, label) in BUTTONS {
                if commands.iter().any(|c| c == cmd) {
                    let desc = EntityDescription::new("button", format!("{key}_{suffix}")).name(label).device(&info);
                    buttons.push((cmd, Entity::register(desc, "unknown", json!({ "command": cmd }))?));
                }
            }
        }
        info!("UPS \"{ups}\" ({}): {} readings, {} commands", r.name(ups), readings.len(), commands.len());
        self.ups.insert(
            ups.to_string(),
            Ups { name: ups.to_string(), status, power, low, replace, readings, watts, buttons, commands },
        );
        Ok(())
    }

    fn show(u: &mut Ups, r: &Reads) -> Result<()> {
        let flags = r.flags();
        u.status.set(proto::status(&flags), json!({ "options": proto::STATES, "flags": flags.join(" ") }))?;
        u.power.set(on_off(!flags.contains(&"OB")), json!({}))?;
        u.low.set(on_off(flags.contains(&"LB")), json!({}))?;
        u.replace.set(on_off(flags.contains(&"RB")), json!({}))?;
        for ((var, _, _, _, _, div, dp, _), e) in &mut u.readings {
            match r.num(var) {
                Some(v) => e.set(&fmt(v / *div, *dp), json!({}))?,
                None => e.unavailable()?,
            };
        }
        if let Some(e) = &mut u.watts {
            match r.watts() {
                Some((w, estimated)) => e.set(&fmt(w, 0), json!({ "estimated": estimated }))?,
                None => e.unavailable()?,
            };
        }
        Ok(())
    }

    fn gone(u: &mut Ups) -> Result<()> {
        for e in [&mut u.status, &mut u.power, &mut u.low, &mut u.replace] {
            e.unavailable()?;
        }
        for (_, e) in &mut u.readings {
            e.unavailable()?;
        }
        if let Some(e) = &mut u.watts {
            e.unavailable()?;
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        let all = match self.read_all() {
            Ok(all) => {
                self.misses = 0;
                all
            }
            Err(e) => {
                self.misses = self.misses.saturating_add(1);
                if self.misses == MISSES {
                    warn!("{} stopped answering: {e}", self.cfg.host.trim());
                    for u in self.ups.values_mut() {
                        Self::gone(u)?;
                    }
                }
                return if self.ups.is_empty() && self.misses == 1 { Err(e) } else { Ok(()) };
            }
        };
        for (ups, reads) in &all {
            match (self.ups.get_mut(ups), reads) {
                (Some(u), Ok(r)) => Self::show(u, r)?,
                (Some(u), Err(why)) => {
                    if u.status.state() != Some("unavailable") {
                        warn!("UPS \"{ups}\": {why}");
                    }
                    Self::gone(u)?;
                }
                (None, Ok(r)) => self.add(ups, r)?,
                (None, Err(why)) => warn!("UPS \"{ups}\": {why}"),
            }
        }
        for (name, u) in &mut self.ups {
            if !all.iter().any(|(n, _)| n == name) {
                Self::gone(u)?;
            }
        }
        Ok(())
    }

    fn run(&self, ups: &str, command: &str) -> Result<()> {
        let u = self.ups.get(ups).ok_or_else(|| Error::not_found(format!("no UPS \"{ups}\"")))?;
        if !u.commands.iter().any(|c| c == command) {
            let some: Vec<&str> = u.commands.iter().map(String::as_str).take(12).collect();
            return Err(Error::invalid(format!(
                "\"{}\" has no command \"{command}\"; it has: {}",
                u.name,
                if some.is_empty() { "none".to_string() } else { some.join(", ") }
            )));
        }
        let mut c = Conn::open(&self.cfg)?;
        c.login(&self.cfg)?;
        c.one(&format!("INSTCMD {} {}", proto::quote(ups), proto::quote(command))).map_err(Fail::into_error)?;
        let _ = c.conn.write(b"LOGOUT\n");
        info!("ran {command} on \"{ups}\"");
        Ok(())
    }

    /// The UPS an entity belongs to.
    fn ups_of(&self, entity_id: &str) -> Option<String> {
        self.ups.iter().find_map(|(name, u)| {
            let ids = [&u.status, &u.power, &u.low, &u.replace]
                .into_iter()
                .chain(u.readings.iter().map(|(_, e)| e))
                .chain(u.watts.iter())
                .chain(u.buttons.iter().map(|(_, e)| e));
            ids.into_iter().any(|e| e.id == entity_id).then(|| name.clone())
        })
    }
}

impl Plugin for Nut {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if cfg.host.trim().is_empty() {
            bail!("enter the address of the machine running the NUT server");
        }
        ServiceDef::new("nut", "command")
            .description("Run one of a UPS's instant commands (`command`, such as test.battery.start.quick) on the UPS of the entities named.")
            .register()?;
        let poll = Duration::from_secs(cfg.poll_seconds.max(5));
        let mut me = Nut { cfg, ups: BTreeMap::new(), misses: 0 };
        me.poll()?;
        if me.ups.is_empty() {
            warn!("the NUT server at {} has no UPS", me.cfg.host.trim());
        }
        timers::every("poll", poll)?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let command = if call.is("button", "press") {
            None
        } else if call.is("nut", "command") {
            Some(call.str("command").ok_or_else(|| Error::invalid("nut.command needs `command`"))?.to_string())
        } else {
            return Err(call.unsupported());
        };
        let mut ran = vec![];
        for eid in &call.entity_ids {
            let ups = self.ups_of(eid).ok_or_else(|| Error::not_found(format!("{eid} isn't a NUT UPS")))?;
            let cmd = match &command {
                Some(c) => c.clone(),
                None => self.ups[&ups]
                    .buttons
                    .iter()
                    .find(|(_, e)| e.id == *eid)
                    .map(|(c, _)| c.to_string())
                    .ok_or_else(|| Error::invalid(format!("{eid} isn't a button")))?,
            };
            if !ran.contains(&(ups.clone(), cmd.clone())) {
                self.run(&ups, &cmd)?;
                ran.push((ups, cmd));
            }
        }
        self.poll()?;
        Ok(command.map(|c| json!({ "ran": c, "ups": ran.into_iter().map(|(u, _)| u).collect::<Vec<_>>() })))
    }
}

export_plugin!(Nut);
