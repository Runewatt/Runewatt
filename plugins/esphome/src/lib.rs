//! ESPHome native API: ESPHome devices (including ratgdo garage controllers)
//! over TCP 6053, plaintext or Noise-encrypted, with live state pushes.
//!
//! ```text
//! frame (plain)  0x00 | varint len | varint type | protobuf
//! frame (noise)  0x01 | u16 BE len | ChaChaPoly( u16 BE type | u16 BE len | protobuf )
//! session        Hello(1)+Authentication(3) -> HelloResponse(2); DeviceInfo(9->10);
//!                ListEntities(11 -> 12..18/46/49/52/58/61/63/97/107/116, actions 41, Done 19);
//!                SubscribeStates(20); states pushed (21..27, 47, 50, 53, 59, 64, 98, 108, 117);
//!                commands (30..33, 48, 51, 54, 60, 62, 65, 99, 118); actions 42 -> 131;
//!                Ping(7/8) both ways, GetTime(36->37), Disconnect(5/6)
//! from devices   SubscribeHomeAssistantStates(38) -> wanted states (39), sent as 40 (ha.rs);
//!                SubscribeHomeassistantServices(34) -> actions and events (35), answered 130
//! adding         a device waiting to be added (TXT api_provisioning=zero-psk) takes
//!                Noise with the all-zeros key and a new key (124 -> 125)
//! bluetooth      SubscribeBluetoothLEAdvertisements(66, flags=raw) -> raw adverts (93),
//!                decoded as BTHome v2, Xiaomi MiBeacon or Govee into sensors (bthome.rs)
//! ```
//!
//! TECHO5 (open firmware for Echo Shows, Dots and Spots, the ThinkSmart View and the Skylight
//! Calendar) speaks this API; its settings are selects, texts and numbers, its speaker a media
//! player, its firmware an update entity, and its actions (alarm_set, ssh_keys...) user actions.

mod actions;
mod bthome;
mod ha;
mod noise;
mod pb;

use pb::{Msg, Out};
use runewatt_plugin_sdk::lan::{TcpConn, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::BTreeMap;

const PORT: u16 = 6053;
const IO: Duration = Duration::from_secs(10);
const PING_EVERY_MS: u64 = 20_000;
const DEAD_AFTER_MS: u64 = 90_000;
const RETRY_MS: u64 = 30_000;
const SERVICE: &str = "_esphomelib._tcp.local.";

#[derive(Deserialize, Default)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    /// Each device's base64 API encryption key, by the name it announces (mDNS) or its host.
    #[serde(default)]
    api_keys: Vec<ApiKey>,
    /// The older form of the same: `["name=key", ...]`, or the object form `{"name": "key"}`.
    /// Still read; `api_keys` wins for a device in both (see `Cfg::keys`).
    #[serde(default, deserialize_with = "keys_de")]
    encryption_keys: BTreeMap<String, String>,
    /// key for every device that has no entry above
    encryption_key: Option<String>,
    /// legacy API password (deprecated in ESPHome)
    password: Option<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "yes")]
    bluetooth: bool,
    /// Xiaomi and BTHome sensors that encrypt their readings: address and bindkey of each.
    #[serde(default)]
    bluetooth_bindkeys: Vec<ble_formats::Bindkey>,
    /// The older form of the same, from before the list: `<address> <bindkey>` per line.
    /// Still read; the list wins for an address in both.
    #[serde(default)]
    bindkeys: Vec<String>,
    /// Add devices that are waiting to be added (no key yet), giving each a new key of its own.
    #[serde(default)]
    adopt: bool,
    /// Devices (by name or address, or "*" for all) that may call Runewatt actions.
    #[serde(default)]
    allow_actions: Vec<String>,
}
#[derive(Deserialize)]
struct ApiKey {
    device: String,
    key: String,
}

impl Cfg {
    /// Folds `api_keys` into `encryption_keys`, over the older entries for the same device.
    fn merge_keys(&mut self) {
        for k in self.api_keys.drain(..) {
            self.encryption_keys.insert(k.device.trim().to_string(), k.key.trim().to_string());
        }
    }
}

fn yes() -> bool {
    true
}

fn keys_de<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<BTreeMap<String, String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Keys {
        List(Vec<String>),
        Map(BTreeMap<String, String>),
    }
    Ok(match Keys::deserialize(d)? {
        Keys::Map(m) => m,
        Keys::List(l) => {
            let mut m = BTreeMap::new();
            for entry in l {
                // Split on the first '=': base64 keys end in '=' padding, names never contain one.
                let (name, key) = entry.split_once('=').ok_or_else(|| {
                    serde::de::Error::custom(format!("encryption_keys entry {entry:?} must be name=key"))
                })?;
                m.insert(name.trim().to_string(), key.trim().to_string());
            }
            m
        }
    })
}

