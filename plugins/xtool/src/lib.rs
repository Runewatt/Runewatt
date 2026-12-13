//! Local, read-only P2/P2S monitoring. See README.md for supported paths and verification limits.
mod discovery;
mod peripherals;
mod transport;
use runewatt_plugin_sdk::{
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use transport::{Legacy, V2, protocol};
use xtool_protocol::{
    rpc::{self, Authorization, ReadPath},
    status::{self, State},
};

#[derive(Deserialize)]
struct ConfigData {
    #[serde(default)]
    host: String,
    #[serde(default = "auto")]
    protocol: String,
    #[serde(default = "poll")]
    poll_seconds: u64,
}
fn auto() -> String {
    "auto".into()
}
fn poll() -> u64 {
    5
}

#[derive(Clone, Serialize, Deserialize)]
struct Identity {
    serial: String,
    model: String,
    firmware: Option<String>,
}
impl Identity {
    fn parse(value: &Value) -> Result<Self> {
        let text = |key: &str| {
            value[key].as_str().filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        };
        let serial = text("sn").ok_or("xTool did not report its serial number")?.to_string();
        let model = text("deviceName")
            .ok_or("xTool did not report its model")?
            .trim_start_matches("xTool ")
            .to_ascii_uppercase();
        if !matches!(model.as_str(), "P2" | "P2S") {
            bail!("This monitor currently supports xTool P2 and P2S cutters");
        }
        let firmware = value["firmware"]
            .as_str()
            .or_else(|| value["firmware"]["package_version"].as_str())
            .filter(|s| s.len() <= 128 && !s.chars().any(char::is_control))
            .map(str::to_string);
        Ok(Self { serial, model, firmware })
    }
    fn key(&self) -> String {
        format!("xtool_{}", self.serial.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>())
    }
    fn device(&self) -> DeviceInfo {
        let mut info = DeviceInfo::new(self.key(), format!("xTool {}", self.model))
            .manufacturer("xTool")
            .model(&self.model)
            .serial_number(&self.serial);
        if let Some(version) = &self.firmware {
            info = info.sw_version(version);
        }
        info
    }
}

// Tokens are private plugin storage and are never included in entity attributes or logs.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    host: String,
    token: String,
    identity: Option<Identity>,
    completed: Vec<String>,
}
enum Connection {
    Rest,
    V2(Box<V2>),
}
struct Monitor {
    discovery: discovery::Discovery,
    cfg: ConfigData,
    saved: Saved,
    connection: Option<Connection>,
    setup: Entity,
    setup_attributes: Value,
    entities: BTreeMap<&'static str, Entity>,
    pairing_until: Option<u64>,
    retry_at: u64,
    next_poll: u64,
    active_job: Option<String>,
    pending_finished: Option<String>,
    legacy: Option<Legacy>,
    legacy_retry: u64,
    live_error: Option<String>,
    stopping: bool,
    stopped_task: Option<String>,
    peripherals: peripherals::Poller,
}

