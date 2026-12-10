//! Denon and Marantz AV receivers over their network control protocol: plain-text commands on
//! TCP port 23, each ending in a carriage return.
//!
//! Queries end in `?` and are answered with the current value: `ZM?` gives `ZMON` or `ZMOFF`
//! (main zone power), `MV?` gives `MV50` or `MV505` (volume 50 or 50.5 on the 0-98 scale, where
//! 80 is 0 dB) plus `MVMAX 98`, `MU?` gives `MUON`/`MUOFF`, `SI?` the input (`SISAT/CBL`), and
//! `MS?` the surround mode (`MSDOLBY ATMOS`). The same commands without `?` set the value. Zone 2
//! and 3 use `Z2`/`Z3` followed by `ON`, `OFF`, a volume, an input or `MUON`/`MUOFF`. On newer
//! receivers `SSFUN ?` lists the names given to inputs and `SSSOD ?` which inputs are in use,
//! and `NSFRN ?` gives the receiver's own name.
//!
//! Many receivers take one control connection at a time, so this plugin connects for each poll
//! or command and lets go straight after, leaving the port free for other apps in between.

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::BTreeMap;

const PORT: u16 = 23;
const CONNECT: Duration = Duration::from_secs(3);
/// How long to wait for an answer to one query.
const ANSWER: Duration = Duration::from_millis(400);
/// Polls in a row a receiver can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// Volume set, mute, on, off, volume step, select source.
const ZONE_FEATURES: u32 = 4 | 8 | 128 | 256 | 1024 | 2048;
/// The zone features plus select sound mode.
const MAIN_FEATURES: u32 = ZONE_FEATURES | 65536;

/// Input codes and the names they show with until the receiver says otherwise.
pub const SOURCES: &[(&str, &str)] = &[
    ("PHONO", "Phono"),
    ("CD", "CD"),
    ("TUNER", "Tuner"),
    ("DVD", "DVD"),
    ("BD", "Blu-ray"),
    ("TV", "TV Audio"),
    ("SAT/CBL", "Cable / Satellite"),
    ("SAT", "Satellite"),
    ("MPLAY", "Media Player"),
    ("GAME", "Game"),
    ("HDRADIO", "HD Radio"),
    ("NET", "HEOS Music"),
    ("PANDORA", "Pandora"),
    ("SIRIUSXM", "SiriusXM"),
    ("SPOTIFY", "Spotify"),
    ("FLICKR", "Flickr"),
    ("IRADIO", "Internet Radio"),
    ("SERVER", "Media Server"),
    ("FAVORITES", "Favorites"),
    ("AUX1", "AUX1"),
    ("AUX2", "AUX2"),
    ("AUX3", "AUX3"),
    ("AUX4", "AUX4"),
    ("AUX5", "AUX5"),
    ("AUX6", "AUX6"),
    ("AUX7", "AUX7"),
    ("BT", "Bluetooth"),
    ("USB/IPOD", "USB"),
    ("USB", "USB"),
    ("IPD", "iPod"),
    ("8K", "8K"),
];
/// Shown in the source list when the receiver doesn't say which inputs it uses.
const DEFAULT_LIST: &[&str] =
    &["PHONO", "CD", "TUNER", "DVD", "BD", "TV", "SAT/CBL", "MPLAY", "GAME", "NET", "BT", "AUX1", "AUX2", "USB/IPOD"];
/// Surround modes every receiver takes as a command; what plays may be more specific.
pub const SOUND_MODES: &[&str] =
    &["DIRECT", "PURE DIRECT", "STEREO", "MOVIE", "MUSIC", "GAME", "AUTO", "MCH STEREO", "VIRTUAL"];
/// What comes after `Z2` or `Z3` that isn't power, volume, mute or an input.
const ZONE_OTHER: &[&str] = &["CS", "CV", "HPF", "PS", "SLP", "QUICK", "STBY", "HDA", "SMART", "SOURCE"];

#[derive(Deserialize)]
struct Cfg {
    hosts: Vec<String>,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}

/// The address part of what was typed: `telnet://192.168.1.40:23/` gives `192.168.1.40`.
pub fn clean_host(h: &str) -> Option<String> {
    let h = h.trim().trim_start_matches("telnet://").trim_start_matches("http://").trim_end_matches('/');
    let h = h.strip_suffix(":23").unwrap_or(h);
    if h.is_empty() || h.contains(char::is_whitespace) || h.contains('/') { None } else { Some(h.to_string()) }
}

