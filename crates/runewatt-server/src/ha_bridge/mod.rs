//! Bridge mode: mirror a running Home Assistant's entities into Runewatt (docs/ha-bridge.md).
//!
//! The bridge signs in to Home Assistant's WebSocket API with a long-lived token and
//!
//! * mirrors the entities that pass the include/exclude lists, with Home Assistant's entity
//!   ids when they're free, their devices and their rooms. States flow in as they change;
//! * claims each mirrored entity with the entity-service router, so `light.turn_on` on a
//!   mirrored light becomes `call_service` on Home Assistant;
//! * offers the Home Assistant actions Runewatt doesn't have itself (notify, scripts, ...) that
//!   match the owner's list, as Runewatt actions that forward the call;
//! * reconnects on its own. While Home Assistant is away its entities are `unavailable`.
//!
//! Mirrored entities are ordinary registry entries with platform [`PLATFORM`] and Home
//! Assistant's entity id as unique id, so names, rooms and hiding set in Runewatt stick, and a
//! Runewatt plugin can take a device over later. The token is a setting (`ha_token`), kept in
//! `.storage/runewatt.settings` (0600) and never shown or logged.

pub(crate) mod link;
pub mod rules;

use crate::entity_services::{EntityServiceRouter, standard_services};
use futures::FutureExt;
use link::{Link, LinkError};
use parking_lot::{Mutex, RwLock};
use rules::{HaArea, HaDevice, HaEntity};
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::registry::{DeviceInfo, EntityUpdate};
use runewatt_core::service::{SupportsResponse, TARGET_KEYS};
use runewatt_core::units;
use runewatt_core::{
    EntityId, Runewatt, ServiceCall, ServiceDescription, ServiceError, ServiceHandler, SetStateOptions,
};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

pub use rules::PLATFORM;

/// Bridge settings (the `ha_*` settings on the Home Assistant page).
#[derive(Clone, PartialEq)]
pub struct HaOptions {
    pub enabled: bool,
    /// Home Assistant's address, such as `http://homeassistant.local:8123`.
    pub url: String,
    /// A long-lived access token. Never logged.
    pub token: String,
    /// Entity id patterns to mirror (`*` matches anything).
    pub include: Vec<String>,
    /// Entity id patterns to leave out, checked after `include`.
    pub exclude: Vec<String>,
    /// Mirror entities Home Assistant files under Diagnostic or Configuration.
    pub diagnostic: bool,
    /// `domain.service` patterns of Home Assistant actions to offer.
    pub actions: Vec<String>,
}

impl Default for HaOptions {
    fn default() -> Self {
        let v = |s: &[&str]| s.iter().map(|x| (*x).to_owned()).collect();
        Self {
            enabled: false,
            url: String::new(),
            token: String::new(),
            include: v(&["*"]),
            exclude: v(&["zone.*"]),
            diagnostic: false,
            actions: v(&["notify.*", "script.*", "automation.*", "input_*.*", "timer.*", "counter.*"]),
        }
    }
}

impl std::fmt::Debug for HaOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HaOptions")
            .field("enabled", &self.enabled)
            .field("url", &self.url)
            .field("token", &if self.token.is_empty() { "" } else { "<redacted>" })
            .field("include", &self.include)
            .field("exclude", &self.exclude)
            .field("diagnostic", &self.diagnostic)
            .field("actions", &self.actions)
            .finish()
    }
}