impl Monitor {
    fn setup_status(&mut self, state: &str, attributes: Value) -> Result<bool> {
        self.setup_attributes = attributes.clone();
        self.setup.set(state, self.discovery.enrich(attributes))
    }
    fn save(&self) -> Result<()> {
        storage::set_json("connection", &self.saved)
    }
    fn safe_error(&self, error: &Error) -> String {
        let mut text = error.to_string();
        if !self.saved.token.is_empty() {
            text = text.replace(&self.saved.token, "[redacted]");
        }
        text.chars().take(240).collect()
    }
    fn down(&mut self, detail: &str, retry: bool) -> Result<()> {
        self.legacy = None;
        self.pending_finished = None;
        self.connection = None;
        self.pairing_until = None;
        self.active_job = None;
        for entity in self.entities.values_mut() {
            entity.unavailable()?;
        }
        self.retry_at = if retry { timers::now_ms().saturating_add(30_000) } else { u64::MAX };
        self.setup_status(if retry { "unavailable" } else { "needs_pairing" }, json!({"error":detail}))?;
        Ok(())
    }
    fn entity(
        &mut self,
        key: &'static str,
        domain: &str,
        name: &str,
        unit: Option<&str>,
        class: Option<&str>,
    ) -> Result<&mut Entity> {
        if !self.entities.contains_key(key) {
            let identity = self.saved.identity.as_ref().ok_or("Read the cutter's identity first")?;
            let mut description = EntityDescription::new(domain, format!("{}_{key}", identity.key()))
                .name(name)
                .device(&identity.device());
            if let Some(unit) = unit {
                description = description.unit(unit);
            }
            if let Some(class) = class {
                description = description.device_class(class);
            }
            self.entities.insert(key, Entity::register(description, "unknown", json!({}))?);
        }
        Ok(self.entities.get_mut(key).unwrap())
    }
    fn identity(&mut self, value: &Value) -> Result<()> {
        let identity = Identity::parse(value)?;
        if let Some(previous) = &self.saved.identity
            && previous.serial != identity.serial
        {
            bail!("A different cutter is at this address. Remove this integration and set up that cutter separately.");
        }
        self.setup = Entity::register(
            EntityDescription::new("sensor", "connection")
                .name("xTool connection")
                .diagnostic()
                .device(&identity.device()),
            "connecting",
            json!({}),
        )?;
        self.saved.identity = Some(identity);
        self.save()
    }
    fn read(&mut self, path: ReadPath) -> Result<Value> {
        match self.connection.as_mut().ok_or("xTool is not connected")? {
            Connection::Rest => transport::rest(&self.cfg.host, path.legacy()),
            Connection::V2(v2) => v2.read(path),
        }
    }
    fn accept_pairing(&mut self, outcome: Authorization, allow_button: bool) -> Result<bool> {
        match outcome {
            Authorization::Accepted { permanent_token, session_token } => {
                if let Some(token) = permanent_token {
                    self.saved.token = token;
                }
                if let Some(Connection::V2(v2)) = self.connection.as_mut() {
                    v2.session = session_token;
                }
                self.save()?;
                self.pairing_until = None;
                Ok(true)
            }
            Authorization::NeedsButton if allow_button => {
                self.pairing_until = Some(timers::now_ms().saturating_add(60_000));
                self.setup_status("needs_pairing", json!({"error":"Press the cutter's physical button to confirm pairing. Waiting for up to 60 seconds."}))?;
                Ok(false)
            }
            Authorization::NeedsButton => {
                self.down("Choose Pair cutter, then press its physical button when prompted.", false)?;
                Ok(false)
            }
            Authorization::Denied => {
                self.down("Pairing was denied. Choose Pair cutter to try again.", false)?;
                Ok(false)
            }
            Authorization::Expired => {
                self.down("Pairing timed out. Choose Pair cutter to try again.", false)?;
                Ok(false)
            }
            Authorization::Busy => {
                self.down(
                    "The cutter is busy with another client. Close xTool Studio's connection and test again.",
                    true,
                )?;
                Ok(false)
            }
            Authorization::Rejected(code) => {
                self.down(
                    &format!("The cutter refused authentication ({code}). Choose Pair cutter to try again."),
                    false,
                )?;
                Ok(false)
            }
        }
    }
    fn connect(&mut self, pairing: bool) -> Result<()> {
        self.peripherals = peripherals::Poller::default();
        self.legacy = None;
        self.legacy_retry = 0;
        self.live_error = None;
        self.stopping = false;
        self.stopped_task = None;
        self.pending_finished = None;
        for entity in self.entities.values_mut() {
            entity.unavailable()?;
        }
        self.connection = None;
        self.active_job = None;
        self.pairing_until = None;
        if self.cfg.host.is_empty() {
            self.setup_status("needs_setup", json!({"error":"Find cutters or enter the cutter address in Settings."}))?;
            self.retry_at = u64::MAX;
            return Ok(());
        }
        // An HTTP response only proves REST support once its model/serial parse successfully.
        if self.cfg.protocol != "v2" {
            match transport::rest(&self.cfg.host, ReadPath::MachineInfo.legacy()) {
                Ok(value) => {
                    self.identity(&value)?;
                    self.connection = Some(Connection::Rest);
                    self.legacy_tick()?;
                    return self.refresh();
                }
                Err(error) if self.cfg.protocol == "legacy" || error.is_denied() => return Err(error),
                Err(_) => {}
            }
        }
        let mut v2 = V2::connect(&self.cfg.host)?;
        let id = v2.id();
        let request = protocol(rpc::parity(
            id,
            timers::now_ms(),
            "mk-guest",
            &locale::current().time_zone,
            if pairing { "" } else { &self.saved.token },
        ))?;
        let (code, data) = v2.request(request)?;
        self.connection = Some(Connection::V2(Box::new(v2)));
        if self.accept_pairing(protocol(rpc::authorization(code, &data))?, pairing)? {
            self.finish_connection()?;
        }
        Ok(())
    }
    fn finish_connection(&mut self) -> Result<()> {
        let info = self.read(ReadPath::MachineInfo)?;
        self.identity(&info)?;
        self.refresh()
    }
    fn show_status(&mut self, mut snapshot: status::Snapshot, full: bool) -> Result<()> {
        if !full && snapshot.task_id.is_none() && matches!(snapshot.state, State::Paused | State::Finished) {
            snapshot.task_id = self.active_job.clone().or_else(|| self.stopped_task.clone());
        }
        if self.stopped_task.as_ref().zip(snapshot.task_id.as_ref()).is_some_and(|(old, new)| old != new) {
            self.stopping = false;
            self.stopped_task = None;
        }
        let name = if self.stopping && snapshot.state == State::Finished {
            "cancelled"
        } else {
            match snapshot.state {
                State::Initializing => "initializing",
                State::Idle => "idle",
                State::Ready => "ready",
                State::Running => "running",
                State::Paused => "paused",
                State::Finished => "finished",
                State::Sleeping => "sleeping",
                State::Measuring => "measuring",
                State::Framing => "framing",
                State::FrameReady => "frame_ready",
                State::Updating => "updating",
                State::Error => "error",
                State::Unknown => "unknown",
            }
        };
        self.entity("status", "sensor", "Status", None, None)?
            .set(name, json!({"raw_mode":snapshot.raw_mode,"submode":snapshot.submode,"task_id":snapshot.task_id}))?;
        let running = match snapshot.state {
            State::Running => "on",
            State::Unknown => "unknown",
            _ => "off",
        };
        self.entity("running", "binary_sensor", "Running", None, Some("running"))?.set(running, json!({}))?;
        self.entity("job", "sensor", "Job", None, None)?
            .set(snapshot.task_id.as_deref().unwrap_or("unknown"), json!({}))?;
        if let Some(value) = snapshot.cpu_celsius {
            self.entity("cpu_temperature", "sensor", "Controller temperature", Some("°C"), Some("temperature"))?
                .set(&value.to_string(), json!({}))?;
        } else if full && let Some(entity) = self.entities.get_mut("cpu_temperature") {
            entity.set("unknown", json!({}))?;
        }
        if matches!(snapshot.state, State::Running | State::Paused) && !self.stopping {
            self.active_job = snapshot.task_id.clone();
        } else if snapshot.state == State::Finished {
            // V2 reports success/failure separately; a finished mode alone is not proof of success.
            if matches!(self.connection, Some(Connection::Rest)) && self.legacy.is_some() && !self.stopping {
                self.finished(snapshot.task_id.as_deref())?;
            }
        } else {
            self.active_job = None;
        }
        Ok(())
    }
    fn finished(&mut self, task: Option<&str>) -> Result<()> {
        let Some(task) = task.filter(|task| self.active_job.as_deref() == Some(*task)) else {
            return Ok(());
        };
        self.active_job = None;
        self.pending_finished = Some(task.to_string());
        Ok(())
    }
    fn flush_finished(&mut self) -> Result<()> {
        let Some(task) = self.pending_finished.take() else {
            return Ok(());
        };
        if self.saved.completed.contains(&task) {
            return Ok(());
        }
        self.saved.completed.push(task.clone());
        if self.saved.completed.len() > 64 {
            self.saved.completed.remove(0);
        }
        // Save before publishing so reconnect/restart cannot replay completion notifications.
        self.save()?;
        let identity = self.saved.identity.as_ref().ok_or("Missing xTool identity")?;
        events::fire(
            "xtool_job_finished",
            &json!({"serial_number":identity.serial,"task_id":task,
            "entity_id":self.entities.get("status").map(|e| &e.id)}),
        )?;
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        let body = self.read(ReadPath::RunningStatus)?;
        let snapshot = if matches!(self.connection, Some(Connection::V2(_))) {
            status::v2_snapshot(&body)
        } else {
            status::snapshot(&body)
        };
        self.show_status(protocol(snapshot)?, true)?;
        self.show_alarms(&body)?;
        let progress = match self.read(ReadPath::Progress) {
            Ok(body) => {
                if matches!(self.connection, Some(Connection::V2(_))) {
                    status::v2_progress(&body).ok()
                } else {
                    status::p2_progress(&body).ok()
                }
            }
            Err(error) if error.is_denied() || error.to_string().contains("needs pairing") => return Err(error),
            Err(_) => None,
        };
        for (key, name, unit, value) in [
            ("progress", "Job progress", "%", progress.as_ref().and_then(|p| p.percent)),
            ("elapsed", "Job elapsed time", "s", progress.as_ref().and_then(|p| p.elapsed_seconds)),
        ] {
            if value.is_some() || self.entities.contains_key(key) {
                self.entity(key, "sensor", name, Some(unit), None)?
                    .set(&value.map(|v| v.to_string()).unwrap_or_else(|| "unknown".into()), json!({}))?;
            }
        }
        if matches!(self.connection, Some(Connection::Rest)) {
            self.read_peripheral(xtool_protocol::peripheral::Kind::Lid)?;
        }
        self.legacy_tick()?;
        self.pushes()?;
        self.next_poll = timers::now_ms().saturating_add(self.cfg.poll_seconds * 1000);
        self.retry_at = 0;
        self.setup_status(
            "connected",
            json!({"protocol":if matches!(self.connection,Some(Connection::Rest)) {"legacy"} else {"v2"},
                "updates":if matches!(self.connection,Some(Connection::V2(_))) || self.legacy.is_some() {"live"} else {"polling"},"live_error":self.live_error}),
        )?;
        Ok(())
    }
    fn pushes(&mut self) -> Result<()> {
        // A request's reply may be followed by newer pushed state. Apply it in
        // this timer turn so the published state ends with the latest report.
        if let Some(Connection::V2(v2)) = self.connection.as_mut() {
            v2.heartbeat()?;
        }
        let pushes = match self.connection.as_mut() {
            Some(Connection::V2(v2)) => std::mem::take(&mut v2.pushes),
            Some(Connection::Rest) => {
                self.legacy.as_mut().map(|live| std::mem::take(&mut live.pushes)).unwrap_or_default()
            }
            _ => vec![],
        };
        for push in pushes {
            if let Some((kind, reading)) =
                push["url"].as_str().and_then(|url| xtool_protocol::peripheral::pushed(url, &push["data"]))
            {
                self.show_peripheral(kind, Some(reading))?;
            }
            if let Some(alarm) = push["url"].as_str().and_then(|url| xtool_protocol::alarm::push(url, &push["data"])) {
                self.report_alarm(alarm)?;
            }
            if push["url"] == "/work/mode" && push["data"]["module"] == "STATUS_CONTROLLER" {
                if push["data"]["type"] == "WORK_STOPED" {
                    self.stopping = true;
                    self.stopped_task =
                        self.active_job.take().or_else(|| self.pending_finished.clone()).or_else(|| {
                            self.entities
                                .get("job")
                                .and_then(|e| e.state())
                                .filter(|id| *id != "unknown" && *id != "unavailable")
                                .map(str::to_string)
                        });
                    self.pending_finished = None;
                    self.entity("status", "sensor", "Status", None, None)?.set("cancelling", json!({}))?;
                    self.entity("running", "binary_sensor", "Running", None, Some("running"))?
                        .set("unknown", json!({}))?;
                } else if push["data"]["type"] == "WORK_PREPARED" {
                    self.stopping = false;
                    self.stopped_task = None;
                }
            }
            if (push["url"] == "/gap/status" && push["data"]["module"] == "GAP")
                || (push["url"] == "/drawer/status" && push["data"]["module"] == "DRAWER")
            {
                let state = match push["data"]["type"].as_str() {
                    Some("OPEN") => Some("on"),
                    Some("CLOSE") => Some("off"),
                    _ => None,
                };
                if let Some(state) = state {
                    let (key, name) =
                        if push["data"]["module"] == "GAP" { ("lid", "Lid") } else { ("drawer", "Baseplate") };
                    self.entity(key, "binary_sensor", name, None, Some("opening"))?.set(state, json!({}))?;
                }
            }
            if push["url"] == "/work/mode"
                && push["data"]["module"] == "STATUS_CONTROLLER"
                && push["data"]["type"] == "MODE_CHANGE"
                && push["data"]["info"].is_object()
            {
                self.show_status(protocol(status::snapshot(&json!({"curMode":push["data"]["info"]})))?, false)?;
            }
            if push["url"] == "/work/result"
                && push["data"]["module"] == "WORK_RESULT"
                && push["data"]["type"] == "WORK_FINISHED"
            {
                let info = &push["data"]["info"];
                let task = info["taskId"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| info["taskId"].as_u64().map(|n| n.to_string()));
                let current = self.entities.get("job").and_then(|entity| entity.state());
                if task.as_deref().is_none_or(|task| Some(task) != current) {
                    continue;
                }
                if info["result"] == "failed" {
                    self.pending_finished = None;
                    self.active_job = None;
                    self.entity("status", "sensor", "Status", None, None)?
                        .set("error", json!({"error":"The cutter reported that the job failed."}))?;
                    self.entity("running", "binary_sensor", "Running", None, Some("running"))?.set("off", json!({}))?;
                } else if info["result"] == "success" {
                    self.finished(task.as_deref())?;
                    self.entity("status", "sensor", "Status", None, None)?.set("finished", json!({"task_id":task}))?;
                    self.entity("running", "binary_sensor", "Running", None, Some("running"))?.set("off", json!({}))?;
                }
            }
        }
        self.flush_finished()?;
        Ok(())
    }
    fn tick(&mut self) -> Result<()> {
        if let Err(error) = self.discovery.tick() {
            self.discovery.detail = error.to_string();
        }
        let state = self.setup.state().unwrap_or("needs_setup").to_string();
        self.setup_status(&state, self.setup_attributes.clone())?;
        if self.cfg.host.is_empty() {
            self.setup_status("needs_setup", json!({"error":"Find cutters or enter the cutter address in Settings."}))?;
        }
        if let Some(deadline) = self.pairing_until {
            if timers::now_ms() >= deadline {
                return self.down("Pairing timed out. Choose Pair cutter to try again.", false);
            }
            let Some(Connection::V2(v2)) = self.connection.as_mut() else {
                bail!("Pairing connection was lost");
            };
            let id = v2.id();
            let (code, data) = v2.request(protocol(rpc::pairing_status(id, timers::now_ms()))?)?;
            let outcome = protocol(rpc::authorization(code, &data))?;
            if matches!(outcome, Authorization::NeedsButton) {
                return Ok(());
            }
            if self.accept_pairing(outcome, false)? {
                self.finish_connection()?;
            }
            return Ok(());
        }
        if self.connection.is_none() {
            if timers::now_ms() >= self.retry_at {
                self.connect(false)?;
            }
            return Ok(());
        }
        if let Some(Connection::V2(v2)) = self.connection.as_mut() {
            v2.heartbeat()?;
        }
        self.legacy_tick()?;
        if timers::now_ms() >= self.next_poll {
            self.refresh()?;
        } else {
            self.poll_peripheral()?;
            self.legacy_tick()?;
            self.pushes()?;
        }
        Ok(())
    }
    fn legacy_tick(&mut self) -> Result<()> {
        if !matches!(self.connection, Some(Connection::Rest)) {
            return Ok(());
        }
        if self.legacy.is_none() && timers::now_ms() >= self.legacy_retry {
            match Legacy::connect(&self.cfg.host) {
                Ok(live) => {
                    self.legacy = Some(live);
                    self.live_error = None;
                    self.active_job = None;
                    self.next_poll = 0;
                }
                Err(error) => {
                    self.legacy_retry =
                        if error.is_denied() { u64::MAX } else { timers::now_ms().saturating_add(30_000) };
                    self.live_error = Some(self.safe_error(&error));
                }
            }
        }
        if let Some(live) = self.legacy.as_mut()
            && let Err(error) = live.tick()
        {
            self.live_error = Some(self.safe_error(&error));
            self.legacy = None;
            self.legacy_retry = timers::now_ms().saturating_add(30_000);
            self.active_job = None;
            self.pending_finished = None;
            self.next_poll = 0;
        }
        Ok(())
    }
    fn handle_failure(&mut self, error: Error) -> Result<()> {
        let detail = self.safe_error(&error);
        let retry = !detail.contains("needs pairing") && !error.is_denied();
        warn!("{detail}");
        self.down(&detail, retry)?;
        if error.is_denied() {
            self.setup_status("unavailable", json!({"error":detail}))?;
        }
        Ok(())
    }
}

