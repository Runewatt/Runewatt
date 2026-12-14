//! X-Sense Wi-Fi water leak detectors (SWS51 sensors on an SBS50 base station) through the
//! X-Sense cloud. The base station has no local API, so this plugin signs in with the X-Sense
//! account, reads the station's device shadow, and gets changes pushed over MQTT on a
//! WebSocket, polling as a fallback. See README.md.

mod cloud;
mod mqtt;
mod push;
mod shadow;
mod sigv4;
mod srp;
mod time;

use cloud::{Cloud, Saved};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::util::hex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use shadow::{Sensor, Station};
use std::collections::BTreeMap;

const MANUFACTURER: &str = "X-Sense";
/// How often the account's station and sensor list is read again, to find sensors added later.
const INVENTORY_MS: u64 = 5 * 60_000;
/// How often everything is read again while changes are pushed, in case one was missed.
const REFRESH_MS: u64 = 5 * 60_000;
/// How soon a push on a shadow this plugin doesn't read prompts a read of the station.
const PROMPTED_READ_MS: u64 = 2_000;
/// The longest wait between attempts after failures.
const MAX_BACKOFF_MS: u64 = 15 * 60_000;
const SIGNAL_LEVELS: [&str; 4] = ["no_signal", "weak", "moderate", "good"];
const MISSING: &str = "Enter the email and password of your X-Sense account in the plugin's settings.";

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}

fn default_poll() -> u64 {
    30
}

impl Cfg {
    /// Ties saved sign-ins and device lists to the account they came from.
    fn binding(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.email.trim().to_ascii_lowercase().as_bytes());
        h.update(b"\n");
        h.update(self.password.as_bytes());
        hex(&h.finalize())
    }
    fn poll_ms(&self) -> u64 {
        self.poll_seconds.clamp(15, 3600) * 1000
    }
    fn complete(&self) -> bool {
        !self.email.trim().is_empty() && !self.password.trim().is_empty()
    }
}

/// The device list from the last successful read, so entities come back after a restart
/// even while the cloud can't be reached.
#[derive(Serialize, Deserialize, Default)]
struct Known {
    binding: String,
    stations: Vec<Station>,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Test,
    Silence,
}

struct XSense {
    cfg: Cfg,
    cloud: Cloud,
    stations: Vec<Station>,
    connection: Entity,
    /// Entities by unique id.
    entities: BTreeMap<String, Entity>,
    /// Button entity ids to the action and the sensor's serial number.
    buttons: BTreeMap<String, (Action, String)>,
    next_poll: u64,
    next_inventory: u64,
    failures: u32,
    blocked: Option<String>,
    push: push::Push,
    /// The base stations (things) the push connection subscribed to.
    push_things: Vec<String>,
    /// Fetch new device keys before the next push connection (the last ones were refused).
    stale_keys: bool,
    /// Each station's last full report (by serial number), which pushed changes update.
    reports: BTreeMap<String, Value>,
}

fn station_device(s: &Station) -> DeviceInfo {
    DeviceInfo::new(format!("xsense-{}", s.sn), &s.name)
        .manufacturer(MANUFACTURER)
        .model(format!("{} base station", s.model))
        .model_id(&s.model)
        .serial_number(&s.sn)
}

fn sensor_device(s: &Station, d: &Sensor) -> DeviceInfo {
    DeviceInfo::new(format!("xsense-{}", d.sn), &d.name)
        .manufacturer(MANUFACTURER)
        .model(format!("{} water leak detector", d.model))
        .model_id(&d.model)
        .serial_number(&d.sn)
        .via(format!("xsense-{}", s.sn))
}

impl XSense {
    fn status(&mut self, state: &str, error: &str) -> Result<()> {
        let sensors: usize = self.stations.iter().map(|s| s.sensors.len()).sum();
        self.connection.set(
            state,
            json!({
                "error": error,
                "updates": if self.push.live() { "push" } else { "polling" },
                "push_error": self.push.error,
                "poll_seconds": self.interval() / 1000,
                "base_stations": self.stations.len(),
                "leak_sensors": sensors,
                "retry_at": if self.failures > 0 { Some(self.next_poll) } else { None },
            }),
        )?;
        Ok(())
    }

