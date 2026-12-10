//! Daikin air conditioners and heat pumps with a Daikin Wi-Fi adapter that has the local HTTP
//! API (BRP069A/B adapters and units with them built in, often sold as "Daikin Online
//! Controller" units): on and off, mode, target temperature, fan speed and swing, the room and
//! outdoor temperatures, and today's energy use.
//!
//! The adapter answers plain `GET`s with `key=value` pairs joined by commas (`ret=OK,pow=1,...`):
//! `/common/basic_info` (name, MAC, firmware), `/aircon/get_model_info` (what the unit can do),
//! `/aircon/get_control_info` (power, mode, targets, fan; plus the target each mode remembers,
//! `dt1`..`dt7`), `/aircon/get_sensor_info` (room and outdoor temperature, compressor) and
//! `/aircon/get_day_power_ex` (today's energy per hour, in tenths of a kWh). Every change is one
//! `/aircon/set_control_info` with the whole state: `pow`, `mode`, `stemp`, `shum`, `f_rate`
//! and `f_dir`.
//!
//! Adapters are found with Daikin's own discovery: `DAIKIN_UDP/common/basic_info` broadcast to
//! UDP 30050, sent from port 30000 where the adapters answer.
//!
//! Units on Daikin's newer cloud-only adapters (Onecta, BRP069C) and the BRP072C adapters that
//! need a key over HTTPS aren't covered.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::BTreeMap;

const TIMEOUT: Duration = Duration::from_secs(6);
const MISSES: u32 = 3;
const RETRY: Duration = Duration::from_secs(60);
const DISCOVERY_PORT: u16 = 30050;
const ANSWER_PORT: u16 = 30000;
pub const DISCOVERY: &[u8] = b"DAIKIN_UDP/common/basic_info";
/// HA's climate features: target temperature, fan mode, swing mode, turn off, turn on.
const FEATURES: u32 = 1 | 8 | 128 | 256;
const SWING: u32 = 32;
/// Energy is read this many polls apart.
const ENERGY_EVERY: u32 = 10;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    30
}

/// `http://host` from what was typed.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let rest = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") => r,
        Some(_) => return None,
        None => h,
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) || authority.contains('@') {
        return None;
    }
    Some(format!("http://{authority}"))
}

/// A slug for ids: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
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

/// `ret=OK,pow=1,mode=4` as a map; `None` unless `ret=OK`.
pub fn parse(text: &str) -> Option<BTreeMap<String, String>> {
    let m: BTreeMap<String, String> = text
        .trim()
        .split(',')
        .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
        .collect();
    (m.get("ret").map(String::as_str) == Some("OK")).then_some(m)
}

/// The adapter's percent-encoded name (`%4c%69%76%69%6e%67` → `Living`).
pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).trim().to_string()
}

/// A number, or `None` for `-`, `--`, `M` and the like.
pub fn num(s: Option<&String>) -> Option<f64> {
    s?.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Daikin's mode number as Home Assistant's `hvac_mode`.
pub fn ha_mode(pow: &str, mode: &str) -> &'static str {
    if pow != "1" {
        return "off";
    }
    match mode {
        "2" => "dry",
        "3" => "cool",
        "4" => "heat",
        "6" => "fan_only",
        _ => "heat_cool",
    }
}

/// Home Assistant's `hvac_mode` as Daikin's mode number (`None` for off).
pub fn daikin_mode(ha: &str) -> Result<Option<&'static str>> {
    Ok(Some(match ha {
        "off" => return Ok(None),
        "heat_cool" | "auto" => "1",
        "dry" => "2",
        "cool" => "3",
        "heat" => "4",
        "fan_only" => "6",
        other => return Err(Error::invalid(format!("unsupported hvac_mode {other}"))),
    }))
}

pub const FAN_MODES: [(&str, &str); 7] =
    [("A", "auto"), ("B", "quiet"), ("3", "1"), ("4", "2"), ("5", "3"), ("6", "4"), ("7", "5")];
pub const SWING_MODES: [(&str, &str); 4] = [("0", "off"), ("1", "vertical"), ("2", "horizontal"), ("3", "both")];

fn name_of<'a>(table: &'a [(&'a str, &'a str)], code: &str) -> Option<&'a str> {
    table.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}
fn code_of<'a>(table: &'a [(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    table.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(c, _)| *c)
}