/// What the Settings page shows about the connection.
#[derive(Clone, Debug, Default)]
struct Status {
    /// `off`, `connecting`, `connected` or `error`.
    state: &'static str,
    ha_version: Option<String>,
    location_name: Option<String>,
    entities: usize,
    actions: usize,
    error: Option<String>,
    since: Option<chrono::DateTime<chrono::Utc>>,
    retry_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Why a session ended.
enum Fail {
    /// Worth retrying soon (network, Home Assistant restarting).
    Retry(String),
    /// Won't fix itself (bad token, wrong address); retried rarely.
    Stuck(String),
}

impl From<LinkError> for Fail {
    fn from(e: LinkError) -> Self {
        match e {
            LinkError::Auth(_) => Fail::Stuck(e.to_string()),
            other => Fail::Retry(other.to_string()),
        }
    }
}

/// Home Assistant's registries, as far as the token may read them.
#[derive(Default)]
struct Directory {
    entities: HashMap<String, HaEntity>,
    devices: HashMap<String, HaDevice>,
    areas: HashMap<String, String>,
}

struct Running {
    opts: HaOptions,
    task: Option<JoinHandle<()>>,
    kick: Arc<Notify>,
}

/// The bridge. One per server; [`HaBridge::configure`] starts, restarts or stops it.
pub struct HaBridge {
    runewatt: Runewatt,
    router: Arc<EntityServiceRouter>,
    /// This server's config folder, to notice being pointed at itself.
    config_dir: Option<PathBuf>,
    running: Mutex<Running>,
    status: RwLock<Status>,
    link: RwLock<Option<Link>>,
    /// Home Assistant's `last_updated` of each mirrored state, to drop stale events.
    seen: Mutex<HashMap<String, String>>,
    /// Actions offered on Home Assistant's behalf, with the handler that marks them ours.
    actions: Mutex<Vec<(String, String, ServiceHandler)>>,
    /// Home Assistant's temperature unit (its thermostats' states don't say), once connected.
    ha_unit: RwLock<Option<&'static str>>,
    /// The home's temperature unit the mirrored states were last put in.
    mirrored_in: Mutex<Option<&'static str>>,
    me: Weak<HaBridge>,
}

const RETRY_MAX: Duration = Duration::from_secs(60);
const RETRY_STUCK: Duration = Duration::from_secs(300);
const PING_EVERY: Duration = Duration::from_secs(30);

impl HaBridge {
    pub fn new(runewatt: Runewatt, router: Arc<EntityServiceRouter>, config_dir: Option<PathBuf>) -> Arc<Self> {
        Arc::new_cyclic(|me| HaBridge {
            runewatt,
            router,
            config_dir,
            running: Mutex::new(Running { opts: HaOptions::default(), task: None, kick: Arc::new(Notify::new()) }),
            status: RwLock::new(Status { state: "off", ..Default::default() }),
            link: RwLock::new(None),
            seen: Mutex::new(HashMap::new()),
            actions: Mutex::new(Vec::new()),
            ha_unit: RwLock::new(None),
            mirrored_in: Mutex::new(None),
            me: me.clone(),
        })
    }

    /// Apply settings: start, restart (when anything changed) or stop the bridge.
    pub fn configure(&self, opts: HaOptions) {
        let mut run = self.running.lock();
        if run.opts == opts && (run.task.is_some() || !opts.enabled) {
            return;
        }
        if let Some(t) = run.task.take() {
            t.abort();
        }
        *self.link.write() = None;
        self.go_offline();
        self.drop_actions();
        run.opts = opts.clone();
        let ready = opts.enabled && !opts.url.trim().is_empty() && !opts.token.is_empty();
        if !opts.enabled {
            // Off: mirrored entities stay in the registry (and come back when it's on again).
            self.router.release_owner(PLATFORM);
            self.set_status(Status { state: "off", ..Default::default() });
            return;
        }
        if !ready {
            let missing =
                if opts.url.trim().is_empty() { "Add Home Assistant's address." } else { "Add an access token." };
            self.set_status(Status { state: "error", error: Some(missing.into()), ..Default::default() });
            return;
        }
        let Some(me) = self.me.upgrade() else { return };
        let kick = run.kick.clone();
        run.task = Some(tokio::spawn(me.run(opts, kick)));
    }

    /// Try again now instead of waiting out the retry delay.
    pub fn reconnect(&self) {
        self.running.lock().kick.notify_one();
    }

    /// Stop without changing the settings (server shutdown).
    pub fn stop(&self) {
        if let Some(t) = self.running.lock().task.take() {
            t.abort();
        }
        *self.link.write() = None;
    }

    /// The bridge's settings (address and token), for importing from the same Home Assistant.
    pub fn options(&self) -> HaOptions {
        self.running.lock().opts.clone()
    }