    fn all_unavailable(&mut self) -> Result<()> {
        for (uid, e) in self.entities.iter_mut() {
            if !uid.ends_with("-test") && !uid.ends_with("-silence") {
                e.unavailable()?;
            }
        }
        Ok(())
    }

    /// How long until the stations are read again: the configured interval, or a slow
    /// refresh while changes are pushed.
    fn interval(&self) -> u64 {
        if self.push.live() { REFRESH_MS.max(self.cfg.poll_ms()) } else { self.cfg.poll_ms() }
    }

    fn block(&mut self, reason: &str) -> Result<()> {
        warn!("X-Sense needs setup: {reason}");
        self.blocked = Some(reason.to_string());
        self.stop_push();
        self.all_unavailable()?;
        self.status("needs_setup", reason)
    }

    /// Register an entity unless it already is.
    fn add(
        &mut self,
        domain: &str,
        uid: &str,
        state: &str,
        desc: impl FnOnce(EntityDescription) -> EntityDescription,
    ) -> Result<()> {
        if !self.entities.contains_key(uid) {
            let e = Entity::register(desc(EntityDescription::new(domain, uid)), state, json!({}))?;
            self.entities.insert(uid.to_string(), e);
        }
        Ok(())
    }

    /// Register the entities for every known station and sensor (new ones only).
    fn register(&mut self) -> Result<()> {
        for s in self.stations.clone() {
            let dev = station_device(&s);
            self.add("binary_sensor", &format!("{}-connectivity", s.sn), "unavailable", |d| {
                d.translation_key("station_online").device_class("connectivity").diagnostic().device(&dev)
            })?;
            self.add("sensor", &format!("{}-wifi_signal", s.sn), "unavailable", |d| {
                d.translation_key("wifi_signal")
                    .device_class("signal_strength")
                    .unit("dBm")
                    .state_class("measurement")
                    .diagnostic()
                    .disabled_by_default()
                    .device(&dev)
            })?;
            for sensor in &s.sensors {
                let dev = sensor_device(&s, sensor);
                let sn = &sensor.sn;
                self.add("binary_sensor", &format!("{sn}-leak"), "unavailable", |d| {
                    d.translation_key("leak").device_class("moisture").device(&dev)
                })?;
                self.add("sensor", &format!("{sn}-battery"), "unavailable", |d| {
                    d.translation_key("battery")
                        .device_class("battery")
                        .unit("%")
                        .state_class("measurement")
                        .diagnostic()
                        .device(&dev)
                })?;
                self.add("binary_sensor", &format!("{sn}-connectivity"), "unavailable", |d| {
                    d.translation_key("online").device_class("connectivity").diagnostic().device(&dev)
                })?;
                self.add("sensor", &format!("{sn}-signal"), "unavailable", |d| {
                    d.translation_key("signal").device_class("enum").diagnostic().device(&dev)
                })?;
                for (key, action, icon) in
                    [("test", Action::Test, "mdi:bell-ring"), ("silence", Action::Silence, "mdi:volume-off")]
                {
                    let uid = format!("{sn}-{key}");
                    self.add("button", &uid, "unknown", |d| d.translation_key(key).icon(icon).device(&dev))?;
                    let id = self.entities[&uid].id.clone();
                    self.buttons.insert(id, (action, sn.clone()));
                }
            }
        }
        Ok(())
    }

    fn set(&mut self, uid: &str, state: &str, attrs: Value) -> Result<()> {
        if let Some(e) = self.entities.get_mut(uid) {
            e.set(state, attrs)?;
        }
        Ok(())
    }

    fn unavailable(&mut self, uid: &str) -> Result<()> {
        if let Some(e) = self.entities.get_mut(uid) {
            e.unavailable()?;
        }
        Ok(())
    }

