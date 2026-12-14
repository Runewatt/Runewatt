//! Klipper 3D printers through Moonraker's HTTP API (port 7125, or behind Mainsail or Fluidd on 80).
//!
//! `GET /server/info` says whether Klipper is connected (`klippy_connected`, `klippy_state`).
//! `GET /printer/objects/query?webhooks&print_stats&virtual_sdcard&extruder&heater_bed` is the
//! rest: `print_stats.state` (`standby`, `printing`, `paused`, `complete`, `cancelled`,
//! `error`), `filename`, `print_duration`, `virtual_sdcard.progress` (0 to 1), and each heater's
//! `temperature` and `target`. `POST /printer/print/{pause,resume,cancel}` controls the print and
//! `POST /printer/gcode/script?script=...` sends G-code. Moonraker trusts clients on the local
//! network by default; one set up with API keys takes the key as `X-Api-Key`.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(5);
/// Polls in a row Moonraker can miss before everything shows as unavailable.
const MISSES: u32 = 3;
const QUERY: &str = "printer/objects/query?webhooks&print_stats&virtual_sdcard&extruder&heater_bed";

/// What the printer is doing, as the status sensor shows it.
pub const STATUSES: &[&str] = &["offline", "ready", "printing", "paused", "complete", "cancelled", "error"];

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default)]
    api_key: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}

/// The API's base from what was typed. A bare host gets Moonraker's port, 7125; with a scheme
/// or a port it's used as it is (Mainsail and Fluidd pass the API through on port 80).
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest, typed_scheme) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (s.to_ascii_lowercase(), r, true)
        }
        Some(_) => return None,
        None => ("http".to_string(), h, false),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    let has_port =
        authority.rsplit_once(':').is_some_and(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            && !authority.ends_with(']');
    if typed_scheme || has_port {
        Some(format!("{scheme}://{authority}"))
    } else {
        Some(format!("{scheme}://{authority}:7125"))
    }
}

/// A slug for ids: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').chars().take(64).collect()
}

/// What Moonraker's answers show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub status: &'static str,
    /// (`extruder` or `heater_bed`, temperature, target).
    pub heaters: Vec<(&'static str, f64, Option<f64>)>,
    /// Percent.
    pub progress: Option<f64>,
    /// Seconds, estimated from the time so far and the progress.
    pub time_left: Option<f64>,
    pub job: Option<String>,
}

/// Reads `/printer/objects/query`'s `result.status`.
pub fn read_status(s: &Value) -> Reading {
    let ps = &s["print_stats"];
    let state = ps["state"].as_str().unwrap_or("standby");
    let status = match (s["webhooks"]["state"].as_str(), state) {
        (Some("shutdown" | "error"), _) => "error",
        (Some("startup"), _) => "offline",
        (_, "printing") => "printing",
        (_, "paused") => "paused",
        (_, "complete") => "complete",
        (_, "cancelled") => "cancelled",
        (_, "error") => "error",
        _ => "ready",
    };
    let mut heaters = vec![];
    for key in ["extruder", "heater_bed"] {
        if let Some(t) = s[key]["temperature"].as_f64().filter(|x| x.is_finite()) {
            heaters.push((key, t, s[key]["target"].as_f64().filter(|x| x.is_finite())));
        }
    }
    let busy = matches!(status, "printing" | "paused");
    let progress =
        s["virtual_sdcard"]["progress"].as_f64().filter(|x| x.is_finite()).map(|p| (p * 100.0).clamp(0.0, 100.0));
    let progress = match status {
        "printing" | "paused" => progress,
        "complete" => Some(100.0),
        _ => None,
    };
    let spent = ps["print_duration"].as_f64().filter(|x| x.is_finite() && *x > 0.0);
    let time_left = match (busy, progress, spent) {
        (true, Some(p), Some(t)) if p >= 1.0 => Some(t * (100.0 - p) / p),
        _ => None,
    };
    let job = ps["filename"].as_str().map(str::trim).filter(|f| !f.is_empty() && status != "ready").map(|f| {
        // `subfolder/benchy.gcode` shows as `benchy.gcode`.
        f.rsplit('/').next().unwrap_or(f).to_string()
    });
    Reading { status, heaters, progress, time_left, job }
}

