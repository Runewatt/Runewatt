//! Samsung Tizen TV, local control.
//!
//! State:   GET http://<tv>:8001/api/v2/  -> device.PowerState ("on" | "standby"), modelName, wifiMac.
//!          No answer at all = off (deep standby).
//! Control: wss://<tv>:8002/api/v2/channels/samsung.remote.control?name=<b64 name>[&token=<t>]
//!          -> {"event":"ms.channel.connect","data":{"token":...}} once allowed on the TV
//!          -> {"event":"ms.channel.unauthorized"} if denied.
//!          keys: {"method":"ms.remote.control","params":{"Cmd":"Click","DataOfCmd":"KEY_VOLUP",...}}
//!          apps: ms.channel.emit ed.installedApp.get / ed.apps.launch
//! Power on: Wake-on-LAN (host-sent magic packet to the configured MAC).

use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, tls, wake_on_lan};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::util::base64_encode;
use runewatt_plugin_sdk::ws::{Message, WebSocket};
use serde::Deserialize;
mod art;

const NAME: &str = "Runewatt";
const IO: Duration = Duration::from_secs(5);
const PROMPT_WINDOW_MS: u64 = 60_000;
// PAUSE|VOLUME_MUTE|PREVIOUS|NEXT|TURN_OFF|VOLUME_STEP|SELECT_SOURCE|STOP|PLAY (+TURN_ON with a MAC)
const BASE_FEATURES: u32 = 1 | 8 | 16 | 32 | 256 | 1024 | 2048 | 4096 | 16384;
const TURN_ON: u32 = 128;
const INPUTS: &[(&str, &str)] =
    &[("TV", "KEY_TV"), ("HDMI1", "KEY_HDMI1"), ("HDMI2", "KEY_HDMI2"), ("HDMI3", "KEY_HDMI3"), ("HDMI4", "KEY_HDMI4")];

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default)]
    frame_art: bool,
    #[serde(default)]
    mac: Option<String>,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}

/// Polls the pairing socket while the TV shows its prompt.
const PAIRING_TIMER: &str = "pairing";

enum Pairing {
    Idle,
    Waiting { ws: WebSocket, deadline: u64 },
}

struct Tv {
    art: art::Art,
    cfg: Cfg,
    entity: Entity,
    model: String,
    wifi_mac: Option<String>,
    apps: Vec<(String, String)>,
    pairing: Pairing,
    power: String,
}

impl Tv {
    fn info(&self) -> Result<Value> {
        let r = Request::get(format!("http://{}:8001/api/v2/", self.cfg.host))
            .timeout(Duration::from_secs(3))
            .send_lan(Trust::PublicRoots)?;
        if !r.ok() {
            bail!("TV answered HTTP {}", r.status);
        }
        r.json()
    }

    fn open(&self) -> Result<WebSocket> {
        let token = storage::get_string("token")?;
        let mut path = format!("/api/v2/channels/samsung.remote.control?name={}", base64_encode(NAME.as_bytes()));
        if let Some(t) = &token {
            path.push_str(&format!("&token={t}"));
        }
        let conn = TcpConn::connect_tls(&self.cfg.host, 8002, tls(Trust::TrustOnFirstUse).no_hostname(), IO)?;
        WebSocket::handshake(conn, &format!("{}:8002", self.cfg.host), &path, IO)
    }

    /// Handle the TV's first message: connected (maybe with a new token) or not.
    fn on_hello(msg: &Message) -> Result<Option<bool>> {
        let Message::Text(t) = msg else { return Ok(None) };
        let v: Value = runewatt_plugin_sdk::serde_json::from_str(t)?;
        match v["event"].as_str() {
            Some("ms.channel.connect") => {
                if let Some(tok) = v.pointer("/data/token").and_then(Value::as_str)
                    && storage::get_string("token")?.as_deref() != Some(tok)
                {
                    storage::set_string("token", tok)?;
                    info!("Samsung TV allowed Runewatt; token saved");
                }
                Ok(Some(true))
            }
            Some("ms.channel.unauthorized") => Ok(Some(false)),
            _ => Ok(None),
        }
    }

    /// Open an authorized remote session (requires a prior pairing).
    fn session(&self) -> Result<WebSocket> {
        if storage::get_string("token")?.is_none() {
            bail!("not paired: call samsung_tv.pair and accept the prompt on the TV");
        }
        let mut ws = self.open()?;
        loop {
            let Some(m) = ws.recv(IO)? else { bail!("the TV didn't answer the remote channel") };
            match Self::on_hello(&m)? {
                Some(true) => return Ok(ws),
                Some(false) => {
                    bail!(
                        "the TV refused Runewatt; allow it under Settings > General > External Device Manager > Device Connection Manager"
                    )
                }
                None => continue,
            }
        }
    }

