//! OctoPrint over its REST API, with an application key sent as `X-Api-Key`.
//!
//! `GET /api/version` checks the key. `GET /api/printer` is the printer's state flags and
//! temperatures (`tool0`, `tool1`, `bed`, `chamber`, each `{actual, target}`); it answers 409
//! when OctoPrint has no printer connected. `GET /api/job` is the file being printed and its
//! progress (`completion` in percent, `printTimeLeft` in seconds). `POST /api/job` pauses,
//! resumes and cancels; `POST /api/printer/command` sends G-code lines.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(5);
/// Polls in a row OctoPrint can miss before everything shows as unavailable.
const MISSES: u32 = 3;

/// What the printer is doing, as the status sensor shows it.
pub const STATUSES: &[&str] = &["offline", "ready", "printing", "pausing", "paused", "cancelling", "error"];

#[derive(Deserialize)]
struct Cfg {
    host: String,
    api_key: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}

/// `http://host` from what was typed: `octopi.local`, `192.168.1.50:5000`, `https://octopi/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (s.to_ascii_lowercase(), r)
        }
        Some(_) => return None,
        None => ("http".to_string(), h),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("{scheme}://{authority}"))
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

/// One heater's reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Heater {
    /// `tool0`, `bed`, …
    pub key: String,
    pub actual: Option<f64>,
    pub target: Option<f64>,
}

/// What OctoPrint's answers show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub status: &'static str,
    pub heaters: Vec<Heater>,
    /// Percent.
    pub progress: Option<f64>,
    /// Seconds.
    pub time_left: Option<f64>,
    pub job: Option<String>,
}

/// The status from `/api/printer`'s `state.flags`; None (no printer connected) is offline.
pub fn status(printer: Option<&Value>) -> &'static str {
    let Some(p) = printer else { return "offline" };
    let f = &p["state"]["flags"];
    let on = |k: &str| f[k].as_bool() == Some(true);
    if on("error") {
        return "error";
    }
    for s in ["cancelling", "pausing", "paused", "printing"] {
        if on(s) {
            return s;
        }
    }
    if on("operational") { "ready" } else { "offline" }
}

/// Heaters from `/api/printer`'s `temperature`, in a steady order: tools, then bed, then chamber.
pub fn heaters(printer: &Value) -> Vec<Heater> {
    let Some(t) = printer["temperature"].as_object() else { return vec![] };
    let mut out: Vec<Heater> = t
        .iter()
        .filter(|(k, _)| k.starts_with("tool") || *k == "bed" || *k == "chamber")
        .map(|(k, v)| Heater {
            key: k.clone(),
            actual: v["actual"].as_f64().filter(|x| x.is_finite()),
            target: v["target"].as_f64().filter(|x| x.is_finite()),
        })
        .filter(|h| h.actual.is_some())
        .collect();
    let rank = |k: &str| match k {
        "bed" => 1,
        "chamber" => 2,
        _ => 0,
    };
    out.sort_by(|a, b| rank(&a.key).cmp(&rank(&b.key)).then(a.key.cmp(&b.key)));
    out
}

/// A heater's name: `tool0` is the nozzle, `tool1` is "Nozzle 2", and so on.
pub fn heater_name(key: &str) -> String {
    match key {
        "bed" => "Bed temperature".into(),
        "chamber" => "Chamber temperature".into(),
        "tool0" => "Nozzle temperature".into(),
        k => match k.strip_prefix("tool").and_then(|n| n.parse::<u32>().ok()) {
            Some(n) => format!("Nozzle {} temperature", n + 1),
            None => format!("{k} temperature"),
        },
    }
}