fn slug(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

/// `MV505` means 50.5; `MV05` means 5.
pub fn parse_volume(digits: &str) -> Option<f64> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: f64 = digits.parse().ok()?;
    Some(if digits.len() == 3 { n / 10.0 } else { n })
}

/// The digits for a volume on the 0-98 scale, to the nearest half step: 50.5 gives `505`.
pub fn volume_digits(v: f64) -> String {
    let half = (v.clamp(0.0, 98.0) * 2.0).round() as u32;
    if half.is_multiple_of(2) { format!("{:02}", half / 2) } else { format!("{:02}5", half / 2) }
}

/// One zone's state, from what the receiver says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Zone {
    pub on: Option<bool>,
    pub volume: Option<f64>,
    pub muted: Option<bool>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Receiver {
    pub main: Zone,
    pub max_volume: Option<f64>,
    pub sound_mode: Option<String>,
    pub zones: [Zone; 2],
    pub name: Option<String>,
    /// Input code to the name given on the receiver (`SSFUN`).
    pub names: BTreeMap<String, String>,
    /// Inputs marked unused on the receiver (`SSSOD … DEL`).
    pub unused: Vec<String>,
}

fn is_source(code: &str, names: &BTreeMap<String, String>) -> bool {
    SOURCES.iter().any(|(c, _)| *c == code) || names.contains_key(code)
}