fn heater_name(key: &str) -> &'static str {
    if key == "heater_bed" { "Bed temperature" } else { "Nozzle temperature" }
}

struct Moonraker {
    base: String,
    api_key: String,
    key: String,
    info: DeviceInfo,
    status: Entity,
    progress: Entity,
    time_left: Entity,
    job: Entity,
    printing: Entity,
    error: Entity,
    heaters: Vec<(&'static str, Entity)>,
    buttons: Vec<(Entity, &'static str)>,
    misses: u32,
}

impl Moonraker {
    fn send(&self, mut r: Request) -> Result<Response> {
        if !self.api_key.trim().is_empty() {
            r = r.header("X-Api-Key", self.api_key.trim());
        }
        r.timeout(TIMEOUT).send_lan(Trust::TrustOnFirstUse)
    }

    fn get(&self, path: &str) -> Result<Value> {
        let r = self.send(Request::get(format!("{}/{path}", self.base)))?;
        if matches!(r.status, 401 | 403) {
            bail!("Moonraker wants an API key (or this address added to its trusted clients)");
        }
        Ok(r.error_for_status()?.json::<Value>()?["result"].take())
    }

    fn post(&self, path: &str, query: Option<(&str, &str)>) -> Result<()> {
        let mut req = Request::post(format!("{}/{path}", self.base));
        if let Some((k, v)) = query {
            req = req.query(k, v);
        }
        let r = self.send(req)?;
        if !r.ok() {
            let v: Value = r.json().unwrap_or(Value::Null);
            let why =
                v["error"]["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("HTTP {}", r.status));
            bail!("Moonraker said no: {why}");
        }
        Ok(())
    }

    fn read(&self) -> Result<Reading> {
        let info = self.get("server/info")?;
        if info["klippy_connected"].as_bool() == Some(false) || info["klippy_state"].as_str() == Some("disconnected") {
            return Ok(Reading { status: "offline", ..Default::default() });
        }
        Ok(read_status(&self.get(QUERY)?["status"]))
    }

    fn show(&mut self, r: &Reading) -> Result<()> {
        for (key, _, _) in &r.heaters {
            if self.heaters.iter().any(|(k, _)| k == key) {
                continue;
            }
            let d = EntityDescription::new("sensor", format!("{}_{key}_temperature", self.key))
                .name(heater_name(key))
                .device(&self.info)
                .unit("°C")
                .icon(if *key == "heater_bed" { "mdi:radiator" } else { "mdi:printer-3d-nozzle-heat" })
                .device_class("temperature")
                .state_class("measurement");
            self.heaters.push((key, Entity::register(d, "unknown", json!({}))?));
        }
        for (key, e) in &mut self.heaters {
            match r.heaters.iter().find(|(k, _, _)| k == key) {
                Some((_, t, target)) => e.set(
                    &format!("{t:.1}"),
                    json!({ "unit_of_measurement": "°C", "device_class": "temperature", "state_class": "measurement", "target": target }),
                )?,
                None => e.set("unknown", json!({}))?,
            };
        }
        self.status.set(r.status, json!({ "device_class": "enum", "options": STATUSES }))?;
        match r.progress {
            Some(p) => self.progress.set(&format!("{p:.0}"), json!({ "unit_of_measurement": "%" }))?,
            None => self.progress.set("unknown", json!({}))?,
        };
        match r.time_left {
            Some(s) => self.time_left.set(
                &format!("{:.0}", (s / 60.0).ceil()),
                json!({ "unit_of_measurement": "min", "device_class": "duration" }),
            )?,
            None => self.time_left.set("unknown", json!({}))?,
        };
        self.job.set(r.job.as_deref().unwrap_or("unknown"), json!({}))?;
        self.printing.set(if r.status == "printing" { "on" } else { "off" }, json!({ "device_class": "running" }))?;
        self.error.set(if r.status == "error" { "on" } else { "off" }, json!({ "device_class": "problem" }))?;
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        match self.read() {
            Ok(r) => {
                if self.misses >= MISSES {
                    info!("Moonraker at {} answers again", self.base);
                }
                self.misses = 0;
                self.show(&r)?;
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("Moonraker at {} isn't answering: {e}", self.base);
                    for (_, h) in &mut self.heaters {
                        h.unavailable()?;
                    }
                    for e in [
                        &mut self.status,
                        &mut self.progress,
                        &mut self.time_left,
                        &mut self.job,
                        &mut self.printing,
                        &mut self.error,
                    ] {
                        e.unavailable()?;
                    }
                }
            }
        }
        Ok(())
    }
}

fn entity(domain: &str, id: String, name: &str, info: &DeviceInfo, class: Option<&str>, icon: &str) -> Result<Entity> {
    let mut d = EntityDescription::new(domain, id).name(name).device(info).icon(icon);
    if let Some(c) = class {
        d = d.device_class(c);
    }
    Entity::register(d, "unknown", json!({}))
}

impl Plugin for Moonraker {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host).ok_or_else(|| {
            Error::invalid(format!("{:?} isn't a Moonraker address (like voron.local or 192.168.1.51:7125)", cfg.host))
        })?;
        let probe = |path: &str| -> Result<Value> {
            let mut r = Request::get(format!("{base}/{path}")).timeout(TIMEOUT);
            if !cfg.api_key.trim().is_empty() {
                r = r.header("X-Api-Key", cfg.api_key.trim());
            }
            let r = r.send_lan(Trust::TrustOnFirstUse)?;
            if matches!(r.status, 401 | 403) {
                return Err(Error::needs_setup(format!(
                    "Moonraker at {base} wants an API key, or this address added to trusted_clients in moonraker.conf"
                )));
            }
            Ok(r.error_for_status()?.json::<Value>()?["result"].take())
        };
        let server = probe("server/info").map_err(|e| {
            if e.is_needs_setup() { e } else { Error::msg(format!("{base} didn't answer like Moonraker: {e}")) }
        })?;
        if server.get("klippy_state").is_none() && server.get("moonraker_version").is_none() {
            bail!("{base} didn't answer like Moonraker");
        }
        // Klipper's own name for the machine, when Klipper is up.
        let printer = probe("printer/info").ok();
        let hostname = printer.as_ref().and_then(|p| p["hostname"].as_str()).map(str::trim).filter(|h| !h.is_empty());
        let authority = base.split_once("://").map_or(base.as_str(), |(_, a)| a);
        let key = slug(authority.strip_suffix(":7125").unwrap_or(authority));
        let name = hostname.map_or_else(|| "Klipper printer".to_string(), str::to_string);
        let mut info = DeviceInfo::new(format!("moonraker:{key}"), &name).manufacturer("Klipper").model("Moonraker");
        if let Some(v) = printer.as_ref().and_then(|p| p["software_version"].as_str()) {
            info = info.sw_version(v);
        }
        ServiceDef::new("moonraker", "send_gcode")
            .description("Send G-code to the printer, like \"G28\" to home it or a macro's name.")
            .schema(json!({ "type": "object", "required": ["commands"], "properties": { "commands": {
                "description": "One command per line, or a list.",
                "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }] } } }))
            .response(ResponseSupport::Optional)
            .register()?;
        let k = |s: &str| format!("{key}_{s}");
        let mut buttons = vec![];
        for (what, label, icon) in [
            ("pause", "Pause print", "mdi:pause"),
            ("resume", "Resume print", "mdi:play"),
            ("cancel", "Cancel print", "mdi:stop"),
        ] {
            buttons.push((entity("button", k(what), label, &info, None, icon)?, what));
        }
        let mut me = Moonraker {
            status: entity("sensor", k("status"), "Status", &info, Some("enum"), "mdi:printer-3d")?,
            progress: entity("sensor", k("progress"), "Progress", &info, None, "mdi:progress-clock")?,
            time_left: entity("sensor", k("time_left"), "Time left", &info, Some("duration"), "mdi:timer-sand")?,
            job: entity("sensor", k("job"), "Printing file", &info, None, "mdi:file-outline")?,
            printing: entity(
                "binary_sensor",
                k("printing"),
                "Printing",
                &info,
                Some("running"),
                "mdi:printer-3d-nozzle",
            )?,
            error: entity(
                "binary_sensor",
                k("error"),
                "Printer error",
                &info,
                Some("problem"),
                "mdi:alert-circle-outline",
            )?,
            base,
            api_key: cfg.api_key,
            key,
            info,
            heaters: vec![],
            buttons,
            misses: 0,
        };
        let r = me.read()?;
        me.show(&r)?;
        info!("{name} through Moonraker at {}", me.base);
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(5)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("moonraker", "send_gcode") {
            let lines: Vec<String> = match &call.data["commands"] {
                Value::String(s) => s.lines().map(|l| l.trim().to_string()).collect(),
                Value::Array(a) => a.iter().filter_map(|x| x.as_str()).map(|l| l.trim().to_string()).collect(),
                _ => vec![],
            };
            let lines: Vec<String> = lines.into_iter().filter(|l| !l.is_empty()).collect();
            if lines.is_empty() {
                bail!("commands needs at least one G-code line, like \"G28\"");
            }
            self.post("printer/gcode/script", Some(("script", &lines.join("\n"))))?;
            return Ok(Some(json!({ "sent": lines.len() })));
        }
        for eid in &call.entity_ids {
            let Some((_, what)) = self.buttons.iter().find(|(e, _)| e.id == *eid) else { continue };
            if !call.is("button", "press") {
                return Err(call.unsupported());
            }
            let what = *what;
            self.post(&format!("printer/print/{what}"), None)?;
        }
        let _ = self.poll();
        Ok(None)
    }
}

export_plugin!(Moonraker);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("voron.local").as_deref(), Some("http://voron.local:7125"));
        assert_eq!(base_url("192.168.1.51:7125").as_deref(), Some("http://192.168.1.51:7125"));
        assert_eq!(base_url("http://voron.local/").as_deref(), Some("http://voron.local"));
        assert_eq!(base_url("ftp://x"), None);
    }

    #[test]
    fn printing() {
        let s = json!({ "webhooks": { "state": "ready" },
            "print_stats": { "state": "printing", "filename": "parts/benchy.gcode", "print_duration": 1200.0 },
            "virtual_sdcard": { "progress": 0.25 },
            "extruder": { "temperature": 240.3, "target": 240.0 }, "heater_bed": { "temperature": 99.8, "target": 100.0 } });
        let r = read_status(&s);
        assert_eq!(r.status, "printing");
        assert_eq!(r.progress, Some(25.0));
        assert_eq!(r.time_left, Some(3600.0));
        assert_eq!(r.job.as_deref(), Some("benchy.gcode"));
        assert_eq!(r.heaters[0], ("extruder", 240.3, Some(240.0)));
    }

    #[test]
    fn states() {
        let st = |w: &str, p: &str| {
            read_status(&json!({ "webhooks": { "state": w }, "print_stats": { "state": p, "filename": "a.gcode" } }))
        };
        assert_eq!(st("ready", "standby").status, "ready");
        assert_eq!(st("ready", "standby").job, None);
        assert_eq!(st("ready", "complete").progress, Some(100.0));
        assert_eq!(st("shutdown", "printing").status, "error");
        assert_eq!(st("startup", "standby").status, "offline");
        assert_eq!(st("ready", "cancelled").status, "cancelled");
    }
}