    pub fn status_json(&self) -> Value {
        let s = self.status.read().clone();
        let run = self.running.lock();
        json!({
            "state": s.state,
            "enabled": run.opts.enabled,
            "url": run.opts.url,
            "ha_version": s.ha_version,
            "location_name": s.location_name,
            "entities": s.entities,
            "actions": s.actions,
            "error": s.error,
            "since": s.since.map(|t| runewatt_core::time::isoformat(&t)),
            "retry_at": s.retry_at.map(|t| runewatt_core::time::isoformat(&t)),
        })
    }

    fn set_status(&self, mut s: Status) {
        s.since = Some(chrono::Utc::now());
        *self.status.write() = s;
    }

    async fn run(self: Arc<Self>, opts: HaOptions, kick: Arc<Notify>) {
        let mut delay = Duration::from_secs(1);
        loop {
            self.set_status(Status { state: "connecting", ..Default::default() });
            let started = Instant::now();
            let fail = self.session(&opts).await;
            *self.link.write() = None;
            self.go_offline();
            let (why, wait) = match fail {
                Fail::Stuck(why) => (why, RETRY_STUCK),
                Fail::Retry(why) => {
                    // A connection that held for a while starts over at the shortest delay.
                    if started.elapsed() > RETRY_MAX {
                        delay = Duration::from_secs(1);
                    }
                    let d = delay;
                    delay = (delay * 2).min(RETRY_MAX);
                    (why, d)
                }
            };
            tracing::warn!(error = %why, retry_in = ?wait, "Home Assistant bridge disconnected");
            let retry_at = chrono::Utc::now() + chrono::Duration::from_std(wait).unwrap_or_default();
            self.set_status(Status {
                state: "error",
                error: Some(why),
                retry_at: Some(retry_at),
                ..Default::default()
            });
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = kick.notified() => delay = Duration::from_secs(1),
            }
        }
    }

    /// One connection, from signing in until it drops. Always ends in a [`Fail`].
    async fn session(&self, opts: &HaOptions) -> Fail {
        match self.session_inner(opts).await {
            Ok(never) => match never {},
            Err(f) => f,
        }
    }

    async fn session_inner(&self, opts: &HaOptions) -> Result<std::convert::Infallible, Fail> {
        let url = rules::websocket_url(&opts.url).map_err(Fail::Stuck)?;
        let (link, mut events, hello) = link::connect(&url, &opts.token).await?;
        let config = link.call(json!({"type": "get_config"})).await?;
        *self.ha_unit.write() = config["unit_system"]["temperature"].as_str().and_then(units::parse_unit);
        let ours = self.config_dir.as_ref().map(|d| d.display().to_string());
        if config.get("runewatt_version").is_some()
            && ours.is_some()
            && config["config_dir"].as_str() == ours.as_deref()
        {
            return Err(Fail::Stuck("that address is this Runewatt server; give Home Assistant's address".into()));
        }
        // Subscribe before reading states, so no change falls between the two.
        link.call(json!({"type": "subscribe_events", "event_type": "state_changed"})).await?;
        let dir = fetch_directory(&link).await;
        let states = link.call(json!({"type": "get_states"})).await?;
        let services =
            if opts.actions.is_empty() { None } else { link.call(json!({"type": "get_services"})).await.ok() };
        *self.link.write() = Some(link.clone());
        let entities = self.sync(opts, states.as_array().map(Vec::as_slice).unwrap_or_default(), &dir);
        let actions = self.sync_actions(opts, services.as_ref());
        tracing::info!(entities, actions, ha_version = %hello.ha_version, "Home Assistant bridge connected");
        self.set_status(Status {
            state: "connected",
            ha_version: Some(hello.ha_version).filter(|v| !v.is_empty()),
            location_name: config["location_name"].as_str().map(str::to_owned),
            entities,
            actions,
            ..Default::default()
        });

        let mut ping = tokio::time::interval(PING_EVERY);
        ping.tick().await;
        loop {
            tokio::select! {
                ev = events.recv() => match ev {
                    Some(ev) => self.on_event(opts, &dir, &ev),
                    None => return Err(Fail::Retry("Home Assistant closed the connection".into())),
                },
                _ = ping.tick() => {
                    link.call(json!({"type": "ping"})).await?;
                }
            }
        }
    }