    fn keys(&self, keys: &[&str]) -> Result<()> {
        let mut ws = self.session()?;
        for k in keys {
            ws.send_text(&json!({ "method": "ms.remote.control", "params": { "Cmd": "Click", "DataOfCmd": k, "Option": "false", "TypeOfRemote": "SendRemoteKey" } }).to_string())?;
        }
        ws.close()
    }

    fn emit(&self, event: &str, data: Option<Value>) -> Result<WebSocket> {
        let ws = self.session()?;
        let mut params = json!({ "event": event, "to": "host" });
        if let Some(d) = data {
            params["data"] = d;
        }
        ws.send_text(&json!({ "method": "ms.channel.emit", "params": params }).to_string())?;
        Ok(ws)
    }

    fn load_apps(&mut self) -> Result<()> {
        let mut ws = self.emit("ed.installedApp.get", None)?;
        while let Some(m) = ws.recv(IO)? {
            let Message::Text(t) = m else { continue };
            let v: Value = runewatt_plugin_sdk::serde_json::from_str(&t)?;
            if v["event"] == "ed.installedApp.get" {
                self.apps = v
                    .pointer("/data/data")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|a| Some((a["name"].as_str()?.to_string(), a["appId"].as_str()?.to_string())))
                    .collect();
                break;
            }
        }
        ws.close()
    }

    fn publish(&mut self) -> Result<()> {
        let mut sources: Vec<String> = INPUTS.iter().map(|(n, _)| n.to_string()).collect();
        sources.extend(self.apps.iter().map(|(n, _)| n.clone()));
        let state = if self.power == "on" { "on" } else { "off" };
        self.entity.set(
            state,
            json!({ "device_class": "tv", "source_list": sources, "power_state": self.power, "model": self.model, "frame_art": self.cfg.frame_art }),
        )?;
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        self.power = match self.info() {
            Ok(v) => {
                self.wifi_mac =
                    v.pointer("/device/wifiMac").and_then(Value::as_str).map(String::from).or(self.wifi_mac.take());
                // Pre-2019 models don't report PowerState; answering at all means on.
                v.pointer("/device/PowerState").and_then(Value::as_str).unwrap_or("on").to_string()
            }
            Err(_) => "off".into(),
        };
        if self.power == "on"
            && self.apps.is_empty()
            && storage::get_string("token")?.is_some()
            && let Err(e) = self.load_apps()
        {
            debug!("couldn't list apps: {e}");
        }
        self.publish()
    }

    fn start_pairing(&mut self) -> Result<Value> {
        let ws = self.open()?;
        timers::every(PAIRING_TIMER, Duration::from_secs(1))?;
        self.pairing = Pairing::Waiting { ws, deadline: timers::now_ms() + PROMPT_WINDOW_MS };
        Ok(json!({ "status": "accept the 'Runewatt' prompt on the TV with its remote" }))
    }

    fn step_pairing(&mut self) -> Result<()> {
        let Pairing::Waiting { mut ws, deadline } = std::mem::replace(&mut self.pairing, Pairing::Idle) else {
            return Ok(());
        };
        let finish = |outcome: Option<bool>| -> Result<()> {
            timers::cancel(PAIRING_TIMER)?;
            match outcome {
                Some(true) => info!("paired with the Samsung TV"),
                Some(false) => warn!(
                    "the TV denied Runewatt; allow it under Settings > General > External Device Manager > Device Connection Manager, then pair again"
                ),
                None => warn!("pairing timed out: nobody accepted the prompt on the TV"),
            }
            Ok(())
        };
        let received = match ws.recv(Duration::from_millis(0)) {
            Ok(r) => r,
            Err(e) => {
                timers::cancel(PAIRING_TIMER)?;
                return Err(Error::msg(format!("pairing failed: {e}")));
            }
        };
        match received {
            Some(m) => match Self::on_hello(&m)? {
                Some(ok) => {
                    let _ = ws.close();
                    finish(Some(ok))?;
                    if ok {
                        self.refresh()?;
                    }
                }
                None => self.pairing = Pairing::Waiting { ws, deadline },
            },
            None if timers::now_ms() > deadline => finish(None)?,
            None => self.pairing = Pairing::Waiting { ws, deadline },
        }
        Ok(())
    }
}

