//! Roku TVs and players over ECP (External Control Protocol): HTTP on port 8060.
//!
//! `GET /query/device-info` says what it is and whether it's on (`power-mode`),
//! `/query/active-app` what's showing, `/query/apps` what's installed and
//! `/query/media-player` whether something plays. Commands are `POST /keypress/<key>` and
//! `POST /launch/<app id>`. Devices answer SSDP searches for `roku:ecp`, or are typed in.
//! Newer Roku OS versions only take commands when "Control by mobile apps" is allowed in
//! Settings › System › Advanced system settings.

use runewatt_plugin_sdk::lan::{Trust, search_ssdp};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::util::{xml_tag, xml_unescape};
use serde::Deserialize;
use std::collections::BTreeMap;

const ST: &str = "roku:ecp";
const PORT: u16 = 8060;
const TIMEOUT: Duration = Duration::from_secs(5);
/// Every device: pause, previous, next, select source, play.
const BASE: u32 = 1 | 16 | 32 | 2048 | 16384;
/// TVs also: mute, volume steps, turn on and off.
const TV: u32 = 8 | 1024 | 128 | 256;
/// Polls in a row a device can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// Keys `roku_ecp.send_key` accepts (ECP's names).
const KEYS: &[&str] = &[
    "Home",
    "Rev",
    "Fwd",
    "Play",
    "Select",
    "Left",
    "Right",
    "Down",
    "Up",
    "Back",
    "InstantReplay",
    "Info",
    "Backspace",
    "Search",
    "Enter",
    "VolumeDown",
    "VolumeUp",
    "VolumeMute",
    "PowerOff",
    "PowerOn",
    "Power",
    "ChannelUp",
    "ChannelDown",
    "InputTuner",
    "InputHDMI1",
    "InputHDMI2",
    "InputHDMI3",
    "InputHDMI4",
    "InputAV1",
    "FindRemote",
];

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
    5
}

/// `<app id="12" ...>Netflix</app>` elements: (id, name). An app without an id is the home screen.
pub fn apps(xml: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find("<app") {
        rest = &rest[i + 4..];
        // Not `<apps>`.
        if !rest.starts_with([' ', '>', '\t', '\n']) {
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let attrs = &rest[..end];
        let body = &rest[end + 1..];
        let Some(close) = body.find("</app>") else { break };
        let name = xml_unescape(body[..close].trim());
        let id = attrs.split("id=\"").nth(1).and_then(|s| s.split('"').next()).unwrap_or("").to_string();
        out.push((id, name));
        rest = &body[close..];
    }
    out
}

/// What a device shows now.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Now {
    pub on: bool,
    /// (id, name); id empty on the home screen.
    pub app: Option<(String, String)>,
    /// `play`, `pause`, `buffer` ... from the media player.
    pub player: Option<String>,
    pub position_s: Option<f64>,
    pub duration_s: Option<f64>,
}

impl Now {
    pub fn state(&self) -> &'static str {
        if !self.on {
            return "off";
        }
        match self.player.as_deref() {
            Some("play") | Some("buffer") => "playing",
            Some("pause") => "paused",
            _ if self.app.as_ref().is_none_or(|(id, _)| id.is_empty()) => "idle",
            _ => "on",
        }
    }
}

fn ms(s: &str) -> Option<f64> {
    s.trim().trim_end_matches("ms").trim().parse::<f64>().ok().map(|v| v / 1000.0)
}

/// The `<player state="...">` attribute and position/duration from `/query/media-player`.
pub fn player(xml: &str) -> (Option<String>, Option<f64>, Option<f64>) {
    let state = xml
        .find("<player")
        .and_then(|i| xml[i..].split("state=\"").nth(1))
        .and_then(|s| s.split('"').next())
        .map(String::from);
    (state, xml_tag(xml, "position").and_then(ms), xml_tag(xml, "duration").and_then(ms))
}

struct Device {
    host: String,
    name: String,
    is_tv: bool,
    apps: Vec<(String, String)>,
    now: Now,
    entity: Entity,
    misses: u32,
}

struct Roku {
    cfg: Cfg,
    /// By serial number.
    devices: BTreeMap<String, Device>,
}

fn base(host: &str) -> String {
    if host.contains(':') { format!("http://{host}") } else { format!("http://{host}:{PORT}") }
}

fn get(host: &str, path: &str) -> Result<String> {
    Request::get(format!("{}{path}", base(host)))
        .timeout(TIMEOUT)
        .send_lan(Trust::PublicRoots)?
        .error_for_status()?
        .text()
}

fn post(host: &str, path: &str) -> Result<()> {
    Request::post(format!("{}{path}", base(host)))
        .timeout(TIMEOUT)
        .body(Vec::<u8>::new())
        .send_lan(Trust::PublicRoots)?
        .error_for_status()
        .map_err(|e| {
            if e.to_string().contains("403") {
                Error::msg(format!(
                    "the Roku at {host} refused the command: allow \"Control by mobile apps\" in its advanced system settings"
                ))
            } else {
                e
            }
        })?;
    Ok(())
}

