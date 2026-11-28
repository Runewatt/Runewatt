//! Any camera with an RTSP stream.
//!
//! The plugin describes the camera; Runewatt does the video. When someone opens the camera, the
//! core calls the hidden `camera.stream_source` service and this plugin answers with the
//! stream and snapshot addresses and the login. The core checks those addresses against this
//! plugin's own `lan:*` grants, connects to the camera once, and relays the video to every
//! viewer (WebRTC, a WebSocket stream, or snapshots). The password never reaches a browser.
//!
//! Every `check_seconds` the plugin asks the camera `OPTIONS` over its RTSP port, so the
//! entity shows `unavailable` when the camera is off the network.

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;

const IO: Duration = Duration::from_secs(3);
/// HA's `CameraEntityFeature.STREAM`.
const SUPPORT_STREAM: u32 = 2;

#[derive(Deserialize, Clone)]
struct Cfg {
    host: String,
    #[serde(default = "default_name")]
    name: String,
    #[serde(default = "default_rtsp_port")]
    rtsp_port: u16,
    #[serde(default = "default_path")]
    path: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    snapshot_path: Option<String>,
    #[serde(default = "default_http_port")]
    http_port: u16,
    #[serde(default = "default_check")]
    check_seconds: u64,
}
fn default_name() -> String {
    "Camera".into()
}
fn default_rtsp_port() -> u16 {
    554
}
fn default_path() -> String {
    "/stream1".into()
}
fn default_http_port() -> u16 {
    80
}
fn default_check() -> u64 {
    60
}

/// `/x` for `x` or `/x`; keeps any query.
fn slash(p: &str) -> String {
    let p = p.trim();
    if p.starts_with('/') { p.to_owned() } else { format!("/{p}") }
}

impl Cfg {
    fn host_part(&self) -> String {
        let h = self.host.trim();
        if h.contains(':') && !h.starts_with('[') { format!("[{h}]") } else { h.to_owned() }
    }
    fn stream_url(&self) -> String {
        format!("rtsp://{}:{}{}", self.host_part(), self.rtsp_port, slash(&self.path))
    }
    fn snapshot_url(&self) -> Option<String> {
        let p = self.snapshot_path.as_deref().map(str::trim).filter(|p| !p.is_empty())?;
        let port = if self.http_port == 80 { String::new() } else { format!(":{}", self.http_port) };
        Some(format!("http://{}{port}{}", self.host_part(), slash(p)))
    }
}

/// Ask the camera `OPTIONS`; returns its `Server` header, if any.
fn check(cfg: &Cfg) -> Result<Option<String>> {
    let c = TcpConn::connect(cfg.host.trim(), cfg.rtsp_port, IO)?;
    c.write(format!("OPTIONS {} RTSP/1.0\r\nCSeq: 1\r\nUser-Agent: Runewatt\r\n\r\n", cfg.stream_url()).as_bytes())?;
    let head = c.read_until(b"\r\n\r\n", 8192, IO)?;
    let text = String::from_utf8_lossy(&head);
    if !text.starts_with("RTSP/1.0 ") {
        bail!("{}:{} answered, but not as an RTSP camera", cfg.host, cfg.rtsp_port);
    }
    Ok(text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case("server").then(|| v.trim().to_owned())
    }))
}

struct RtspCamera {
    cfg: Cfg,
    camera: Entity,
    failures: u32,
}

impl RtspCamera {
    fn attributes(&self, server: Option<&str>) -> Value {
        let mut a = json!({ "supported_features": SUPPORT_STREAM, "frontend_stream_type": "web_rtc" });
        if let Some(s) = server {
            a["brand"] = json!(s);
        }
        a
    }

    fn refresh(&mut self) -> Result<()> {
        match check(&self.cfg) {
            Ok(server) => {
                self.failures = 0;
                let attrs = self.attributes(server.as_deref());
                self.camera.set("idle", attrs)?;
            }
            Err(e) => {
                self.failures += 1;
                // One missed check can be a busy camera; two in a row is "off the network".
                if self.failures >= 2 {
                    warn!("camera {} isn't answering: {e}", self.cfg.host);
                    self.camera.unavailable()?;
                }
            }
        }
        Ok(())
    }
}

impl Plugin for RtspCamera {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if cfg.host.trim().is_empty() {
            bail!("enter the camera's address");
        }
        let id = format!("{}-{}", cfg.host.trim(), cfg.rtsp_port);
        let dev = DeviceInfo::new(format!("rtsp:{id}"), &cfg.name);
        let camera =
            Entity::register(EntityDescription::new("camera", &id).name(&cfg.name).device(&dev), "idle", json!({}))?;
        timers::every("check", Duration::from_secs(cfg.check_seconds.max(15)))?;
        let mut me = RtspCamera { cfg, camera, failures: 1 };
        // A camera that's off at startup is unavailable, not a failed setup; checks continue.
        me.refresh()?;
        info!("camera {} at {}", me.cfg.name, me.cfg.stream_url());
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.refresh()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("camera", "stream_source") {
            let mut answer = json!({ "stream_url": self.cfg.stream_url() });
            if let Some(s) = self.cfg.snapshot_url() {
                answer["snapshot_url"] = json!(s);
            }
            if let Some(u) = self.cfg.username.as_deref().filter(|u| !u.is_empty()) {
                answer["username"] = json!(u);
                answer["password"] = json!(self.cfg.password.clone().unwrap_or_default());
            }
            return Ok(Some(answer));
        }
        Err(call.unsupported())
    }
}

export_plugin!(RtspCamera);
