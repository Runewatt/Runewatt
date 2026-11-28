//! Lutron Caséta (Smart Bridge / Smart Bridge Pro) over LEAP.
//!
//! ```text
//! Pairing (`lutron.pair`, once):
//!   1. keystore: import Lutron's published pairing credential ("lap"),
//!      generate our own RSA-2048 key ("leap") and a CSR for it.
//!   2. TLS to :8083 presenting "lap"; the user presses the bridge's button;
//!      the bridge sends a status with "PhysicalAccess".
//!   3. Send the CSR (/pair, CommandType CSR); the bridge returns our signed
//!      certificate + its root CA. The certificate goes into the keystore
//!      (the private key never leaves the host), the CA into storage.
//! Control: TLS to :8081 presenting "leap", verifying the bridge against its CA.
//!   Newline-delimited JSON: {"CommuniqueType","Header":{"ClientTag","Url"},"Body"}.
//!   ReadRequest /device, /button, /zone/<id>/status; SubscribeRequest
//!   /button/<id>/status/event and /occupancygroup/status;
//!   CreateRequest /zone/<id>/commandprocessor {GoToLevel|GoToDimmedLevel|GoToFanSpeed|Raise|Lower|Stop}.
//!   Zone changes arrive unsolicited; the connection is drained every second.
//! ```

use runewatt_plugin_sdk::lan::{KeyAlgorithm, TcpConn, TlsExt, Trust, keystore, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::BTreeMap;

include!(concat!(env!("OUT_DIR"), "/lap_real.rs"));
const LAP_CERT: &str = include_str!(concat!(env!("OUT_DIR"), "/lap-cert.pem"));
const LAP_KEY: &str = include_str!(concat!(env!("OUT_DIR"), "/lap-key.pem"));
const LUTRON_ROOT: &str = include_str!(concat!(env!("OUT_DIR"), "/lutron-root-ca.pem"));

const PAIR_PORT: u16 = 8083;
const LEAP_PORT: u16 = 8081;
const BUTTON_WINDOW_MS: u64 = 180_000;
const IO: Duration = Duration::from_secs(5);

const DIMMERS: &[&str] = &[
    "WallDimmer",
    "PlugInDimmer",
    "InLineDimmer",
    "SunnataDimmer",
    "TempInWallPaddleDimmer",
    "WallDimmerWithPreset",
    "DivaSmartDimmer",
];
const SWITCHES: &[&str] = &[
    "WallSwitch",
    "OutdoorPlugInSwitch",
    "PlugInSwitch",
    "InLineSwitch",
    "PowPakSwitch",
    "SunnataSwitch",
    "TempInWallPaddleSwitch",
    "DivaSmartSwitch",
];
const FANS: &[&str] = &["CasetaFanSpeedController", "MaestroFanSpeedController", "FanSpeed"];
const SHADES: &[&str] = &[
    "SerenaHoneycombShade",
    "SerenaRollerShade",
    "TriathlonHoneycombShade",
    "TriathlonEssentialsRollerShade",
    "TriathlonRollerShade",
    "QsWirelessShade",
    "Shade",
    "PalladiomWireFreeShade",
    "SerenaEssentialsRollerShade",
];
const FAN_SPEEDS: &[(&str, u8)] = &[("Off", 0), ("Low", 25), ("Medium", 50), ("MediumHigh", 75), ("High", 100)];

#[derive(Deserialize)]
struct Cfg {
    host: String,
}

/// Newline-delimited JSON over a TLS connection.
struct Leap {
    conn: TcpConn,
    buf: Vec<u8>,
    tag: u64,
}

impl Leap {
    fn new(conn: TcpConn) -> Self {
        Self { conn, buf: vec![], tag: 0 }
    }
    fn send(&self, v: &Value) -> Result<()> {
        let mut line = v.to_string().into_bytes();
        line.extend_from_slice(b"\r\n");
        self.conn.write(&line)
    }
    /// Everything currently readable, as parsed messages (non-blocking).
    fn drain(&mut self) -> Result<Vec<Value>> {
        loop {
            let chunk = self.conn.read(64 * 1024, Duration::from_millis(0))?;
            if chunk.is_empty() {
                break;
            }
            self.buf.extend(chunk);
        }
        let mut out = vec![];
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let text = String::from_utf8_lossy(&line);
            if !text.trim().is_empty() {
                out.push(runewatt_plugin_sdk::serde_json::from_str(text.trim())?);
            }
        }
        Ok(out)
    }
    /// One message, waiting up to the IO timeout.
    fn next(&mut self) -> Result<Value> {
        let line = self.conn.read_until(b"\n", 1 << 20, IO)?;
        let mut all = std::mem::take(&mut self.buf);
        all.extend(line);
        let text = String::from_utf8_lossy(&all);
        Ok(runewatt_plugin_sdk::serde_json::from_str(text.trim())?)
    }
    fn next_tag(&mut self) -> String {
        self.tag += 1;
        format!("h{}", self.tag)
    }
}

