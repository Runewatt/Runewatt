//! Sony BRAVIA TVs over their local REST API: HTTP on port 80, JSON-RPC posted to
//! `/sony/<service>` with the TV's pre-shared key in an `X-Auth-PSK` header.
//!
//! `system` says what it is (`getSystemInformation`), whether it's on (`getPowerStatus`)
//! and which remote buttons it has (`getRemoteControllerInfo`); `audio` reads and sets the
//! volume; `avContent` lists the inputs and says what's showing; `appControl` lists and
//! opens apps. Remote buttons (play, pause, home ...) are IRCC codes sent as a SOAP action
//! to `/sony/IRCC`. TVs answer SSDP searches for the ScalarWebAPI service, or are typed in.
//!
//! The key is set on the TV in Settings › Network & Internet › Home network › IP control:
//! Authentication "Normal and Pre-Shared Key", and the key itself. Turning on over the
//! network needs "Remote start" on there too.

use runewatt_plugin_sdk::lan::{Trust, search_ssdp};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const ST: &str = "urn:schemas-sony-com:service:ScalarWebAPI:1";
const TIMEOUT: Duration = Duration::from_secs(5);
/// Pause, set volume, mute, previous, next, turn on, turn off, volume steps, select source,
/// stop, play.
const FEATURES: u32 = 1 | 4 | 8 | 16 | 32 | 128 | 256 | 1024 | 2048 | 4096 | 16384;
/// Polls in a row a TV can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// Its answer when nothing it can describe is showing (an app, the home screen) or the
/// screen is off.
const ILLEGAL_STATE: i64 = 7;
const DISPLAY_OFF: i64 = 40005;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    /// The pre-shared key set on the TVs.
    #[serde(default)]
    psk: String,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    5
}

/// What the TV said instead of a result: its error code and message.
#[derive(Debug, PartialEq)]
pub struct Refusal(pub i64, pub String);

/// The `result` of a JSON-RPC answer, or the refusal in its `error`.
pub fn answer(v: &Value) -> std::result::Result<Value, Refusal> {
    if let Some(e) = v.get("error").and_then(Value::as_array) {
        let code = e.first().and_then(Value::as_i64).unwrap_or(0);
        return Err(Refusal(code, e.get(1).and_then(Value::as_str).unwrap_or("").to_string()));
    }
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
}

/// `getCurrentExternalInputsStatus`: (name, uri), named by the label set on the TV, or
/// the input's own title.
pub fn inputs(result: &Value) -> Vec<(String, String)> {
    let list = result.get(0).and_then(Value::as_array).cloned().unwrap_or_default();
    list.iter()
        .filter_map(|i| {
            let uri = i.get("uri")?.as_str()?.to_string();
            let label = i.get("label").and_then(Value::as_str).unwrap_or("").trim();
            let title = i.get("title").and_then(Value::as_str).unwrap_or("").trim();
            let name = if label.is_empty() { title } else { label };
            (!name.is_empty()).then(|| (name.to_string(), uri))
        })
        .collect()
}

/// `getApplicationList`: (title, uri).
pub fn apps(result: &Value) -> Vec<(String, String)> {
    let list = result.get(0).and_then(Value::as_array).cloned().unwrap_or_default();
    list.iter()
        .filter_map(|a| Some((a.get("title")?.as_str()?.trim().to_string(), a.get("uri")?.as_str()?.to_string())))
        .filter(|(t, _)| !t.is_empty())
        .collect()
}

/// `getVolumeInformation`: the speakers' (volume, maximum, muted).
pub fn volume(result: &Value) -> Option<(u32, u32, bool)> {
    let list = result.get(0)?.as_array()?;
    let v = list.iter().find(|v| v["target"] == "speaker").or(list.first())?;
    let n = |k: &str| v.get(k).and_then(Value::as_u64).map(|n| n as u32);
    Some((n("volume")?, n("maxVolume").filter(|m| *m > 0).unwrap_or(100), v["mute"] == true))
}

/// `getRemoteControllerInfo`: button name -> IRCC code.
pub fn codes(result: &Value) -> BTreeMap<String, String> {
    let list = result.get(1).and_then(Value::as_array).cloned().unwrap_or_default();
    list.iter()
        .filter_map(|c| Some((c.get("name")?.as_str()?.to_string(), c.get("value")?.as_str()?.to_string())))
        .collect()
}