/// Today's energy from `get_day_power_ex`: the hourly heating and cooling figures (tenths of a
/// kWh, `/`-separated) summed, in kWh.
pub fn energy_today(m: &BTreeMap<String, String>) -> Option<f64> {
    let sum = |k: &str| -> Option<f64> {
        let v = m.get(k)?;
        Some(v.split('/').filter_map(|x| x.trim().parse::<f64>().ok()).sum())
    };
    let (h, c) = (sum("curr_day_heat"), sum("curr_day_cool"));
    if h.is_none() && c.is_none() {
        return None;
    }
    Some((h.unwrap_or(0.0) + c.unwrap_or(0.0)) / 10.0)
}

/// The query for `set_control_info`: the current state with `changes` applied. Switching mode
/// takes the target that mode remembers (`dt<mode>`, `dh<mode>`).
pub fn control_query(ctrl: &BTreeMap<String, String>, changes: &[(&str, String)]) -> String {
    let get = |k: &str| ctrl.get(k).cloned().unwrap_or_default();
    let mut v: BTreeMap<&str, String> = BTreeMap::new();
    for k in ["pow", "mode", "stemp", "shum", "f_rate", "f_dir"] {
        v.insert(k, get(k));
    }
    let new_mode = changes.iter().find(|(k, _)| *k == "mode").map(|(_, m)| m.clone());
    if let Some(m) = new_mode.filter(|m| *m != get("mode")) {
        if let Some(t) = ctrl.get(&format!("dt{m}")).filter(|t| !t.is_empty()) {
            v.insert("stemp", t.clone());
        }
        if let Some(h) = ctrl.get(&format!("dh{m}")).filter(|h| !h.is_empty()) {
            v.insert("shum", h.clone());
        }
    }
    for (k, val) in changes {
        v.insert(k, val.clone());
    }
    if v["shum"].is_empty() {
        v.insert("shum", "0".into());
    }
    ["pow", "mode", "stemp", "shum", "f_rate", "f_dir"]
        .iter()
        .map(|k| format!("{k}={}", v[k].replace(' ', "%20")))
        .collect::<Vec<_>>()
        .join("&")
}

struct Unit {
    base: String,
    key: String,
    name: String,
    info: DeviceInfo,
    fan: bool,
    swing: Vec<&'static str>,
    ctrl: BTreeMap<String, String>,
    climate: Option<Entity>,
    sensors: BTreeMap<&'static str, Entity>,
    misses: u32,
    polls: u32,
}

fn get(base: &str, path: &str) -> Result<BTreeMap<String, String>> {
    let text = Request::get(format!("{base}{path}"))
        .timeout(TIMEOUT)
        .send_lan(Trust::TrustOnFirstUse)?
        .error_for_status()?
        .text()?;
    parse(&text).ok_or_else(|| Error::msg(format!("{path}: {}", text.chars().take(60).collect::<String>())))
}

impl Unit {
    fn connect(base: &str) -> Result<Unit> {
        let basic = get(base, "/common/basic_info")
            .map_err(|e| Error::msg(format!("{base} didn't answer like a Daikin adapter: {e}")))?;
        if basic.get("type").is_some_and(|t| t != "aircon") {
            bail!("{base} is a Daikin {}, not an air conditioner", basic["type"]);
        }
        let model = get(base, "/aircon/get_model_info").unwrap_or_default();
        let mac = basic.get("mac").filter(|m| !m.is_empty()).cloned();
        let key = slug(mac.as_deref().unwrap_or_else(|| base.trim_start_matches("http://")));
        let name = basic
            .get("name")
            .map(|n| unescape(n))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Air conditioner".into());
        let mut info = DeviceInfo::new(format!("daikin:{key}"), &name).manufacturer("Daikin");
        if let Some(m) = model.get("model").filter(|m| !m.is_empty() && *m != "NOTSUPPORT") {
            info = info.model(m);
        }
        if let Some(v) = basic.get("ver").filter(|v| !v.is_empty()) {
            info = info.sw_version(v.replace('_', "."));
        }
        if let Some(m) = &mac {
            info = info.mac(m);
        }
        let fan = model.get("en_frate").is_none_or(|v| v == "1");
        let swing: Vec<&'static str> =
            match (model.get("en_fdir").map(String::as_str), model.get("s_fdir").map(String::as_str)) {
                (Some("0"), _) => vec![],
                (_, Some("1")) => vec!["off", "vertical"],
                _ => SWING_MODES.iter().map(|(_, n)| *n).collect(),
            };
        let mut u = Unit {
            base: base.to_string(),
            key,
            name,
            info,
            fan,
            swing,
            ctrl: BTreeMap::new(),
            climate: None,
            sensors: BTreeMap::new(),
            misses: 0,
            polls: 0,
        };
        u.poll()?;
        Ok(u)
    }