fn id(href: &Value) -> Option<String> {
    href.as_str().and_then(|h| h.rsplit('/').next()).map(String::from)
}

fn fade(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

#[derive(Clone, Debug)]
enum Kind {
    Dimmer,
    Switch,
    Fan,
    Shade,
}

struct Zone {
    kind: Kind,
    entity: Entity,
    level: i64,
    fan: Option<String>,
}

struct ButtonInfo {
    number: i64,
    device: String,
    serial: String,
    area: String,
}

enum Phase {
    Unpaired,
    WaitingForButton { leap: Leap, csr: String, deadline: u64 },
    WaitingForCert { leap: Leap, deadline: u64 },
    Connected { leap: Leap },
    Disconnected { retry_at: u64 },
}

struct Caseta {
    host: String,
    phase: Phase,
    zones: BTreeMap<String, Zone>,
    buttons: BTreeMap<String, ButtonInfo>,
    /// subscription ClientTag -> button id
    button_tags: BTreeMap<String, String>,
    occupancy: BTreeMap<String, Entity>,
    occupancy_areas: BTreeMap<String, String>,
    areas: BTreeMap<String, String>,
    ticks: u64,
}

impl Caseta {
    // ---- pairing --------------------------------------------------------

    fn start_pairing(&mut self) -> Result<Value> {
        if !LAP_IS_REAL {
            warn!(
                "built with a placeholder pairing credential: a real Smart Bridge will refuse it. Run scripts/fetch-lutron-lap.sh and rebuild."
            );
        }
        keystore::import_shared("lap", LAP_CERT, LAP_KEY)?;
        keystore::generate("leap", KeyAlgorithm::Rsa2048)?;
        let csr = keystore::certificate_request("leap", "runewatt")?;
        let opts = tls(Trust::TrustOnFirstUse).no_hostname().identity("lap");
        let conn = TcpConn::connect_tls(&self.host, PAIR_PORT, opts, IO).map_err(|e| {
            if LAP_IS_REAL {
                e
            } else {
                Error::msg(format!("{e} (placeholder pairing credential: run scripts/fetch-lutron-lap.sh)"))
            }
        })?;
        self.phase =
            Phase::WaitingForButton { leap: Leap::new(conn), csr, deadline: timers::now_ms() + BUTTON_WINDOW_MS };
        info!("pairing: press the small black button on the back of the Smart Bridge within 3 minutes");
        Ok(json!({ "status": "press the small black button on the back of the Smart Bridge within 3 minutes" }))
    }

    fn step_pairing(&mut self) -> Result<()> {
        let now = timers::now_ms();
        match std::mem::replace(&mut self.phase, Phase::Unpaired) {
            Phase::WaitingForButton { mut leap, csr, deadline } => {
                let pressed = leap.drain()?.iter().any(|m| {
                    m.pointer("/Header/ContentType").and_then(Value::as_str).is_some_and(|c| c.starts_with("status;"))
                        && m.pointer("/Body/Status/Permissions")
                            .and_then(Value::as_array)
                            .is_some_and(|p| p.iter().any(|x| x == "PhysicalAccess"))
                });
                if pressed {
                    leap.send(&json!({
                        "Header": { "RequestType": "Execute", "Url": "/pair", "ClientTag": "get-cert" },
                        "Body": { "CommandType": "CSR", "Parameters": { "CSR": csr, "DisplayName": "runewatt", "DeviceUID": "000000000000", "Role": "Admin" } }
                    }))?;
                    self.phase = Phase::WaitingForCert { leap, deadline: now + 30_000 };
                } else if now > deadline {
                    warn!("pairing timed out: the bridge button wasn't pressed");
                } else {
                    self.phase = Phase::WaitingForButton { leap, csr, deadline };
                }
            }
            Phase::WaitingForCert { mut leap, deadline } => {
                let msgs = leap.drain()?;
                if let Some(m) = msgs.iter().find(|m| m.pointer("/Header/ClientTag") == Some(&json!("get-cert"))) {
                    let cert = m
                        .pointer("/Body/SigningResult/Certificate")
                        .and_then(Value::as_str)
                        .ok_or("bridge sent no certificate")?;
                    let ca = m
                        .pointer("/Body/SigningResult/RootCertificate")
                        .and_then(Value::as_str)
                        .ok_or("bridge sent no root certificate")?;
                    keystore::set_certificate("leap", cert)?;
                    storage::set_string("bridge_ca", ca)?;
                    keystore::delete("lap")?;
                    info!("paired with the Smart Bridge");
                    self.connect()?;
                } else if now > deadline {
                    warn!("pairing failed: no certificate from the bridge");
                } else {
                    self.phase = Phase::WaitingForCert { leap, deadline };
                }
            }
            other => self.phase = other,
        }
        Ok(())
    }

    // ---- LEAP session ---------------------------------------------------

    fn open(&self) -> Result<TcpConn> {
        let ca = storage::get_string("bridge_ca")?.ok_or("not paired: call lutron.pair")?;
        let attempt = |ca: &str| {
            TcpConn::connect_tls(
                &self.host,
                LEAP_PORT,
                tls(Trust::CaPem(ca.to_string())).no_hostname().identity("leap"),
                IO,
            )
        };
        match attempt(&ca) {
            Ok(c) => Ok(c),
            // Some bridges chain to Lutron's root rather than the CA they hand out.
            Err(e) if !LUTRON_ROOT.trim().is_empty() => attempt(LUTRON_ROOT).map_err(|_| e),
            Err(e) => Err(e),
        }
    }

    fn request(&mut self, kind: &str, url: &str, body: Option<Value>) -> Result<Value> {
        let Phase::Connected { leap } = &mut self.phase else { bail!("not connected to the Smart Bridge") };
        let tag = leap.next_tag();
        let mut msg = json!({ "CommuniqueType": kind, "Header": { "ClientTag": tag, "Url": url } });
        if let Some(b) = body {
            msg["Body"] = b;
        }
        leap.send(&msg)?;
        let mut pending = vec![];
        let resp = loop {
            let Phase::Connected { leap } = &mut self.phase else { unreachable!() };
            let m = leap.next()?;
            if m.pointer("/Header/ClientTag") == Some(&json!(tag)) {
                break m;
            }
            pending.push(m);
        };
        for m in pending {
            self.dispatch(&m)?;
        }
        let status = resp.pointer("/Header/StatusCode").and_then(Value::as_str).unwrap_or("");
        if !status.starts_with('2') {
            bail!("{kind} {url} failed: {status}");
        }
        Ok(resp)
    }

    fn connect(&mut self) -> Result<()> {
        self.phase = Phase::Connected { leap: Leap::new(self.open()?) };
        let ping = self.request("ReadRequest", "/server/1/status/ping", None)?;
        let version = ping.pointer("/Body/PingResponse/LEAPVersion").cloned().unwrap_or(Value::Null);
        if let Ok(a) = self.request("ReadRequest", "/area", None) {
            for area in a.pointer("/Body/Areas").and_then(Value::as_array).into_iter().flatten() {
                if let (Some(i), Some(n)) = (id(&area["href"]), area["Name"].as_str()) {
                    self.areas.insert(i, n.to_string());
                }
            }
        }
        let devices = self.request("ReadRequest", "/device", None)?;
        let mut groups: BTreeMap<String, (String, String, String)> = BTreeMap::new();
        for d in devices.pointer("/Body/Devices").and_then(Value::as_array).cloned().unwrap_or_default() {
            let ty = d["DeviceType"].as_str().unwrap_or("");
            let name = d["FullyQualifiedName"]
                .as_array()
                .map(|p| p.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
                .unwrap_or_else(|| d["Name"].as_str().unwrap_or("Lutron").to_string());
            let serial = d["SerialNumber"].to_string().trim_matches('"').to_string();
            let area = id(&d["AssociatedArea"]["href"]).and_then(|a| self.areas.get(&a).cloned()).unwrap_or_default();
            let dev = DeviceInfo::new(format!("lutron:{serial}"), &name)
                .manufacturer("Lutron")
                .model(d["ModelNumber"].as_str().unwrap_or(ty))
                .area(&area);
            for g in d["ButtonGroups"].as_array().into_iter().flatten() {
                if let Some(g) = id(&g["href"]) {
                    groups.insert(g, (name.clone(), serial.clone(), area.clone()));
                }
            }
            let Some(zone) = d["LocalZones"].as_array().and_then(|z| z.first()).and_then(|z| id(&z["href"])) else {
                continue;
            };
            let t = ty.to_string();
            let (kind, domain, features) = if DIMMERS.contains(&ty) {
                (Kind::Dimmer, "light", 32)
            } else if SWITCHES.contains(&ty) {
                (Kind::Switch, "switch", 0)
            } else if FANS.contains(&ty) {
                (Kind::Fan, "fan", 1 | 16 | 32)
            } else if SHADES.contains(&ty) || t.contains("Shade") {
                (Kind::Shade, "cover", 15)
            } else {
                continue;
            };
            if self.zones.contains_key(&zone) {
                continue;
            }
            let mut desc = EntityDescription::new(domain, &serial).name(&name).features(features).device(&dev);
            if matches!(kind, Kind::Shade) {
                desc = desc.device_class("shade");
            }
            let entity = Entity::register(desc, "unknown", json!({}))?;
            self.zones.insert(zone.clone(), Zone { kind, entity, level: -1, fan: None });
        }
        for z in self.zones.keys().cloned().collect::<Vec<_>>() {
            let r = self.request("ReadRequest", &format!("/zone/{z}/status"), None)?;
            self.dispatch(&r)?;
        }
        let buttons = self.request("ReadRequest", "/button", None)?;
        for b in buttons.pointer("/Body/Buttons").and_then(Value::as_array).cloned().unwrap_or_default() {
            let (Some(bid), Some(parent)) = (id(&b["href"]), id(&b["Parent"]["href"])) else {
                continue;
            };
            let Some((device, serial, area)) = groups.get(&parent).cloned() else {
                continue;
            };
            self.buttons.insert(
                bid.clone(),
                ButtonInfo { number: b["ButtonNumber"].as_i64().unwrap_or(0), device, serial, area },
            );
            let r = self.request("SubscribeRequest", &format!("/button/{bid}/status/event"), None)?;
            if let Some(tag) = r.pointer("/Header/ClientTag").and_then(Value::as_str) {
                self.button_tags.insert(tag.to_string(), bid);
            }
        }
        if let Ok(r) = self.request("ReadRequest", "/occupancygroup", None) {
            for g in r.pointer("/Body/OccupancyGroups").and_then(Value::as_array).into_iter().flatten() {
                let area =
                    g.pointer("/AssociatedAreas/0/Area/href").and_then(id).and_then(|a| self.areas.get(&a).cloned());
                if let (Some(gid), Some(area)) = (id(&g["href"]), area) {
                    self.occupancy_areas.insert(gid, area);
                }
            }
        }
        if let Ok(r) = self.request("SubscribeRequest", "/occupancygroup/status", None) {
            self.dispatch(&r)?;
        }
        info!("connected to Caséta (LEAP {version}): {} zones, {} Pico buttons", self.zones.len(), self.buttons.len());
        Ok(())
    }

    /// Apply any status/event message.
    fn dispatch(&mut self, m: &Value) -> Result<()> {
        if let Some(zs) = m.pointer("/Body/ZoneStatus") {
            self.zone_status(zs)?;
        }
        for zs in m.pointer("/Body/ZoneStatuses").and_then(Value::as_array).into_iter().flatten() {
            self.zone_status(zs)?;
        }
        if let Some(bs) = m.pointer("/Body/ButtonStatus") {
            let bid = id(&bs["Button"]["href"]).or_else(|| {
                m.pointer("/Header/ClientTag").and_then(Value::as_str).and_then(|t| self.button_tags.get(t).cloned())
            });
            let ev = bs.pointer("/ButtonEvent/EventType").and_then(Value::as_str).unwrap_or("");
            if let (Some(bid), false) = (bid, ev.is_empty())
                && let Some(b) = self.buttons.get(&bid)
            {
                events::fire(
                    "lutron_button_event",
                    &json!({
                        "device_name": b.device, "serial": b.serial, "area_name": b.area,
                        "button_number": b.number, "action": ev.to_ascii_lowercase(),
                    }),
                )?;
            }
        }
        for g in m.pointer("/Body/OccupancyGroupStatuses").and_then(Value::as_array).into_iter().flatten() {
            let Some(gid) = id(&g["OccupancyGroup"]["href"]) else { continue };
            let state = match g["OccupancyStatus"].as_str() {
                Some("Occupied") => "on",
                Some("Unoccupied") => "off",
                _ => "unknown",
            };
            if !self.occupancy.contains_key(&gid) {
                let name = format!(
                    "{} Occupancy",
                    self.occupancy_areas.get(&gid).cloned().unwrap_or_else(|| format!("Group {gid}"))
                );
                let e = Entity::register(
                    EntityDescription::new("binary_sensor", format!("occupancy-{gid}"))
                        .name(name)
                        .device_class("occupancy"),
                    state,
                    json!({}),
                )?;
                self.occupancy.insert(gid.clone(), e);
            }
            self.occupancy.get_mut(&gid).unwrap().set(state, json!({}))?;
        }
        Ok(())
    }

    fn zone_status(&mut self, zs: &Value) -> Result<()> {
        let Some(zid) = id(&zs["Zone"]["href"]) else { return Ok(()) };
        let Some(z) = self.zones.get_mut(&zid) else { return Ok(()) };
        if let Some(l) = zs["Level"].as_i64() {
            z.level = l;
        }
        if let Some(f) = zs["FanSpeed"].as_str() {
            z.fan = Some(f.to_string());
        }
        let (state, attrs) = match z.kind {
            Kind::Dimmer => {
                let on = z.level > 0;
                let mut a = json!({ "supported_color_modes": ["brightness"] });
                if on {
                    a["color_mode"] = json!("brightness");
                    a["brightness"] = json!(((z.level as f64) * 255.0 / 100.0).round() as i64);
                }
                (if on { "on" } else { "off" }, a)
            }
            Kind::Switch => (if z.level > 0 { "on" } else { "off" }, json!({})),
            Kind::Fan => {
                let pct = z
                    .fan
                    .as_deref()
                    .and_then(|f| FAN_SPEEDS.iter().find(|(n, _)| *n == f))
                    .map(|(_, p)| *p)
                    .unwrap_or(0);
                (if pct > 0 { "on" } else { "off" }, json!({ "percentage": pct, "percentage_step": 25 }))
            }
            Kind::Shade => (if z.level > 0 { "open" } else { "closed" }, json!({ "current_position": z.level.max(0) })),
        };
        z.entity.set(state, attrs)?;
        Ok(())
    }

    fn command(&mut self, zone: &str, cmd: Value) -> Result<()> {
        self.request("CreateRequest", &format!("/zone/{zone}/commandprocessor"), Some(json!({ "Command": cmd })))?;
        Ok(())
    }

    fn level_cmd(level: i64, transition: Option<f64>) -> Value {
        match transition {
            Some(t) => {
                json!({ "CommandType": "GoToDimmedLevel", "DimmedLevelParameters": { "Level": level, "FadeTime": fade(t) } })
            }
            None => json!({ "CommandType": "GoToLevel", "Parameter": [{ "Type": "Level", "Value": level }] }),
        }
    }

    fn on_disconnect(&mut self, e: &Error) {
        warn!("lost the Smart Bridge connection: {e}; retrying in 30 s");
        for z in self.zones.values_mut() {
            let _ = z.entity.unavailable();
        }
        self.phase = Phase::Disconnected { retry_at: timers::now_ms() + 30_000 };
    }
}

impl Plugin for Caseta {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("lutron", "pair")
            .description("Start pairing; then press the button on the back of the Smart Bridge.")
            .response(ResponseSupport::Optional)
            .register()?;
        timers::every("poll", Duration::from_secs(1))?;
        let mut me = Caseta {
            host: cfg.host,
            phase: Phase::Unpaired,
            zones: BTreeMap::new(),
            buttons: BTreeMap::new(),
            button_tags: BTreeMap::new(),
            occupancy: BTreeMap::new(),
            occupancy_areas: BTreeMap::new(),
            areas: BTreeMap::new(),
            ticks: 0,
        };
        if keystore::certificate("leap")?.is_some() && storage::get_string("bridge_ca")?.is_some() {
            me.connect()?;
        } else {
            warn!("not paired yet: call lutron.pair, then press the button on the back of the Smart Bridge");
        }
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.ticks += 1;
        match &mut self.phase {
            Phase::WaitingForButton { .. } | Phase::WaitingForCert { .. } => return self.step_pairing(),
            Phase::Disconnected { retry_at } if timers::now_ms() >= *retry_at => {
                return match self.connect() {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        self.on_disconnect(&e);
                        Err(e)
                    }
                };
            }
            Phase::Connected { leap } => {
                let msgs = match leap.drain() {
                    Ok(m) => m,
                    Err(e) => {
                        self.on_disconnect(&e);
                        return Err(e);
                    }
                };
                for m in msgs {
                    self.dispatch(&m)?;
                }
                if self.ticks.is_multiple_of(60)
                    && let Err(e) = self.request("ReadRequest", "/server/1/status/ping", None)
                {
                    self.on_disconnect(&e);
                    return Err(e);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("lutron", "pair") {
            return self.start_pairing().map(Some);
        }
        let targets: Vec<(String, Kind)> = self
            .zones
            .iter()
            .filter(|(_, z)| call.entity_ids.contains(&z.entity.id))
            .map(|(k, z)| (k.clone(), z.kind.clone()))
            .collect();
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        for (zone, kind) in targets {
            let t = call.f64("transition");
            let cmd = match (kind, call.service.as_str()) {
                (Kind::Dimmer, "turn_on") => {
                    let pct = call
                        .f64("brightness")
                        .map(|b| b / 255.0 * 100.0)
                        .or(call.f64("brightness_pct"))
                        .unwrap_or(100.0);
                    Self::level_cmd(pct.round().clamp(0.0, 100.0) as i64, t)
                }
                (Kind::Dimmer, "turn_off") => Self::level_cmd(0, t),
                (Kind::Switch, "turn_on") => Self::level_cmd(100, None),
                (Kind::Switch, "turn_off") => Self::level_cmd(0, None),
                (Kind::Fan, "turn_on" | "set_percentage") => {
                    let pct = call.f64("percentage").unwrap_or(100.0);
                    let speed = FAN_SPEEDS
                        .iter()
                        .min_by_key(|(_, p)| ((*p as f64) - pct).abs() as i64)
                        .map(|(n, _)| *n)
                        .unwrap_or("High");
                    json!({ "CommandType": "GoToFanSpeed", "FanSpeedParameters": { "FanSpeed": speed } })
                }
                (Kind::Fan, "turn_off") => {
                    json!({ "CommandType": "GoToFanSpeed", "FanSpeedParameters": { "FanSpeed": "Off" } })
                }
                (Kind::Shade, "open_cover") => Self::level_cmd(100, None),
                (Kind::Shade, "close_cover") => Self::level_cmd(0, None),
                (Kind::Shade, "set_cover_position") => Self::level_cmd(
                    call.f64("position").ok_or("set_cover_position needs position")?.round().clamp(0.0, 100.0) as i64,
                    None,
                ),
                (Kind::Shade, "stop_cover") => json!({ "CommandType": "Stop" }),
                _ => return Err(call.unsupported()),
            };
            self.command(&zone, cmd)?;
        }
        Ok(None)
    }
}

export_plugin!(Caseta);