    fn inventory(&mut self) -> Result<()> {
        let houses = self.cloud.call("102007", &[("utctimestamp", json!("0"))])?;
        let houses = houses.as_array().cloned().unwrap_or_default();
        let mut found = Vec::new();
        for h in houses {
            let Some(id) = shadow::text(&h, "houseId").filter(|s| !s.is_empty()) else { continue };
            let region = shadow::text(&h, "mqttRegion")
                .or_else(|| shadow::text(&h, "houseRegion"))
                .unwrap_or_else(|| cloud::COGNITO_REGION.into());
            let data = self.cloud.call("103007", &[("houseId", json!(id)), ("utctimestamp", json!("0"))])?;
            let mqtt = push::mqtt_host(shadow::text(&h, "mqttServer").as_deref(), &region);
            found
                .extend(shadow::stations(&id, &region, &data).into_iter().map(|s| Station { mqtt: mqtt.clone(), ..s }));
        }
        let before: usize = self.stations.iter().map(|s| s.sensors.len()).sum();
        let after: usize = found.iter().map(|s| s.sensors.len()).sum();
        if found != self.stations {
            info!("X-Sense account has {} base station(s) and {after} leak sensor(s)", found.len());
            if after > before && before > 0 {
                info!("found {} new X-Sense leak sensor(s)", after - before);
            }
            self.stations = found;
            storage::set_json("stations", &Known { binding: self.cfg.binding(), stations: self.stations.clone() })?;
        }
        self.register()
    }

    fn read_station(&mut self, s: &Station) -> Result<()> {
        let thing = s.thing();
        let reported = match self.cloud.reported(&s.region, &thing, "2nd_mainpage")? {
            Some(r) => Some(r),
            None => self.cloud.reported(&s.region, &thing, "mainpage")?,
        };
        let reported = reported.unwrap_or_else(|| json!({}));
        self.reports.insert(s.sn.clone(), reported.clone());
        self.apply(s, &reported)
    }