/// The source a playing content uri is: one of the inputs, or the tuner.
pub fn source_of(uri: &str, inputs: &[(String, String)]) -> Option<String> {
    if let Some((name, _)) = inputs.iter().find(|(_, u)| u == uri) {
        return Some(name.clone());
    }
    uri.starts_with("tv:").then(|| "TV".to_string())
}

fn base(host: &str) -> String {
    format!("http://{host}")
}

fn refused(host: &str) -> Error {
    Error::invalid(format!(
        "the TV at {host} refused the pre-shared key: on the TV, set Settings › Network & Internet › Home network › IP control › Authentication to \"Normal and Pre-Shared Key\", and enter the same key here"
    ))
}

fn rpc(
    host: &str,
    psk: &str,
    service: &str,
    method: &str,
    params: Value,
) -> Result<std::result::Result<Value, Refusal>> {
    rpc_v(host, psk, service, method, "1.0", params)
}

fn rpc_v(
    host: &str,
    psk: &str,
    service: &str,
    method: &str,
    version: &str,
    params: Value,
) -> Result<std::result::Result<Value, Refusal>> {
    let params: Vec<Value> = if params.is_null() { vec![] } else { vec![params] };
    let body = json!({ "method": method, "id": 1, "params": params, "version": version });
    let r = Request::post(format!("{}/sony/{service}", base(host)))
        .timeout(TIMEOUT)
        .header("X-Auth-PSK", psk)
        .json(&body)?
        .send_lan(Trust::PublicRoots)?;
    if r.status == 401 || r.status == 403 {
        return Err(refused(host));
    }
    let v: Value = r.error_for_status()?.json()?;
    Ok(answer(&v))
}

/// A call that has to work: a refusal is an error.
fn must(host: &str, psk: &str, service: &str, method: &str, params: Value) -> Result<Value> {
    rpc(host, psk, service, method, params)?
        .map_err(|Refusal(code, msg)| Error::msg(format!("{method}: {msg} ({code})")))
}

fn ircc(host: &str, psk: &str, code: &str) -> Result<()> {
    let body = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:X_SendIRCC xmlns:u=\"urn:schemas-sony-com:service:IRCC:1\"><IRCCCode>{code}</IRCCCode></u:X_SendIRCC>\
         </s:Body></s:Envelope>"
    );
    let r = Request::post(format!("{}/sony/IRCC", base(host)))
        .timeout(TIMEOUT)
        .header("X-Auth-PSK", psk)
        .header("Content-Type", "text/xml; charset=UTF-8")
        .header("SOAPACTION", "\"urn:schemas-sony-com:service:IRCC:1#X_SendIRCC\"")
        .body(body.into_bytes())
        .send_lan(Trust::PublicRoots)?;
    if r.status == 401 || r.status == 403 {
        return Err(refused(host));
    }
    r.error_for_status()?;
    Ok(())
}

#[derive(Default)]
struct Now {
    on: bool,
    /// (volume, maximum, muted).
    volume: Option<(u32, u32, bool)>,
    /// The content uri showing, and its title.
    content: Option<(String, String)>,
}

struct Tv {
    host: String,
    name: String,
    entity: Entity,
    inputs: Vec<(String, String)>,
    apps: Vec<(String, String)>,
    codes: BTreeMap<String, String>,
    now: Now,
    misses: u32,
}

impl Tv {
    fn attrs(&self) -> Value {
        let sources: Vec<&str> = self.inputs.iter().chain(&self.apps).map(|(n, _)| n.as_str()).collect();
        let mut a = json!({ "device_class": "tv", "source_list": sources });
        if self.now.on {
            if let Some((v, max, mute)) = self.now.volume {
                a["volume_level"] = json!((v as f64 / max as f64 * 100.0).round() / 100.0);
                a["is_volume_muted"] = json!(mute);
            }
            if let Some((uri, title)) = &self.now.content {
                if let Some(s) = source_of(uri, &self.inputs) {
                    a["source"] = json!(s);
                }
                if !title.is_empty() {
                    a["media_title"] = json!(title);
                }
            }
        }
        a
    }

    fn show(&mut self) -> Result<()> {
        let a = self.attrs();
        self.entity.set(if self.now.on { "on" } else { "off" }, a)?;
        Ok(())
    }