    /// Mirror Home Assistant's current states. Returns how many entities are mirrored.
    fn sync(&self, opts: &HaOptions, states: &[Value], dir: &Directory) -> usize {
        let mut present = HashSet::new();
        for s in states {
            let Some(ha_id) = s["entity_id"].as_str() else { continue };
            if !rules::mirrors(&opts.include, &opts.exclude, opts.diagnostic, ha_id, dir.entities.get(ha_id)) {
                continue;
            }
            if self.apply(ha_id, s, dir, true) {
                present.insert(ha_id.to_owned());
            }
        }
        // Entries mirrored before: gone from Home Assistant, or left out now.
        for e in self.runewatt.registries.entities.list() {
            if e.platform != PLATFORM {
                continue;
            }
            let ha_id = e.unique_id.as_str();
            if !rules::mirrors(&opts.include, &opts.exclude, opts.diagnostic, ha_id, dir.entities.get(ha_id)) {
                self.router.release(&e.entity_id);
                self.runewatt.states.remove(&e.entity_id, None);
                if let Err(err) = self.runewatt.registries.entities.remove(&e.entity_id) {
                    tracing::warn!(entity_id = %e.entity_id, "couldn't remove an entity the bridge no longer mirrors: {err}");
                }
            } else if !present.contains(ha_id) {
                self.mark_unavailable(&e.entity_id);
            }
        }
        present.len()
    }

    fn on_event(&self, opts: &HaOptions, dir: &Directory, ev: &Value) {
        if ev["event_type"] != "state_changed" {
            return;
        }
        let data = &ev["data"];
        let Some(ha_id) = data["entity_id"].as_str() else { return };
        if !rules::mirrors(&opts.include, &opts.exclude, opts.diagnostic, ha_id, dir.entities.get(ha_id)) {
            return;
        }
        let new = &data["new_state"];
        if new.is_null() {
            // Removed in Home Assistant (or its integration is reloading).
            self.seen.lock().remove(ha_id);
            if let Some(id) = self.runewatt_id(ha_id) {
                self.mark_unavailable(&id);
            }
            return;
        }
        self.apply(ha_id, new, dir, false);
    }

    /// Mirror one Home Assistant state. `full` refreshes the registry entry too (on sync);
    /// otherwise a known entity only gets its new state. Returns whether it's mirrored.
    fn apply(&self, ha_id: &str, s: &Value, dir: &Directory, full: bool) -> bool {
        let Some(state) = s["state"].as_str() else { return false };
        let attrs = s["attributes"].as_object().cloned().unwrap_or_default();
        let updated = s["last_updated"].as_str().unwrap_or_default().to_owned();
        {
            let mut seen = self.seen.lock();
            // Events queued before the full read can be older than what it returned.
            if !full && seen.get(ha_id).is_some_and(|prev| updated.as_str() < prev.as_str()) {
                return true;
            }
            seen.insert(ha_id.to_owned(), updated);
        }
        let known = if full { None } else { self.runewatt_id(ha_id) };
        let id = match known {
            Some(id) => id,
            None => match self.ensure(ha_id, &attrs, dir) {
                Some(id) => id,
                None => return false,
            },
        };
        if !standard_services(id.domain()).is_empty() && self.router.owner_of(&id).as_deref() != Some(PLATFORM) {
            self.router.claim(id.clone(), PLATFORM, self.handler());
        }
        let (state, attrs) = self.in_home_units(id.domain(), state.to_owned(), attrs);
        if let Err(e) = self.runewatt.states.set(id.clone(), state, attrs, SetStateOptions::default()) {
            tracing::debug!(entity_id = %id, "couldn't mirror a state: {e}");
        }
        true
    }

