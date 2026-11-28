//! Sonos players over local UPnP (port 1400).
//!
//! Discovery: SSDP ST urn:schemas-upnp-org:device:ZonePlayer:1 (or configured hosts).
//! Identity:  GET /xml/device_description.xml -> roomName, modelName, UDN.
//! Control:   SOAP POST /MediaRenderer/AVTransport/Control (Play, Pause, Stop, Next,
//!            Previous, GetTransportInfo, GetPositionInfo) and
//!            /MediaRenderer/RenderingControl/Control (Get/SetVolume, Get/SetMute).

use runewatt_plugin_sdk::lan::{Trust, search_ssdp};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::{xml_escape, xml_tag, xml_unescape};
use serde::Deserialize;
use std::collections::BTreeMap;

const ST: &str = "urn:schemas-upnp-org:device:ZonePlayer:1";
const AVT: (&str, &str) = ("/MediaRenderer/AVTransport/Control", "urn:schemas-upnp-org:service:AVTransport:1");
const RC: (&str, &str) = ("/MediaRenderer/RenderingControl/Control", "urn:schemas-upnp-org:service:RenderingControl:1");
// PAUSE|VOLUME_SET|VOLUME_MUTE|PREVIOUS_TRACK|NEXT_TRACK|VOLUME_STEP|STOP|PLAY
const FEATURES: u32 = 1 | 4 | 8 | 16 | 32 | 1024 | 4096 | 16384;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}

struct Player {
    ip: String,
    entity: Entity,
    volume: u8,
    state: String,
}

fn soap(ip: &str, (path, service): (&str, &str), action: &str, args: &[(&str, String)]) -> Result<String> {
    let mut inner = String::from("<InstanceID>0</InstanceID>");
    for (k, v) in args {
        inner.push_str(&format!("<{k}>{}</{k}>", xml_escape(v)));
    }
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{service}">{inner}</u:{action}></s:Body></s:Envelope>"#
    );
    let r = Request::post(format!("http://{ip}:1400{path}"))
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{service}#{action}\""))
        .body(body)
        .timeout(Duration::from_secs(5))
        .send_lan(Trust::PublicRoots)?;
    let text = r.text()?;
    if !r.ok() {
        let code = xml_tag(&text, "errorCode").unwrap_or("?");
        // 701: transition not available; 800-ish: player is a group member, not the coordinator.
        bail!("{action} failed on {ip}: UPnP error {code}");
    }
    Ok(text)
}

fn describe(ip: &str) -> Result<(String, String, String)> {
    let x = Request::get(format!("http://{ip}:1400/xml/device_description.xml"))
        .timeout(Duration::from_secs(5))
        .send_lan(Trust::PublicRoots)?
        .error_for_status()?
        .text()?;
    let room = xml_tag(&x, "roomName").unwrap_or("Sonos").to_string();
    let model = xml_tag(&x, "modelName").unwrap_or("Sonos").to_string();
    let udn = xml_tag(&x, "UDN").unwrap_or(ip).trim_start_matches("uuid:").to_string();
    Ok((room, model, udn))
}

fn now_playing(ip: &str) -> Result<Value> {
    let pos = soap(ip, AVT, "GetPositionInfo", &[])?;
    let meta = xml_unescape(xml_tag(&pos, "TrackMetaData").unwrap_or(""));
    let mut a = json!({ "media_content_type": "music" });
    if meta.is_empty() || meta == "NOT_IMPLEMENTED" {
        return Ok(a);
    }
    let field = |t: &str| xml_tag(&meta, t).map(xml_unescape).filter(|s| !s.is_empty());
    if let Some(v) = field("title") {
        a["media_title"] = json!(v);
    }
    if let Some(v) = field("creator") {
        a["media_artist"] = json!(v);
    }
    if let Some(v) = field("album") {
        a["media_album_name"] = json!(v);
    }
    if let Some(art) = field("albumArtURI") {
        a["entity_picture"] = json!(if art.starts_with('/') { format!("http://{ip}:1400{art}") } else { art });
    }
    let hms = |s: &str| s.split(':').filter_map(|p| p.parse::<u64>().ok()).fold(0, |acc, x| acc * 60 + x);
    if let Some(d) = xml_tag(&pos, "TrackDuration") {
        a["media_duration"] = json!(hms(d));
    }
    if let Some(p) = xml_tag(&pos, "RelTime") {
        a["media_position"] = json!(hms(p));
    }
    Ok(a)
}

struct Sonos {
    players: BTreeMap<String, Player>,
}

