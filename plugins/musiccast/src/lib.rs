//! Yamaha MusicCast receivers, sound bars and speakers over Yamaha Extended Control (YXC):
//! HTTP JSON on port 80 under `/YamahaExtendedControl/v1/`.
//!
//! `system/getDeviceInfo` says what it is, `system/getFeatures` which zones, inputs, sound
//! programs and volume range it has, `system/getNameText` their display names,
//! `<zone>/getStatus` power, volume, mute, input and sound program, and `netusb/getPlayInfo`
//! what a network or USB input plays. Commands are GETs too (`<zone>/setPower?power=on`).
//! Every answer has a `response_code`: 0 is fine. Devices are found among the UPnP media
//! renderers that answer SSDP and then answer `getDeviceInfo`, or are typed in.
//!
//! Each zone (main, zone2 ...) is one media player.

use runewatt_plugin_sdk::lan::{Trust, search_ssdp};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const ST: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
const API: &str = "/YamahaExtendedControl/v1";
const TIMEOUT: Duration = Duration::from_secs(5);
/// Pause, set volume, mute, previous, next, turn on, turn off, volume step, select source,
/// stop, play.
const FEATURES: u32 = 1 | 4 | 8 | 16 | 32 | 128 | 256 | 1024 | 2048 | 4096 | 16384;
const SOUND_MODE: u32 = 65536;
/// Polls in a row a device can miss before it shows as unavailable.
const MISSES: u32 = 3;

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
    10
}

/// What a `response_code` means.
fn code_text(code: i64) -> String {
    match code {
        1 => "it is starting up".into(),
        2 => "internal error".into(),
        3 => "it doesn't understand the request".into(),
        4 => "a parameter is out of range".into(),
        5 => "it won't do that right now (guarded, often because the zone is off)".into(),
        6 => "it timed out".into(),
        99 => "it is updating its firmware".into(),
        c => format!("error {c}"),
    }
}

fn base(host: &str) -> String {
    format!("http://{host}{API}")
}

/// GET a YXC path and check its `response_code`.
fn yxc(host: &str, path: &str) -> Result<Value> {
    let v: Value = Request::get(format!("{}/{path}", base(host)))
        .timeout(TIMEOUT)
        .send_lan(Trust::PublicRoots)?
        .error_for_status()?
        .json()?;
    match v["response_code"].as_i64() {
        Some(0) => Ok(v),
        Some(c) => Err(Error::msg(format!("{host}: {}", code_text(c)))),
        None => Err(Error::msg(format!("{host} doesn't speak MusicCast"))),
    }
}

/// Percent-encodes a query value (input and program ids are plain, but to be safe).
fn q(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A zone's fixed facts from `getFeatures` and `getNameText`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ZoneInfo {
    pub id: String,
    pub name: String,
    /// (id, display name).
    pub inputs: Vec<(String, String)>,
    /// (id, display name).
    pub programs: Vec<(String, String)>,
    pub vol_min: i64,
    pub vol_max: i64,
    pub vol_step: i64,
}

/// Inputs whose play info comes from `netusb/getPlayInfo`.
pub fn netusb_inputs(features: &Value) -> Vec<String> {
    features["system"]["input_list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["play_info_type"] == "netusb")
        .filter_map(|i| i["id"].as_str().map(String::from))
        .collect()
}

/// The zones from `getFeatures`, named from `getNameText` (`device` names the main zone).
pub fn zones(features: &Value, names: &Value, device: &str) -> Vec<ZoneInfo> {
    let text = |list: &str, id: &str| -> Option<String> {
        names[list]
            .as_array()?
            .iter()
            .find(|e| e["id"] == id)
            .and_then(|e| e["text"].as_str())
            .filter(|t| !t.trim().is_empty())
            .map(String::from)
    };
    let pretty = |id: &str| -> String {
        let mut c = id.replace('_', " ");
        if let Some(f) = c.get_mut(0..1) {
            f.make_ascii_uppercase();
        }
        c
    };
    let mut out = vec![];
    for z in features["zone"].as_array().into_iter().flatten() {
        let Some(id) = z["id"].as_str() else { continue };
        let ids = |k: &str| -> Vec<String> {
            z[k].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect()
        };
        let range = z["range_step"].as_array().into_iter().flatten().find(|r| r["id"] == "volume");
        let num = |k: &str, d: i64| range.and_then(|r| r[k].as_i64()).unwrap_or(d);
        let name = if id == "main" {
            device.to_string()
        } else {
            format!("{device} {}", text("zone_list", id).unwrap_or_else(|| pretty(id)))
        };
        out.push(ZoneInfo {
            id: id.to_string(),
            name,
            inputs: ids("input_list")
                .into_iter()
                .map(|i| {
                    let n = text("input_list", &i).unwrap_or_else(|| pretty(&i));
                    (i, n)
                })
                .collect(),
            programs: ids("sound_program_list")
                .into_iter()
                .map(|p| {
                    let n = text("sound_program_list", &p).unwrap_or_else(|| pretty(&p));
                    (p, n)
                })
                .collect(),
            vol_min: num("min", 0),
            vol_max: num("max", 100).max(1),
            vol_step: num("step", 1).max(1),
        });
    }
    out
}

/// What a zone shows now.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub on: bool,
    pub volume: i64,
    pub mute: bool,
    pub input: String,
    pub program: Option<String>,
    /// From `netusb/getPlayInfo` when the input is a network or USB one.
    pub play: Option<Value>,
}