    fn home_unit(&self) -> &'static str {
        units::temperature_unit(&self.runewatt.config.read().unit_system)
    }

    /// A Home Assistant state with its temperatures in this home's units (runewatt_core::units).
    fn in_home_units(
        &self,
        domain: &str,
        state: String,
        mut attrs: Map<String, Value>,
    ) -> (String, Map<String, Value>) {
        let home = self.home_unit();
        *self.mirrored_in.lock() = Some(home);
        if let Some(ha) = *self.ha_unit.read()
            && ha != home
            && matches!(domain, "climate" | "water_heater")
            && !attrs.contains_key("temperature_unit")
        {
            attrs.insert("temperature_unit".into(), Value::from(ha));
        }
        units::to_home_units(domain, state, attrs, home)
    }

    /// The home's units changed (Settings › Home): put the mirrored states in the new ones. Each
    /// is exact again at its next change from Home Assistant.
    pub fn units_changed(&self) {
        let mirrored = *self.mirrored_in.lock();
        if !mirrored.is_some_and(|u| u != self.home_unit()) {
            return;
        }
        let ids: Vec<String> = self.seen.lock().keys().cloned().collect();
        for id in ids.iter().filter_map(|ha| self.runewatt_id(ha)) {
            let Some(s) = self.runewatt.states.get(&id) else { continue };
            let (state, attrs) = self.in_home_units(id.domain(), s.state.clone(), s.attributes.clone());
            let _ = self.runewatt.states.set(id.clone(), state, attrs, SetStateOptions::default());
        }
    }

    /// Register (or refresh) the Runewatt entry for a Home Assistant entity.
    fn ensure(&self, ha_id: &str, attrs: &Map<String, Value>, dir: &Directory) -> Option<EntityId> {
        let reg = dir.entities.get(ha_id);
        let domain = ha_id.split_once('.')?.0;
        let entities = &self.runewatt.registries.entities;
        let existed = entities.get_entity_id(domain, PLATFORM, ha_id).is_some();
        let device =
            reg.and_then(|r| r.device_id.as_ref()).and_then(|d| dir.devices.get(d)).and_then(|d| self.device(d, dir));
        let entry = match self.runewatt.register_entity(rules::registration(ha_id, attrs, reg, device.clone())?) {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(entity_id = %ha_id, "couldn't mirror a Home Assistant entity: {e}");
                return None;
            }
        };
        if !existed {
            // First time only, so rooms and hiding changed in Runewatt afterwards stick.
            let device_area =
                device.as_deref().and_then(|d| self.runewatt.registries.devices.get(d)).and_then(|d| d.area_id);
            let area = reg
                .and_then(|r| r.area_id.as_ref())
                .and_then(|a| self.area(a, dir))
                .filter(|a| Some(a) != device_area.as_ref());
            let hidden = reg.is_some_and(|r| r.hidden_by.is_some());
            if area.is_some() || hidden {
                let upd = EntityUpdate {
                    area_id: area.map(Some),
                    hidden_by: hidden.then(|| Some("integration".to_owned())),
                    ..Default::default()
                };
                if let Err(e) = entities.update(&entry.entity_id, upd) {
                    tracing::debug!(entity_id = %entry.entity_id, "couldn't set a mirrored entity's room: {e}");
                }
            }
        }
        Some(entry.entity_id)
    }

    fn area(&self, ha_area: &str, dir: &Directory) -> Option<String> {
        let name = dir.areas.get(ha_area)?;
        self.runewatt.registries.areas.get_or_create(name).ok().map(|a| a.area_id)
    }

    fn device(&self, d: &HaDevice, dir: &Directory) -> Option<String> {
        let info = DeviceInfo {
            identifiers: vec![(PLATFORM.into(), d.id.clone())],
            name: d.name_by_user.clone().or_else(|| d.name.clone()),
            manufacturer: d.manufacturer.clone(),
            model: d.model.clone(),
            model_id: d.model_id.clone(),
            sw_version: d.sw_version.clone(),
            hw_version: d.hw_version.clone(),
            serial_number: d.serial_number.clone(),
            suggested_area_id: d.area_id.as_deref().and_then(|a| self.area(a, dir)),
            ..Default::default()
        };
        match self.runewatt.registries.devices.get_or_create(info) {
            Ok(dev) => Some(dev.id),
            Err(e) => {
                tracing::debug!("couldn't mirror a Home Assistant device: {e}");
                None
            }
        }
    }

    fn runewatt_id(&self, ha_id: &str) -> Option<EntityId> {
        let domain = ha_id.split_once('.')?.0;
        self.runewatt.registries.entities.get_entity_id(domain, PLATFORM, ha_id)
    }

    fn ha_id(&self, id: &EntityId) -> Option<String> {
        self.runewatt.registries.entities.get(id).filter(|e| e.platform == PLATFORM).map(|e| e.unique_id)
    }

    fn mark_unavailable(&self, id: &EntityId) {
        if let Some(s) = self.runewatt.states.get(id)
            && s.state != "unavailable"
        {
            let _ =
                self.runewatt.states.set(id.clone(), "unavailable", s.attributes.clone(), SetStateOptions::default());
        }
    }

    /// Every mirrored entity becomes `unavailable` (connection lost or bridge stopped).
    fn go_offline(&self) {
        self.seen.lock().clear();
        for e in self.runewatt.registries.entities.list() {
            if e.platform == PLATFORM {
                self.mark_unavailable(&e.entity_id);
            }
        }
    }

    /// Offer the Home Assistant actions that match the owner's list and that Runewatt doesn't
    /// have itself. Returns how many are offered.
    fn sync_actions(&self, opts: &HaOptions, services: Option<&Value>) -> usize {
        let mut wanted: Vec<(String, String, ServiceDescription)> = Vec::new();
        let mut mine = self.actions.lock();
        if let Some(domains) = services.and_then(Value::as_object) {
            for (domain, svcs) in domains {
                let Some(svcs) = svcs.as_object() else { continue };
                for (service, desc) in svcs {
                    if !rules::offers_action(&opts.actions, domain, service) {
                        continue;
                    }
                    let ours = mine.iter().any(|(d, s, _)| d == domain && s == service);
                    if !ours && self.runewatt.services.has_service(domain, service) {
                        continue;
                    }
                    wanted.push((domain.clone(), service.clone(), describe(desc)));
                }
            }
        }
        let services_reg = &self.runewatt.services;
        mine.retain(|(d, s, h)| {
            let keep = wanted.iter().any(|(wd, ws, _)| wd == d && ws == s);
            if !keep {
                services_reg.remove_if(d, s, h);
            }
            keep
        });
        for (domain, service, desc) in wanted {
            let h = self.handler();
            match services_reg.register(&domain, &service, desc, h.clone()) {
                Ok(()) => {
                    mine.retain(|(d, s, _)| !(d == &domain && s == &service));
                    mine.push((domain, service, h));
                }
                Err(e) => tracing::debug!("couldn't offer {domain}.{service}: {e}"),
            }
        }
        mine.len()
    }

    fn drop_actions(&self) {
        for (d, s, h) in self.actions.lock().drain(..) {
            self.runewatt.services.remove_if(&d, &s, &h);
        }
    }

    fn handler(&self) -> ServiceHandler {
        let me = self.me.clone();
        Arc::new(move |call: ServiceCall| {
            let me = me.upgrade();
            async move {
                match me {
                    Some(b) => b.forward(call).await,
                    None => Err(ServiceError::Failed("the Home Assistant bridge stopped".into())),
                }
            }
            .boxed()
        })
    }

    /// Hand a call to Home Assistant, with mirrored entity ids turned back into its own.
    async fn forward(&self, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        let link =
            self.link.read().clone().ok_or_else(|| ServiceError::Failed("Home Assistant isn't connected".into()))?;
        let mut data = call.data.clone();
        for k in TARGET_KEYS {
            data.remove(k);
        }
        // A temperature to set, in Home Assistant's units.
        if let Some(ha) = *self.ha_unit.read() {
            units::native_call(&call.domain, &call.service, &mut data, self.home_unit(), ha, None);
        }
        let mut msg =
            json!({"type": "call_service", "domain": call.domain, "service": call.service, "service_data": data});
        if let Some(ids) = &call.entity_ids {
            let ha: Vec<String> = ids.iter().filter_map(|e| self.ha_id(e)).collect();
            if ha.is_empty() {
                return Err(ServiceError::Validation(format!(
                    "{}.{} runs on Home Assistant, and none of the targeted entities come from it",
                    call.domain, call.service
                )));
            }
            msg["target"] = json!({"entity_id": ha});
        }
        if call.return_response {
            msg["return_response"] = json!(true);
        }
        match link.call(msg).await {
            Ok(r) => Ok(if call.return_response { r.get("response").cloned().filter(Value::is_object) } else { None }),
            Err(LinkError::Remote { code, message })
                if matches!(code.as_str(), "service_validation_error" | "invalid_format" | "not_found") =>
            {
                Err(ServiceError::Validation(format!("Home Assistant: {message}")))
            }
            Err(e) => Err(ServiceError::Failed(format!("Home Assistant: {e}"))),
        }
    }
}