    fn features(&self) -> u32 {
        let mut f = FEATURES;
        if !self.fan {
            f &= !8;
        }
        if !self.swing.is_empty() {
            f |= SWING;
        }
        f
    }

    fn sensor(
        &mut self,
        key: &'static str,
        name: &str,
        value: Option<f64>,
        unit: &str,
        class: &str,
        state_class: &str,
    ) -> Result<()> {
        let Some(v) = value else { return Ok(()) };
        let state = format!("{}", (v * 100.0).round() / 100.0);
        let attrs = json!({ "unit_of_measurement": unit, "device_class": class, "state_class": state_class });
        if let Some(e) = self.sensors.get_mut(key) {
            e.set(&state, attrs)?;
            return Ok(());
        }
        let mut d = EntityDescription::new("sensor", format!("daikin_{}_{key}", self.key))
            .name(format!("{} {name}", self.name))
            .unit(unit)
            .device_class(class)
            .state_class(state_class)
            .device(&self.info);
        if key == "compressor" {
            d = d.diagnostic();
        }
        self.sensors.insert(key, Entity::register(d, &state, attrs)?);
        Ok(())
    }

    fn show(&mut self, sensor: &BTreeMap<String, String>) -> Result<()> {
        let c = &self.ctrl;
        let pow = c.get("pow").map_or("0", String::as_str);
        let mode = ha_mode(pow, c.get("mode").map_or("", String::as_str));
        let cmp = num(sensor.get("cmpfreq"));
        let action = match (mode, cmp) {
            ("off", _) => "off",
            ("fan_only", _) => "fan",
            (_, Some(f)) if f <= 0.0 => "idle",
            ("heat", Some(_)) => "heating",
            ("cool", Some(_)) => "cooling",
            ("dry", Some(_)) => "drying",
            _ => "",
        };
        let mut a = json!({
            "hvac_modes": ["off", "heat_cool", "cool", "heat", "dry", "fan_only"],
            "min_temp": 10, "max_temp": 32, "target_temp_step": 0.5,
            "temperature_unit": "°C",
        });
        if !action.is_empty() {
            a["hvac_action"] = json!(action);
        }
        if let Some(t) = num(sensor.get("htemp")) {
            a["current_temperature"] = json!(t);
        }
        if let Some(h) = num(sensor.get("hhum")) {
            a["current_humidity"] = json!(h);
        }
        if let Some(t) = num(c.get("stemp")).filter(|_| matches!(mode, "heat" | "cool" | "heat_cool")) {
            a["temperature"] = json!(t);
        }
        if self.fan {
            a["fan_modes"] = json!(FAN_MODES.iter().map(|(_, n)| *n).collect::<Vec<_>>());
            if let Some(f) = c.get("f_rate").and_then(|f| name_of(&FAN_MODES, f)) {
                a["fan_mode"] = json!(f);
            }
        }
        if !self.swing.is_empty() {
            a["swing_modes"] = json!(self.swing);
            if let Some(s) = c.get("f_dir").and_then(|f| name_of(&SWING_MODES, f)) {
                a["swing_mode"] = json!(s);
            }
        }
        match self.climate.as_mut() {
            Some(e) => {
                e.set(mode, a)?;
            }
            None => {
                let d = EntityDescription::new("climate", format!("daikin_{}", self.key))
                    .name(&self.name)
                    .features(self.features())
                    .device(&self.info);
                self.climate = Some(Entity::register(d, mode, a)?);
            }
        }
        self.sensor(
            "inside_temperature",
            "inside temperature",
            num(sensor.get("htemp")),
            "°C",
            "temperature",
            "measurement",
        )?;
        self.sensor(
            "outside_temperature",
            "outside temperature",
            num(sensor.get("otemp")),
            "°C",
            "temperature",
            "measurement",
        )?;
        self.sensor("humidity", "humidity", num(sensor.get("hhum")), "%", "humidity", "measurement")?;
        self.sensor("compressor", "compressor frequency", cmp, "Hz", "frequency", "measurement")?;
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        let read = get(&self.base, "/aircon/get_control_info")
            .and_then(|c| get(&self.base, "/aircon/get_sensor_info").map(|s| (c, s)));
        match read {
            Ok((ctrl, sensor)) => {
                if self.misses >= MISSES {
                    info!("{} answers again", self.name);
                }
                self.misses = 0;
                self.ctrl = ctrl;
                self.show(&sensor)?;
                if self.polls.is_multiple_of(ENERGY_EVERY)
                    && let Ok(p) = get(&self.base, "/aircon/get_day_power_ex")
                {
                    self.sensor("energy_today", "energy today", energy_today(&p), "kWh", "energy", "total_increasing")?;
                }
                self.polls = self.polls.wrapping_add(1);
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", self.name, self.base);
                    for s in self.climate.iter_mut().chain(self.sensors.values_mut()) {
                        s.unavailable()?;
                    }
                }
                if self.climate.is_none() {
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn set(&mut self, changes: &[(&str, String)]) -> Result<()> {
        let q = control_query(&self.ctrl, changes);
        get(&self.base, &format!("/aircon/set_control_info?{q}"))
            .map_err(|e| Error::msg(format!("{} didn't take the change: {e}", self.name)))?;
        self.poll()
    }
}

/// Adapters that answer the broadcast: their addresses.
fn broadcast() -> Vec<String> {
    let sock = match UdpSocket::open_on(ANSWER_PORT).or_else(|_| UdpSocket::open()) {
        Ok(s) => s,
        Err(e) => {
            warn!("looking for Daikin adapters: {e}");
            return vec![];
        }
    };
    if let Err(e) = sock.broadcast(DISCOVERY_PORT, DISCOVERY) {
        warn!("looking for Daikin adapters: {e}");
        return vec![];
    }
    let mut out: Vec<String> = vec![];
    for d in sock.collect(Duration::from_secs(2), 512) {
        let text = String::from_utf8_lossy(&d.data);
        if parse(&text).is_some_and(|m| m.get("type").is_none_or(|t| t == "aircon")) {
            let base = format!("http://{}", d.address);
            if !out.contains(&base) {
                out.push(base);
            }
        }
    }
    out
}

struct Daikin {
    cfg: Cfg,
    units: Vec<Unit>,
    ticks: u32,
}

impl Daikin {
    fn scan(&mut self, discover: bool) -> Option<Error> {
        let mut found: Vec<String> = self.cfg.hosts.iter().filter_map(|h| base_url(h)).collect();
        if discover && self.cfg.discover {
            found.extend(broadcast());
        }
        let mut first = None;
        for b in found {
            if self.units.iter().any(|u| u.base == b) {
                continue;
            }
            match Unit::connect(&b) {
                Ok(u) => {
                    if !self.units.iter().any(|x| x.key == u.key) {
                        info!("Daikin {} at {b}", u.name);
                        self.units.push(u);
                    }
                }
                Err(e) => {
                    warn!("{b}: {e}");
                    first.get_or_insert(e);
                }
            }
        }
        first
    }
}

impl Plugin for Daikin {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no addresses are set: turn discovery on or add an address");
        }
        if let Some(bad) = cfg.hosts.iter().find(|h| !h.trim().is_empty() && base_url(h).is_none()) {
            return Err(Error::invalid(format!("{bad:?} isn't an adapter address (like 192.168.1.50)")));
        }
        let poll = Duration::from_secs(cfg.poll_seconds.max(10));
        let mut me = Daikin { cfg, units: vec![], ticks: 0 };
        me.scan(true);
        info!("{} Daikin units", me.units.len());
        ServiceDef::new("daikin", "discover")
            .description("Look for Daikin air conditioners on the network again.")
            .register()?;
        timers::every("poll", poll)?;
        timers::every("discover", RETRY)?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            self.ticks = self.ticks.wrapping_add(1);
            self.scan(self.ticks.is_multiple_of(10));
            return Ok(());
        }
        for u in &mut self.units {
            u.poll()?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("daikin", "discover") {
            let before = self.units.len();
            self.scan(true);
            return Ok(Some(json!({ "found": self.units.len() - before, "units": self.units.len() })));
        }
        if call.domain != "climate" {
            return Err(call.unsupported());
        }
        for eid in &call.entity_ids {
            let Some(u) = self.units.iter_mut().find(|u| u.climate.as_ref().is_some_and(|e| e.id == *eid)) else {
                return Err(Error::invalid(format!("no Daikin unit {eid}")));
            };
            let mut ch: Vec<(&str, String)> = vec![];
            match call.service.as_str() {
                "turn_on" => ch.push(("pow", "1".into())),
                "turn_off" => ch.push(("pow", "0".into())),
                "set_hvac_mode" => match daikin_mode(call.str("hvac_mode").ok_or("missing hvac_mode")?)? {
                    None => ch.push(("pow", "0".into())),
                    Some(m) => ch.extend([("pow", "1".into()), ("mode", m.to_string())]),
                },
                "set_temperature" => {
                    if let Some(m) = call.str("hvac_mode") {
                        match daikin_mode(m)? {
                            None => ch.push(("pow", "0".into())),
                            Some(m) => ch.extend([("pow", "1".into()), ("mode", m.to_string())]),
                        }
                    }
                    let t = call.f64("temperature").ok_or("missing temperature")?;
                    let t = (t.clamp(10.0, 32.0) * 2.0).round() / 2.0;
                    ch.push(("stemp", format!("{t:.1}")));
                }
                "set_fan_mode" => {
                    let f = call.str("fan_mode").ok_or("missing fan_mode")?;
                    let code = code_of(&FAN_MODES, f).ok_or_else(|| Error::invalid(format!("unknown fan mode {f}")))?;
                    ch.push(("f_rate", code.to_string()));
                }
                "set_swing_mode" => {
                    let s = call.str("swing_mode").ok_or("missing swing_mode")?;
                    let code = code_of(&SWING_MODES, s)
                        .filter(|_| u.swing.iter().any(|x| x.eq_ignore_ascii_case(s)))
                        .ok_or_else(|| Error::invalid(format!("unknown swing mode {s}")))?;
                    ch.push(("f_dir", code.to_string()));
                }
                _ => return Err(call.unsupported()),
            }
            u.set(&ch)?;
        }
        Ok(None)
    }
}

export_plugin!(Daikin);

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: &str = "ret=OK,pow=1,mode=4,adv=,stemp=21.0,shum=0,dt1=25.0,dt2=M,dt3=24.0,dt4=21.0,dt5=21.0,dt7=25.0,dh1=AUTO,dh2=50,dh3=0,dh4=0,dh5=0,dh7=AUTO,dhh=50,b_mode=4,b_stemp=21.0,b_shum=0,alert=255,f_rate=A,f_dir=0";