impl Plugin for Monitor {
    fn init(config: Config) -> Result<Self> {
        let mut cfg: ConfigData = config.de()?;
        if !cfg.host.trim().is_empty() {
            cfg.host = transport::host(&cfg.host)?;
        }
        if !matches!(cfg.protocol.as_str(), "auto" | "legacy" | "v2") || !(2..=300).contains(&cfg.poll_seconds) {
            bail!("Invalid xTool protocol or polling interval");
        }
        let mut saved: Saved = storage::get_json("connection")?.unwrap_or_default();
        if saved.host != cfg.host {
            saved = Saved { host: cfg.host.clone(), ..Default::default() };
        }
        for (service, name, description) in [
            ("discover", "Find cutters", "Find local cutters and check their model and serial without pairing."),
            ("test_connection", "Test connection", "Check the cutter and refresh monitoring."),
            ("pair", "Pair cutter", "Start pairing, then press the cutter's physical button when prompted."),
        ] {
            ServiceDef::new("xtool", service)
                .name(name)
                .description(description)
                .response(ResponseSupport::Optional)
                .register()?;
        }
        let setup = Entity::register(
            EntityDescription::new("sensor", "connection").name("xTool connection").diagnostic(),
            "connecting",
            json!({}),
        )?;
        let mut monitor = Self {
            discovery: discovery::Discovery::default(),
            cfg,
            saved,
            connection: None,
            setup,
            setup_attributes: json!({}),
            entities: BTreeMap::new(),
            pairing_until: None,
            retry_at: 0,
            next_poll: 0,
            active_job: None,
            pending_finished: None,
            legacy: None,
            legacy_retry: 0,
            live_error: None,
            stopping: false,
            stopped_task: None,
            peripherals: peripherals::Poller::default(),
        };
        monitor.save()?;
        if let Err(error) = monitor.connect(false) {
            monitor.handle_failure(error)?;
        }
        timers::every("monitor", Duration::from_secs(1))?;
        Ok(monitor)
    }
    fn on_timer(&mut self, _: &str) -> Result<()> {
        if let Err(error) = self.tick() {
            self.handle_failure(error)?;
        }
        Ok(())
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("xtool", "discover") {
            if let Err(error) = self.discovery.start() {
                self.discovery.detail = error.to_string();
                let state = self.setup.state().unwrap_or("needs_setup").to_string();
                self.setup_status(&state, self.setup_attributes.clone())?;
                return Err(error);
            }
            let state = self.setup.state().unwrap_or("needs_setup").to_string();
            self.setup_status(&state, self.setup_attributes.clone())?;
            return Ok(Some(json!({"status":"scanning"})));
        }
        if !call.is("xtool", "pair") && !call.is("xtool", "test_connection") {
            return Err(call.unsupported());
        }
        if let Err(error) = self.connect(call.service == "pair") {
            let detail = self.safe_error(&error);
            self.handle_failure(error)?;
            return Err(Error::unavailable(detail));
        }
        Ok(Some(json!({"status":self.setup.state()})))
    }
}
export_plugin!(Monitor);