fn b64decode(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.trim().bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

// ------------------------------------------------------------ transport ----

struct Conn {
    tcp: TcpConn,
    buf: Vec<u8>,
    /// (send key, receive key, send n, receive n)
    noise: Option<([u8; 32], [u8; 32], u64, u64)>,
    pending: Vec<(u16, Vec<u8>)>,
}

impl Conn {
    fn open(host: &str, psk: Option<[u8; 32]>) -> Result<Self> {
        let tcp = TcpConn::connect(host, PORT, IO)?;
        let mut c = Conn { tcp, buf: vec![], noise: None, pending: vec![] };
        if let Some(psk) = psk {
            let mut e = [0u8; 32];
            getrandom::fill(&mut e).map_err(|e| Error::msg(format!("random: {e}")))?;
            let (hs, m1) = noise::Handshake::start(&psk, e)?;
            let mut out = vec![0x01, 0x00, 0x00]; // empty "client hello" frame
            let len = m1.len() + 1;
            out.extend([0x01, (len >> 8) as u8, len as u8, 0x00]);
            out.extend(m1);
            c.tcp.write(&out)?;
            let hello = c.raw_noise_frame()?;
            if hello.first() != Some(&0x01) {
                bail!("device offered an unsupported encryption protocol");
            }
            let reply = c.raw_noise_frame()?;
            match reply.first() {
                Some(0) => {}
                _ => {
                    let why = String::from_utf8_lossy(reply.get(1..).unwrap_or_default()).to_string();
                    if why.contains("MAC failure") {
                        bail!("invalid encryption key");
                    }
                    bail!("encryption handshake refused: {why}");
                }
            }
            let (tx, rx) = hs.finish(&reply[1..])?;
            c.noise = Some((tx, rx, 0, 0));
        }
        Ok(c)
    }

    fn fill(&mut self, timeout: Duration) -> Result<bool> {
        let chunk = self.tcp.read(64 * 1024, timeout)?;
        let got = !chunk.is_empty();
        self.buf.extend(chunk);
        Ok(got)
    }

    fn raw_noise_frame(&mut self) -> Result<Vec<u8>> {
        loop {
            if self.buf.len() >= 3 {
                if self.buf[0] != 0x01 {
                    bail!("device isn't using encryption (remove its encryption key from the config)");
                }
                let len = ((self.buf[1] as usize) << 8) | self.buf[2] as usize;
                if self.buf.len() >= 3 + len {
                    let f = self.buf[3..3 + len].to_vec();
                    self.buf.drain(..3 + len);
                    return Ok(f);
                }
            }
            if !self.fill(IO)? {
                bail!("device stopped answering during the encryption handshake");
            }
        }
    }

    fn send(&mut self, ty: u16, payload: &[u8]) -> Result<()> {
        let frame = match &mut self.noise {
            Some((tx, _, n, _)) => {
                use chacha20poly1305::aead::{Aead, KeyInit, Payload};
                let mut plain = vec![(ty >> 8) as u8, ty as u8, (payload.len() >> 8) as u8, payload.len() as u8];
                plain.extend_from_slice(payload);
                let c = chacha20poly1305::ChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(tx))
                    .encrypt(chacha20poly1305::Nonce::from_slice(&noise::nonce(*n)), Payload { msg: &plain, aad: &[] })
                    .map_err(|_| Error::msg("encrypt failed"))?;
                *n += 1;
                let mut f = vec![0x01, (c.len() >> 8) as u8, c.len() as u8];
                f.extend(c);
                f
            }
            None => {
                let mut f = vec![0x00];
                pb::put_varint(&mut f, payload.len() as u64);
                pb::put_varint(&mut f, ty as u64);
                f.extend_from_slice(payload);
                f
            }
        };
        self.tcp.write(&frame)
    }

    /// Complete messages currently in the buffer.
    fn parse(&mut self) -> Result<Vec<(u16, Vec<u8>)>> {
        let mut out = vec![];
        loop {
            match &mut self.noise {
                Some((_, rx, _, n)) => {
                    if self.buf.len() < 3 {
                        break;
                    }
                    let len = ((self.buf[1] as usize) << 8) | self.buf[2] as usize;
                    if self.buf.len() < 3 + len {
                        break;
                    }
                    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
                    let p = chacha20poly1305::ChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(rx))
                        .decrypt(
                            chacha20poly1305::Nonce::from_slice(&noise::nonce(*n)),
                            Payload { msg: &self.buf[3..3 + len], aad: &[] },
                        )
                        .map_err(|_| Error::msg("decryption failed"))?;
                    *n += 1;
                    self.buf.drain(..3 + len);
                    if p.len() < 4 {
                        bail!("short encrypted message");
                    }
                    let ty = u16::from_be_bytes([p[0], p[1]]);
                    let l = u16::from_be_bytes([p[2], p[3]]) as usize;
                    out.push((ty, p.get(4..4 + l).unwrap_or_default().to_vec()));
                }
                None => {
                    if self.buf.is_empty() {
                        break;
                    }
                    match self.buf[0] {
                        0x00 => {}
                        0x01 => bail!("device requires encryption: add its API encryption key to the config"),
                        _ => bail!("garbled frame from device"),
                    }
                    let mut i = 1;
                    let (Some(len), Some(ty)) =
                        (pb::read_varint(&self.buf, &mut i), pb::read_varint(&self.buf, &mut i))
                    else {
                        break;
                    };
                    let len = len as usize;
                    if self.buf.len() < i + len {
                        break;
                    }
                    out.push((ty as u16, self.buf[i..i + len].to_vec()));
                    self.buf.drain(..i + len);
                }
            }
        }
        Ok(out)
    }

    /// Housekeeping replies; returns false if the message was consumed.
    fn housekeeping(&mut self, ty: u16, payload: &[u8]) -> Result<bool> {
        match ty {
            7 => self.send(8, &[])?,
            36 => {
                let secs = (timers::now_ms() / 1000) as u32;
                self.send(37, &Out::default().fixed32(1, secs).0)?;
            }
            4 if Msg::parse(payload).is_some_and(|m| m.bool(1)) => bail!("invalid API password"),
            5 => {
                let _ = self.send(6, &[]);
                bail!("device asked to disconnect (rebooting?)");
            }
            _ => return Ok(true),
        }
        Ok(false)
    }

    /// Wait for a message of type `want`, keeping others for later.
    fn wait(&mut self, want: u16) -> Result<Msg> {
        for _ in 0..1000 {
            // Housekeep everything parsed so far (an AuthenticationResponse can
            // trail the message we're waiting for), then look for `want`.
            for (ty, p) in self.parse()? {
                if self.housekeeping(ty, &p)? {
                    self.pending.push((ty, p));
                }
            }
            if let Some(i) = self.pending.iter().position(|(t, _)| *t == want) {
                let (_, p) = self.pending.remove(i);
                return Msg::parse(&p).ok_or_else(|| Error::msg("bad message from device"));
            }
            if !self.fill(IO)? {
                bail!("device did not answer (waiting for message {want})");
            }
        }
        bail!("no message {want} from device")
    }

    /// Everything that's arrived (non-blocking), after housekeeping.
    fn drain(&mut self) -> Result<Vec<(u16, Vec<u8>)>> {
        while self.fill(Duration::from_millis(0))? {}
        let mut out = std::mem::take(&mut self.pending);
        for (ty, p) in self.parse()? {
            if self.housekeeping(ty, &p)? {
                out.push((ty, p));
            }
        }
        Ok(out)
    }
}

// ------------------------------------------------------------- entities ----