impl Status {
    pub fn parse(v: &Value) -> Status {
        Status {
            on: v["power"] == "on",
            volume: v["volume"].as_i64().unwrap_or(0),
            mute: v["mute"].as_bool().unwrap_or(false),
            input: v["input"].as_str().unwrap_or("").to_string(),
            program: v["sound_program"].as_str().map(String::from),
            play: None,
        }
    }

    pub fn state(&self) -> &'static str {
        if !self.on {
            return "off";
        }
        match self.play.as_ref().and_then(|p| p["playback"].as_str()) {
            Some("play" | "fast_forward" | "fast_reverse") => "playing",
            Some("pause") => "paused",
            Some("stop") => "idle",
            _ => "on",
        }
    }
}

struct Zone {
    info: ZoneInfo,
    now: Status,
    entity: Entity,
}

struct Device {
    host: String,
    name: String,
    netusb: Vec<String>,
    zones: Vec<Zone>,
    misses: u32,
}

impl Zone {
    fn attrs(&self, host: &str) -> Value {
        let i = &self.info;
        let mut a = json!({
            "device_class": "receiver",
            "source_list": i.inputs.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(),
        });
        if !i.programs.is_empty() {
            a["sound_mode_list"] = json!(i.programs.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>());
        }
        if !self.now.on {
            return a;
        }
        let span = (i.vol_max - i.vol_min).max(1) as f64;
        a["volume_level"] = json!((((self.now.volume - i.vol_min) as f64 / span) * 1000.0).round() / 1000.0);
        a["is_volume_muted"] = json!(self.now.mute);
        let source = i.inputs.iter().find(|(id, _)| *id == self.now.input).map(|(_, n)| n.clone());
        a["source"] = json!(source.unwrap_or_else(|| self.now.input.clone()));
        if let Some(p) = &self.now.program {
            a["sound_mode"] = json!(i.programs.iter().find(|(id, _)| id == p).map(|(_, n)| n.as_str()).unwrap_or(p));
        }
        if let Some(p) = &self.now.play {
            a["media_content_type"] = json!("music");
            let field = |k: &str| p[k].as_str().filter(|s| !s.is_empty());
            if let Some(v) = field("track") {
                a["media_title"] = json!(v);
            }
            if let Some(v) = field("artist") {
                a["media_artist"] = json!(v);
            }
            if let Some(v) = field("album") {
                a["media_album_name"] = json!(v);
            }
            if let Some(art) = field("albumart_url") {
                a["entity_picture"] =
                    json!(if art.starts_with('/') { format!("http://{host}{art}") } else { art.to_string() });
            }
            if let Some(t) = p["play_time"].as_i64().filter(|t| *t >= 0) {
                a["media_position"] = json!(t);
            }
            if let Some(t) = p["total_time"].as_i64().filter(|t| *t > 0) {
                a["media_duration"] = json!(t);
            }
        }
        a
    }

    fn show(&mut self, host: &str) -> Result<()> {
        let a = self.attrs(host);
        self.entity.set(self.now.state(), a)?;
        Ok(())
    }
}

impl Device {
    fn poll(&mut self) -> Result<()> {
        let mut play: Option<Value> = None;
        for z in &mut self.zones {
            let mut s = Status::parse(&yxc(&self.host, &format!("{}/getStatus", z.info.id))?);
            if s.on && self.netusb.contains(&s.input) {
                if play.is_none() {
                    play = yxc(&self.host, "netusb/getPlayInfo").ok();
                }
                s.play = play.clone();
            }
            z.now = s;
        }
        Ok(())
    }

    fn show(&mut self) -> Result<()> {
        for z in &mut self.zones {
            z.show(&self.host)?;
        }
        Ok(())
    }
}

struct MusicCast {
    cfg: Cfg,
    /// By device id.
    devices: BTreeMap<String, Device>,
}