    fn poll(&mut self, psk: &str) -> Result<()> {
        let power = must(&self.host, psk, "system", "getPowerStatus", Value::Null)?;
        self.now.on = power[0]["status"] == "active";
        if !self.now.on {
            self.now = Now::default();
            return Ok(());
        }
        self.now.volume = match rpc(&self.host, psk, "audio", "getVolumeInformation", Value::Null)? {
            Ok(r) => volume(&r),
            Err(_) => None,
        };
        self.now.content = match rpc(&self.host, psk, "avContent", "getPlayingContentInfo", Value::Null)? {
            Ok(r) => {
                let c = &r[0];
                let uri = c["uri"].as_str().unwrap_or("").to_string();
                let title = c["programTitle"].as_str().filter(|t| !t.is_empty()).or(c["title"].as_str()).unwrap_or("");
                Some((uri, title.to_string()))
            }
            // An app or the home screen.
            Err(Refusal(ILLEGAL_STATE | DISPLAY_OFF, _)) => None,
            Err(Refusal(code, msg)) => {
                debug!("{}: getPlayingContentInfo: {msg} ({code})", self.name);
                None
            }
        };
        Ok(())
    }

    /// The inputs and apps, which change rarely and are read when it's on.
    fn lists(&mut self, psk: &str) {
        if let Ok(Ok(r)) = rpc(&self.host, psk, "avContent", "getCurrentExternalInputsStatus", Value::Null) {
            self.inputs = inputs(&r);
        }
        if let Ok(Ok(r)) = rpc(&self.host, psk, "appControl", "getApplicationList", Value::Null) {
            self.apps = apps(&r);
        }
    }

    fn button(&self, psk: &str, name: &str) -> Result<()> {
        let code = self
            .codes
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, c)| c.clone())
            .ok_or_else(|| Error::invalid(format!("{} has no \"{name}\" button", self.name)))?;
        ircc(&self.host, psk, &code)
    }
}

struct Bravia {
    cfg: Cfg,
    /// By serial number (or MAC address).
    tvs: BTreeMap<String, Tv>,
    /// Hosts it couldn't add yet, tried again with the next search.
    waiting: BTreeSet<String>,
}

impl Bravia {
    fn add(&mut self, host: &str) -> Result<()> {
        let psk = self.cfg.psk.clone();
        let info = must(host, &psk, "system", "getSystemInformation", Value::Null)?;
        let info = &info[0];
        let s = |k: &str| info[k].as_str().unwrap_or("").trim().to_string();
        let id = if s("serial").is_empty() { s("macAddr").replace([':', '-'], "").to_lowercase() } else { s("serial") };
        if id.is_empty() {
            bail!("{host} doesn't say its serial number or MAC address");
        }
        if let Some(tv) = self.tvs.get_mut(&id) {
            if tv.host != host {
                info!("{} moved to {host}", tv.name);
                tv.host = host.to_string();
            }
            return Ok(());
        }
        let model = s("model");
        let name = if model.is_empty() { "Sony TV".to_string() } else { format!("Sony {model}") };
        let mut dev = DeviceInfo::new(format!("bravia:{id}"), &name)
            .manufacturer("Sony")
            .model(if model.is_empty() { "BRAVIA".to_string() } else { model.clone() })
            .sw_version(s("generation"));
        if !s("serial").is_empty() {
            dev = dev.serial_number(s("serial"));
        }
        if !s("macAddr").is_empty() {
            dev = dev.connection("mac", s("macAddr").to_lowercase());
        }
        let codes =
            rpc(host, &psk, "system", "getRemoteControllerInfo", Value::Null)?.map(|r| codes(&r)).unwrap_or_default();
        let entity = Entity::register(
            EntityDescription::new("media_player", format!("bravia-{}", id.to_lowercase()))
                .name(&name)
                .device(&dev)
                .device_class("tv")
                .features(FEATURES),
            "unknown",
            json!({}),
        )?;
        let mut tv = Tv {
            host: host.to_string(),
            name,
            entity,
            inputs: vec![],
            apps: vec![],
            codes,
            now: Now::default(),
            misses: 0,
        };
        if let Err(e) = tv.poll(&psk) {
            warn!("{host}: {e}");
        }
        tv.lists(&psk);
        info!("{} at {host} ({} inputs, {} apps)", tv.name, tv.inputs.len(), tv.apps.len());
        tv.show()?;
        self.tvs.insert(id, tv);
        Ok(())
    }