struct Kind {
    list: u16,
    state: u16,
    domain: &'static str,
    icon: u32,
    class: u32,
    category: u32,
    disabled: u32,
}

const KINDS: &[Kind] = &[
    Kind { list: 12, state: 21, domain: "binary_sensor", icon: 8, class: 5, category: 9, disabled: 7 },
    Kind { list: 13, state: 22, domain: "cover", icon: 10, class: 8, category: 11, disabled: 9 },
    Kind { list: 14, state: 23, domain: "fan", icon: 10, class: 0, category: 11, disabled: 9 },
    Kind { list: 15, state: 24, domain: "light", icon: 14, class: 0, category: 15, disabled: 13 },
    Kind { list: 16, state: 25, domain: "sensor", icon: 5, class: 9, category: 13, disabled: 12 },
    Kind { list: 17, state: 26, domain: "switch", icon: 5, class: 9, category: 8, disabled: 7 },
    Kind { list: 18, state: 27, domain: "text_sensor", icon: 5, class: 8, category: 7, disabled: 6 },
    Kind { list: 46, state: 47, domain: "climate", icon: 19, class: 0, category: 20, disabled: 18 },
    Kind { list: 49, state: 50, domain: "number", icon: 5, class: 13, category: 10, disabled: 9 },
    Kind { list: 58, state: 59, domain: "lock", icon: 5, class: 0, category: 7, disabled: 6 },
    Kind { list: 61, state: 0, domain: "button", icon: 5, class: 8, category: 7, disabled: 6 },
    Kind { list: 52, state: 53, domain: "select", icon: 5, class: 0, category: 8, disabled: 7 },
    Kind { list: 63, state: 64, domain: "media_player", icon: 5, class: 0, category: 7, disabled: 6 },
    Kind { list: 97, state: 98, domain: "text", icon: 5, class: 0, category: 7, disabled: 6 },
    Kind { list: 107, state: 108, domain: "event", icon: 5, class: 8, category: 7, disabled: 6 },
    Kind { list: 116, state: 117, domain: "update", icon: 5, class: 8, category: 7, disabled: 6 },
];

/// The media player features (Home Assistant's MediaPlayerEntityFeature bits, which ESPHome's
/// feature_flags use too) this plugin carries out: pause, volume set/mute/step, on, off, play
/// media, stop, clear playlist, play, repeat and announcements.
const MEDIA_HANDLED: u32 = 1 | 4 | 8 | 128 | 256 | 512 | 1024 | 4096 | 8192 | 16384 | 262144 | 1048576;

fn media_features(info: &Msg) -> u32 {
    let flags = info.u32(11);
    let flags = if flags != 0 {
        flags
    } else {
        // Before feature_flags (ESPHome 2026.9): play media, stop, volume, announce; pause if said.
        512 | 4096 | 4 | 8 | 1048576 | if info.bool(8) { 1 | 16384 } else { 0 }
    };
    flags & MEDIA_HANDLED
}

/// RFC 3339 in UTC, to the millisecond, for an event entity's state.
fn rfc3339(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}+00:00", rem / 3600, rem % 3600 / 60, rem % 60, ms % 1000)
}

const CLIMATE_MODES: &[&str] = &["off", "heat_cool", "cool", "heat", "fan_only", "dry", "auto"];

struct Ent {
    kind: &'static Kind,
    uid: String,
    info: Msg,
    entity: Entity,
}