/// The job's file, progress and time left, while there is a job.
pub fn read_job(job: &Value, r: &mut Reading) {
    let file = &job["job"]["file"];
    r.job = file["display"].as_str().or(file["name"].as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    let busy = matches!(r.status, "printing" | "pausing" | "paused" | "cancelling");
    r.progress = job["progress"]["completion"].as_f64().filter(|x| x.is_finite()).map(|p| p.clamp(0.0, 100.0));
    if !busy && r.progress.is_some_and(|p| p < 100.0) {
        r.progress = None;
    }
    r.time_left =
        busy.then(|| job["progress"]["printTimeLeft"].as_f64()).flatten().filter(|x| x.is_finite() && *x >= 0.0);
}

/// G-code lines from a service call: one string (split on new lines) or a list.
pub fn gcode_lines(v: &Value) -> Vec<String> {
    let lines: Vec<String> = match v {
        Value::String(s) => s.lines().map(str::to_string).collect(),
        Value::Array(a) => a.iter().filter_map(|x| x.as_str()).map(str::to_string).collect(),
        _ => vec![],
    };
    lines.into_iter().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

struct Button {
    entity: Entity,
    /// The body POSTed to `/api/job`.
    body: Value,
}

struct OctoPrint {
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
    heaters: Vec<(String, Entity)>,
    buttons: Vec<Button>,
    misses: u32,
}

impl OctoPrint {
    fn send(&self, r: Request) -> Result<Response> {
        // OctoPi's HTTPS uses a certificate it made itself.
        r.header("X-Api-Key", self.api_key.as_str()).timeout(TIMEOUT).send_lan(Trust::TrustOnFirstUse)
    }

    fn get(&self, path: &str) -> Result<Response> {
        self.send(Request::get(format!("{}/api/{path}", self.base)))
    }

    fn post(&self, path: &str, body: &Value) -> Result<()> {
        let r = self.send(Request::post(format!("{}/api/{path}", self.base)).json(body)?)?;
        if r.status == 409 {
            let why = String::from_utf8_lossy(&r.body).chars().take(200).collect::<String>();
            bail!(
                "OctoPrint said no: {}",
                if why.trim().is_empty() { "the printer isn't in a state for that" } else { why.trim() }
            );
        }
        r.error_for_status()?;
        Ok(())
    }

    fn read(&self) -> Result<Reading> {
        let p = self.get("printer?exclude=sd")?;
        let printer: Option<Value> = match p.status {
            409 => None,
            _ => Some(p.error_for_status()?.json()?),
        };
        let mut r = Reading {
            status: status(printer.as_ref()),
            heaters: printer.as_ref().map(heaters).unwrap_or_default(),
            ..Default::default()
        };
        if r.status != "offline" {
            let job: Value = self.get("job")?.error_for_status()?.json()?;
            read_job(&job, &mut r);
        }
        Ok(r)
    }

    fn show(&mut self, r: &Reading) -> Result<()> {
        for h in &r.heaters {
            if self.heaters.iter().any(|(k, _)| *k == h.key) {
                continue;
            }
            let icon = if h.key == "bed" { "mdi:radiator" } else { "mdi:printer-3d-nozzle-heat" };
            let d = EntityDescription::new("sensor", format!("{}_{}_temperature", self.key, h.key))
                .name(heater_name(&h.key))
                .device(&self.info)
                .unit("°C")
                .icon(icon)
                .device_class("temperature")
                .state_class("measurement");
            self.heaters.push((h.key.clone(), Entity::register(d, "unknown", json!({}))?));
        }
        for (key, e) in &mut self.heaters {
            match r.heaters.iter().find(|h| h.key == *key) {
                Some(h) => e.set(
                    &format!("{:.1}", h.actual.unwrap_or_default()),
                    json!({ "unit_of_measurement": "°C", "device_class": "temperature", "state_class": "measurement", "target": h.target }),
                )?,
                None => e.set("unknown", json!({}))?,
            };
        }
        let options: Vec<&str> = STATUSES.to_vec();
        self.status.set(r.status, json!({ "device_class": "enum", "options": options }))?;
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
        let busy = matches!(r.status, "printing" | "pausing" | "cancelling");
        self.printing.set(if busy { "on" } else { "off" }, json!({ "device_class": "running" }))?;
        self.error.set(if r.status == "error" { "on" } else { "off" }, json!({ "device_class": "problem" }))?;
        Ok(())
    }

    fn all_unavailable(&mut self) -> Result<()> {
        for (_, e) in &mut self.heaters {
            e.unavailable()?;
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
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        match self.read() {
            Ok(r) => {
                if self.misses >= MISSES {
                    info!("OctoPrint at {} answers again", self.base);
                }
                self.misses = 0;
                self.show(&r)?;
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("OctoPrint at {} isn't answering: {e}", self.base);
                    self.all_unavailable()?;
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

impl Plugin for OctoPrint {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host).ok_or_else(|| {
            Error::invalid(format!("{:?} isn't an OctoPrint address (like octopi.local or 192.168.1.50)", cfg.host))
        })?;
        let api_key = cfg.api_key.trim().to_string();
        if api_key.is_empty() {
            return Err(Error::needs_setup(
                "add an application key (in OctoPrint: Settings › Application Keys, or the API key under Settings › API)",
            ));
        }
        let probe = OctoPrint::probe(&base, &api_key)?;
        ServiceDef::new("octoprint", "send_gcode")
            .description("Send G-code to the printer, like \"G28\" to home it or \"M104 S200\" to heat the nozzle.")
            .schema(json!({ "type": "object", "required": ["commands"], "properties": { "commands": {
                "description": "One command per line, or a list.",
                "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }] } } }))
            .response(ResponseSupport::Optional)
            .register()?;
        let key = slug(base.split_once("://").map_or(base.as_str(), |(_, a)| a));
        let mut info = DeviceInfo::new(format!("octoprint:{key}"), probe.name.as_str()).manufacturer("OctoPrint");
        if let Some(v) = &probe.version {
            info = info.sw_version(v);
        }
        let k = |s: &str| format!("{key}_{s}");
        let status = entity("sensor", k("status"), "Status", &info, Some("enum"), "mdi:printer-3d")?;
        let progress = entity("sensor", k("progress"), "Progress", &info, None, "mdi:progress-clock")?;
        let time_left = entity("sensor", k("time_left"), "Time left", &info, Some("duration"), "mdi:timer-sand")?;
        let job = entity("sensor", k("job"), "Printing file", &info, None, "mdi:file-outline")?;
        let printing =
            entity("binary_sensor", k("printing"), "Printing", &info, Some("running"), "mdi:printer-3d-nozzle")?;
        let error =
            entity("binary_sensor", k("error"), "Printer error", &info, Some("problem"), "mdi:alert-circle-outline")?;
        let mut buttons = vec![];
        for (what, name, icon, body) in [
            ("pause", "Pause print", "mdi:pause", json!({ "command": "pause", "action": "pause" })),
            ("resume", "Resume print", "mdi:play", json!({ "command": "pause", "action": "resume" })),
            ("cancel", "Cancel print", "mdi:stop", json!({ "command": "cancel" })),
        ] {
            buttons.push(Button { entity: entity("button", k(what), name, &info, None, icon)?, body });
        }
        let mut me = OctoPrint {
            base,
            api_key,
            key,
            info,
            status,
            progress,
            time_left,
            job,
            printing,
            error,
            heaters: vec![],
            buttons,
            misses: 0,
        };
        let r = me.read()?;
        me.show(&r)?;
        info!("OctoPrint {} at {}", probe.version.as_deref().unwrap_or(""), me.base);
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(5)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("octoprint", "send_gcode") {
            let lines = gcode_lines(&call.data["commands"]);
            if lines.is_empty() {
                bail!("commands needs at least one G-code line, like \"G28\"");
            }
            self.post("printer/command", &json!({ "commands": lines }))?;
            return Ok(Some(json!({ "sent": lines.len() })));
        }
        for eid in &call.entity_ids {
            let Some(b) = self.buttons.iter().find(|b| b.entity.id == *eid) else { continue };
            if !call.is("button", "press") {
                return Err(call.unsupported());
            }
            let body = b.body.clone();
            self.post("job", &body)?;
        }
        // Show the change now rather than at the next poll.
        let _ = self.poll();
        Ok(None)
    }
}

/// What the first contact learns.
struct Probe {
    name: String,
    version: Option<String>,
}

impl OctoPrint {
    fn probe(base: &str, api_key: &str) -> Result<Probe> {
        let send = |path: &str| {
            Request::get(format!("{base}/api/{path}"))
                .header("X-Api-Key", api_key)
                .timeout(TIMEOUT)
                .send_lan(Trust::TrustOnFirstUse)
        };
        let v = send("version").map_err(|e| Error::msg(format!("{base} didn't answer like OctoPrint: {e}")))?;
        if matches!(v.status, 401 | 403) {
            return Err(Error::needs_setup(format!(
                "OctoPrint at {base} turned the key down: make a new application key in OctoPrint's settings"
            )));
        }
        let v: Value = v
            .error_for_status()
            .and_then(|r| r.json())
            .map_err(|e| Error::msg(format!("{base} didn't answer like OctoPrint: {e}")))?;
        if v["server"].as_str().is_none() && v["api"].as_str().is_none() {
            bail!("{base} didn't answer like OctoPrint");
        }
        // The instance's own name, if it has one (Settings › Appearance).
        let name = send("settings")
            .ok()
            .filter(Response::ok)
            .and_then(|r| r.json::<Value>().ok())
            .and_then(|s| s["appearance"]["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string))
            .unwrap_or_else(|| "OctoPrint".to_string());
        Ok(Probe { name, version: v["server"].as_str().map(str::to_string) })
    }
}

export_plugin!(OctoPrint);

#[cfg(test)]
mod tests {
    use super::*;

    fn printer(flags: Value) -> Value {
        json!({ "state": { "text": "x", "flags": flags }, "temperature": {
            "bed": { "actual": 59.8, "target": 60.0 }, "tool1": { "actual": 25.0, "target": 0.0 },
            "tool0": { "actual": 214.6, "target": 215.0 }, "W": { "actual": 1.0 } } })
    }

    #[test]
    fn addresses() {
        assert_eq!(base_url("octopi.local").as_deref(), Some("http://octopi.local"));
        assert_eq!(base_url(" https://192.168.1.50:5000/ ").as_deref(), Some("https://192.168.1.50:5000"));
        assert_eq!(base_url("ftp://x"), None);
        assert_eq!(base_url(""), None);
    }

    #[test]
    fn statuses() {
        assert_eq!(status(None), "offline");
        let p = |f: Value| status(Some(&printer(f)));
        assert_eq!(p(json!({ "operational": true, "ready": true })), "ready");
        assert_eq!(p(json!({ "operational": true, "printing": true })), "printing");
        assert_eq!(p(json!({ "operational": true, "paused": true })), "paused");
        assert_eq!(p(json!({ "operational": true, "printing": true, "cancelling": true })), "cancelling");
        assert_eq!(p(json!({ "closedOrError": true, "error": true })), "error");
        assert_eq!(p(json!({ "closedOrError": true })), "offline");
    }

    #[test]
    fn heaters_in_order() {
        let h = heaters(&printer(json!({})));
        let keys: Vec<&str> = h.iter().map(|h| h.key.as_str()).collect();
        assert_eq!(keys, ["tool0", "tool1", "bed"]);
        assert_eq!(h[0].target, Some(215.0));
        assert_eq!(heater_name("tool0"), "Nozzle temperature");
        assert_eq!(heater_name("tool1"), "Nozzle 2 temperature");
    }

    #[test]
    fn job_progress() {
        let job = json!({ "job": { "file": { "name": "benchy.gcode", "display": "Benchy.gcode" } },
            "progress": { "completion": 42.37, "printTimeLeft": 3599 }, "state": "Printing" });
        let mut r = Reading { status: "printing", ..Default::default() };
        read_job(&job, &mut r);
        assert_eq!(r.job.as_deref(), Some("Benchy.gcode"));
        assert_eq!(r.progress, Some(42.37));
        assert_eq!(r.time_left, Some(3599.0));
        // A finished job keeps its 100 %, an abandoned one shows nothing.
        let mut idle = Reading { status: "ready", ..Default::default() };
        read_job(&job, &mut idle);
        assert_eq!((idle.progress, idle.time_left), (None, None));
        let done = json!({ "job": { "file": { "name": "a.gcode" } }, "progress": { "completion": 100.0, "printTimeLeft": 0 } });
        read_job(&done, &mut idle);
        assert_eq!(idle.progress, Some(100.0));
    }

    #[test]
    fn gcode() {
        assert_eq!(gcode_lines(&json!("G28\n\n M104 S200 ")), ["G28", "M104 S200"]);
        assert_eq!(gcode_lines(&json!(["G28", ""])), ["G28"]);
        assert!(gcode_lines(&json!(5)).is_empty());
    }
}