    /// Show a station's report: its own state and each sensor's.
    fn apply(&mut self, s: &Station, reported: &Value) -> Result<()> {
        // The shadow is written by the station, so it can't say when the station went offline;
        // the account's device list can. Offline if either says so.
        let online = shadow::flag(reported, &["onLine", "online"]) != Some(false) && s.online != Some(false);
        self.set(&format!("{}-connectivity", s.sn), if online { "on" } else { "off" }, json!({}))?;
        match shadow::num(reported, &["wifiRSSI", "wifiRssi"]) {
            Some(rssi) if online => self.set(&format!("{}-wifi_signal", s.sn), &rssi.to_string(), json!({}))?,
            _ => self.unavailable(&format!("{}-wifi_signal", s.sn))?,
        }
        for d in &s.sensors {
            let sn = &d.sn;
            let Some(child) = shadow::child(reported, sn) else {
                // Paired, but the station hasn't reported it yet.
                for key in ["leak", "battery", "connectivity", "signal"] {
                    self.unavailable(&format!("{sn}-{key}"))?;
                }
                continue;
            };
            let r = shadow::reading(&child);
            let sensor_online = online && r.online.unwrap_or(true);
            self.set(&format!("{sn}-connectivity"), if sensor_online { "on" } else { "off" }, json!({}))?;
            if !sensor_online {
                for key in ["leak", "battery", "signal"] {
                    self.unavailable(&format!("{sn}-{key}"))?;
                }
                continue;
            }
            self.set(
                &format!("{sn}-leak"),
                if r.wet { "on" } else { "off" },
                json!({ "silenced": r.silenced, "end_of_life": r.end_of_life }),
            )?;
            match r.battery {
                Some(b) => self.set(&format!("{sn}-battery"), &b.to_string(), json!({}))?,
                None => self.unavailable(&format!("{sn}-battery"))?,
            }
            match r.signal {
                Some(level) => self.set(&format!("{sn}-signal"), level, json!({ "options": SIGNAL_LEVELS }))?,
                None => self.unavailable(&format!("{sn}-signal"))?,
            }
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        let now = timers::now_ms();
        if now >= self.next_inventory || self.stations.is_empty() {
            self.inventory()?;
            self.next_inventory = now + INVENTORY_MS;
        }
        for s in self.stations.clone() {
            self.read_station(&s)?;
        }
        Ok(())
    }

    /// One attempt, if it's time: read the stations, then schedule the next one.
    fn step(&mut self, force: bool) -> Result<()> {
        if self.blocked.is_some() {
            return Ok(());
        }
        let now = timers::now_ms();
        if !force && now < self.next_poll {
            return Ok(());
        }
        match self.poll() {
            Ok(()) => {
                self.failures = 0;
                self.next_poll = now + self.interval();
                let error = if self.stations.is_empty() {
                    "No X-Sense base station was found in this account. Add it in the X-Sense app, or share it with this account."
                } else {
                    ""
                };
                self.status("connected", error)
            }
            Err(e) if e.is_needs_setup() => {
                // Forget a sign-in X-Sense turned down, so the next start signs in again.
                self.cloud.saved.tokens = None;
                storage::set_json("session", &self.cloud.saved)?;
                let reason = e.setup_reason().unwrap_or(MISSING).to_string();
                self.block(&reason)?;
                Err(e)
            }
            Err(e) => {
                self.failures = self.failures.saturating_add(1);
                let wait = (self.cfg.poll_ms() << self.failures.min(6)).min(MAX_BACKOFF_MS);
                self.next_poll = now + wait;
                self.next_inventory = 0;
                warn!("X-Sense update failed (attempt {}): {e}", self.failures);
                self.all_unavailable()?;
                self.status("unavailable", &e.to_string())?;
                Err(e)
            }
        }
    }

    /// Connect for pushed changes if it's time: after a successful read, never while
    /// waiting for setup or during an outage (polling backs off then).
    fn maybe_push(&mut self) {
        if self.blocked.is_some() || self.failures > 0 || self.stations.is_empty() {
            return;
        }
        let things: Vec<String> = self.stations.iter().map(Station::thing).collect();
        if self.push.active() && things != self.push_things {
            info!("X-Sense base stations changed; reconnecting for live updates");
            self.connect_push(false);
        } else if !self.push.active() && timers::now_ms() >= self.push.retry_at {
            self.connect_push(false);
        }
    }

    fn connect_push(&mut self, renew: bool) {
        let mut renew = renew || std::mem::take(&mut self.stale_keys);
        let mut targets = Vec::new();
        let mut keys_end = u64::MAX;
        let result = (|| -> Result<()> {
            for s in &self.stations {
                let host = if s.mqtt.is_empty() { push::mqtt_host(None, &s.region) } else { s.mqtt.clone() };
                let (url, end) = self.cloud.mqtt_url(&host, &s.region, std::mem::take(&mut renew))?;
                keys_end = keys_end.min(end);
                targets.push(push::Target { host, url, thing: s.thing() });
            }
            self.push.open(&targets, keys_end)
        })();
        match result {
            Ok(()) => {
                self.push_things = targets.into_iter().map(|t| t.thing).collect();
                if let Err(e) = timers::every("push", Duration::from_secs(1)) {
                    warn!("X-Sense live updates can't start: {e}");
                    self.stop_push();
                }
            }
            Err(e) => {
                let why = e.to_string();
                // A refused signature means the device keys ended early: fetch new ones next time.
                self.stale_keys = why.contains("HTTP 401") || why.contains("HTTP 403");
                warn!("X-Sense live updates unavailable, polling instead: {why}");
                self.push.failed(why);
                let _ = timers::cancel("push");
                self.after_push_lost();
            }
        }
    }

    fn stop_push(&mut self) {
        self.push.close();
        let _ = timers::cancel("push");
    }

    /// Back to polling at the configured interval until pushes are back.
    fn after_push_lost(&mut self) {
        let now = timers::now_ms();
        self.next_poll = self.next_poll.min(now + self.cfg.poll_ms());
        if self.blocked.is_none() && self.failures == 0 {
            let _ = self.status("connected", "");
        }
    }

    /// Handle what the push connection delivered.
    fn pump(&mut self) -> Result<()> {
        for update in self.push.pump() {
            match update {
                push::Update::Ready => {
                    info!("X-Sense live updates connected");
                    // Catch anything that changed while there was no connection. A failure
                    // shows on the connection status, and polling retries it.
                    let _ = self.step(true);
                }
                push::Update::Report { thing, shadow, reported } => {
                    let Some(s) = self.stations.iter().find(|s| s.thing() == thing).cloned() else { continue };
                    if shadow == "2nd_mainpage" || shadow == "mainpage" {
                        let full = self.reports.entry(s.sn.clone()).or_insert_with(|| json!({}));
                        push::merge(full, &reported);
                        let full = full.clone();
                        self.apply(&s, &full)?;
                    } else {
                        // Something else changed on the station: read its report soon.
                        let now = timers::now_ms();
                        self.next_poll = self.next_poll.min(now + PROMPTED_READ_MS);
                    }
                }
                push::Update::Presence { thing } => {
                    debug!("X-Sense base station {thing} connected or disconnected");
                    // The account's device list says whether it is online now.
                    self.next_inventory = 0;
                    self.next_poll = timers::now_ms();
                }
                push::Update::Renew => self.connect_push(true),
                push::Update::Lost(why) => {
                    warn!("X-Sense live updates lost, polling until they are back: {why}");
                    let _ = timers::cancel("push");
                    self.after_push_lost();
                }
            }
        }
        Ok(())
    }

    fn press(&mut self, action: Action, sn: &str) -> Result<()> {
        let station = self
            .stations
            .iter()
            .find(|s| s.sensors.iter().any(|d| d.sn == sn))
            .cloned()
            .ok_or_else(|| Error::not_found(format!("X-Sense sensor {sn}")))?;
        let user = self.cloud.command_user();
        let now = timers::now_ms();
        let (name, desired) = match action {
            Action::Test => (
                format!("2nd_selftest_{sn}"),
                json!({
                    "deviceSN": sn, "shadow": "waterSelfTest", "stationSN": station.sn,
                    "userId": user, "time": now.to_string(),
                }),
            ),
            Action::Silence => (
                "2nd_appwater".to_string(),
                json!({
                    "deviceSN": sn, "shadow": "appWater", "stationSN": station.sn, "userId": user,
                    "time": time::utc(now).compact(), "silenceTime": "", "setType": "0",
                }),
            ),
        };
        self.cloud.desire(&station.region, &station.thing(), &name, desired)?;
        info!("asked X-Sense sensor {sn} to {}", if action == Action::Test { "self-test" } else { "silence" });
        // Read back soon, so a silenced alarm or a test shows without waiting a whole interval.
        self.next_poll = self.next_poll.min(now + 5_000);
        Ok(())
    }
}

impl Plugin for XSense {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.complete() {
            return Err(Error::needs_setup(MISSING));
        }
        let binding = cfg.binding();
        let saved = storage::get_json::<Saved>("session")?
            .filter(|s| s.binding == binding)
            .unwrap_or_else(|| Saved { binding: binding.clone(), ..Default::default() });
        let stations = storage::get_json::<Known>("stations")?
            .filter(|k| k.binding == binding)
            .map(|k| k.stations)
            .unwrap_or_default();
        let connection = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic(),
            "unavailable",
            json!({}),
        )?;
        ServiceDef::new("xsense", "test_connection")
            .description("Sign in to X-Sense and read the base stations and leak sensors again.")
            .register()?;
        let cloud = Cloud::new(&cfg.email, &cfg.password, saved);
        let mut me = Self {
            cfg,
            cloud,
            stations,
            connection,
            entities: BTreeMap::new(),
            buttons: BTreeMap::new(),
            next_poll: 0,
            next_inventory: 0,
            failures: 0,
            blocked: None,
            push: push::Push::default(),
            push_things: Vec::new(),
            stale_keys: false,
            reports: BTreeMap::new(),
        };
        me.register()?;
        // If X-Sense can't be reached right now, keep running and retry with backoff.
        if let Err(e) = me.step(true)
            && e.is_needs_setup()
        {
            storage::delete("session")?;
            return Err(e);
        }
        timers::every("tick", Duration::from_secs(5))?;
        me.maybe_push();
        Ok(me)
    }

    fn on_timer(&mut self, name: &str) -> Result<()> {
        if name == "push" {
            return self.pump();
        }
        // Failures are already on the connection status; the next tick backs off.
        let _ = self.step(false);
        self.maybe_push();
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("xsense", "test_connection") => {
                self.blocked = None;
                self.failures = 0;
                self.next_inventory = 0;
                self.push.reset();
                self.step(true)?;
                self.maybe_push();
                Ok(None)
            }
            ("button", "press") => {
                for eid in &call.entity_ids {
                    let Some((action, sn)) = self.buttons.get(eid).cloned() else {
                        return Err(Error::not_found(eid.clone()));
                    };
                    if let Some(reason) = &self.blocked {
                        return Err(Error::unavailable(reason.clone()));
                    }
                    self.press(action, &sn)?;
                }
                Ok(None)
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(XSense);