fn render(kind: &Kind, info: &Msg, s: &Msg) -> (String, Value) {
    let onoff = |b: bool| if b { "on" } else { "off" }.to_string();
    match kind.domain {
        "binary_sensor" => (if s.bool(3) { "unknown".into() } else { onoff(s.bool(2)) }, json!({})),
        "switch" => (if s.bool(4) { "unknown".into() } else { onoff(s.bool(2)) }, json!({})),
        "text_sensor" => (if s.bool(3) { "unknown".into() } else { s.str(2) }, json!({})),
        "sensor" => {
            let v = s.f32(2);
            let mut a = json!({});
            let unit = info.str(6);
            if !unit.is_empty() {
                a["unit_of_measurement"] = json!(unit);
            }
            if let Some(sc) = ["", "measurement", "total_increasing", "total", "measurement_angle"]
                .get(info.u64(10) as usize)
                .filter(|x| !x.is_empty())
            {
                a["state_class"] = json!(sc);
            }
            if s.bool(3) || v.is_nan() {
                return ("unknown".into(), a);
            }
            let d = info.i32(7).clamp(0, 6) as usize;
            (format!("{:.*}", d, v), a)
        }
        "number" => {
            let a = json!({ "min": info.f32(6), "max": info.f32(7), "step": info.f32(8), "unit_of_measurement": info.str(11) });
            if s.bool(3) || s.f32(2).is_nan() {
                return ("unknown".into(), a);
            }
            (crate_fmt(s.f32(2) as f64), a)
        }
        "cover" => {
            let pos = (s.f32(3) * 100.0).round().clamp(0.0, 100.0) as i64;
            let state = match s.u64(5) {
                1 => "opening",
                2 => "closing",
                _ if pos > 0 => "open",
                _ => "closed",
            };
            let mut a = json!({});
            if info.bool(6) {
                a["current_position"] = json!(pos);
            }
            (state.into(), a)
        }
        "fan" => {
            let count = info.i32(8).max(1) as f64;
            let on = s.bool(2);
            let mut a = json!({ "percentage": if on { if info.bool(6) { (s.i32(6) as f64 / count * 100.0).round() } else { 100.0 } } else { 0.0 } });
            if info.bool(5) {
                a["oscillating"] = json!(s.bool(3));
            }
            (onoff(on), a)
        }
        "light" => {
            let modes = info.varints(12);
            let (ct, rgb) = (modes.iter().any(|m| m & (8 | 16) != 0), modes.iter().any(|m| m & 32 != 0));
            let bri = modes.iter().any(|m| m & 2 != 0);
            let mut supported = vec![];
            if ct {
                supported.push("color_temp");
            }
            if rgb {
                supported.push("rgb");
            }
            if supported.is_empty() {
                supported.push(if bri { "brightness" } else { "onoff" });
            }
            let mut a = json!({ "supported_color_modes": supported });
            if s.bool(2) {
                let cm = s.u64(11);
                a["color_mode"] = json!(if cm & 32 != 0 && rgb {
                    "rgb"
                } else if cm & (8 | 16) != 0 && ct {
                    "color_temp"
                } else {
                    supported[0]
                });
                if bri {
                    a["brightness"] = json!((s.f32(3) * 255.0).round() as i64);
                }
                if ct && s.f32(8) > 0.0 {
                    a["color_temp_kelvin"] = json!((1_000_000.0 / s.f32(8)).round() as i64);
                }
                if rgb {
                    let c = |f| (s.f32(f) * 255.0).round() as i64;
                    a["rgb_color"] = json!([c(4), c(5), c(6)]);
                }
                let fx = s.str(9);
                if !fx.is_empty() {
                    a["effect"] = json!(fx);
                }
            }
            (onoff(s.bool(2)), a)
        }
        "lock" => (
            ["unknown", "locked", "unlocked", "jammed", "locking", "unlocking", "opening", "open"]
                .get(s.u64(2) as usize)
                .unwrap_or(&"unknown")
                .to_string(),
            json!({}),
        ),
        "climate" => {
            let modes: Vec<&str> =
                info.varints(7).iter().filter_map(|m| CLIMATE_MODES.get(*m as usize).copied()).collect();
            let unit = match info.u64(28) {
                1 => "°F",
                2 => "K",
                _ => "°C",
            };
            let mut a = json!({
                "hvac_modes": modes, "min_temp": info.f32(8), "max_temp": info.f32(9),
                "target_temp_step": if info.f32(10) > 0.0 { info.f32(10) } else { 0.5 }, "temperature_unit": unit,
            });
            if info.bool(5) && !s.f32(3).is_nan() {
                a["current_temperature"] = json!(s.f32(3));
            }
            if info.bool(6) {
                a["target_temp_low"] = json!(s.f32(5));
                a["target_temp_high"] = json!(s.f32(6));
            } else {
                a["temperature"] = json!(s.f32(4));
            }
            if info.bool(12) {
                a["hvac_action"] = json!(
                    ["off", "off", "cooling", "heating", "idle", "drying", "fan", "defrosting"]
                        .get(s.u64(8) as usize)
                        .unwrap_or(&"idle")
                );
            }
            if info.bool(22) && !s.f32(14).is_nan() {
                a["current_humidity"] = json!(s.f32(14).round());
            }
            (
                if s.bool(17) {
                    "unknown".into()
                } else {
                    CLIMATE_MODES.get(s.u64(2) as usize).unwrap_or(&"off").to_string()
                },
                a,
            )
        }
        "select" => (if s.bool(3) { "unknown".into() } else { s.str(2) }, json!({ "options": info.strs(6) })),
        "text" => {
            let max = info.u32(9);
            let mut a = json!({
                "min": info.u32(8),
                "max": if max == 0 { 255 } else { max },
                "mode": if info.u64(11) == 1 { "password" } else { "text" },
            });
            if !info.str(10).is_empty() {
                a["pattern"] = json!(info.str(10));
            }
            (if s.bool(3) { "unknown".into() } else { s.str(2) }, a)
        }
        "media_player" => {
            // Announcing has no state of its own in Home Assistant: it's playing.
            let state = match s.u64(2) {
                1 => "idle",
                2 | 4 => "playing",
                3 => "paused",
                5 => "off",
                6 => "on",
                _ => "unknown",
            };
            let volume = (s.f32(3) as f64 * 100.0).round() / 100.0;
            (state.into(), json!({ "volume_level": volume, "is_volume_muted": s.bool(4) }))
        }
        "update" => {
            if s.bool(2) {
                return ("unknown".into(), json!({}));
            }
            let (installed, latest) = (s.str(6), s.str(7));
            let mut a = json!({ "installed_version": installed, "latest_version": latest, "in_progress": s.bool(3) });
            if s.bool(3) && s.bool(4) {
                a["update_percentage"] = json!(s.f32(5).round().clamp(0.0, 100.0));
            }
            for (k, f) in [("title", 8), ("release_summary", 9), ("release_url", 10)] {
                if !s.str(f).is_empty() {
                    a[k] = json!(s.str(f));
                }
            }
            let offered = !latest.is_empty() && latest != installed;
            (onoff(offered), a)
        }
        _ => ("unknown".into(), json!({})),
    }
}

fn crate_fmt(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
}

// --------------------------------------------------------------- devices ----

struct Dev {
    host: String,
    /// name from mDNS (for key lookup), if discovered
    mdns_name: Option<String>,
    encrypted_hint: bool,
    conn: Option<Conn>,
    mac: String,
    name: String,
    ents: BTreeMap<u32, Ent>,
    retry_at: u64,
    last_ping: u64,
    last_rx: u64,
    warned_key: bool,
    ble: bool,
    /// It said over mDNS that it's waiting to be added (api_provisioning=zero-psk).
    provisionable: bool,
    /// The device's node name (kitchen-show), which its actions are named after.
    node: String,
    /// Its own actions, by the Runewatt service name: (key, ListEntitiesServicesResponse).
    actions: BTreeMap<String, (u32, Msg)>,
    /// What it asked to follow of Runewatt's states: (entity, attribute) -> once.
    wants: BTreeMap<(String, String), bool>,
    /// The value last sent for each of those, so only changes go out.
    sent: BTreeMap<(String, String), String>,
    warned_actions: bool,
}

struct EspHome {
    cfg: Cfg,
    devs: BTreeMap<String, Dev>,
    ble: bthome::Ble,
    last_scan: u64,
    /// Keys this plugin gave devices it added, by device name (or address).
    adopted: BTreeMap<String, String>,
    next_call: u32,
    /// The entities the state_changed subscription is filtered to.
    following: Vec<String>,
    warned_states: bool,
}