impl Plugin for Tv {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let mut model = "Samsung TV".to_string();
        let mut wifi_mac = None;
        let probe = Request::get(format!("http://{}:8001/api/v2/", cfg.host))
            .timeout(Duration::from_secs(3))
            .send_lan(Trust::PublicRoots);
        if let Ok(v) = probe.and_then(|r| r.json::<Value>()) {
            model = v.pointer("/device/modelName").and_then(Value::as_str).unwrap_or(&model).to_string();
            wifi_mac = v.pointer("/device/wifiMac").and_then(Value::as_str).map(String::from);
        }
        let features = BASE_FEATURES | if cfg.mac.is_some() { TURN_ON } else { 0 };
        let uid = cfg.mac.clone().or(wifi_mac.clone()).unwrap_or_else(|| cfg.host.clone());
        let dev = DeviceInfo::new(format!("samsung-tv:{uid}"), "Samsung TV").manufacturer("Samsung").model(&model);
        let entity = Entity::register(
            EntityDescription::new("media_player", &uid)
                .name("Samsung TV")
                .device_class("tv")
                .features(features)
                .device(&dev),
            "off",
            json!({}),
        )?;
        for (svc, desc) in [
            ("pair", "Start pairing; accept the prompt on the TV."),
            ("send_key", "Send any remote key, e.g. {\"key\": \"KEY_HOME\"}."),
            ("launch_app", "Launch an app by id, e.g. {\"app_id\": \"3201907018807\"}."),
        ] {
            ServiceDef::new("samsung_tv", svc).description(desc).response(ResponseSupport::Optional).register()?;
        }
        if cfg.frame_art {
            for svc in ["art_request", "art_job", "art_upload_begin", "art_upload_chunk"] {
                ServiceDef::new("samsung_tv", svc)
                    .description("Frame gallery operation; target exactly one TV. Photos remain local.")
                    .schema(json!({"type":"object","properties":{"bytes":{"type":"string","writeOnly":true}}}))
                    .response(ResponseSupport::Only)
                    .register()?;
            }
        }
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(5)))?;
        let mut me = Tv {
            cfg,
            entity,
            model,
            wifi_mac,
            apps: vec![],
            pairing: Pairing::Idle,
            power: "off".into(),
            art: art::Art::default(),
        };
        me.refresh()?;
        if storage::get_string("token")?.is_none() {
            warn!("not paired: call samsung_tv.pair and accept the prompt on the TV");
        }
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == art::TIMER {
            return self.art.tick(&self.cfg.host);
        }
        if timer == PAIRING_TIMER {
            return self.step_pairing();
        }
        if self.art.busy() {
            return Ok(());
        }
        self.refresh()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "samsung_tv" && call.service.starts_with("art_") {
            if !self.cfg.frame_art {
                bail!("Enable Frame Art Mode in this TV plugin's settings first")
            }
            if call.entity_ids.as_slice() != [self.entity.id.as_str()] {
                bail!("Choose exactly one Frame TV")
            }
            return self.art.call(&call).map(Some);
        }
        match (call.domain.as_str(), call.service.as_str()) {
            ("samsung_tv", "pair") => return self.start_pairing().map(Some),
            ("samsung_tv", "send_key") => self.keys(&[call.str("key").ok_or("send_key needs key")?])?,
            ("samsung_tv", "launch_app") => {
                let id = call.str("app_id").ok_or("launch_app needs app_id")?;
                self.emit("ed.apps.launch", Some(json!({ "appId": id, "action_type": "DEEP_LINK" })))?.close()?;
            }
            ("media_player", "turn_on") => match &self.cfg.mac {
                Some(mac) => wake_on_lan(mac)?,
                None => bail!(
                    "add the TV's MAC address to the config to turn it on{}",
                    self.wifi_mac.as_ref().map(|m| format!(" (it reports {m})")).unwrap_or_default()
                ),
            },
            ("media_player", "turn_off") if self.power == "on" => self.keys(&["KEY_POWER"])?,
            ("media_player", "turn_off") => {}
            ("media_player", "volume_up") => self.keys(&["KEY_VOLUP"])?,
            ("media_player", "volume_down") => self.keys(&["KEY_VOLDOWN"])?,
            ("media_player", "volume_mute") => self.keys(&["KEY_MUTE"])?,
            ("media_player", "media_play") => self.keys(&["KEY_PLAY"])?,
            ("media_player", "media_pause") => self.keys(&["KEY_PAUSE"])?,
            ("media_player", "media_stop") => self.keys(&["KEY_STOP"])?,
            ("media_player", "media_next_track") => self.keys(&["KEY_FF"])?,
            ("media_player", "media_previous_track") => self.keys(&["KEY_REWIND"])?,
            ("media_player", "select_source") => {
                let src = call.str("source").ok_or("select_source needs source")?;
                if let Some((_, key)) = INPUTS.iter().find(|(n, _)| n.eq_ignore_ascii_case(src)) {
                    self.keys(&[key])?;
                } else if let Some((_, id)) = self.apps.iter().find(|(n, _)| n.eq_ignore_ascii_case(src)).cloned() {
                    self.emit("ed.apps.launch", Some(json!({ "appId": id, "action_type": "DEEP_LINK" })))?.close()?;
                } else {
                    bail!("unknown source {src}");
                }
            }
            _ => return Err(call.unsupported()),
        }
        self.refresh()?;
        Ok(None)
    }
}

export_plugin!(Tv);