impl Device {
    fn attrs(&self) -> Value {
        let mut sources = vec!["Home".to_string()];
        sources.extend(self.apps.iter().map(|(_, n)| n.clone()));
        let mut a = json!({
            "device_class": if self.is_tv { "tv" } else { "receiver" },
            "source_list": sources,
        });
        if self.now.on {
            if let Some((id, name)) = &self.now.app {
                let source = if id.is_empty() { "Home" } else { name.as_str() };
                a["source"] = json!(source);
                a["app_name"] = json!(source);
                if !id.is_empty() {
                    a["app_id"] = json!(id);
                }
            }
            if let Some(p) = self.now.position_s {
                a["media_position"] = json!(p);
            }
            if let Some(d) = self.now.duration_s.filter(|d| *d > 0.0) {
                a["media_duration"] = json!(d);
            }
        }
        a
    }

    fn show(&mut self) -> Result<()> {
        let a = self.attrs();
        self.entity.set(self.now.state(), a)?;
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        let info = get(&self.host, "/query/device-info")?;
        // Players have no power mode and are always on; TVs in standby say DisplayOff or Ready.
        self.now.on = xml_tag(&info, "power-mode").is_none_or(|m| m == "PowerOn");
        if !self.now.on {
            self.now = Now { on: false, ..Now::default() };
            return Ok(());
        }
        let active = get(&self.host, "/query/active-app")?;
        self.now.app = apps(&active).into_iter().next();
        let at_home = self.now.app.as_ref().is_none_or(|(id, _)| id.is_empty());
        (self.now.player, self.now.position_s, self.now.duration_s) = if at_home {
            (None, None, None)
        } else {
            get(&self.host, "/query/media-player").map(|x| player(&x)).unwrap_or((None, None, None))
        };
        Ok(())
    }

    fn key(&self, key: &str) -> Result<()> {
        post(&self.host, &format!("/keypress/{key}"))
    }
}

impl Roku {
    fn add(&mut self, host: &str) -> Result<()> {
        let info = get(host, "/query/device-info")?;
        let serial = xml_tag(&info, "serial-number").or(xml_tag(&info, "device-id")).unwrap_or("").to_string();
        if serial.is_empty() {
            bail!("{host} doesn't look like a Roku");
        }
        if let Some(d) = self.devices.get_mut(&serial) {
            if d.host != host {
                info!("{} moved to {host}", d.name);
                d.host = host.to_string();
            }
            return Ok(());
        }
        let model = xml_tag(&info, "model-name").unwrap_or("Roku").to_string();
        let name = xml_tag(&info, "user-device-name")
            .or(xml_tag(&info, "friendly-device-name"))
            .filter(|n| !n.trim().is_empty())
            .map(xml_unescape)
            .unwrap_or_else(|| model.clone());
        let is_tv = xml_tag(&info, "is-tv") == Some("true");
        let installed = get(host, "/query/apps").map(|x| apps(&x)).unwrap_or_default();
        let dev = DeviceInfo::new(format!("roku:{serial}"), &name)
            .manufacturer(xml_tag(&info, "vendor-name").unwrap_or("Roku"))
            .model(model)
            .serial_number(serial.clone())
            .sw_version(xml_tag(&info, "software-version").unwrap_or(""))
            .address(host);
        let features = BASE | if is_tv { TV } else { 0 };
        let entity = Entity::register(
            EntityDescription::new("media_player", format!("roku-{serial}"))
                .name(&name)
                .device(&dev)
                .device_class(if is_tv { "tv" } else { "receiver" })
                .features(features),
            "unknown",
            json!({}),
        )?;
        info!("Roku {name} at {host} ({} apps)", installed.len());
        let mut d =
            Device { host: host.to_string(), name, is_tv, apps: installed, now: Now::default(), entity, misses: 0 };
        if let Err(e) = d.poll() {
            warn!("{host}: {e}");
        }
        d.show()?;
        self.devices.insert(serial, d);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut hosts: Vec<String> =
            self.cfg.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        if self.cfg.discover {
            match search_ssdp(ST, Duration::from_secs(3)) {
                Ok(found) => hosts.extend(found.into_iter().map(|r| r.address)),
                Err(e) => warn!("looking for Rokus: {e}"),
            }
        }
        hosts.dedup();
        for h in hosts {
            if let Err(e) = self.add(&h) {
                warn!("{h}: {e}");
            }
        }
        Ok(())
    }

    fn refresh(&mut self, serial: &str) -> Result<()> {
        let d = self.devices.get_mut(serial).expect("device");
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
                    d.entity.unavailable()?;
                }
                Ok(())
            }
        }
    }

    fn refresh_apps(&mut self) {
        for d in self.devices.values_mut() {
            if let Ok(x) = get(&d.host, "/query/apps") {
                d.apps = apps(&x);
            }
        }
    }
}