impl EspHome {
    fn psk_for(&self, d: &Dev) -> Result<Option<[u8; 32]>> {
        let raw = d
            .mdns_name
            .as_ref()
            .and_then(|n| self.cfg.encryption_keys.get(n))
            .or_else(|| self.cfg.encryption_keys.get(&d.host))
            .or_else(|| d.mdns_name.as_ref().and_then(|n| self.adopted.get(n)))
            .or_else(|| self.adopted.get(&d.host))
            .or(self.cfg.encryption_key.as_ref());
        match raw {
            None => Ok(None),
            Some(k) => {
                let b = b64decode(k).ok_or("encryption key isn't valid base64")?;
                Ok(Some(b.try_into().map_err(|_| Error::msg("encryption key must decode to 32 bytes"))?))
            }
        }
    }

    fn scan(&mut self) {
        self.last_scan = timers::now_ms();
        let Ok(found) = browse_mdns(SERVICE, Duration::from_secs(3)) else {
            return;
        };
        for s in found {
            let Some(addr) = s.addresses.iter().find(|a| !a.contains(':')).cloned() else {
                continue;
            };
            let name = s.instance_name.split("._esphomelib").next().unwrap_or(&s.instance_name).to_string();
            let encrypted = s.txt.iter().any(|(k, v)| k == "api_encryption" && !v.is_empty());
            let provisionable = s.txt.iter().any(|(k, v)| k == "api_provisioning" && v == "zero-psk");
            if let Some(d) = self.devs.values_mut().find(|d| d.host == addr || d.mdns_name.as_deref() == Some(&name)) {
                // Waiting to be added comes and goes (TECHO5 opens a window for it).
                d.provisionable = provisionable && !encrypted;
                d.encrypted_hint = encrypted;
                continue;
            }
            info!("found ESPHome device {name} at {addr}");
            let mut d = Dev::new(addr.clone(), Some(name), encrypted);
            d.provisionable = provisionable && !encrypted;
            self.devs.insert(addr, d);
        }
    }

    /// Whether this device may call Runewatt actions (`allow_actions`).
    fn may_act(&self, d: &Dev) -> bool {
        self.cfg.allow_actions.iter().map(|a| a.trim()).any(|a| {
            a == "*"
                || a == d.host
                || d.mdns_name.as_deref() == Some(a)
                || (!d.node.is_empty() && a.eq_ignore_ascii_case(&d.node))
                || (!d.name.is_empty() && a.eq_ignore_ascii_case(&d.name))
        })
    }