    fn scan(&mut self) {
        let mut hosts: Vec<String> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        if self.cfg.discover {
            match search_ssdp(ST, Duration::from_secs(3)) {
                Ok(found) => hosts.extend(found.into_iter().map(|r| r.address)),
                Err(e) => warn!("looking for BRAVIA TVs: {e}"),
            }
        }
        hosts.extend(std::mem::take(&mut self.waiting));
        hosts.sort();
        hosts.dedup();
        for h in hosts {
            if self.tvs.values().any(|t| t.host == h) {
                continue;
            }
            if let Err(e) = self.add(&h) {
                warn!("{h}: {e}");
                self.waiting.insert(h);
            }
        }
    }

    fn refresh(&mut self, id: &str) -> Result<()> {
        let psk = self.cfg.psk.clone();
        let tv = self.tvs.get_mut(id).expect("tv");
        let was_on = tv.now.on;
        match tv.poll(&psk) {
            Ok(()) => {
                if tv.misses >= MISSES {
                    info!("{} is answering again", tv.name);
                }
                tv.misses = 0;
                if tv.now.on && (!was_on || tv.inputs.is_empty()) {
                    tv.lists(&psk);
                }
                tv.show()
            }
            Err(e) => {
                tv.misses += 1;
                if tv.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", tv.name, tv.host);
                }
                if tv.misses >= MISSES {
                    tv.entity.unavailable()?;
                }
                Ok(())
            }
        }
    }
}

impl Plugin for Bravia {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no TV addresses are set: turn discovery on or add an address");
        }
        if cfg.psk.trim().is_empty() {
            bail!(
                "enter the TV's pre-shared key: set it on the TV in Settings › Network & Internet › Home network › IP control, with Authentication \"Normal and Pre-Shared Key\""
            );
        }
        ServiceDef::new("bravia", "discover").description("Look for new BRAVIA TVs on the network.").register()?;
        ServiceDef::new("bravia", "send_command")
            .description(
                "Press a remote button by name: Home, Back, Confirm, Up, Down, Left, Right, Netflix, Input, Num1 ...",
            )
            .register()?;
        let mut me = Bravia { cfg, tvs: BTreeMap::new(), waiting: BTreeSet::new() };
        me.scan();
        info!("{} BRAVIA TVs", me.tvs.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            let psk = self.cfg.psk.clone();
            for tv in self.tvs.values_mut().filter(|t| t.now.on) {
                tv.lists(&psk);
            }
            self.scan();
            return Ok(());
        }
        let ids: Vec<String> = self.tvs.keys().cloned().collect();
        for id in ids {
            self.refresh(&id)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("bravia", "discover") {
            let before = self.tvs.len();
            self.scan();
            return Ok(Some(json!({ "found": self.tvs.len() - before, "tvs": self.tvs.len() })));
        }
        let psk = self.cfg.psk.clone();
        for eid in &call.entity_ids {
            let Some(tv) = self.tvs.values_mut().find(|t| t.entity.id == *eid) else { continue };
            let host = tv.host.clone();
            match (call.domain.as_str(), call.service.as_str()) {
                ("bravia", "send_command") => {
                    let name = call.str("command").ok_or_else(|| Error::invalid("send_command needs `command`"))?;
                    tv.button(&psk, name)?;
                }
                ("media_player", "turn_on") => {
                    must(&host, &psk, "system", "setPowerStatus", json!({ "status": true }))?;
                    tv.now.on = true;
                }
                ("media_player", "turn_off") => {
                    must(&host, &psk, "system", "setPowerStatus", json!({ "status": false }))?;
                    tv.now = Now::default();
                }
                ("media_player", "volume_set") => {
                    let level = call
                        .data
                        .get("volume_level")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| Error::invalid("volume_set needs `volume_level` (0 to 1)"))?;
                    let max = tv.now.volume.map(|v| v.1).unwrap_or(100);
                    let v = (level.clamp(0.0, 1.0) * max as f64).round() as u32;
                    must(
                        &host,
                        &psk,
                        "audio",
                        "setAudioVolume",
                        json!({ "target": "speaker", "volume": v.to_string() }),
                    )?;
                    if let Some(now) = tv.now.volume.as_mut() {
                        now.0 = v;
                    }
                }
                ("media_player", s @ ("volume_up" | "volume_down")) => {
                    let step = if s == "volume_up" { "+1" } else { "-1" };
                    must(&host, &psk, "audio", "setAudioVolume", json!({ "target": "speaker", "volume": step }))?;
                    if let Some(now) = tv.now.volume.as_mut() {
                        now.0 = if s == "volume_up" { (now.0 + 1).min(now.1) } else { now.0.saturating_sub(1) };
                    }
                }
                ("media_player", "volume_mute") => {
                    let mute = call
                        .data
                        .get("is_volume_muted")
                        .and_then(Value::as_bool)
                        .ok_or_else(|| Error::invalid("volume_mute needs `is_volume_muted`"))?;
                    must(&host, &psk, "audio", "setAudioMute", json!({ "status": mute }))?;
                    if let Some(now) = tv.now.volume.as_mut() {
                        now.2 = mute;
                    }
                }
                ("media_player", "select_source") => {
                    let want = call.str("source").ok_or_else(|| Error::invalid("select_source needs `source`"))?;
                    if let Some((name, uri)) = tv.inputs.iter().find(|(n, _)| n.eq_ignore_ascii_case(want)).cloned() {
                        must(&host, &psk, "avContent", "setPlayContent", json!({ "uri": uri }))?;
                        tv.now.content = Some((uri, name));
                    } else if let Some((_, uri)) = tv.apps.iter().find(|(n, _)| n.eq_ignore_ascii_case(want)).cloned() {
                        must(&host, &psk, "appControl", "setActiveApp", json!({ "uri": uri }))?;
                        tv.now.content = None;
                    } else {
                        bail!("{} has no input or app \"{want}\"", tv.name);
                    }
                }
                ("media_player", "media_play") => tv.button(&psk, "Play")?,
                ("media_player", "media_pause") => tv.button(&psk, "Pause")?,
                ("media_player", "media_play_pause") => tv.button(&psk, "Play")?,
                ("media_player", "media_stop") => tv.button(&psk, "Stop")?,
                ("media_player", "media_next_track") => tv.button(&psk, "Next")?,
                ("media_player", "media_previous_track") => tv.button(&psk, "Prev")?,
                _ => return Err(call.unsupported()),
            }
            debug!("{} {}.{}", tv.name, call.domain, call.service);
            tv.show()?;
        }
        Ok(None)
    }
}