impl Receiver {
    /// Takes in one line from the receiver, whatever it answers.
    pub fn apply(&mut self, line: &str) {
        let line = line.trim_matches(|c: char| c == '\r' || c == '\n' || c == '\0');
        if let Some(rest) = line.strip_prefix("ZM") {
            match rest {
                "ON" => self.main.on = Some(true),
                "OFF" => self.main.on = Some(false),
                _ => {}
            }
        } else if let Some(rest) = line.strip_prefix("MVMAX") {
            self.max_volume = parse_volume(rest.trim());
        } else if let Some(rest) = line.strip_prefix("MV") {
            if let Some(v) = parse_volume(rest) {
                self.main.volume = Some(v);
            }
        } else if let Some(rest) = line.strip_prefix("MU") {
            match rest {
                "ON" => self.main.muted = Some(true),
                "OFF" => self.main.muted = Some(false),
                _ => {}
            }
        } else if let Some(rest) = line.strip_prefix("SI") {
            if !rest.is_empty() {
                self.main.source = Some(rest.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("MS") {
            // `MSQUICK1` and friends are presets, not a surround mode.
            if !rest.is_empty() && !rest.starts_with("QUICK") && !rest.starts_with("SMART") {
                self.sound_mode = Some(rest.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("NSFRN ") {
            let n = rest.trim();
            if !n.is_empty() {
                self.name = Some(n.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("SSFUN") {
            if let Some((code, name)) = rest.split_once(' ') {
                let name = name.trim();
                if !code.is_empty() && code != "END" && !name.is_empty() {
                    self.names.insert(code.to_string(), name.to_string());
                }
            }
        } else if let Some(rest) = line.strip_prefix("SSSOD") {
            if let Some((code, used)) = rest.split_once(' ')
                && !code.is_empty()
                && used.trim() == "DEL"
                && !self.unused.iter().any(|c| c == code)
            {
                self.unused.push(code.to_string());
            }
        } else if let Some(i) = line.strip_prefix("Z2").map(|_| 0).or_else(|| line.strip_prefix("Z3").map(|_| 1)) {
            let rest = &line[2..];
            let zone = &mut self.zones[i];
            match rest {
                "ON" => zone.on = Some(true),
                "OFF" => zone.on = Some(false),
                "MUON" => zone.muted = Some(true),
                "MUOFF" => zone.muted = Some(false),
                _ => {
                    if let Some(v) = parse_volume(rest) {
                        zone.volume = Some(v);
                    } else if !ZONE_OTHER.iter().any(|p| rest.starts_with(p)) && is_source(rest, &self.names) {
                        zone.source = Some(rest.to_string());
                    }
                }
            }
        }
    }

    /// The name an input shows with.
    pub fn source_name(&self, code: &str) -> String {
        if let Some(n) = self.names.get(code) {
            return n.clone();
        }
        SOURCES.iter().find(|(c, _)| *c == code).map(|(_, n)| n.to_string()).unwrap_or_else(|| code.to_string())
    }

    /// Input codes for the source list: the ones the receiver names and uses, or a common set.
    pub fn source_codes(&self) -> Vec<String> {
        let codes: Vec<String> = if self.names.is_empty() {
            DEFAULT_LIST.iter().map(|c| c.to_string()).collect()
        } else {
            self.names.keys().cloned().collect()
        };
        codes.into_iter().filter(|c| !self.unused.contains(c)).collect()
    }

    /// The input code for a name from the source list (or a code typed as is).
    pub fn source_code(&self, name: &str) -> Option<String> {
        let codes = self.source_codes();
        codes
            .iter()
            .find(|c| self.source_name(c) == name)
            .or_else(|| codes.iter().find(|c| c.eq_ignore_ascii_case(name)))
            .cloned()
            .or_else(|| {
                SOURCES.iter().find(|(c, n)| *n == name || c.eq_ignore_ascii_case(name)).map(|(c, _)| c.to_string())
            })
    }

    fn zone(&self, z: usize) -> &Zone {
        if z == 0 { &self.main } else { &self.zones[z - 1] }
    }

    /// A zone's media player state and attributes.
    pub fn attrs(&self, z: usize) -> (&'static str, Value) {
        let zone = self.zone(z);
        let list: Vec<String> = self.source_codes().iter().map(|c| self.source_name(c)).collect();
        let mut a = json!({ "source_list": list });
        if z == 0 {
            a["sound_mode_list"] = json!(SOUND_MODES);
        }
        if zone.on != Some(true) {
            return ("off", a);
        }
        if let Some(v) = zone.volume {
            a["volume_level"] = json!((v / 100.0 * 1000.0).round() / 1000.0);
        }
        if let Some(m) = zone.muted {
            a["is_volume_muted"] = json!(m);
        }
        if let Some(s) = &zone.source {
            a["source"] = json!(self.source_name(s));
        }
        if z == 0
            && let Some(m) = &self.sound_mode
        {
            a["sound_mode"] = json!(m);
        }
        ("on", a)
    }
}

/// The command prefix for a zone: main zone commands differ by what they set.
fn zone_prefix(z: usize) -> &'static str {
    match z {
        1 => "Z2",
        2 => "Z3",
        _ => "",
    }
}

/// The command for a media player service on zone `z`, given what the receiver said last.
pub fn command(r: &Receiver, z: usize, call: &ServiceCall) -> Result<String> {
    let p = zone_prefix(z);
    let zone = r.zone(z);
    let mv = if z == 0 { "MV" } else { p };
    let mu = if z == 0 { "MU".to_string() } else { format!("{p}MU") };
    Ok(match call.service.as_str() {
        "turn_on" => {
            if z == 0 {
                "ZMON".into()
            } else {
                format!("{p}ON")
            }
        }
        "turn_off" => {
            if z == 0 {
                "ZMOFF".into()
            } else {
                format!("{p}OFF")
            }
        }
        "toggle" => {
            let on = zone.on == Some(true);
            match (z, on) {
                (0, true) => "ZMOFF".into(),
                (0, false) => "ZMON".into(),
                (_, true) => format!("{p}OFF"),
                (_, false) => format!("{p}ON"),
            }
        }
        "volume_up" => format!("{mv}UP"),
        "volume_down" => format!("{mv}DOWN"),
        "volume_set" => {
            let level = call.f64("volume_level").ok_or_else(|| Error::invalid("volume_set needs volume_level"))?;
            let max = r.max_volume.unwrap_or(98.0);
            format!("{mv}{}", volume_digits((level.clamp(0.0, 1.0) * 100.0).min(max)))
        }
        "volume_mute" => {
            let m = call
                .data
                .get("is_volume_muted")
                .and_then(Value::as_bool)
                .ok_or_else(|| Error::invalid("volume_mute needs is_volume_muted"))?;
            format!("{mu}{}", if m { "ON" } else { "OFF" })
        }
        "select_source" => {
            let name = call.str("source").ok_or_else(|| Error::invalid("select_source needs source"))?;
            let code = r.source_code(name).ok_or_else(|| Error::invalid(format!("unknown source {name:?}")))?;
            if z == 0 { format!("SI{code}") } else { format!("{p}{code}") }
        }
        "select_sound_mode" if z == 0 => {
            let m = call.str("sound_mode").ok_or_else(|| Error::invalid("select_sound_mode needs sound_mode"))?;
            let m = m.trim().to_ascii_uppercase();
            if m.is_empty() || m.contains(['\r', '\n']) {
                bail!("sound_mode can't be empty");
            }
            format!("MS{m}")
        }
        _ => return Err(call.unsupported()),
    })
}

/// One connection to a receiver, for one poll or one command.
struct Link {
    conn: TcpConn,
    /// Lines read so far, so a poll can tell a quiet port from a receiver.
    lines: std::cell::Cell<u32>,
}

impl Link {
    fn open(host: &str) -> Result<Self> {
        Ok(Link { conn: TcpConn::connect(host, PORT, CONNECT)?, lines: Default::default() })
    }

    /// The next line, or None once nothing more comes within `wait` (a read that times out is
    /// the end of an answer; a connection that broke shows on the next write).
    fn line(&self, wait: Duration) -> Result<Option<String>> {
        let raw = match self.conn.read_until(b"\r", 256, wait) {
            Ok(raw) if !raw.is_empty() => raw,
            _ => return Ok(None),
        };
        self.lines.set(self.lines.get() + 1);
        Ok(Some(String::from_utf8_lossy(&raw).trim_end_matches('\r').to_string()))
    }

    /// Sends a query and takes in what comes back until a line starting with `until` (or the
    /// wait passes).
    fn ask(&self, r: &mut Receiver, cmd: &str, until: &str) -> Result<()> {
        self.conn.write(format!("{cmd}\r").as_bytes())?;
        while let Some(l) = self.line(ANSWER)? {
            r.apply(&l);
            if l.starts_with(until) {
                break;
            }
        }
        Ok(())
    }

    /// Sends a query answered with a list (`SSFUN ?`), taking it in up to its `END` line.
    fn ask_list(&self, r: &mut Receiver, cmd: &str, prefix: &str) -> Result<()> {
        self.conn.write(format!("{cmd}\r").as_bytes())?;
        while let Some(l) = self.line(ANSWER)? {
            r.apply(&l);
            if l.strip_prefix(prefix).is_some_and(|rest| rest.trim() == "END") {
                break;
            }
        }
        Ok(())
    }

    /// Reads whatever arrives for a short while (the answer to a command that changed something).
    fn drain(&self, r: &mut Receiver) -> Result<Vec<String>> {
        let mut got = vec![];
        while let Some(l) = self.line(ANSWER)? {
            r.apply(&l);
            got.push(l);
        }
        Ok(got)
    }
}

struct Avr {
    host: String,
    key: String,
    r: Receiver,
    main: Entity,
    zones: [Option<Entity>; 2],
    misses: u32,
}

impl Avr {
    fn show(&mut self) -> Result<()> {
        let (s, a) = self.r.attrs(0);
        self.main.set(s, a)?;
        for z in 0..2 {
            let (s, a) = self.r.attrs(z + 1);
            if let Some(e) = self.zones[z].as_mut() {
                e.set(s, a)?;
            }
        }
        Ok(())
    }

    /// Asks for everything that changes.
    fn poll(&mut self) -> Result<()> {
        let link = Link::open(&self.host)?;
        let r = &mut self.r;
        link.ask(r, "ZM?", "ZM")?;
        link.ask(r, "MV?", "MV")?;
        link.ask(r, "MU?", "MU")?;
        link.ask(r, "SI?", "SI")?;
        link.ask(r, "MS?", "MS")?;
        for (i, p) in ["Z2", "Z3"].iter().enumerate() {
            if self.zones[i].is_some() {
                link.ask(r, &format!("{p}?"), p)?;
                link.ask(r, &format!("{p}MU?"), &format!("{p}MU"))?;
            }
        }
        if link.lines.get() == 0 {
            bail!("connected, but the receiver didn't answer");
        }
        Ok(())
    }
}

struct DenonAvr {
    cfg: Cfg,
    avrs: Vec<Avr>,
}

impl DenonAvr {
    /// Connects to a receiver for the first time: its name, inputs and zones.
    fn add(&mut self, host: &str) -> Result<()> {
        let link = Link::open(host)?;
        let mut r = Receiver::default();
        link.ask(&mut r, "ZM?", "ZM")?;
        if r.main.on.is_none() {
            bail!("{host} doesn't answer like a Denon or Marantz receiver");
        }
        link.ask(&mut r, "NSFRN ?", "NSFRN")?;
        link.ask_list(&mut r, "SSFUN ?", "SSFUN")?;
        link.ask_list(&mut r, "SSSOD ?", "SSSOD")?;
        let mut has = [false; 2];
        for (i, p) in ["Z2", "Z3"].iter().enumerate() {
            link.ask(&mut r, &format!("{p}?"), p)?;
            has[i] = r.zones[i].on.is_some();
        }
        drop(link);
        let key = slug(host);
        let name = r.name.clone().unwrap_or_else(|| "AV Receiver".to_string());
        let dev =
            DeviceInfo::new(format!("denonavr:{key}"), &name).manufacturer("Denon / Marantz").model("AV receiver");
        let player = |suffix: &str, label: String, features: u32| -> Result<Entity> {
            Entity::register(
                EntityDescription::new("media_player", format!("denonavr-{key}{suffix}"))
                    .name(label)
                    .device(&dev)
                    .device_class("receiver")
                    .features(features),
                "unknown",
                json!({}),
            )
        };
        let main = player("", name.clone(), MAIN_FEATURES)?;
        let mut zones = [None, None];
        for (i, n) in [2, 3].iter().enumerate() {
            if has[i] {
                zones[i] = Some(player(&format!("-zone{n}"), format!("{name} Zone {n}"), ZONE_FEATURES)?);
            }
        }
        info!("receiver \"{name}\" at {host}, {} zones", 1 + has.iter().filter(|h| **h).count());
        let mut avr = Avr { host: host.to_string(), key, r, main, zones, misses: 0 };
        if let Err(e) = avr.poll() {
            warn!("{host}: {e}");
        }
        avr.show()?;
        self.avrs.push(avr);
        Ok(())
    }

    fn refresh(&mut self, i: usize) -> Result<()> {
        let avr = &mut self.avrs[i];
        match avr.poll() {
            Ok(()) => {
                if avr.misses >= MISSES {
                    info!("{} answers again", avr.host);
                }
                avr.misses = 0;
                avr.show()
            }
            Err(e) => {
                avr.misses += 1;
                if avr.misses == MISSES {
                    warn!("{} isn't answering: {e}", avr.host);
                    avr.main.unavailable()?;
                    for z in avr.zones.iter_mut().flatten() {
                        z.unavailable()?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl Plugin for DenonAvr {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let mut hosts = vec![];
        for h in &cfg.hosts {
            if h.trim().is_empty() {
                continue;
            }
            hosts.push(
                clean_host(h)
                    .ok_or_else(|| Error::invalid(format!("{h:?} isn't a receiver address (like 192.168.1.40)")))?,
            );
        }
        if hosts.is_empty() {
            bail!("add the address of at least one receiver");
        }
        ServiceDef::new("denonavr", "send_command")
            .description("Send a command from the receiver's control protocol, like \"PSDYNVOL MED\" or \"CV?\", and get back what it answers.")
            .schema(json!({ "type": "object", "required": ["command"], "properties": { "command": { "type": "string" } } }))
            .response(ResponseSupport::Optional)
            .register()?;
        let mut me = DenonAvr { cfg, avrs: vec![] };
        for h in hosts {
            if let Err(e) = me.add(&h) {
                warn!("{h}: {e}");
            }
        }
        if me.avrs.is_empty() {
            bail!(
                "no receiver answered on port 23; check the address, and that network control is on in the receiver's settings"
            );
        }
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(5)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        for i in 0..self.avrs.len() {
            self.refresh(i)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("denonavr", "send_command") {
            let cmd = call.str("command").map(str::trim).unwrap_or("");
            if cmd.is_empty() || cmd.contains(['\r', '\n']) {
                return Err(Error::invalid("command must be one line"));
            }
            let avr = if call.entity_ids.is_empty() {
                self.avrs.first_mut()
            } else {
                self.avrs.iter_mut().find(|a| {
                    call.entity_ids.iter().any(|e| *e == a.main.id || a.zones.iter().flatten().any(|z| z.id == *e))
                })
            }
            .ok_or_else(|| Error::invalid("no receiver for that entity"))?;
            let link = Link::open(&avr.host)?;
            link.conn.write(format!("{cmd}\r").as_bytes())?;
            let lines = link.drain(&mut avr.r)?;
            drop(link);
            avr.show()?;
            return Ok(Some(json!({ "response": lines })));
        }
        if call.domain != "media_player" {
            return Err(call.unsupported());
        }
        for eid in &call.entity_ids {
            let Some(avr) =
                self.avrs.iter_mut().find(|a| a.main.id == *eid || a.zones.iter().flatten().any(|z| z.id == *eid))
            else {
                continue;
            };
            let z = if avr.main.id == *eid {
                0
            } else {
                1 + avr.zones.iter().position(|z| z.as_ref().is_some_and(|z| z.id == *eid)).unwrap_or(0)
            };
            let cmd = command(&avr.r, z, &call)?;
            let link = Link::open(&avr.host)?;
            link.conn.write(format!("{cmd}\r").as_bytes())?;
            link.drain(&mut avr.r)?;
            drop(link);
            avr.show()?;
            debug!("{} {}: {cmd}", avr.key, call.service);
        }
        Ok(None)
    }
}

export_plugin!(DenonAvr);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes() {
        assert_eq!(parse_volume("50"), Some(50.0));
        assert_eq!(parse_volume("505"), Some(50.5));
        assert_eq!(parse_volume("05"), Some(5.0));
        assert_eq!(parse_volume("MAX"), None);
        assert_eq!(volume_digits(50.5), "505");
        assert_eq!(volume_digits(5.0), "05");
        assert_eq!(volume_digits(5.4), "055");
        assert_eq!(volume_digits(120.0), "98");
    }

    #[test]
    fn addresses() {
        assert_eq!(clean_host(" telnet://192.168.1.40:23/ ").as_deref(), Some("192.168.1.40"));
        assert_eq!(clean_host("avr.local").as_deref(), Some("avr.local"));
        assert_eq!(clean_host(""), None);
        assert_eq!(clean_host("a b"), None);
    }

    #[test]
    fn reads_what_the_receiver_says() {
        let mut r = Receiver::default();
        for l in [
            "ZMON",
            "MV455",
            "MVMAX 98",
            "MUOFF",
            "SISAT/CBL",
            "MSDOLBY ATMOS",
            "MSQUICK1",
            "Z2ON",
            "Z235",
            "Z2TUNER",
            "Z2CS",
            "Z2MUON",
            "Z3OFF",
            "NSFRN Living Room",
        ] {
            r.apply(l);
        }
        assert_eq!(
            r.main,
            Zone { on: Some(true), volume: Some(45.5), muted: Some(false), source: Some("SAT/CBL".into()) }
        );
        assert_eq!(r.max_volume, Some(98.0));
        assert_eq!(r.sound_mode.as_deref(), Some("DOLBY ATMOS"));
        assert_eq!(
            r.zones[0],
            Zone { on: Some(true), volume: Some(35.0), muted: Some(true), source: Some("TUNER".into()) }
        );
        assert_eq!(r.zones[1].on, Some(false));
        assert_eq!(r.name.as_deref(), Some("Living Room"));
        let (s, a) = r.attrs(0);
        assert_eq!(s, "on");
        assert_eq!(a["volume_level"], 0.455);
        assert_eq!(a["source"], "Cable / Satellite");
        assert_eq!(a["sound_mode"], "DOLBY ATMOS");
        let (s, a) = r.attrs(2);
        assert_eq!(s, "off");
        assert!(a.get("volume_level").is_none());
    }

    #[test]
    fn renamed_and_unused_inputs() {
        let mut r = Receiver::default();
        for l in [
            "SSFUNSAT/CBL Cable box",
            "SSFUNGAME PlayStation",
            "SSFUNCD CD",
            "SSFUN END",
            "SSSODCD DEL",
            "SSSODGAME USE",
            "SSSODEND",
            "SIGAME",
        ] {
            r.apply(l);
        }
        assert_eq!(r.source_codes(), vec!["GAME", "SAT/CBL"]);
        assert_eq!(r.source_name("GAME"), "PlayStation");
        assert_eq!(r.source_code("Cable box").as_deref(), Some("SAT/CBL"));
        assert_eq!(r.source_code("game").as_deref(), Some("GAME"));
        assert_eq!(r.source_code("Bluetooth").as_deref(), Some("BT"));
        assert_eq!(r.source_code("Nope"), None);
    }
}