    fn connect(&mut self, host: &str) -> Result<()> {
        let (psk, adopting) = {
            let d = &self.devs[host];
            let label = d.mdns_name.as_deref().unwrap_or(host);
            match self.psk_for(d)? {
                Some(k) => (Some(k), false),
                None if d.provisionable && self.cfg.adopt => (Some([0u8; 32]), true),
                None if d.provisionable => bail!(
                    "is waiting to be added: turn on Add devices waiting to be added, or add {label} and its key under API encryption keys"
                ),
                None if d.encrypted_hint => {
                    bail!("needs an API encryption key (add {label} and its key under API encryption keys)")
                }
                None => (None, false),
            }
        };
        let mut c = match Conn::open(host, psk) {
            // The window to add it shut between the announcement and now.
            Err(e) if adopting && e.to_string().contains("invalid encryption key") => {
                self.devs.get_mut(host).unwrap().provisionable = false;
                bail!("is no longer waiting to be added: it needs an API encryption key")
            }
            r => r?,
        };
        c.send(1, &Out::default().str(1, "Runewatt").varint(2, 1).varint(3, 14).0)?;
        c.send(3, &Out::default().str(1, self.cfg.password.as_deref().unwrap_or("")).0)?;
        let hello = c.wait(2)?;
        c.send(9, &[])?;
        let info = c.wait(10)?;
        if adopting {
            return self.adopt(host, c, &info);
        }
        let mac = info.str(3).to_ascii_lowercase();
        let name = Some(info.str(13)).filter(|n| !n.is_empty()).unwrap_or(info.str(2));
        let dev_info = DeviceInfo::new(format!("esphome:{mac}"), &name)
            .manufacturer(Some(info.str(12)).filter(|m| !m.is_empty()).unwrap_or("Espressif".into()))
            .model(Some(info.str(8)).filter(|m| !m.is_empty()).unwrap_or(info.str(6)))
            .sw_version(format!("ESPHome {}", info.str(4)))
            .area(info.str(16));
        c.send(11, &[])?;
        let mut listed: Vec<(&'static Kind, Msg)> = vec![];
        let mut actions: Vec<Msg> = vec![];
        let listing = |t: u16| t == 19 || t == 41 || KINDS.iter().any(|k| k.list == t);
        loop {
            let got = loop {
                if let Some(i) = c.pending.iter().position(|(t, _)| listing(*t)) {
                    break c.pending.remove(i);
                }
                for (ty, p) in c.parse()? {
                    if c.housekeeping(ty, &p)? {
                        c.pending.push((ty, p));
                    }
                }
                if !c.pending.iter().any(|(t, _)| listing(*t)) && !c.fill(IO)? {
                    bail!("device stopped while listing entities");
                }
            };
            if got.0 == 19 {
                break;
            }
            let Some(m) = Msg::parse(&got.1) else { continue };
            if got.0 == 41 {
                actions.push(m);
                continue;
            }
            listed.push((KINDS.iter().find(|k| k.list == got.0).unwrap(), m));
        }

        let d = self.devs.get_mut(host).unwrap();
        let mut old = std::mem::take(&mut d.ents);
        let prefix = mac.replace(':', "");
        for (kind, m) in listed {
            let key = m.u32(2);
            let uid = format!("{prefix}-{}-{key:08x}", kind.domain);
            let entity = match old.remove(&key).filter(|e| e.uid == uid) {
                Some(e) => e.entity,
                None => {
                    let ename = m.str(3);
                    let full = if ename.is_empty() { name.clone() } else { format!("{name} {ename}") };
                    let domain = if kind.domain == "text_sensor" { "sensor" } else { kind.domain };
                    let mut desc = EntityDescription::new(domain, &uid).name(full).device(&dev_info);
                    if kind.class != 0 && !m.str(kind.class).is_empty() {
                        desc = desc.device_class(&m.str(kind.class));
                    }
                    if !m.str(kind.icon).is_empty() {
                        desc = desc.icon(&m.str(kind.icon));
                    }
                    if kind.domain == "sensor" && !m.str(6).is_empty() {
                        desc = desc.unit(&m.str(6));
                    }
                    // ESPHome's categories: 1 config, 2 diagnostic. A device's disabled-by-default
                    // entities stay out of the way as diagnostics, as before.
                    desc = match m.u64(kind.category) {
                        1 if !m.bool(kind.disabled) => desc.entity_category("config"),
                        0 if !m.bool(kind.disabled) => desc,
                        _ => desc.diagnostic(),
                    };
                    desc = desc.features(match kind.domain {
                        "cover" => 1 | 2 | if m.bool(6) { 4 } else { 0 } | if m.bool(12) { 8 } else { 0 },
                        "light" if m.varints(12).iter().any(|x| x & 2 != 0) => 32 | 4,
                        "fan" => (if m.bool(6) { 1 } else { 0 }) | if m.bool(5) { 2 } else { 0 } | 16 | 32,
                        "climate" => (if m.bool(6) { 2 } else { 1 }) | 128 | 256,
                        "lock" if m.bool(9) => 1,
                        "media_player" => media_features(&m),
                        // install, progress
                        "update" => 1 | 4,
                        _ => 0,
                    });
                    let attrs = match kind.domain {
                        "event" => json!({ "event_type": null, "event_types": m.strs(9) }),
                        _ => json!({}),
                    };
                    Entity::register(desc, "unknown", attrs)?
                }
            };
            d.ents.insert(key, Ent { kind, uid, info: m, entity });
        }
        for (_, e) in old {
            let _ = runewatt_plugin_sdk::entity::remove(&e.entity.id);
        }
        d.node = info.str(2);
        d.actions = actions::register(&d.node, &name, actions);
        // It asks again for what it follows and runs, on every connection.
        d.wants.clear();
        d.sent.clear();
        c.send(20, &[])?;
        c.send(38, &[])?;
        c.send(34, &[])?;
        let wants_ble = self.cfg.bluetooth && info.u32(15) & 1 != 0;
        if wants_ble {
            c.send(66, &Out::default().varint(1, 1).0)?;
        }
        let now = timers::now_ms();
        let d = self.devs.get_mut(host).unwrap();
        d.mac = mac;
        d.name = name.clone();
        d.conn = Some(c);
        d.last_ping = now;
        d.last_rx = now;
        d.ble = wants_ble;
        info!(
            "connected to {name} (ESPHome {}, API {}.{}{}): {} entities{}",
            info.str(4),
            hello.u32(1),
            hello.u32(2),
            if psk.is_some() { ", encrypted" } else { "" },
            d.ents.len(),
            if wants_ble { ", Bluetooth proxy" } else { "" }
        );
        self.pump(host)
    }

    fn pump(&mut self, host: &str) -> Result<()> {
        let Some(d) = self.devs.get_mut(host) else { return Ok(()) };
        let Some(c) = d.conn.as_mut() else { return Ok(()) };
        let msgs = c.drain()?;
        if !msgs.is_empty() {
            d.last_rx = timers::now_ms();
        }
        let src = d.name.clone();
        for (ty, p) in msgs {
            let Some(m) = Msg::parse(&p) else { continue };
            if ty == 93 {
                for adv in m.messages(1) {
                    self.ble.advert(&src, adv.u64(1), adv.sint(2), adv.bytes(4))?;
                }
                continue;
            }
            match ty {
                35 => {
                    ha::action(self, host, &m);
                    continue;
                }
                39 => {
                    ha::want(self, host, &m);
                    continue;
                }
                _ => {}
            }
            let d = self.devs.get_mut(host).unwrap();
            if let Some(e) = d.ents.get_mut(&m.u32(1))
                && e.kind.state == ty
            {
                if e.kind.domain == "event" {
                    // An event entity's state is when it last fired.
                    let a = json!({ "event_type": m.str(2), "event_types": e.info.strs(9) });
                    e.entity.set(&rfc3339(timers::now_ms()), a)?;
                    continue;
                }
                let (s, a) = render(e.kind, &e.info, &m);
                e.entity.set(&s, a)?;
            }
        }
        Ok(())
    }

    /// Gives a device waiting to be added a key of its own, over the all-zeros key it accepts until
    /// then. The next connection uses the new key.
    fn adopt(&mut self, host: &str, mut c: Conn, info: &Msg) -> Result<()> {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|e| Error::msg(format!("random: {e}")))?;
        let b64 = runewatt_plugin_sdk::util::base64_encode(&key);
        // The key goes as its base64 text, as Home Assistant sends it.
        c.send(124, &Out::default().bytes(1, b64.as_bytes()).0)?;
        let ok = c.wait(125)?.bool(1);
        let _ = c.send(5, &[]);
        let d = self.devs.get_mut(host).unwrap();
        let name = Some(info.str(13)).filter(|n| !n.is_empty()).unwrap_or(info.str(2));
        if !ok {
            d.provisionable = false;
            bail!("is waiting to be added but refused the new encryption key");
        }
        let id = d.mdns_name.clone().unwrap_or_else(|| host.to_string());
        d.provisionable = false;
        d.encrypted_hint = true;
        d.retry_at = 0;
        self.adopted.insert(id, b64);
        storage::set_json("adopted", &self.adopted)?;
        info!("added {name}: it has an encryption key of its own now");
        Ok(())
    }

    fn drop_conn(&mut self, host: &str, why: &str) {
        let Some(d) = self.devs.get_mut(host) else { return };
        if d.conn.take().is_some() || d.retry_at == 0 {
            warn!("{}: {why}; retrying in 30 s", if d.name.is_empty() { host } else { &d.name });
        }
        for e in d.ents.values_mut() {
            let _ = e.entity.unavailable();
        }
        d.retry_at = timers::now_ms() + RETRY_MS;
    }