export_plugin!(Bravia);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_answers() {
        let r = json!({ "result": [{ "status": "active" }], "id": 1 });
        assert_eq!(answer(&r).unwrap()[0]["status"], "active");
        assert_eq!(answer(&json!({ "error": [7, "Illegal State"], "id": 1 })), Err(Refusal(7, "Illegal State".into())));

        let i = json!([[
            { "uri": "extInput:hdmi?port=1", "title": "HDMI 1", "label": "", "connection": true },
            { "uri": "extInput:hdmi?port=2", "title": "HDMI 2", "label": "PlayStation", "connection": true },
            { "uri": "extInput:composite?port=1", "title": "", "label": "" }
        ]]);
        let ins = inputs(&i);
        assert_eq!(
            ins,
            vec![
                ("HDMI 1".to_string(), "extInput:hdmi?port=1".to_string()),
                ("PlayStation".to_string(), "extInput:hdmi?port=2".to_string())
            ]
        );
        assert_eq!(source_of("extInput:hdmi?port=2", &ins).as_deref(), Some("PlayStation"));
        assert_eq!(source_of("tv:dvbt?trip=1.2.3", &ins).as_deref(), Some("TV"));
        assert_eq!(source_of("extInput:cec?type=player", &ins), None);

        let a =
            json!([[{ "title": "Netflix", "uri": "com.sony.dtv.com.netflix.ninja" }, { "title": " ", "uri": "x" }]]);
        assert_eq!(apps(&a), vec![("Netflix".to_string(), "com.sony.dtv.com.netflix.ninja".to_string())]);

        let v = json!([[
            { "target": "headphone", "volume": 5, "mute": false, "maxVolume": 100 },
            { "target": "speaker", "volume": 18, "mute": true, "maxVolume": 80 }
        ]]);
        assert_eq!(volume(&v), Some((18, 80, true)));

        let c = json!([{ "bundled": true }, [{ "name": "Home", "value": "AAAAAQAAAAEAAABgAw==" }]]);
        assert_eq!(codes(&c)["Home"], "AAAAAQAAAAEAAABgAw==");
    }
}