impl Sonos {
    fn read(p: &mut Player) -> Result<()> {
        let ti = soap(&p.ip, AVT, "GetTransportInfo", &[])?;
        let state = match xml_tag(&ti, "CurrentTransportState").unwrap_or("") {
            "PLAYING" => "playing",
            "PAUSED_PLAYBACK" => "paused",
            "TRANSITIONING" => "buffering",
            _ => "idle",
        };
        let vol: u8 = xml_tag(&soap(&p.ip, RC, "GetVolume", &[("Channel", "Master".into())])?, "CurrentVolume")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let muted = xml_tag(&soap(&p.ip, RC, "GetMute", &[("Channel", "Master".into())])?, "CurrentMute") == Some("1");
        let mut a = now_playing(&p.ip).unwrap_or_else(|_| json!({}));
        a["volume_level"] = json!(vol as f64 / 100.0);
        a["is_volume_muted"] = json!(muted);
        p.volume = vol;
        p.state = state.to_string();
        p.entity.set(state, a)?;
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let mut errs = vec![];
        for p in self.players.values_mut() {
            if let Err(e) = Self::read(p) {
                p.entity.unavailable()?;
                errs.push(e.to_string());
            }
        }
        if errs.is_empty() { Ok(()) } else { Err(Error::msg(errs.join("; "))) }
    }
}

impl Plugin for Sonos {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let ips: Vec<String> = if cfg.hosts.is_empty() {
            let mut found: Vec<String> =
                search_ssdp(ST, Duration::from_secs(3))?.into_iter().map(|r| r.address).collect();
            found.sort();
            found.dedup();
            found
        } else {
            cfg.hosts.clone()
        };
        if ips.is_empty() {
            bail!("no Sonos players found; enter their IP addresses");
        }
        let mut players = BTreeMap::new();
        let mut skipped = vec![];
        for ip in ips {
            let (room, model, udn) = match describe(&ip) {
                Ok(d) => d,
                Err(e) => {
                    warn!("skipping {ip}: {e}");
                    skipped.push(format!("{ip}: {e}"));
                    continue;
                }
            };
            let dev = DeviceInfo::new(format!("sonos:{udn}"), &room).manufacturer("Sonos").model(&model).area(&room);
            let entity = Entity::register(
                EntityDescription::new("media_player", &udn)
                    .name(&room)
                    .device_class("speaker")
                    .features(FEATURES)
                    .device(&dev),
                "idle",
                json!({}),
            )?;
            players.insert(udn, Player { ip, entity, volume: 0, state: "idle".into() });
        }
        if players.is_empty() {
            bail!("no Sonos player could be reached ({})", skipped.join("; "));
        }
        let mut me = Sonos { players };
        if let Err(e) = me.refresh() {
            warn!("initial refresh: {e}");
        }
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(5)))?;
        info!("Sonos ready with {} player(s)", me.players.len());
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.refresh()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let keys: Vec<String> = self
            .players
            .iter()
            .filter(|(_, p)| call.entity_ids.contains(&p.entity.id))
            .map(|(k, _)| k.clone())
            .collect();
        if keys.is_empty() {
            return Err(call.unsupported());
        }
        for k in keys {
            let (ip, vol, state) = {
                let p = &self.players[&k];
                (p.ip.clone(), p.volume, p.state.clone())
            };
            let set_vol = |v: i64| {
                soap(
                    &ip,
                    RC,
                    "SetVolume",
                    &[("Channel", "Master".into()), ("DesiredVolume", v.clamp(0, 100).to_string())],
                )
            };
            match call.service.as_str() {
                "media_play" => soap(&ip, AVT, "Play", &[("Speed", "1".into())])?,
                "media_pause" => soap(&ip, AVT, "Pause", &[])?,
                "media_play_pause" if state == "playing" => soap(&ip, AVT, "Pause", &[])?,
                "media_play_pause" => soap(&ip, AVT, "Play", &[("Speed", "1".into())])?,
                "media_stop" => soap(&ip, AVT, "Stop", &[])?,
                "media_next_track" => soap(&ip, AVT, "Next", &[])?,
                "media_previous_track" => soap(&ip, AVT, "Previous", &[])?,
                "volume_set" => {
                    set_vol((call.f64("volume_level").ok_or("volume_set needs volume_level")? * 100.0).round() as i64)?
                }
                "volume_up" => set_vol(vol as i64 + 2)?,
                "volume_down" => set_vol(vol as i64 - 2)?,
                "volume_mute" => {
                    let m = call.bool("is_volume_muted").ok_or("volume_mute needs is_volume_muted")?;
                    soap(
                        &ip,
                        RC,
                        "SetMute",
                        &[("Channel", "Master".into()), ("DesiredMute", (if m { "1" } else { "0" }).into())],
                    )?
                }
                _ => return Err(call.unsupported()),
            };
            let p = self.players.get_mut(&k).unwrap();
            Self::read(p)?;
        }
        Ok(None)
    }
}

export_plugin!(Sonos);