    fn tick(&mut self) {
        let now = timers::now_ms();
        if self.cfg.discover && now.saturating_sub(self.last_scan) >= 300_000 {
            self.scan();
        }
        for host in self.devs.keys().cloned().collect::<Vec<_>>() {
            let d = &self.devs[&host];
            if d.conn.is_none() {
                if now >= d.retry_at {
                    let r = self.connect(&host);
                    if let Err(e) = r {
                        let quiet =
                            e.to_string().contains("needs an API encryption key") && self.devs[&host].warned_key;
                        if !quiet {
                            self.drop_conn(&host, &e.to_string());
                        }
                        let d = self.devs.get_mut(&host).unwrap();
                        d.warned_key = true;
                        d.retry_at = now + RETRY_MS;
                    }
                }
                continue;
            }
            let r = (|| -> Result<()> {
                self.pump(&host)?;
                let d = self.devs.get_mut(&host).unwrap();
                if now.saturating_sub(d.last_rx) > DEAD_AFTER_MS {
                    bail!("no answer to keepalive pings");
                }
                if now.saturating_sub(d.last_ping) >= PING_EVERY_MS {
                    d.last_ping = now;
                    d.conn.as_mut().unwrap().send(7, &[])?;
                }
                Ok(())
            })();
            if let Err(e) = r {
                self.drop_conn(&host, &e.to_string());
            }
        }
        let _ = self.ble.expire(now);
    }

    fn send(&mut self, host: &str, ty: u16, payload: Vec<u8>) -> Result<()> {
        let c = self.devs.get_mut(host).and_then(|d| d.conn.as_mut()).ok_or("device is offline")?;
        c.send(ty, &payload)
    }
}

impl Dev {
    fn new(host: String, mdns_name: Option<String>, encrypted_hint: bool) -> Self {
        Dev {
            host,
            mdns_name,
            encrypted_hint,
            conn: None,
            mac: String::new(),
            name: String::new(),
            ents: BTreeMap::new(),
            retry_at: 0,
            last_ping: 0,
            last_rx: 0,
            warned_key: false,
            ble: false,
            provisionable: false,
            node: String::new(),
            actions: BTreeMap::new(),
            wants: BTreeMap::new(),
            sent: BTreeMap::new(),
            warned_actions: false,
        }
    }
}