impl Plugin for Roku {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no device addresses are set: turn discovery on or add an address");
        }
        ServiceDef::new("roku_ecp", "discover").description("Look for new Roku devices on the network.").register()?;
        ServiceDef::new("roku_ecp", "send_key")
            .description("Press a remote button: Home, Back, Select, Up, Down, Left, Right, Play, Rev, Fwd, Info, InputHDMI1 ...")
            .register()?;
        let mut me = Roku { cfg, devices: BTreeMap::new() };
        me.scan()?;
        info!("{} Roku devices", me.devices.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            self.refresh_apps();
            return self.scan();
        }
        let serials: Vec<String> = self.devices.keys().cloned().collect();
        for s in serials {
            self.refresh(&s)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("roku_ecp", "discover") {
            let before = self.devices.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.devices.len() - before, "devices": self.devices.len() })));
        }
        for eid in &call.entity_ids {
            let Some(d) = self.devices.values_mut().find(|d| d.entity.id == *eid) else { continue };
            let tv_only = |d: &Device| -> Result<()> {
                if d.is_tv { Ok(()) } else { Err(Error::unsupported(format!("{} isn't a TV", d.name))) }
            };
            let playing = d.now.state() == "playing";
            match (call.domain.as_str(), call.service.as_str()) {
                ("roku_ecp", "send_key") => {
                    let want = call.str("key").ok_or_else(|| Error::invalid("send_key needs `key`"))?;
                    let key = KEYS
                        .iter()
                        .find(|k| k.eq_ignore_ascii_case(want))
                        .ok_or_else(|| Error::invalid(format!("unknown key \"{want}\"")))?;
                    d.key(key)?;
                }
                ("media_player", "turn_on") => {
                    tv_only(d)?;
                    d.key("PowerOn")?;
                    d.now.on = true;
                }
                ("media_player", "turn_off") => {
                    tv_only(d)?;
                    d.key("PowerOff")?;
                    d.now = Now::default();
                }
                ("media_player", "volume_up") => {
                    tv_only(d)?;
                    d.key("VolumeUp")?
                }
                ("media_player", "volume_down") => {
                    tv_only(d)?;
                    d.key("VolumeDown")?
                }
                ("media_player", "volume_mute") => {
                    tv_only(d)?;
                    d.key("VolumeMute")?
                }
                // Play is a toggle on Roku.
                ("media_player", "media_play") if !playing => d.key("Play")?,
                ("media_player", "media_pause") if playing => d.key("Play")?,
                ("media_player", "media_play" | "media_pause") => {}
                ("media_player", "media_play_pause") => d.key("Play")?,
                ("media_player", "media_next_track") => d.key("Fwd")?,
                ("media_player", "media_previous_track") => d.key("Rev")?,
                ("media_player", "select_source") => {
                    let want = call.str("source").ok_or_else(|| Error::invalid("select_source needs `source`"))?;
                    if want.eq_ignore_ascii_case("home") {
                        d.key("Home")?;
                    } else {
                        let (id, name) = d
                            .apps
                            .iter()
                            .find(|(_, n)| n.eq_ignore_ascii_case(want))
                            .cloned()
                            .ok_or_else(|| Error::invalid(format!("no app \"{want}\" on {}", d.name)))?;
                        post(&d.host, &format!("/launch/{id}"))?;
                        d.now.app = Some((id, name));
                        d.now.player = None;
                    }
                }
                _ => return Err(call.unsupported()),
            }
            debug!("{} {}.{}", d.name, call.domain, call.service);
            d.show()?;
        }
        Ok(None)
    }
}

export_plugin!(Roku);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ecp_answers() {
        let x = r#"<?xml version="1.0" encoding="UTF-8" ?>
<apps>
	<app id="31012" type="menu" version="2.0.53">FandangoNOW Movies &amp; TV</app>
	<app id="12" subtype="ndka" type="appl" version="5.1.3">Netflix</app>
</apps>"#;
        assert_eq!(apps(x), vec![("31012".into(), "FandangoNOW Movies & TV".into()), ("12".into(), "Netflix".into())]);
        assert_eq!(apps("<active-app><app>Roku</app></active-app>"), vec![(String::new(), "Roku".into())]);
        let p = r#"<player error="false" state="pause"><plugin bandwidth="1 bps" id="12" name="Netflix"/><position>61000 ms</position><duration>3600000 ms</duration></player>"#;
        assert_eq!(player(p), (Some("pause".into()), Some(61.0), Some(3600.0)));
        let mut n =
            Now { on: true, app: Some(("12".into(), "Netflix".into())), player: Some("play".into()), ..Now::default() };
        assert_eq!(n.state(), "playing");
        n.player = Some("close".into());
        assert_eq!(n.state(), "on");
        n.app = Some((String::new(), "Roku".into()));
        assert_eq!(n.state(), "idle");
        n.on = false;
        assert_eq!(n.state(), "off");
    }
}
