//! Tuya Wi-Fi devices (Smart Life and the hundreds of brands built on Tuya) over their
//! local connection: TCP port 6668, protocol versions 3.3, 3.4 and 3.5, encrypted with
//! each device's local key. No cloud at run time.
//!
//! A device is a set of numbered data points (DPs): `{"1": true, "20": 350}`. Without the
//! device's schema there's no telling which is brightness and which is a timer, so each
//! true/false DP becomes a switch and every other one a sensor, and `tuya_local.set_dp` writes
//! any of them. DP 1 is the main switch on nearly every device.
//!
//! The device answers status queries (`DP_QUERY`), takes changes (`CONTROL`) and sends a
//! `STATUS` frame by itself whenever something changes, so one long-lived connection with
//! a heartbeat every 10 seconds follows it. Devices take only one or two connections at a
//! time: close the phone app's local control, or another integration, if it won't connect.

mod proto;

use proto::*;
use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

const PORT: u16 = 6668;
const CONNECT: Duration = Duration::from_secs(3);
const IO: Duration = Duration::from_secs(5);
/// How long to wait for a device to answer in a version it may not speak.
const PROBE: Duration = Duration::from_secs(3);
const HEARTBEAT_MS: u64 = 10_000;
const RETRY_MS: u64 = 15_000;
const VERSIONS: [Ver; 3] = [Ver::V33, Ver::V34, Ver::V35];

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    devices: Vec<String>,
    #[serde(default = "thirty")]
    poll_seconds: u64,
}
fn thirty() -> u64 {
    30
}

/// One device from the settings: `address | device id | local key | name | options`.
#[derive(Debug, Clone)]
struct Line {
    host: String,
    id: String,
    key: [u8; 16],
    name: String,
    ver: Option<Ver>,
    labels: BTreeMap<String, String>,
}