impl Plugin for EspHome {
    fn init(config: Config) -> Result<Self> {
        let mut cfg: Cfg = config.de().unwrap_or_default();
        cfg.merge_keys();
        ServiceDef::new("esphome_native", "devices")
            .description("ESPHome devices Runewatt knows about and their connection state.")
            .response(ResponseSupport::Only)
            .register()?;
        let mut ble = bthome::Ble::default();
        ble.keys = ble_formats::bindkeys(&cfg.bindkeys, &cfg.bluetooth_bindkeys, ble_formats::Keys::WithOlder)?;
        let adopted = storage::get_json("adopted").ok().flatten().unwrap_or_default();
        let mut me = EspHome {
            devs: BTreeMap::new(),
            ble,
            last_scan: 0,
            cfg,
            adopted,
            next_call: 0,
            following: vec![],
            warned_states: false,
        };
        for h in me.cfg.hosts.clone() {
            me.devs.insert(h.clone(), Dev::new(h, None, false));
        }
        if me.cfg.discover {
            me.scan();
        }
        me.tick();
        timers::every("poll", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.tick();
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("esphome_native", "devices") {
            let list: Vec<Value> = self
                .devs
                .values()
                .map(|d| json!({ "host": d.host, "name": if d.name.is_empty() { d.mdns_name.clone().unwrap_or_default() } else { d.name.clone() }, "connected": d.conn.is_some(), "entities": d.ents.len(), "bluetooth_proxy": d.ble }))
                .collect();
            return Ok(Some(json!({ "devices": list })));
        }
        if call.domain == "esphome_native" {
            let host = self.devs.iter().find(|(_, d)| d.actions.contains_key(&call.service)).map(|(h, _)| h.clone());
            let Some(host) = host else { return Err(call.unsupported()) };
            return actions::execute(self, &host, &call);
        }
        let mut targets = vec![];
        for (host, d) in &self.devs {
            for (key, e) in &d.ents {
                if call.entity_ids.contains(&e.entity.id) {
                    targets.push((host.clone(), *key, e.kind.domain));
                }
            }
        }
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        for (host, key, domain) in targets {
            let info = &self.devs[&host].ents[&key].info;
            let k = |o: Out| o.fixed32(1, key);
            let (ty, payload) = match (domain, call.service.as_str()) {
                ("switch", "turn_on" | "turn_off") => (33, k(Out::default()).bool(2, call.service == "turn_on").0),
                ("button", "press") => (62, k(Out::default()).0),
                ("lock", "lock") => (60, k(Out::default()).varint(2, 1).0),
                ("lock", "unlock") => (60, k(Out::default()).varint(2, 0).0),
                ("lock", "open") => (60, k(Out::default()).varint(2, 2).0),
                ("cover", "open_cover") => (30, k(Out::default()).bool(4, true).f32(5, 1.0).0),
                ("cover", "close_cover") => (30, k(Out::default()).bool(4, true).f32(5, 0.0).0),
                ("cover", "stop_cover") => (30, k(Out::default()).bool(8, true).0),
                ("cover", "set_cover_position") => {
                    let p = call.f64("position").ok_or("set_cover_position needs position")?.clamp(0.0, 100.0);
                    (30, k(Out::default()).bool(4, true).f32(5, (p / 100.0) as f32).0)
                }
                ("light", "turn_off") => {
                    let mut o = k(Out::default()).bool(2, true).bool(3, false);
                    if let Some(t) = call.f64("transition") {
                        o = o.bool(14, true).varint(15, (t * 1000.0) as u64);
                    }
                    (32, o.0)
                }
                ("light", "turn_on") => {
                    let mut o = k(Out::default()).bool(2, true).bool(3, true);
                    if let Some(b) =
                        call.f64("brightness").map(|b| b / 255.0).or(call.f64("brightness_pct").map(|p| p / 100.0))
                    {
                        o = o.bool(4, true).f32(5, b.clamp(0.0, 1.0) as f32);
                    }
                    if let Some(kv) = call.f64("color_temp_kelvin").filter(|x| *x > 0.0) {
                        o = o.bool(12, true).f32(13, (1_000_000.0 / kv) as f32);
                    }
                    if let Some(rgb) = call.data.get("rgb_color").and_then(Value::as_array) {
                        let c = |i: usize| rgb.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32 / 255.0;
                        o = o.bool(6, true).f32(7, c(0)).f32(8, c(1)).f32(9, c(2));
                    }
                    if let Some(fx) = call.str("effect") {
                        o = o.bool(18, true).str(19, fx);
                    }
                    if let Some(t) = call.f64("transition") {
                        o = o.bool(14, true).varint(15, (t * 1000.0) as u64);
                    }
                    (32, o.0)
                }
                ("fan", "turn_off") => (31, k(Out::default()).bool(2, true).bool(3, false).0),
                ("fan", "turn_on" | "set_percentage") => {
                    let pct = call.f64("percentage");
                    if pct == Some(0.0) {
                        (31, k(Out::default()).bool(2, true).bool(3, false).0)
                    } else {
                        let mut o = k(Out::default()).bool(2, true).bool(3, true);
                        if let (Some(p), true) = (pct, info.bool(6)) {
                            let count = info.i32(8).max(1) as f64;
                            o = o.bool(10, true).varint(11, (p / 100.0 * count).ceil().clamp(1.0, count) as u64);
                        }
                        (31, o.0)
                    }
                }
                ("fan", "oscillate") => {
                    (31, k(Out::default()).bool(6, true).bool(7, call.bool("oscillating").unwrap_or(true)).0)
                }
                ("number", "set_value") => {
                    (51, k(Out::default()).f32(2, call.f64("value").ok_or("set_value needs value")? as f32).0)
                }
                ("climate", "set_hvac_mode") => {
                    let m = call.str("hvac_mode").ok_or("set_hvac_mode needs hvac_mode")?;
                    let i = CLIMATE_MODES
                        .iter()
                        .position(|x| *x == m)
                        .ok_or_else(|| Error::msg(format!("unsupported hvac_mode {m}")))?;
                    (48, k(Out::default()).bool(2, true).varint(3, i as u64).0)
                }
                ("climate", "set_temperature") => {
                    let mut o = k(Out::default());
                    if let Some(t) = call.f64("temperature") {
                        o = o.bool(4, true).f32(5, t as f32);
                    }
                    if let (Some(lo), Some(hi)) = (call.f64("target_temp_low"), call.f64("target_temp_high")) {
                        o = o.bool(6, true).f32(7, lo as f32).bool(8, true).f32(9, hi as f32);
                    }
                    (48, o.0)
                }
                ("select", "select_option" | "select_first" | "select_last" | "select_next" | "select_previous") => {
                    let options = info.strs(6);
                    let now = self.devs[&host].ents[&key].entity.state().unwrap_or("").to_string();
                    let at = options.iter().position(|o| *o == now);
                    let cycle = call.bool("cycle").unwrap_or(true);
                    let n = options.len();
                    let pick = match call.service.as_str() {
                        "select_option" => {
                            let o = call.str("option").ok_or("select_option needs option")?;
                            options.iter().position(|x| x == o).ok_or_else(|| {
                                Error::invalid(format!("{o:?} isn't one of the options ({})", options.join(", ")))
                            })?
                        }
                        _ if n == 0 => bail!("this select has no options"),
                        "select_first" => 0,
                        "select_last" => n - 1,
                        "select_next" => match at {
                            Some(i) if i + 1 < n => i + 1,
                            Some(i) if !cycle => i,
                            _ => 0,
                        },
                        _ => match at {
                            Some(0) if !cycle => 0,
                            Some(0) | None => n - 1,
                            Some(i) => i - 1,
                        },
                    };
                    (54, k(Out::default()).str(2, &options[pick]).0)
                }
                ("text", "set_value") => {
                    let v = call.str("value").ok_or("set_value needs value")?;
                    let len = v.chars().count() as u32;
                    let max = if info.u32(9) == 0 { 255 } else { info.u32(9) };
                    if len < info.u32(8) || len > max {
                        return Err(Error::invalid(format!("text must be {} to {max} characters", info.u32(8))));
                    }
                    (99, k(Out::default()).str(2, v).0)
                }
                ("media_player", service) => {
                    let cmd = |c: u64| (65, k(Out::default()).bool(2, true).varint(3, c).0);
                    match service {
                        "media_play" => cmd(0),
                        "media_pause" => cmd(1),
                        "media_stop" => cmd(2),
                        "media_play_pause" => cmd(5),
                        "volume_up" => cmd(6),
                        "volume_down" => cmd(7),
                        "clear_playlist" => cmd(11),
                        "turn_on" => cmd(12),
                        "turn_off" => cmd(13),
                        "volume_mute" => cmd(if call.bool("is_volume_muted").unwrap_or(true) { 3 } else { 4 }),
                        "repeat_set" => match call.str("repeat").unwrap_or("off") {
                            "one" => cmd(9),
                            "off" => cmd(10),
                            r => return Err(Error::invalid(format!("this player repeats one or off, not {r}"))),
                        },
                        "volume_set" => {
                            let v = call.f64("volume_level").ok_or("volume_set needs volume_level")?.clamp(0.0, 1.0);
                            // f32() skips 0.0, which here is a volume of its own.
                            (65, k(Out::default()).bool(4, true).fixed32(5, (v as f32).to_bits()).0)
                        }
                        "play_media" => {
                            let url = call.str("media_content_id").ok_or("play_media needs media_content_id")?;
                            let mut o = k(Out::default()).bool(6, true).str(7, url);
                            if call.bool("announce") == Some(true) {
                                o = o.bool(8, true).bool(9, true);
                            }
                            if call.str("enqueue").is_some_and(|e| e == "add" || e == "next") {
                                // Queue it after what's playing.
                                o = o.bool(2, true).varint(3, 8);
                            }
                            (65, o.0)
                        }
                        _ => return Err(call.unsupported()),
                    }
                }
                ("update", "install") => (118, k(Out::default()).varint(2, 1).0),
                _ => return Err(call.unsupported()),
            };
            self.send(&host, ty, payload)?;
            // The device pushes the resulting state; pick it up right away.
            if let Err(e) = self.pump(&host) {
                self.drop_conn(&host, &e.to_string());
            }
        }
        Ok(None)
    }

    fn on_event(&mut self, event: Event) -> Result<()> {
        if event.event_type == "state_changed" {
            ha::changed(self, &event);
        }
        Ok(())
    }
}

export_plugin!(EspHome);