    #[test]
    fn reads_answers() {
        let m = parse(CTRL).unwrap();
        assert_eq!(m["pow"], "1");
        assert_eq!(m["adv"], "");
        assert_eq!(parse("ret=PARAM NG"), None);
        assert_eq!(unescape("%4c%69%76%69%6e%67%20%72%6f%6f%6d"), "Living room");
        assert_eq!(unescape("Office"), "Office");
        assert_eq!(unescape("50%"), "50%");
        assert_eq!(num(Some(&"-".to_string())), None);
        assert_eq!(num(Some(&"22.5".to_string())), Some(22.5));
        assert_eq!(base_url("192.168.1.50").as_deref(), Some("http://192.168.1.50"));
        assert_eq!(base_url("https://x"), None);
    }

    #[test]
    fn modes() {
        assert_eq!(ha_mode("1", "4"), "heat");
        assert_eq!(ha_mode("1", "7"), "heat_cool");
        assert_eq!(ha_mode("1", "0"), "heat_cool");
        assert_eq!(ha_mode("0", "3"), "off");
        assert_eq!(daikin_mode("cool").unwrap(), Some("3"));
        assert_eq!(daikin_mode("off").unwrap(), None);
        assert!(daikin_mode("eco").is_err());
        assert_eq!(code_of(&FAN_MODES, "Quiet"), Some("B"));
        assert_eq!(name_of(&FAN_MODES, "5"), Some("3"));
    }