/// A Home Assistant `get_services` entry as a Runewatt service description.
fn describe(v: &Value) -> ServiceDescription {
    let supports_response = match v["response"]["optional"].as_bool() {
        None => SupportsResponse::None,
        Some(true) => SupportsResponse::Optional,
        Some(false) => SupportsResponse::Only,
    };
    ServiceDescription {
        name: v["name"].as_str().map(str::to_owned),
        description: v["description"]
            .as_str()
            .map(|d| format!("{d} (runs on Home Assistant)"))
            .or_else(|| Some("Runs on Home Assistant".into())),
        fields: v["fields"].as_object().cloned().unwrap_or_default(),
        target: v.get("target").filter(|t| !t.is_null()).cloned(),
        supports_response,
    }
}

/// Home Assistant's registries. Reading them needs an admin token; without them entities are
/// mirrored without devices and rooms.
async fn fetch_directory(link: &Link) -> Directory {
    let mut dir = Directory::default();
    let list = |ty: &'static str| {
        let link = link.clone();
        async move {
            match link.call(json!({"type": ty})).await {
                Ok(Value::Array(a)) => a,
                Ok(_) => vec![],
                Err(e) => {
                    tracing::info!("Home Assistant bridge: {ty} isn't available ({e}); mirroring without it");
                    vec![]
                }
            }
        }
    };
    let (ents, devs, areas) = tokio::join!(
        list("config/entity_registry/list"),
        list("config/device_registry/list"),
        list("config/area_registry/list")
    );
    for v in ents {
        if let Ok(e) = serde_json::from_value::<HaEntity>(v) {
            dir.entities.insert(e.entity_id.clone(), e);
        }
    }
    for v in devs {
        if let Ok(d) = serde_json::from_value::<HaDevice>(v) {
            dir.devices.insert(d.id.clone(), d);
        }
    }
    for v in areas {
        if let Ok(a) = serde_json::from_value::<HaArea>(v) {
            dir.areas.insert(a.area_id, a.name);
        }
    }
    dir
}

/// `runewatt/ha_bridge/*`: the connection's status, and reconnecting now (admin only).
pub struct HaBridgeExt(pub Arc<HaBridge>);

impl WsExtension for HaBridgeExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "runewatt/ha_bridge/status",
                Need::Admin,
                "The Home Assistant bridge: connected or not, why, and how much it mirrors",
            ),
            WsCommandSpec::new(
                "runewatt/ha_bridge/reconnect",
                Need::Admin,
                "Connect to Home Assistant again now instead of waiting to retry",
            ),
        ]
    }

    fn command(&self, ty: &str, _req: WsRequest) -> Option<WsFuture> {
        let b = self.0.clone();
        match ty {
            "runewatt/ha_bridge/status" => Some(async move { Ok::<_, WsError>(b.status_json()) }.boxed()),
            "runewatt/ha_bridge/reconnect" => Some(
                async move {
                    b.reconnect();
                    Ok(b.status_json())
                }
                .boxed(),
            ),
            _ => None,
        }
    }
}