impl MusicCast {
    fn add(&mut self, host: &str) -> Result<()> {
        let info = yxc(host, "system/getDeviceInfo")?;
        let id = info["device_id"].as_str().unwrap_or("").to_string();
        if id.is_empty() {
            bail!("{host} didn't say its device id");
        }
        if let Some(d) = self.devices.get_mut(&id) {
            if d.host != host {
                info!("{} moved to {host}", d.name);
                d.host = host.to_string();
            }
            return Ok(());
        }
        let features = yxc(host, "system/getFeatures")?;
        let names = yxc(host, "system/getNameText").unwrap_or_default();
        let model = info["model_name"].as_str().unwrap_or("MusicCast").to_string();
        let name = yxc(host, "system/getNetworkStatus")
            .ok()
            .and_then(|n| n["network_name"].as_str().map(String::from))
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| model.clone());
        let dev = DeviceInfo::new(format!("musiccast:{id}"), &name)
            .manufacturer("Yamaha")
            .model(model)
            .serial_number(id.clone())
            .sw_version(info["system_version"].as_f64().map(|v| v.to_string()).unwrap_or_default());
        let mut list = vec![];
        for zi in zones(&features, &names, &name) {
            let features = FEATURES | if zi.programs.is_empty() { 0 } else { SOUND_MODE };
            let entity = Entity::register(
                EntityDescription::new("media_player", format!("musiccast-{id}-{}", zi.id))
                    .name(&zi.name)
                    .device(&dev)
                    .device_class("receiver")
                    .features(features),
                "unknown",
                json!({}),
            )?;
            list.push(Zone { info: zi, now: Status::default(), entity });
        }
        if list.is_empty() {
            bail!("{host} has no zones");
        }
        info!("MusicCast {name} at {host} ({} zones)", list.len());
        let mut d = Device { host: host.to_string(), name, netusb: netusb_inputs(&features), zones: list, misses: 0 };
        if let Err(e) = d.poll() {
            warn!("{host}: {e}");
        }
        d.show()?;
        self.devices.insert(id, d);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<(String, bool)> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).map(|h| (h, true)).collect();
        if self.cfg.discover {
            match search_ssdp(ST, Duration::from_secs(3)) {
                Ok(found) => hosts.extend(found.into_iter().map(|r| (r.address, false))),
                Err(e) => warn!("looking for MusicCast devices: {e}"),
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for (h, typed) in hosts {
            if !seen.insert(h.clone()) || self.devices.values().any(|d| d.host == h) {
                continue;
            }
            match self.add(&h) {
                Ok(()) => {}
                // Other media renderers answer the search too: only typed addresses are worth a warning.
                Err(e) if typed => warn!("{h}: {e}"),
                Err(e) => debug!("{h} isn't MusicCast: {e}"),
            }
        }
        Ok(())
    }

    fn refresh(&mut self, id: &str) -> Result<()> {
        let d = self.devices.get_mut(id).expect("device");
        match d.poll() {
            Ok(()) => {
                d.misses = 0;
                d.show()
            }
            Err(e) => {
                d.misses += 1;
                if d.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", d.name, d.host);
                }
                if d.misses >= MISSES {
                    for z in &mut d.zones {
                        z.entity.unavailable()?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl Plugin for MusicCast {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no device addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("musiccast", "discover")
            .description("Look for new MusicCast devices on the network.")
            .register()?;
        let mut me = MusicCast { cfg, devices: BTreeMap::new() };
        me.scan()?;
        info!("{} MusicCast devices", me.devices.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        let ids: Vec<String> = self.devices.keys().cloned().collect();
        for id in ids {
            self.refresh(&id)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("musiccast", "discover") {
            let before = self.devices.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.devices.len() - before, "devices": self.devices.len() })));
        }
        if call.domain != "media_player" {
            return Err(call.unsupported());
        }
        for eid in &call.entity_ids {
            let Some(d) = self.devices.values_mut().find(|d| d.zones.iter().any(|z| z.entity.id == *eid)) else {
                continue;
            };
            let host = d.host.clone();
            let netusb = d.netusb.clone();
            let z = d.zones.iter_mut().find(|z| z.entity.id == *eid).expect("zone");
            let zid = z.info.id.clone();
            let set = |what: &str| yxc(&host, &format!("{zid}/{what}")).map(|_| ());
            let playback = |p: &str| -> Result<()> {
                if !netusb.contains(&z.now.input) {
                    return Err(Error::unsupported(format!("{} can't be controlled from here", z.now.input)));
                }
                yxc(&host, &format!("netusb/setPlayback?playback={p}")).map(|_| ())
            };
            match call.service.as_str() {
                "turn_on" => set("setPower?power=on")?,
                "turn_off" => set("setPower?power=standby")?,
                "toggle" => set("setPower?power=toggle")?,
                "volume_set" => {
                    let l = call.f64("volume_level").ok_or_else(|| Error::invalid("volume_set needs volume_level"))?;
                    let i = &z.info;
                    let raw = i.vol_min
                        + ((l.clamp(0.0, 1.0) * (i.vol_max - i.vol_min) as f64) / i.vol_step as f64).round() as i64
                            * i.vol_step;
                    set(&format!("setVolume?volume={raw}"))?
                }
                "volume_up" => set(&format!("setVolume?volume=up&step={}", z.info.vol_step))?,
                "volume_down" => set(&format!("setVolume?volume=down&step={}", z.info.vol_step))?,
                "volume_mute" => {
                    let m = call
                        .bool("is_volume_muted")
                        .ok_or_else(|| Error::invalid("volume_mute needs is_volume_muted"))?;
                    set(&format!("setMute?enable={m}"))?
                }
                "select_source" => {
                    let want = call.str("source").ok_or_else(|| Error::invalid("select_source needs `source`"))?;
                    let (id, _) = z
                        .info
                        .inputs
                        .iter()
                        .find(|(id, n)| n.eq_ignore_ascii_case(want) || id.eq_ignore_ascii_case(want))
                        .ok_or_else(|| Error::invalid(format!("no input \"{want}\" on {}", z.info.name)))?;
                    set(&format!("setInput?input={}", q(id)))?
                }
                "select_sound_mode" => {
                    let want =
                        call.str("sound_mode").ok_or_else(|| Error::invalid("select_sound_mode needs `sound_mode`"))?;
                    let (id, _) = z
                        .info
                        .programs
                        .iter()
                        .find(|(id, n)| n.eq_ignore_ascii_case(want) || id.eq_ignore_ascii_case(want))
                        .ok_or_else(|| Error::invalid(format!("no sound program \"{want}\" on {}", z.info.name)))?;
                    set(&format!("setSoundProgram?program={}", q(id)))?
                }
                "media_play" => playback("play")?,
                "media_pause" => playback("pause")?,
                "media_play_pause" => playback("play_pause")?,
                "media_stop" => playback("stop")?,
                "media_next_track" => playback("next")?,
                "media_previous_track" => playback("previous")?,
                _ => return Err(call.unsupported()),
            }
            debug!("{} media_player.{}", z.info.name, call.service);
            // Read back what it did, so volume steps and toggles show the real result.
            if let Err(e) = d.poll() {
                warn!("{}: {e}", d.name);
            }
            d.show()?;
        }
        Ok(None)
    }
}

export_plugin!(MusicCast);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_features_and_status() {
        let f = json!({ "response_code": 0,
            "system": { "input_list": [
                { "id": "spotify", "play_info_type": "netusb" }, { "id": "hdmi1", "play_info_type": "none" } ] },
            "zone": [
                { "id": "main", "input_list": ["spotify", "hdmi1", "net_radio"], "sound_program_list": ["straight", "munich"],
                  "range_step": [{ "id": "volume", "min": 0, "max": 161, "step": 1 }] },
                { "id": "zone2", "input_list": ["spotify"], "range_step": [{ "id": "volume", "min": 0, "max": 60, "step": 1 }] } ] });
        let n = json!({ "response_code": 0, "zone_list": [{ "id": "zone2", "text": "Patio" }],
            "input_list": [{ "id": "hdmi1", "text": "Apple TV" }], "sound_program_list": [{ "id": "munich", "text": "Hall in Munich" }] });
        let z = zones(&f, &n, "Living Room");
        assert_eq!(z.len(), 2);
        assert_eq!(z[0].name, "Living Room");
        assert_eq!(
            z[0].inputs,
            vec![
                ("spotify".into(), "Spotify".into()),
                ("hdmi1".into(), "Apple TV".into()),
                ("net_radio".into(), "Net radio".into())
            ]
        );
        assert_eq!(z[0].programs[1], ("munich".into(), "Hall in Munich".into()));
        assert_eq!((z[0].vol_max, z[1].vol_max), (161, 60));
        assert_eq!(z[1].name, "Living Room Patio");
        assert_eq!(netusb_inputs(&f), vec!["spotify"]);

        let mut s = Status::parse(&json!({ "power": "on", "volume": 80, "mute": false, "input": "spotify" }));
        assert_eq!(s.state(), "on");
        s.play = Some(json!({ "playback": "pause" }));
        assert_eq!(s.state(), "paused");
        s.on = false;
        assert_eq!(s.state(), "off");
        assert_eq!(q("a b&c"), "a%20b%26c");
    }
}
