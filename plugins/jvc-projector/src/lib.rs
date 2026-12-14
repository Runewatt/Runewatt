//! JVC D-ILA projector over the LAN control protocol (TCP 20554).
//!
//! Wire format (JVC "External Command Spec for D-ILA projector"):
//!   device → "PJ_OK"          client → "PJREQ" | "PJREQ_<auth>"     device → "PJACK" | "PJNAK"
//!   operation: '!' 0x89 0x01 <cmd> <data> '\n'   → ack  0x06 0x89 0x01 <cmd[0..2]> '\n'
//!   reference: '?' 0x89 0x01 <cmd> '\n'          → ack, then '@' 0x89 0x01 <cmd[0..2]> <value> '\n'
//! Auth (2024+ models require a network password): first try the password
//! NUL-padded to 16 bytes; on PJNAK retry with hex(sha256(password + "JVCKWPJ")).
//!
//! Entities: remote (power + send_command), power-status sensor, input and
//! picture-mode selects, light-source hours, signal binary sensor.
//! Service: `jvc_projector.send_raw` for arbitrary commands, with a response.

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const PORT: u16 = 20554;
const UNIT: [u8; 2] = [0x89, 0x01];
const IO: Duration = Duration::from_secs(3);

const INPUTS: &[(&str, &str)] = &[("6", "hdmi1"), ("7", "hdmi2")];
/// Common picture modes (CS20191+/CS20241 share these codes; model-specific
/// extras are reported as "unknown-XX").
const PICTURE_MODES: &[(&str, &str)] = &[
    ("00", "film"),
    ("01", "cinema"),
    ("03", "natural"),
    ("04", "hdr10"),
    ("0B", "frame-adapt-hdr"),
    ("0C", "user-1"),
    ("0D", "user-2"),
    ("0E", "user-3"),
    ("0F", "user-4"),
    ("10", "user-5"),
    ("11", "user-6"),
    ("14", "hlg"),
    ("15", "hdr10+"),
    ("17", "filmmaker-mode"),
    ("18", "frame-adapt-hdr2"),
    ("19", "frame-adapt-hdr3"),
    ("1B", "vivid"),
];
const REMOTE_KEYS: &[(&str, &str)] = &[
    ("ok", "732F"),
    ("menu", "732E"),
    ("back", "7303"),
    ("hide", "731D"),
    ("up", "7301"),
    ("down", "7302"),
    ("left", "7336"),
    ("right", "7334"),
    ("info", "7374"),
    ("input", "7308"),
];

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default = "default_name")]
    name: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_name() -> String {
    "JVC Projector".into()
}
fn default_poll() -> u64 {
    15
}

fn power_name(code: &str) -> &'static str {
    match code {
        "0" => "standby",
        "1" => "on",
        "2" => "cooling",
        "3" => "warming",
        "4" => "error",
        _ => "unknown",
    }
}