fn parse_line(s: &str, hosts: &[String]) -> Result<Option<Line>> {
    if s.trim().is_empty() {
        return Ok(None);
    }
    let f: Vec<&str> = s.split('|').map(str::trim).collect();
    if f.len() < 3 || f[..3].iter().any(|x| x.is_empty()) {
        bail!("\"{}\" should be address | device id | local key | name (the name and options are optional)", s.trim());
    }
    let (host, id, key) = (f[0], f[1], f[2]);
    let key: [u8; 16] = key
        .as_bytes()
        .try_into()
        .map_err(|_| Error::invalid(format!("the local key for {id} should be 16 characters, not {}", key.len())))?;
    if !hosts.iter().any(|h| h.trim().eq_ignore_ascii_case(host)) {
        bail!("{host} (for {id}) isn't in the device addresses: add it there too, so the plugin may reach it");
    }
    let name = f.get(3).filter(|n| !n.is_empty()).unwrap_or(&id).to_string();
    let mut ver = None;
    let mut labels = BTreeMap::new();
    for opt in f.get(4).map(|o| o.split(',').map(str::trim).filter(|o| !o.is_empty()).collect()).unwrap_or(vec![]) {
        if let Some(v) = Ver::parse(opt) {
            ver = Some(v);
        } else if let Some((dp, label)) = opt.split_once('=')
            && !dp.trim().is_empty()
            && dp.trim().bytes().all(|b| b.is_ascii_digit())
            && !label.trim().is_empty()
        {
            labels.insert(dp.trim().to_string(), label.trim().to_string());
        } else {
            bail!("unknown option \"{opt}\" for {id}: use a version (3.3, 3.4, 3.5) or names like 1=Fan, 9=Timer");
        }
    }
    Ok(Some(Line { host: host.to_string(), id: id.to_string(), key, name, ver, labels }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Switch,
    Number,
    Text,
}

impl Kind {
    fn of(v: &Value) -> Kind {
        match v {
            Value::Bool(_) => Kind::Switch,
            Value::Number(_) => Kind::Number,
            _ => Kind::Text,
        }
    }
}

/// What's remembered between runs: the version the device speaks and its DPs, so its
/// entities are there (unavailable) while it's unreachable.
#[derive(Default, Clone, Serialize, Deserialize, PartialEq)]
struct Known {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ver: Option<Ver>,
    #[serde(default)]
    dps: BTreeMap<String, Kind>,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
    Ok(b)
}

fn secs() -> u64 {
    timers::now_ms() / 1000
}

/// The DPs in an answer or a status frame: `{"dps": ...}` (3.3) or `{"data": {"dps": ...}}`.
fn dps_of(v: &Value) -> Option<&serde_json::Map<String, Value>> {
    v.get("dps").or_else(|| v.get("data").and_then(|d| d.get("dps"))).and_then(Value::as_object)
}

enum Fail {
    /// Nothing answered on the port: trying other versions won't help.
    Unreachable(Error),
    /// It answered but not in this version, or not with this key.
    Rejected(String),
}

struct Link {
    conn: TcpConn,
    codec: Codec,
    buf: Vec<u8>,
    /// Status frames that came while waiting for an answer.
    pushes: VecDeque<Vec<u8>>,
}

impl Link {
    fn open(line: &Line, ver: Ver) -> std::result::Result<Link, Fail> {
        let conn = TcpConn::connect(&line.host, PORT, CONNECT).map_err(Fail::Unreachable)?;
        let mut link = Link { conn, codec: Codec::new(ver, line.key), buf: vec![], pushes: VecDeque::new() };
        if ver == Ver::V33 {
            return Ok(link);
        }
        let rejected = |e: String| Fail::Rejected(e);
        let local: [u8; 16] = random().map_err(|e| rejected(e.to_string()))?;
        link.send(SESS_START, &local).map_err(|e| rejected(e.to_string()))?;
        let answer = link.recv(PROBE).map_err(|e| rejected(e.to_string()))?;
        let Some((SESS_RESP, p)) = answer else {
            return Err(rejected(format!("it didn't start a {} session", ver.name())));
        };
        if p.len() < 48 || p[16..48] != hmac(&line.key, &local) {
            return Err(rejected("its session answer doesn't match the local key".into()));
        }
        let remote: [u8; 16] = p[..16].try_into().unwrap();
        link.send(SESS_FINISH, &hmac(&line.key, &remote)).map_err(|e| rejected(e.to_string()))?;
        link.codec.key = session_key(ver, &line.key, &local, &remote);
        Ok(link)
    }

    fn send(&mut self, cmd: u32, payload: &[u8]) -> Result<()> {
        let iv: [u8; 12] = if self.codec.ver == Ver::V35 { random()? } else { [0; 12] };
        let f = self.codec.encode(cmd, payload, iv);
        self.conn.write(&f)
    }

    /// The next frame, waiting up to `wait`. None when none came.
    fn recv(&mut self, wait: Duration) -> Result<Option<(u32, Vec<u8>)>> {
        loop {
            match frame_len(&self.buf) {
                Some(Err(())) => {
                    // Junk: skip to the next thing that looks like a frame.
                    let next = (1..self.buf.len().saturating_sub(3))
                        .find(|&i| frame_len(&self.buf[i..]).is_none_or(|r| r.is_ok()))
                        .unwrap_or(self.buf.len().saturating_sub(3).max(1));
                    self.buf.drain(..next.min(self.buf.len()));
                    continue;
                }
                Some(Ok(n)) if self.buf.len() >= n => {
                    let f: Vec<u8> = self.buf.drain(..n).collect();
                    return self.codec.decode(&f).map(Some).map_err(Error::msg);
                }
                _ => {}
            }
            let chunk = self.conn.read(4096, wait)?;
            if chunk.is_empty() {
                return Ok(None);
            }
            self.buf.extend_from_slice(&chunk);
        }
    }

    /// Send and wait for a frame with one of the `want` commands; status frames on the way
    /// are kept.
    fn call(&mut self, cmd: u32, payload: &Value, want: &[u32], wait: Duration) -> Result<Vec<u8>> {
        self.send(cmd, payload.to_string().as_bytes())?;
        loop {
            let Some((c, p)) = self.recv(wait)? else { bail!("no answer") };
            if want.contains(&c) {
                return Ok(p);
            }
            if c == STATUS {
                self.pushes.push_back(p);
            }
        }
    }

    fn query(&mut self, id: &str, wait: Duration) -> Result<serde_json::Map<String, Value>> {
        let (cmd, body) = match self.codec.ver {
            Ver::V33 => (DP_QUERY, json!({ "gwId": id, "devId": id, "uid": id, "t": secs().to_string() })),
            _ => (DP_QUERY_NEW, json!({})),
        };
        let p = self.call(cmd, &body, &[cmd, STATUS], wait)?;
        let v: Value = serde_json::from_slice(&p)
            .map_err(|_| Error::msg(format!("it answered \"{}\"", String::from_utf8_lossy(&p).trim())))?;
        dps_of(&v).cloned().ok_or_else(|| Error::msg(format!("an answer without data points: {v}")))
    }

    fn control(&mut self, id: &str, dps: &Value) -> Result<()> {
        match self.codec.ver {
            Ver::V33 => {
                let body = json!({ "devId": id, "uid": id, "t": secs().to_string(), "dps": dps });
                self.call(CONTROL, &body, &[CONTROL], IO)?;
            }
            _ => {
                let body = json!({ "protocol": 5, "t": secs(), "data": { "dps": dps } });
                self.call(CONTROL_NEW, &body, &[CONTROL_NEW], IO)?;
            }
        }
        Ok(())
    }

    fn heartbeat(&mut self, id: &str) -> Result<()> {
        let body = match self.codec.ver {
            Ver::V33 => json!({ "gwId": id, "devId": id }),
            _ => json!({}),
        };
        self.call(HEART_BEAT, &body, &[HEART_BEAT], IO)?;
        Ok(())
    }
}

struct Dev {
    line: Line,
    /// The version it speaks, from the settings or learned.
    ver: Option<Ver>,
    link: Option<Link>,
    dps: BTreeMap<String, Value>,
    entities: BTreeMap<String, Entity>,
    retry_at: u64,
    beat_at: u64,
    poll_at: u64,
    /// Said that it can't be reached, until it can again.
    trouble: bool,
}

impl Dev {
    fn device(&self) -> DeviceInfo {
        DeviceInfo::new(format!("tuya:{}", self.line.id), &self.line.name).manufacturer("Tuya")
    }

    fn label(&self, dp: &str, kind: Kind) -> String {
        match self.line.labels.get(dp) {
            Some(l) => format!("{} {l}", self.line.name),
            None if dp == "1" && kind == Kind::Switch => self.line.name.clone(),
            None => format!("{} {dp}", self.line.name),
        }
    }

    /// The entity for a DP, made the first time it's seen.
    fn entity(&mut self, dp: &str, kind: Kind) -> Result<&mut Entity> {
        if !self.entities.contains_key(dp) {
            let domain = if kind == Kind::Switch { "switch" } else { "sensor" };
            let e = Entity::register(
                EntityDescription::new(domain, format!("tuya-{}-{dp}", self.line.id))
                    .name(self.label(dp, kind))
                    .device(&self.device()),
                "unknown",
                json!({ "dp": dp }),
            )?;
            self.entities.insert(dp.to_string(), e);
        }
        Ok(self.entities.get_mut(dp).expect("just added"))
    }

    fn show(&mut self, dp: &str, v: &Value) -> Result<()> {
        let state = match v {
            Value::Bool(b) => (if *b { "on" } else { "off" }).to_string(),
            Value::String(s) => s.chars().take(255).collect(),
            Value::Null => "unknown".to_string(),
            v => v.to_string(),
        };
        self.entity(dp, Kind::of(v))?.set(&state, json!({ "dp": dp }))?;
        Ok(())
    }

    /// Take in DPs from an answer or a status frame.
    fn apply(&mut self, dps: &serde_json::Map<String, Value>) -> Result<()> {
        for (dp, v) in dps {
            self.dps.insert(dp.clone(), v.clone());
            self.show(dp, v)?;
        }
        Ok(())
    }

    fn lost(&mut self, why: &str) {
        if self.link.take().is_some() {
            warn!("lost the connection to {}: {why}", self.line.name);
        }
        for e in self.entities.values_mut() {
            let _ = e.unavailable();
        }
        self.retry_at = timers::now_ms() + RETRY_MS;
    }

    /// Connect, working out the version when it isn't known, and read every DP.
    fn connect(&mut self) -> Result<()> {
        let tries: Vec<Ver> = self.ver.map(|v| vec![v]).unwrap_or(VERSIONS.to_vec());
        let mut last = String::new();
        for v in &tries {
            let wait = if tries.len() > 1 { PROBE } else { IO };
            let mut link = match Link::open(&self.line, *v) {
                Ok(l) => l,
                Err(Fail::Unreachable(e)) => return Err(e),
                Err(Fail::Rejected(e)) => {
                    last = e;
                    continue;
                }
            };
            match link.query(&self.line.id, wait) {
                Ok(dps) => {
                    self.ver = Some(*v);
                    self.link = Some(link);
                    self.apply(&dps)?;
                    let now = timers::now_ms();
                    self.beat_at = now + HEARTBEAT_MS;
                    return Ok(());
                }
                Err(e) => last = e.to_string(),
            }
        }
        // A learned version may be out of date after a firmware update: work it out again.
        if self.line.ver.is_none() {
            self.ver = None;
        }
        if tries.len() > 1 {
            bail!(
                "it didn't answer in 3.3, 3.4 or 3.5 ({last}): check its local key, which changes when the device is paired in the app again"
            );
        }
        bail!("{last}");
    }

    /// Status frames waiting, read already or still on the connection.
    fn drain(&mut self) -> Result<()> {
        loop {
            let Some(link) = self.link.as_mut() else { return Ok(()) };
            let p = match link.pushes.pop_front() {
                Some(p) => p,
                None => match link.recv(Duration::ZERO) {
                    Ok(Some((STATUS, p))) => p,
                    Ok(Some(_)) => continue,
                    Ok(None) => return Ok(()),
                    Err(e) => {
                        self.lost(&e.to_string());
                        return Ok(());
                    }
                },
            };
            match serde_json::from_slice::<Value>(&p) {
                Ok(v) => match dps_of(&v) {
                    Some(dps) => self.apply(&dps.clone())?,
                    None => debug!("{}: status without data points: {v}", self.line.name),
                },
                Err(_) => debug!("{}: unreadable status", self.line.name),
            }
        }
    }

    fn set(&mut self, dps: &Value) -> Result<()> {
        let id = self.line.id.clone();
        let Some(link) = self.link.as_mut() else {
            bail!("{} isn't connected", self.line.name);
        };
        if let Err(e) = link.control(&id, dps) {
            self.lost(&e.to_string());
            return Err(e);
        }
        self.drain()
    }
}

struct Tuya {
    devs: Vec<Dev>,
    known: BTreeMap<String, Known>,
    poll_ms: u64,
}

impl Tuya {
    fn remember(&mut self) {
        let mut known = BTreeMap::new();
        for d in &self.devs {
            let k = Known {
                ver: if d.line.ver.is_some() { None } else { d.ver },
                dps: d.dps.iter().map(|(dp, v)| (dp.clone(), Kind::of(v))).collect(),
            };
            let old = self.known.get(&d.line.id).cloned().unwrap_or_default();
            // Keep DPs known from before that this run hasn't seen yet.
            let mut k = k;
            for (dp, kind) in old.dps {
                k.dps.entry(dp).or_insert(kind);
            }
            known.insert(d.line.id.clone(), k);
        }
        if known != self.known {
            self.known = known;
            if let Err(e) = storage::set_json("known", &self.known) {
                warn!("couldn't save what was learned about the devices: {e}");
            }
        }
    }

    fn tick(&mut self) -> Result<()> {
        let now = timers::now_ms();
        let poll_ms = self.poll_ms;
        for d in self.devs.iter_mut() {
            if d.link.is_none() {
                if now < d.retry_at {
                    continue;
                }
                match d.connect() {
                    Ok(()) => {
                        info!("{} connected (Tuya {})", d.line.name, d.ver.map(Ver::name).unwrap_or("?"));
                        d.trouble = false;
                        d.poll_at = now + poll_ms;
                    }
                    Err(e) => {
                        if !d.trouble {
                            warn!("can't reach {} at {}: {e}", d.line.name, d.line.host);
                            d.trouble = true;
                        }
                        d.lost(&e.to_string());
                    }
                }
                continue;
            }
            d.drain()?;
            let id = d.line.id.clone();
            if d.link.is_some() && now >= d.poll_at {
                d.poll_at = now + poll_ms;
                d.beat_at = now + HEARTBEAT_MS;
                match d.link.as_mut().map(|l| l.query(&id, IO)) {
                    Some(Ok(dps)) => d.apply(&dps)?,
                    Some(Err(e)) => d.lost(&e.to_string()),
                    None => {}
                }
            } else if d.link.is_some() && now >= d.beat_at {
                d.beat_at = now + HEARTBEAT_MS;
                if let Some(Err(e)) = d.link.as_mut().map(|l| l.heartbeat(&id)) {
                    d.lost(&e.to_string());
                }
            }
            d.drain()?;
        }
        self.remember();
        Ok(())
    }

    /// The device and DP behind an entity.
    fn find(&self, eid: &str) -> Option<(usize, String)> {
        self.devs
            .iter()
            .enumerate()
            .find_map(|(i, d)| d.entities.iter().find(|(_, e)| e.id == eid).map(|(dp, _)| (i, dp.clone())))
    }
}

impl Plugin for Tuya {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let mut lines = vec![];
        for s in &cfg.devices {
            if let Some(l) = parse_line(s, &cfg.hosts)? {
                if lines.iter().any(|o: &Line| o.id == l.id) {
                    bail!("{} is listed twice", l.id);
                }
                lines.push(l);
            }
        }
        if lines.is_empty() {
            bail!("no devices: add one per line as address | device id | local key | name");
        }
        ServiceDef::new("tuya_local", "set_dp")
            .description("Set a data point on the device behind the entity: `dp` (its number) and `value` (true/false, a number or text).")
            .register()?;
        let known: BTreeMap<String, Known> = storage::get_json("known").ok().flatten().unwrap_or_default();
        let mut devs = vec![];
        for line in lines {
            let k = known.get(&line.id).cloned().unwrap_or_default();
            let mut d = Dev {
                ver: line.ver.or(k.ver),
                line,
                link: None,
                dps: BTreeMap::new(),
                entities: BTreeMap::new(),
                retry_at: 0,
                beat_at: 0,
                poll_at: 0,
                trouble: false,
            };
            for (dp, kind) in &k.dps {
                d.entity(dp, *kind)?.unavailable()?;
            }
            devs.push(d);
        }
        let mut me = Tuya { devs, known, poll_ms: cfg.poll_seconds.max(5) * 1000 };
        me.tick()?;
        timers::every("tick", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "tick" => self.tick(),
            _ => Ok(()),
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let mut changes: BTreeMap<usize, serde_json::Map<String, Value>> = BTreeMap::new();
        for eid in &call.entity_ids {
            let Some((i, dp)) = self.find(eid) else { continue };
            let d = &self.devs[i];
            let (key, value) = match (call.domain.as_str(), call.service.as_str()) {
                ("switch" | "homeassistant", "turn_on") => (dp, json!(true)),
                ("switch" | "homeassistant", "turn_off") => (dp, json!(false)),
                ("switch" | "homeassistant", "toggle") => {
                    let on = d.dps.get(&dp).and_then(Value::as_bool).unwrap_or(false);
                    (dp, json!(!on))
                }
                ("tuya_local", "set_dp") => {
                    let want = match call.data.get("dp") {
                        Some(Value::Number(n)) => n.to_string(),
                        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                        _ => bail!("set_dp needs `dp`, the data point's number"),
                    };
                    let value =
                        call.data.get("value").cloned().ok_or_else(|| Error::invalid("set_dp needs `value`"))?;
                    (want, value)
                }
                _ => return Err(call.unsupported()),
            };
            changes.entry(i).or_default().insert(key, value);
        }
        for (i, dps) in changes {
            self.devs[i].set(&Value::Object(dps))?;
        }
        self.remember();
        Ok(None)
    }
}

export_plugin!(Tuya);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_device_lines() {
        let hosts = vec!["192.168.1.40".to_string()];
        let l = parse_line(
            "192.168.1.40 | bf1234567890abcdef | 0123456789abcdef | Desk lamp | 3.4, 1=Power, 22=Brightness",
            &hosts,
        )
        .unwrap()
        .unwrap();
        assert_eq!(l.id, "bf1234567890abcdef");
        assert_eq!(&l.key, b"0123456789abcdef");
        assert_eq!(l.name, "Desk lamp");
        assert_eq!(l.ver, Some(Ver::V34));
        assert_eq!(l.labels["22"], "Brightness");
        let l = parse_line("192.168.1.40|abc|0123456789abcdef", &hosts).unwrap().unwrap();
        assert_eq!((l.name.as_str(), l.ver), ("abc", None));
        assert!(parse_line("  ", &hosts).unwrap().is_none());
        let err = |s| parse_line(s, &hosts).unwrap_err().to_string();
        assert!(err("192.168.1.40 | abc | short").contains("16 characters"));
        assert!(err("192.168.1.41 | abc | 0123456789abcdef").contains("isn't in the device addresses"));
        assert!(err("192.168.1.40 | abc | 0123456789abcdef | x | 3.9").contains("unknown option"));
        assert!(err("192.168.1.40 | abc").contains("address | device id"));
    }

    #[test]
    fn data_points_from_either_shape() {
        let a = json!({ "devId": "x", "dps": { "1": true } });
        let b = json!({ "protocol": 4, "t": 1, "data": { "dps": { "1": false, "20": 300 } } });
        assert_eq!(dps_of(&a).unwrap()["1"], json!(true));
        assert_eq!(dps_of(&b).unwrap()["20"], json!(300));
        assert!(dps_of(&json!({})).is_none());
    }
}