    #[test]
    fn changes_keep_the_rest() {
        let m = parse(CTRL).unwrap();
        assert_eq!(control_query(&m, &[("stemp", "22.5".into())]), "pow=1&mode=4&stemp=22.5&shum=0&f_rate=A&f_dir=0");
        // Cooling takes the target cooling remembers.
        assert_eq!(control_query(&m, &[("mode", "3".into())]), "pow=1&mode=3&stemp=24.0&shum=0&f_rate=A&f_dir=0");
        assert_eq!(control_query(&m, &[("mode", "2".into())]), "pow=1&mode=2&stemp=M&shum=50&f_rate=A&f_dir=0");
        assert_eq!(control_query(&m, &[("pow", "0".into())]), "pow=0&mode=4&stemp=21.0&shum=0&f_rate=A&f_dir=0");
    }

    #[test]
    fn energy() {
        let m = parse("ret=OK,curr_day_heat=0/0/1/2/3/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0/0,prev_1day_heat=9/9,curr_day_cool=0/0/0/0/0/0/0/0/0/0/0/0/0/0/4/0/0/0/0/0/0/0/0/0").unwrap();
        assert_eq!(energy_today(&m), Some(1.0));
        assert_eq!(energy_today(&parse("ret=OK").unwrap()), None);
    }
}