fn lookup<'a>(table: &'a [(&'a str, &'a str)], code: &str) -> Option<&'a str> {
    table.iter().find(|(c, _)| c.eq_ignore_ascii_case(code)).map(|(_, n)| *n)
}
fn rlookup<'a>(table: &'a [(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    table.iter().find(|(_, n)| *n == name).map(|(c, _)| *c)
}

/// One authenticated session. JVC projectors accept a single client at a
/// time, so the plugin connects, does its work and drops the connection.
struct Session {
    conn: TcpConn,
}

impl Session {
    fn open(host: &str, password: Option<&str>, use_hash: &mut bool) -> Result<Self> {
        let conn = TcpConn::connect(host, PORT, IO)?;
        match conn.read_exact(5, IO)?.as_slice() {
            b"PJ_OK" => {}
            b"PJ_NG" => bail!("projector is busy with another client"),
            other => bail!("unexpected greeting {:?}", String::from_utf8_lossy(other)),
        }
        let Some(pw) = password.filter(|p| !p.is_empty()) else {
            conn.write(b"PJREQ")?;
            return Self::expect_ack(conn);
        };
        let hashed = hex(&Sha256::digest(format!("{pw}JVCKWPJ").as_bytes()));
        let mut padded = pw.as_bytes().to_vec();
        padded.resize(padded.len().max(16), 0);
        let first: Vec<u8> = if *use_hash { hashed.as_bytes().to_vec() } else { padded };
        conn.write(&[b"PJREQ_".as_slice(), &first].concat())?;
        let resp = conn.read_exact(5, IO)?;
        if resp == b"PJNAK" && !*use_hash {
            conn.write(&[b"PJREQ_".as_slice(), hashed.as_bytes()].concat())?;
            let resp = conn.read_exact(5, IO)?;
            if resp == b"PJACK" {
                *use_hash = true;
                return Ok(Self { conn });
            }
            return Err(Error::needs_setup(
                "the projector turned the network password down: check it in the plugin's settings",
            ));
        }
        if resp != b"PJACK" {
            return Err(Error::needs_setup(
                "the projector turned the network password down: check it in the plugin's settings",
            ));
        }
        Ok(Self { conn })
    }

    fn expect_ack(conn: TcpConn) -> Result<Self> {
        match conn.read_exact(5, IO)?.as_slice() {
            b"PJACK" => Ok(Self { conn }),
            b"PJNAK" => {
                Err(Error::needs_setup("the projector wants its network password: enter it in the plugin's settings"))
            }
            other => bail!("bad handshake {:?}", String::from_utf8_lossy(other)),
        }
    }

    fn frame(head: u8, cmd: &str) -> Vec<u8> {
        let mut f = vec![head, UNIT[0], UNIT[1]];
        f.extend_from_slice(cmd.as_bytes());
        f.push(b'\n');
        f
    }

    fn check_ack(&self, cmd: &str) -> Result<()> {
        let line = self.conn.read_until(b"\n", 64, IO)?;
        let want = [&[0x06, UNIT[0], UNIT[1]], &cmd.as_bytes()[..2]].concat();
        if !line.starts_with(&want) {
            bail!("bad ack for {cmd}: {:?}", String::from_utf8_lossy(&line));
        }
        Ok(())
    }

    /// Operation command, e.g. op("PW1").
    fn op(&self, cmd: &str) -> Result<()> {
        self.conn.write(&Self::frame(b'!', cmd))?;
        self.check_ack(cmd)
    }

    /// Reference command, e.g. reference("PW") -> "1".
    fn reference(&self, cmd: &str) -> Result<String> {
        self.conn.write(&Self::frame(b'?', cmd))?;
        self.check_ack(cmd)?;
        let line = self.conn.read_until(b"\n", 256, IO)?;
        let head = [&[b'@', UNIT[0], UNIT[1]], &cmd.as_bytes()[..2]].concat();
        if !line.starts_with(&head) {
            bail!("bad response for {cmd}: {:?}", String::from_utf8_lossy(&line));
        }
        Ok(String::from_utf8_lossy(&line[5..line.len() - 1]).into_owned())
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[derive(Default, Clone)]
struct Snapshot {
    power: String,
    input: Option<String>,
    picture: Option<String>,
    light_hours: Option<u64>,
    signal: Option<bool>,
}

struct Jvc {
    cfg: Cfg,
    use_hash: bool,
    model: String,
    remote: Entity,
    power: Entity,
    input: Entity,
    picture: Entity,
    light: Entity,
    signal: Entity,
    failures: u32,
}

impl Jvc {
    fn session(&mut self) -> Result<Session> {
        let pw = self.cfg.password.clone();
        Session::open(&self.cfg.host, pw.as_deref(), &mut self.use_hash)
    }

    fn read_snapshot(&mut self) -> Result<Snapshot> {
        let s = self.session()?;
        let mut snap = Snapshot { power: power_name(&s.reference("PW")?).into(), ..Default::default() };
        if snap.power == "on" {
            // These references are only answered while the lamp/laser is on.
            snap.input = s
                .reference("IP")
                .ok()
                .map(|c| lookup(INPUTS, &c).map(str::to_string).unwrap_or(format!("unknown-{c}")));
            snap.picture = s
                .reference("PMPM")
                .ok()
                .map(|c| lookup(PICTURE_MODES, &c).map(str::to_string).unwrap_or(format!("unknown-{c}")));
            snap.signal = s.reference("SC").ok().map(|c| c == "1");
        }
        snap.light_hours = s.reference("IFLT").ok().and_then(|h| u64::from_str_radix(&h, 16).ok());
        Ok(snap)
    }

    fn publish(&mut self, snap: &Snapshot) -> Result<()> {
        let on = matches!(snap.power.as_str(), "on" | "warming");
        self.remote.set(if on { "on" } else { "off" }, json!({ "power_status": snap.power, "model": self.model }))?;
        let options: Vec<&str> = ["standby", "on", "warming", "cooling", "error"].to_vec();
        self.power.set(&snap.power, json!({ "options": options }))?;
        let inputs: Vec<&str> = INPUTS.iter().map(|(_, n)| *n).collect();
        let modes: Vec<&str> = PICTURE_MODES.iter().map(|(_, n)| *n).collect();
        match &snap.input {
            Some(i) => self.input.set(i, json!({ "options": inputs }))?,
            None => self.input.set("unknown", json!({ "options": inputs }))?,
        };
        match &snap.picture {
            Some(p) => self.picture.set(p, json!({ "options": modes }))?,
            None => self.picture.set("unknown", json!({ "options": modes }))?,
        };
        if let Some(h) = snap.light_hours {
            self.light.set(&h.to_string(), json!({ "unit_of_measurement": "h", "device_class": "duration" }))?;
        }
        let sig = match snap.signal {
            Some(true) => "on",
            Some(false) => "off",
            None => "unknown",
        };
        self.signal.set(sig, json!({}))?;
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        match self.read_snapshot() {
            Ok(s) => {
                self.failures = 0;
                self.publish(&s)
            }
            Err(e) => {
                self.failures += 1;
                // Projectors drop off the network in deep standby; go unavailable after 3 misses.
                if self.failures >= 3 {
                    for ent in [
                        &mut self.remote,
                        &mut self.power,
                        &mut self.input,
                        &mut self.picture,
                        &mut self.light,
                        &mut self.signal,
                    ] {
                        ent.unavailable()?;
                    }
                }
                Err(e)
            }
        }
    }

    fn require_on(&mut self) -> Result<Session> {
        let s = self.session()?;
        let p = power_name(&s.reference("PW")?);
        if p != "on" {
            bail!("projector is {p}; this command needs it to be on");
        }
        Ok(s)
    }
}

impl Plugin for Jvc {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let mut use_hash = false;
        // Probe once so a bad host or password fails setup loudly.
        let (model, mac) = {
            let s = Session::open(&cfg.host, cfg.password.as_deref(), &mut use_hash)?;
            (s.reference("MD").unwrap_or_else(|_| "JVC D-ILA".into()), s.reference("LSMA").ok())
        };
        let id = mac.clone().unwrap_or_else(|| cfg.host.clone());
        let dev = DeviceInfo::new(format!("jvc:{id}"), &cfg.name).manufacturer("JVC").model(model.trim());
        let e = |domain: &str, key: &str, name: &str| {
            EntityDescription::new(domain, format!("{id}-{key}")).name(format!("{} {name}", cfg.name)).device(&dev)
        };

        let remote = Entity::register(
            EntityDescription::new("remote", format!("{id}-remote")).name(&cfg.name).device(&dev),
            "off",
            json!({}),
        )?;
        let power = Entity::register(e("sensor", "power", "Power Status").device_class("enum"), "unknown", json!({}))?;
        let input = Entity::register(e("select", "input", "Input"), "unknown", json!({}))?;
        let picture = Entity::register(e("select", "picture-mode", "Picture Mode"), "unknown", json!({}))?;
        let light = Entity::register(
            e("sensor", "light-time", "Light Time").device_class("duration").unit("h").diagnostic(),
            "unknown",
            json!({}),
        )?;
        let signal = Entity::register(e("binary_sensor", "signal", "Signal"), "unknown", json!({}))?;

        ServiceDef::new("jvc_projector", "send_raw")
            .description("Send a raw D-ILA command. {\"op\": \"PMPM01\"} or {\"ref\": \"IFLT\"}.")
            .schema(json!({"type": "object", "properties": {"op": {"type": "string"}, "ref": {"type": "string"}}}))
            .response(ResponseSupport::Optional)
            .register()?;

        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(5)))?;
        let mut me = Jvc {
            cfg,
            use_hash,
            model: model.trim().to_string(),
            remote,
            power,
            input,
            picture,
            light,
            signal,
            failures: 0,
        };
        if let Err(e) = me.refresh() {
            warn!("initial refresh failed: {e}");
        }
        info!("JVC projector {} ready ({})", me.model, if me.use_hash { "hashed auth" } else { "plain auth" });
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.refresh()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("remote", "turn_on") => self.session()?.op("PW1")?,
            ("remote", "turn_off") => self.session()?.op("PW0")?,
            ("remote", "send_command") => {
                let cmds: Vec<String> = match call.data.get("command") {
                    Some(Value::String(s)) => vec![s.clone()],
                    Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
                    _ => bail!("send_command needs `command`"),
                };
                let s = self.require_on()?;
                for c in cmds {
                    let code = lookup(REMOTE_KEYS, &c).ok_or_else(|| Error::msg(format!("unknown remote key {c}")))?;
                    s.op(&format!("RC{code}"))?;
                }
            }
            ("select", "select_option") => {
                let opt = call.str("option").ok_or("select_option needs `option`")?.to_string();
                let is_input = call.entity_ids.contains(&self.input.id);
                let (table, prefix) = if is_input { (INPUTS, "IP") } else { (PICTURE_MODES, "PMPM") };
                let code = rlookup(table, &opt).ok_or_else(|| Error::msg(format!("unknown option {opt}")))?;
                self.require_on()?.op(&format!("{prefix}{code}"))?;
            }
            ("jvc_projector", "send_raw") => {
                let s = self.session()?;
                if let Some(op) = call.str("op") {
                    s.op(op)?;
                    return Ok(Some(json!({ "ack": true })));
                }
                let r = call.str("ref").ok_or("send_raw needs `op` or `ref`")?;
                return Ok(Some(json!({ "value": s.reference(r)? })));
            }
            _ => return Err(call.unsupported()),
        }
        self.refresh()?;
        Ok(None)
    }
}

export_plugin!(Jvc);
