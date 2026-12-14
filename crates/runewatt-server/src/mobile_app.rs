//! Home Assistant's phone apps (`mobile_app`, docs/mobile-app.md).
//!
//! The apps sign in the way they do with Home Assistant (`runewatt_api::login`), then:
//!
//! 1. `POST /api/mobile_app/registrations` registers the phone for the signed-in account and
//!    answers with a `webhook_id`. The phone becomes a device, with a `device_tracker` for where
//!    it is.
//! 2. Everything after that is `POST /api/webhook/{webhook_id}` with `{type, data}`:
//!    `register_sensor` and `update_sensor_states` (battery, steps, Wi-Fi, ... as `sensor` and
//!    `binary_sensor` entities), `update_location`, `get_config`, `get_zones`,
//!    `render_template`, `call_service`, `fire_event`, `scan_tag` and `update_registration`.
//!
//! A phone acts as the session it registered with: what it may call, fire or read is what that
//! account may, and signing the phone out (or removing the account) stops its webhook. The
//! webhook id is the secret, as in Home Assistant; payload encryption isn't offered, so use
//! HTTPS for anything beyond the home network (docs/remote-access.md).
//!
//! Each phone gets `notify.mobile_app_<phone>`. A notification goes over the app's own
//! connection to the home when it has one open (`mobile_app/push_notification_channel`, with
//! `mobile_app/push_notification_confirm` when the app confirms what it got), and otherwise
//! through Home Assistant's push relay, the address the app registered with. No other push
//! address is ever posted to, so a phone can't make the server call into the network.
//!
//! Registrations are kept in `<config>/.storage/runewatt.mobile_app`; the last sensor values
//! and location come back after a restart from the saved states (restore.rs).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use chrono::Utc;
use parking_lot::Mutex;
use runewatt_api::activity::ActivityLog;
use runewatt_api::auth::{AuthStore, Principal};
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_api::{Authed, rest::check_service_call};
use runewatt_automation::eval::distance_m;
use runewatt_automation::template::{Reader, Renderer};
use runewatt_core::entity_id::slugify;
use runewatt_core::event::event_types::STATE_CHANGED;
use runewatt_core::registry::{DeviceInfo, EntityRegistration};
use runewatt_core::storage::Store;
use runewatt_core::{
    EntityId, Runewatt, ServiceCall, ServiceDescription, ServiceError, SetStateOptions, State, SupportsResponse, units,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

const STORE_KEY: &str = "runewatt.mobile_app";
pub const DOMAIN: &str = "mobile_app";
/// Phones one account can register, and sensors one phone can have.
const MAX_PER_USER: usize = 20;
const MAX_SENSORS: usize = 300;
/// Largest webhook body: a phone sends all its sensors at once.
pub const MAX_BODY: usize = 256 << 10;
/// A sensor's own attributes, as JSON.
const MAX_ATTR_BYTES: usize = 8 << 10;
const MAX_TEXT: usize = 255;
/// Webhook calls per phone in each window (registering every sensor comes in a burst).
const WINDOW: Duration = Duration::from_secs(10);
const MAX_PER_WINDOW: u32 = 300;
/// Removed phones answer 410 Gone, so the app knows to register again; this many are remembered.
const MAX_REMOVED: usize = 200;
/// Notify action names remembered after their phones are gone ([`Data::given`]).
const MAX_GIVEN: usize = 2000;
/// The only push relay notifications are sent through: Home Assistant's, which the apps register
/// with.
const RELAY_HOST: &str = "mobile-apps.home-assistant.io";
/// How long the relay has to answer, and how long an app has to confirm a notification it got
/// over its own connection before it goes through the relay instead.
const RELAY_TIMEOUT: Duration = Duration::from_secs(10);
const CONFIRM_WAIT: Duration = Duration::from_secs(10);
const MAX_MESSAGE: usize = 4096;
const MAX_DATA_BYTES: usize = 4 << 10;

/// A sensor the phone registered.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Sensor {
    /// `sensor` or `binary_sensor`.
    kind: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entity_category: Option<String>,
}

/// One registered phone.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Registration {
    webhook_id: String,
    user_id: String,
    /// The session it registered with; it acts as that session, and stops with it.
    token_id: String,
    #[serde(default)]
    device_id: Option<String>,
    app_id: String,
    app_name: String,
    app_version: String,
    device_name: String,
    manufacturer: String,
    model: String,
    os_name: String,
    #[serde(default)]
    os_version: Option<String>,
    #[serde(default)]
    app_data: Map<String, Value>,
    created: String,
    #[serde(default)]
    sensors: BTreeMap<String, Sensor>,
    /// Its `notify.<service>` action, named once when it's first registered and kept until it's
    /// removed. Renaming the phone, or another phone of the same name, never moves it (v0.4
    /// review: a name recomputed in registration order could pass to another account's phone).
    #[serde(default)]
    service: Option<String>,
}

impl Registration {
    /// What entities' unique ids start with: the phone's own id, so registering it again (a
    /// reinstall) keeps its entity ids.
    fn key(&self) -> &str {
        self.device_id.as_deref().filter(|d| !d.is_empty()).unwrap_or(&self.webhook_id)
    }

    /// What the app is told about its registration (Home Assistant's `safe_registration`).
    fn public(&self) -> Value {
        json!({
            "app_data": self.app_data,
            "app_id": self.app_id,
            "app_name": self.app_name,
            "app_version": self.app_version,
            "device_name": self.device_name,
            "manufacturer": self.manufacturer,
            "model": self.model,
            "os_name": self.os_name,
            "os_version": self.os_version,
            "supports_encryption": false,
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    registrations: Vec<Registration>,
    #[serde(default)]
    removed: Vec<String>,
    /// Each notify action name ever given, and the account it went to. Removing a phone frees
    /// its name for that account's phones only: given to another account's, an automation
    /// written for `notify.mobile_app_sams_pixel` would send to a stranger (v0.4 review).
    #[serde(default)]
    given: BTreeMap<String, String>,
}

impl Data {
    fn snapshot(&self) -> Data {
        Data { registrations: self.registrations.clone(), removed: self.removed.clone(), given: self.given.clone() }
    }
}

/// An answer to the app: a status and a JSON body.
type Answer = (StatusCode, Value);

fn error(code: &str, message: impl Into<String>, status: StatusCode) -> Answer {
    (status, json!({"success": false, "error": {"code": code, "message": message.into()}}))
}

fn invalid(message: impl Into<String>) -> Answer {
    error("invalid_format", message, StatusCode::BAD_REQUEST)
}

fn ok(v: Value) -> Answer {
    (StatusCode::OK, v)
}

/// Text from the app, trimmed and capped; `None` for anything else or empty.
fn text(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    (!s.is_empty()).then(|| s.chars().take(MAX_TEXT).collect())
}

fn need_text(m: &Map<String, Value>, k: &str) -> Result<String, Answer> {
    text(m.get(k)).ok_or_else(|| invalid(format!("{k} is required")))
}

/// A sensor's state as Home Assistant writes it.
fn state_text(kind: &str, v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "unknown".into(),
        Some(Value::Bool(b)) if kind == "binary_sensor" => (if *b { "on" } else { "off" }).into(),
        Some(Value::Bool(b)) => (if *b { "True" } else { "False" }).into(),
        Some(Value::String(s)) => s.chars().take(255).collect(),
        Some(other) => other.to_string(),
    }
}

/// Calls per webhook in the current window.
#[derive(Default)]
struct Limiter(Mutex<HashMap<String, (Instant, u32)>>);

impl Limiter {
    fn allow(&self, id: &str) -> bool {
        let now = Instant::now();
        let mut m = self.0.lock();
        if m.len() > 1024 {
            m.retain(|_, (t, _)| now.duration_since(*t) < WINDOW);
        }
        let e = m.entry(id.to_owned()).or_insert((now, 0));
        if now.duration_since(e.0) >= WINDOW {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1 <= MAX_PER_WINDOW
    }
}

/// The phones registered with this home.
pub struct MobileApps {
    runewatt: Runewatt,
    auth: Arc<AuthStore>,
    activity: Arc<ActivityLog>,
    store: Option<Store>,
    data: Mutex<Data>,
    limiter: Limiter,
    /// Apps' own connections for notifications, by webhook id.
    channels: Mutex<HashMap<String, Channel>>,
    next_channel: AtomicU64,
    /// Notifications sent over an app's connection, waiting for it to say it got them.
    confirms: Mutex<HashMap<String, oneshot::Sender<()>>>,
    /// The notify action each phone has, by webhook id.
    services: Mutex<HashMap<String, String>>,
    client: reqwest::Client,
    me: Weak<MobileApps>,
    /// A new phone's tracker joins its account's person (person.rs).
    people: OnceLock<Arc<crate::person::People>>,
}

/// An app's open connection for notifications.
#[derive(Clone)]
struct Channel {
    id: u64,
    sink: EventSink,
    /// The app says when it got one (`mobile_app/push_notification_confirm`).
    confirm: bool,
}

impl MobileApps {
    /// Read the registrations kept in `config_dir` and put each phone's entities back up with
    /// their last values.
    pub fn load(
        runewatt: Runewatt,
        auth: Arc<AuthStore>,
        activity: Arc<ActivityLog>,
        config_dir: Option<&Path>,
    ) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let data = match store.as_ref().map(Store::load_or_default::<Data>) {
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                tracing::error!("phone registrations unreadable; phones will need to be added again: {e}");
                Data::default()
            }
            None => Data::default(),
        };
        runewatt.add_component(DOMAIN);
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(RELAY_TIMEOUT)
            .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        let me = Arc::new_cyclic(|me| Self {
            runewatt,
            auth,
            activity,
            store,
            data: Mutex::new(data),
            limiter: Limiter::default(),
            channels: Mutex::new(HashMap::new()),
            next_channel: AtomicU64::new(1),
            confirms: Mutex::new(HashMap::new()),
            services: Mutex::new(HashMap::new()),
            client,
            me: me.clone(),
            people: OnceLock::new(),
        });
        let saved = config_dir.map(crate::restore::saved).unwrap_or_default();
        let regs = me.data.lock().registrations.clone();
        for r in &regs {
            me.restore(r, &saved);
        }
        me.sync_services();
        me
    }

    fn save(&self, d: &Data) {
        if let Some(s) = &self.store
            && let Err(e) = s.save(d)
        {
            tracing::error!("couldn't save phone registrations: {e}");
        }
    }

    /// The phone's entities with their last values, or `unknown` for ones never seen.
    fn restore(&self, r: &Registration, saved: &HashMap<EntityId, State>) {
        let Some(device) = self.device(r) else { return };
        if let Some(id) = self.tracker(r, &device) {
            let last = saved.get(&id).filter(|s| s.state != "unavailable");
            let (state, attrs) = match last {
                Some(s) => (s.state.clone(), s.attributes.clone()),
                None => ("unknown".to_owned(), self.tracker_attrs(r, Map::new())),
            };
            self.set(&id, state, attrs, None);
        }
        for (uid, s) in &r.sensors {
            let Some(id) = self.sensor_entity(r, &device, uid, s) else { continue };
            let last = saved.get(&id).filter(|s| s.state != "unavailable");
            let extra = last.map(|l| own_attrs(&l.attributes)).unwrap_or_default();
            let state = last.map_or_else(|| "unknown".to_owned(), |l| l.state.clone());
            self.publish_sensor(r, s, &id, &state, extra, None);
        }
    }

    fn set(&self, id: &EntityId, state: String, attrs: Map<String, Value>, ctx: Option<runewatt_core::Context>) {
        let opts = SetStateOptions { context: ctx, ..Default::default() };
        if let Err(e) = self.runewatt.states.set(id.clone(), state, attrs, opts) {
            tracing::debug!(entity = %id, "couldn't set a phone's state: {e}");
        }
    }

    // ---------- registry ----------

    fn device(&self, r: &Registration) -> Option<String> {
        let info = DeviceInfo {
            identifiers: vec![(DOMAIN.into(), r.key().to_owned())],
            name: Some(r.device_name.clone()),
            manufacturer: Some(r.manufacturer.clone()),
            model: Some(r.model.clone()),
            sw_version: r.os_version.clone(),
            ..Default::default()
        };
        match self.runewatt.registries.devices.get_or_create(info) {
            Ok(d) => Some(d.id),
            Err(e) => {
                tracing::warn!(phone = %r.device_name, "couldn't add the phone as a device: {e}");
                None
            }
        }
    }

    fn tracker(&self, r: &Registration, device: &str) -> Option<EntityId> {
        let reg = EntityRegistration {
            domain: "device_tracker".into(),
            platform: DOMAIN.into(),
            unique_id: r.key().to_owned(),
            suggested_object_id: Some(slugify(&r.device_name)),
            original_name: Some(r.device_name.clone()),
            original_icon: Some("mdi:cellphone".into()),
            device_id: Some(device.to_owned()),
            ..Default::default()
        };
        self.runewatt.register_entity(reg).map(|e| e.entity_id).map_err(|e| tracing::warn!("phone tracker: {e}")).ok()
    }

    /// The sensor's name without the phone's name in front (older apps send "Pixel 8 Battery Level").
    fn sensor_name(r: &Registration, s: &Sensor) -> String {
        let n = s.name.trim();
        let short = n
            .get(..r.device_name.len())
            .filter(|p| p.eq_ignore_ascii_case(&r.device_name))
            .map_or(n, |_| n[r.device_name.len()..].trim());
        if short.is_empty() { n.to_owned() } else { short.to_owned() }
    }

    fn sensor_entity(&self, r: &Registration, device: &str, uid: &str, s: &Sensor) -> Option<EntityId> {
        let name = format!("{} {}", r.device_name, Self::sensor_name(r, s));
        let reg = EntityRegistration {
            domain: s.kind.clone(),
            platform: DOMAIN.into(),
            unique_id: format!("{}_{uid}", r.key()),
            suggested_object_id: Some(slugify(&name)),
            original_name: Some(name),
            original_icon: s.icon.clone(),
            original_device_class: s.device_class.clone(),
            device_id: Some(device.to_owned()),
            entity_category: s.entity_category.clone(),
            unit_of_measurement: s.unit.clone(),
            ..Default::default()
        };
        self.runewatt.register_entity(reg).map(|e| e.entity_id).map_err(|e| tracing::warn!("phone sensor: {e}")).ok()
    }

    fn sensor_id(&self, r: &Registration, uid: &str, kind: &str) -> Option<EntityId> {
        self.runewatt.registries.entities.get_entity_id(kind, DOMAIN, &format!("{}_{uid}", r.key()))
    }

    fn publish_sensor(
        &self,
        r: &Registration,
        s: &Sensor,
        id: &EntityId,
        state: &str,
        extra: Map<String, Value>,
        ctx: Option<runewatt_core::Context>,
    ) {
        let mut a = extra;
        a.insert("friendly_name".into(), json!(format!("{} {}", r.device_name, Self::sensor_name(r, s))));
        for (k, v) in [
            ("icon", &s.icon),
            ("device_class", &s.device_class),
            ("unit_of_measurement", &s.unit),
            ("state_class", &s.state_class),
        ] {
            if let Some(v) = v {
                a.insert(k.into(), json!(v));
            }
        }
        // A phone's battery temperature, in the home's units like every other.
        let home = units::temperature_unit(&self.runewatt.config.read().unit_system);
        let (state, a) = units::to_home_units(id.domain(), state.to_owned(), a, home);
        self.set(id, state, a, ctx);
    }

    fn tracker_attrs(&self, r: &Registration, mut a: Map<String, Value>) -> Map<String, Value> {
        a.insert("source_type".into(), json!("gps"));
        a.insert("friendly_name".into(), json!(r.device_name));
        a.insert("icon".into(), json!("mdi:cellphone"));
        a
    }

    // ---------- registering ----------

    /// `POST /api/mobile_app/registrations`.
    /// Whether `p` may add a phone, and so whether a phone acting as `p` may keep working.
    fn may_register(p: &Principal) -> bool {
        !p.scopes.is_share() && !p.user.system_generated && p.is_the_person()
    }

    fn register(&self, p: &Principal, body: &Value) -> Answer {
        if p.scopes.is_share() || p.user.system_generated {
            return error("unauthorized", "Only an account can register a phone", StatusCode::UNAUTHORIZED);
        }
        if !p.is_the_person() {
            return error(
                "forbidden",
                "Add a phone by signing in to Runewatt in Home Assistant's app, not with a token",
                StatusCode::FORBIDDEN,
            );
        }
        let Some(m) = body.as_object() else { return invalid("the body must be a JSON object") };
        let field = |k: &str| need_text(m, k);
        let r = (|| -> Result<Registration, Answer> {
            Ok(Registration {
                webhook_id: hex::encode(rand::random::<[u8; 32]>()),
                user_id: p.user.id.clone(),
                token_id: p.token_id.clone(),
                device_id: text(m.get("device_id")),
                app_id: field("app_id")?,
                app_name: field("app_name")?,
                app_version: field("app_version")?,
                device_name: field("device_name")?,
                manufacturer: field("manufacturer")?,
                model: field("model")?,
                os_name: field("os_name")?,
                os_version: text(m.get("os_version")),
                app_data: m.get("app_data").and_then(Value::as_object).cloned().unwrap_or_default(),
                created: runewatt_core::time::isoformat(&Utc::now()),
                sensors: BTreeMap::new(),
                service: None,
            })
        })();
        let mut r = match r {
            Ok(r) => r,
            Err(e) => return e,
        };
        if serde_json::to_vec(&r.app_data).map_or(true, |b| b.len() > MAX_ATTR_BYTES) {
            return invalid("app_data is too big");
        }
        let mut d = self.data.lock();
        // The same phone again (a reinstall, or signing in again): it replaces the old one and
        // keeps its sensors and entity ids.
        let same = r.device_id.as_ref().and_then(|dev| {
            d.registrations.iter().position(|o| o.user_id == r.user_id && o.device_id.as_ref() == Some(dev))
        });
        let others = d.registrations.iter().filter(|o| o.user_id == r.user_id).count() - usize::from(same.is_some());
        if others >= MAX_PER_USER {
            return error(
                "too_many",
                format!("An account can register at most {MAX_PER_USER} phones"),
                StatusCode::BAD_REQUEST,
            );
        }
        if let Some(i) = same {
            let old = d.registrations.remove(i);
            r.sensors = old.sensors;
            // The same phone keeps its notify action.
            r.service = old.service;
            remember_removed(&mut d, old.webhook_id);
        }
        let Some(device) = self.device(&r) else {
            return error("registry", "Couldn't add the phone as a device", StatusCode::INTERNAL_SERVER_ERROR);
        };
        let tracker = self.tracker(&r, &device);
        if let Some(id) = &tracker
            && self.runewatt.states.get(id).is_none()
        {
            let attrs = self.tracker_attrs(&r, Map::new());
            self.set(id, "unknown".into(), attrs, None);
        }
        tracing::info!(phone = %r.device_name, app = %r.app_name, user = %r.user_id, "registered a phone");
        let answer = json!({"webhook_id": r.webhook_id, "secret": null, "cloudhook_url": null, "remote_ui_url": null});
        let user = r.user_id.clone();
        d.registrations.push(r);
        self.save(&d);
        drop(d);
        if let (Some(id), Some(people), None) = (&tracker, self.people.get(), same) {
            people.add_tracker(&user, id);
        }
        self.sync_services();
        (StatusCode::CREATED, answer)
    }

    // ---------- the webhook ----------

    /// Is this one of the phones' webhooks (or a removed one's)?
    pub fn owns(&self, webhook_id: &str) -> bool {
        let d = self.data.lock();
        d.registrations.iter().any(|r| r.webhook_id == webhook_id) || d.removed.iter().any(|w| w == webhook_id)
    }

    /// A call to a phone's webhook.
    pub async fn webhook(&self, webhook_id: &str, body: &[u8]) -> Response {
        let (status, v) = self.webhook_answer(webhook_id, body).await;
        if status == StatusCode::GONE {
            return status.into_response();
        }
        (status, Json(v)).into_response()
    }

    async fn webhook_answer(&self, webhook_id: &str, body: &[u8]) -> Answer {
        if !self.limiter.allow(webhook_id) {
            return error("too_many_requests", "Too many calls; try again shortly", StatusCode::TOO_MANY_REQUESTS);
        }
        let reg = self.data.lock().registrations.iter().find(|r| r.webhook_id == webhook_id).cloned();
        let gone = (StatusCode::GONE, Value::Null);
        let Some(reg) = reg else { return gone };
        // Signed out, or the account removed: the phone has to sign in and register again.
        let Some(p) = self.auth.principal_by_token_id(&reg.token_id).filter(|p| p.user.id == reg.user_id) else {
            tracing::info!(phone = %reg.device_name, "a phone whose session has ended called its webhook");
            return gone;
        };
        // Added with a token, before only signing in could add a phone (v0.4 review): it signs
        // in and registers again, like any other phone.
        if !Self::may_register(&p) {
            tracing::info!(phone = %reg.device_name, "a phone added with a token has to sign in again");
            return gone;
        }
        let Ok(msg) = serde_json::from_slice::<Value>(body) else { return invalid("the body must be JSON") };
        let ty = msg.get("type").and_then(Value::as_str).unwrap_or("");
        if msg.get("encrypted").and_then(Value::as_bool) == Some(true) {
            return error(
                "encryption_not_available",
                "Encryption isn't available; send it unencrypted",
                StatusCode::BAD_REQUEST,
            );
        }
        let data = msg.get("data").cloned().unwrap_or(Value::Null);
        match ty {
            "register_sensor" => self.register_sensor(&reg, &data),
            "update_sensor_states" => self.update_sensors(&reg, &p, &data),
            "update_location" => self.update_location(&reg, &p, &data),
            "update_registration" => self.update_registration(&reg, &data),
            "get_config" => ok(self.config_for(&reg)),
            "get_zones" => ok(Value::Array(self.zones().iter().map(|z| json!(&**z)).collect())),
            "render_template" => self.render_templates(&p, &data),
            "call_service" => self.call_service(&p, &data).await,
            "fire_event" => self.fire_event(&p, &data),
            "scan_tag" => self.scan_tag(&reg, &p, &data),
            "enable_encryption" => {
                error("encryption_not_available", "Encryption isn't available", StatusCode::NOT_FOUND)
            }
            other => invalid(format!("{other:?} isn't a command Runewatt knows")),
        }
    }

    fn register_sensor(&self, reg: &Registration, data: &Value) -> Answer {
        let Some(m) = data.as_object() else { return invalid("data must be an object") };
        let kind = m.get("type").and_then(Value::as_str).unwrap_or("sensor");
        if !matches!(kind, "sensor" | "binary_sensor") {
            return invalid("type must be sensor or binary_sensor");
        }
        let uid = match need_text(m, "unique_id") {
            Ok(u) if u.len() <= 128 => u,
            Ok(_) => return invalid("unique_id is too long"),
            Err(e) => return e,
        };
        let name = text(m.get("name")).unwrap_or_else(|| uid.clone());
        let category = text(m.get("entity_category")).filter(|c| matches!(c.as_str(), "config" | "diagnostic"));
        let s = Sensor {
            kind: kind.to_owned(),
            name,
            device_class: text(m.get("device_class")),
            unit: text(m.get("unit_of_measurement")),
            icon: text(m.get("icon")),
            state_class: text(m.get("state_class")),
            entity_category: category,
        };
        {
            let mut d = self.data.lock();
            let Some(r) = d.registrations.iter_mut().find(|r| r.webhook_id == reg.webhook_id) else {
                return (StatusCode::GONE, Value::Null);
            };
            if !r.sensors.contains_key(&uid) && r.sensors.len() >= MAX_SENSORS {
                return error(
                    "too_many",
                    format!("A phone can have at most {MAX_SENSORS} sensors"),
                    StatusCode::BAD_REQUEST,
                );
            }
            if r.sensors.get(&uid) != Some(&s) {
                r.sensors.insert(uid.clone(), s.clone());
                let snapshot = d.snapshot();
                drop(d);
                self.save(&snapshot);
            }
        }
        let Some(device) = self.device(reg) else {
            return error("registry", "Couldn't add the phone as a device", StatusCode::INTERNAL_SERVER_ERROR);
        };
        let first = self.sensor_id(reg, &uid, kind).is_none();
        let Some(id) = self.sensor_entity(reg, &device, &uid, &s) else {
            return error("registry", "Couldn't add the sensor", StatusCode::INTERNAL_SERVER_ERROR);
        };
        if first && m.get("disabled").and_then(Value::as_bool) == Some(true) {
            let upd = runewatt_core::registry::EntityUpdate {
                disabled_by: Some(Some("integration".into())),
                ..Default::default()
            };
            let _ = self.runewatt.registries.entities.update(&id, upd);
        }
        let extra = sensor_attrs(m.get("attributes"));
        let state = state_text(kind, m.get("state"));
        self.publish_sensor(reg, &s, &id, &state, extra, None);
        (StatusCode::CREATED, json!({"success": true}))
    }

    fn update_sensors(&self, reg: &Registration, p: &Principal, data: &Value) -> Answer {
        let Some(list) = data.as_array() else { return invalid("data must be a list of sensors") };
        // The registration as it is now: sensors registered a moment ago included.
        let reg = self.data.lock().registrations.iter().find(|r| r.webhook_id == reg.webhook_id).cloned();
        let Some(reg) = reg else { return (StatusCode::GONE, Value::Null) };
        let ctx = self.activity.context(p);
        let mut out = Map::new();
        for item in list.iter().take(MAX_SENSORS) {
            let Some(uid) = text(item.get("unique_id")) else { continue };
            let Some(s) = reg.sensors.get(&uid) else {
                out.insert(uid, json!({"success": false, "error": {"code": "not_registered", "message": "Register the sensor first"}}));
                continue;
            };
            let Some(id) = self.sensor_id(&reg, &uid, &s.kind) else {
                out.insert(uid, json!({"success": false, "error": {"code": "not_registered", "message": "Register the sensor first"}}));
                continue;
            };
            if self.runewatt.registries.entities.get(&id).is_some_and(|e| e.disabled_by.is_some()) {
                out.insert(uid, json!({"success": true, "is_disabled": true}));
                continue;
            }
            let mut s = s.clone();
            if let Some(icon) = text(item.get("icon")) {
                s.icon = Some(icon);
            }
            let state = state_text(&s.kind, item.get("state"));
            self.publish_sensor(&reg, &s, &id, &state, sensor_attrs(item.get("attributes")), Some(ctx.clone()));
            out.insert(uid, json!({"success": true}));
        }
        ok(Value::Object(out))
    }

    fn update_location(&self, reg: &Registration, p: &Principal, data: &Value) -> Answer {
        let Some(m) = data.as_object() else { return invalid("data must be an object") };
        let num = |k: &str| m.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
        let gps =
            m.get("gps").and_then(Value::as_array).and_then(|g| Some((g.first()?.as_f64()?, g.get(1)?.as_f64()?)));
        let mut a = Map::new();
        let accuracy = num("gps_accuracy").unwrap_or(0.0).max(0.0);
        if let Some((lat, lon)) = gps {
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                return invalid("gps must be a latitude and a longitude");
            }
            a.insert("latitude".into(), json!(lat));
            a.insert("longitude".into(), json!(lon));
            a.insert("gps_accuracy".into(), json!(accuracy));
        }
        for (from, to) in [
            ("battery", "battery_level"),
            ("altitude", "altitude"),
            ("course", "course"),
            ("speed", "speed"),
            ("vertical_accuracy", "vertical_accuracy"),
        ] {
            if let Some(v) = num(from) {
                a.insert(to.into(), json!(v));
            }
        }
        let state = match (text(m.get("location_name")), gps) {
            (Some(name), _) => name,
            (None, Some((lat, lon))) => self.zone_at(lat, lon, accuracy),
            (None, None) => return invalid("gps or location_name is required"),
        };
        let Some(device) = self.device(reg) else { return ok(json!({})) };
        if let Some(id) = self.tracker(reg, &device) {
            let attrs = self.tracker_attrs(reg, a);
            self.set(&id, state, attrs, Some(self.activity.context(p)));
        }
        ok(json!({}))
    }

    /// Zones in the home: `zone.*` states with a position and a radius.
    fn zones(&self) -> Vec<Arc<State>> {
        self.runewatt
            .states
            .all_in_domain("zone")
            .into_iter()
            .filter(|z| z.attributes.get("latitude").is_some_and(Value::is_number))
            .collect()
    }

    /// Where a phone is: `home`, a zone's name, or `not_home`, as Home Assistant decides it (the
    /// nearest zone it's in, the smaller one when two are as near).
    fn zone_at(&self, lat: f64, lon: f64, accuracy: f64) -> String {
        let mut best: Option<(f64, f64, Arc<State>)> = None;
        for z in self.zones() {
            if z.attributes.get("passive").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let f = |k: &str| z.attributes.get(k).and_then(Value::as_f64);
            let (Some(zlat), Some(zlon)) = (f("latitude"), f("longitude")) else { continue };
            let radius = f("radius").unwrap_or(100.0);
            let dist = distance_m(lat, lon, zlat, zlon);
            if dist - radius >= accuracy {
                continue;
            }
            let better = best.as_ref().is_none_or(|(bd, br, _)| dist < *bd || (dist == *bd && radius < *br));
            if better {
                best = Some((dist, radius, z));
            }
        }
        match best {
            Some((_, _, z)) if z.entity_id.as_str() == crate::zone::HOME_ZONE => "home".into(),
            Some((_, _, z)) => z
                .attributes
                .get("friendly_name")
                .and_then(Value::as_str)
                .map_or_else(|| z.entity_id.object_id().to_owned(), str::to_owned),
            None => "not_home".into(),
        }
    }

    fn update_registration(&self, reg: &Registration, data: &Value) -> Answer {
        let Some(m) = data.as_object() else { return invalid("data must be an object") };
        let mut d = self.data.lock();
        let Some(r) = d.registrations.iter_mut().find(|r| r.webhook_id == reg.webhook_id) else {
            return (StatusCode::GONE, Value::Null);
        };
        if let Some(a) = m.get("app_data").and_then(Value::as_object) {
            if serde_json::to_vec(a).map_or(true, |b| b.len() > MAX_ATTR_BYTES) {
                return invalid("app_data is too big");
            }
            r.app_data = a.clone();
        }
        for (k, slot) in [
            ("app_version", &mut r.app_version),
            ("device_name", &mut r.device_name),
            ("manufacturer", &mut r.manufacturer),
            ("model", &mut r.model),
        ] {
            if let Some(v) = text(m.get(k)) {
                *slot = v;
            }
        }
        if let Some(v) = text(m.get("os_version")) {
            r.os_version = Some(v);
        }
        let updated = r.clone();
        let snapshot = d.snapshot();
        drop(d);
        self.save(&snapshot);
        self.device(&updated);
        self.sync_services();
        ok(updated.public())
    }

    fn config_for(&self, reg: &Registration) -> Value {
        let mut c = self.runewatt.config_json();
        let mut entities = Map::new();
        for (uid, s) in &reg.sensors {
            if let Some(id) = self.sensor_id(reg, uid, &s.kind) {
                let disabled = self.runewatt.registries.entities.get(&id).is_some_and(|e| e.disabled_by.is_some());
                entities.insert(uid.clone(), json!({"disabled": disabled}));
            }
        }
        if let Some(m) = c.as_object_mut() {
            m.insert("theme_color".into(), json!("#5b6cff"));
            m.insert("entities".into(), Value::Object(entities));
        }
        c
    }

    fn render_templates(&self, p: &Principal, data: &Value) -> Answer {
        let Some(m) = data.as_object() else { return invalid("data must be an object of templates") };
        let tz = self.runewatt.config.read().time_zone.parse().unwrap_or(chrono_tz::UTC);
        let scopes = p.scopes.clone();
        let sees_registry = scopes.reads_registry() || scopes.reads_all_entities();
        let can_read: runewatt_automation::CanRead = Arc::new(move |id| scopes.can_read_entity(id));
        let mut out = Map::new();
        for (name, t) in m.iter().take(50) {
            let Some(src) = t.get("template").and_then(Value::as_str) else {
                out.insert(name.clone(), json!({"error": "template is required"}));
                continue;
            };
            let vars = t.get("variables").and_then(Value::as_object).cloned().unwrap_or_default();
            let reader =
                Reader::new(Some(self.runewatt.states.clone()), HashMap::new(), can_read.clone(), Utc::now(), tz)
                    .with_registries(self.runewatt.registries.clone(), sees_registry);
            let r = Renderer::new(reader, &vars).eval(src);
            out.insert(name.clone(), r.unwrap_or_else(|e| json!({"error": e})));
        }
        ok(Value::Object(out))
    }

    async fn call_service(&self, p: &Principal, data: &Value) -> Answer {
        let (Some(domain), Some(service)) = (text(data.get("domain")), text(data.get("service"))) else {
            return invalid("domain and service are required");
        };
        let service_data = data.get("service_data").and_then(Value::as_object).cloned().unwrap_or_default();
        if let Err(e) = check_service_call(&self.runewatt, &p.scopes, &domain, &service, &service_data, None) {
            return error(
                "unauthorized",
                format!("{e}: this account may not call {domain}.{service} on these targets"),
                StatusCode::UNAUTHORIZED,
            );
        }
        let ctx = self.activity.context(p);
        match self.runewatt.services.call(&domain, &service, service_data, None, ctx, false).await {
            Ok(_) => ok(json!({})),
            Err(e) => error("service_call_failed", e.to_string(), StatusCode::BAD_REQUEST),
        }
    }

    fn fire_event(&self, p: &Principal, data: &Value) -> Answer {
        let Some(ty) = text(data.get("event_type")).filter(|t| t.len() <= 64) else {
            return invalid("event_type is required");
        };
        if ty == STATE_CHANGED || ty == runewatt_core::device_triggers::EVENT || !p.scopes.can_fire(&ty) {
            return error("unauthorized", format!("This account may not fire {ty}"), StatusCode::UNAUTHORIZED);
        }
        let ev = data.get("event_data").and_then(Value::as_object).cloned().unwrap_or_default();
        self.runewatt.bus.fire(ty, Value::Object(ev), self.activity.context(p));
        ok(json!({}))
    }

    fn scan_tag(&self, reg: &Registration, p: &Principal, data: &Value) -> Answer {
        let Some(tag) = text(data.get("tag_id")) else { return invalid("tag_id is required") };
        let device = self.device(reg);
        self.runewatt.bus.fire("tag_scanned", json!({"tag_id": tag, "device_id": device}), self.activity.context(p));
        ok(json!({}))
    }

    // ---------- managing phones ----------

    /// The phones `user` registered, or everyone's for an admin.
    pub fn list(&self, user: &str, all: bool) -> Value {
        let d = self.data.lock();
        let phones: Vec<Value> = d
            .registrations
            .iter()
            .filter(|r| all || r.user_id == user)
            .map(|r| {
                let tracker = self.runewatt.registries.entities.get_entity_id("device_tracker", DOMAIN, r.key());
                json!({
                    "webhook_id": r.webhook_id,
                    "user_id": r.user_id,
                    "user_name": self.auth.user(&r.user_id).map(|u| u.name),
                    "mine": r.user_id == user,
                    "device_name": r.device_name,
                    "app_name": r.app_name,
                    "app_version": r.app_version,
                    "manufacturer": r.manufacturer,
                    "model": r.model,
                    "os_name": r.os_name,
                    "os_version": r.os_version,
                    "created": r.created,
                    "sensors": r.sensors.len(),
                    "device_tracker": tracker.map(|t| t.to_string()),
                    "signed_in": self.auth.principal_by_token_id(&r.token_id).is_some(),
                    "notify": self.services.lock().get(&r.webhook_id).map(|s| format!("notify.{s}")),
                })
            })
            .collect();
        Value::Array(phones)
    }

    /// Remove a phone: its registration, its entities and its device.
    pub fn remove(&self, webhook_id: &str, user: &str, admin: bool) -> Result<(), WsError> {
        let mut d = self.data.lock();
        let Some(i) = d.registrations.iter().position(|r| r.webhook_id == webhook_id && (admin || r.user_id == user))
        else {
            return Err(WsError::not_found("No such phone"));
        };
        let r = d.registrations.remove(i);
        remember_removed(&mut d, r.webhook_id.clone());
        let snapshot = d.snapshot();
        drop(d);
        self.save(&snapshot);
        let info = DeviceInfo { identifiers: vec![(DOMAIN.into(), r.key().to_owned())], ..Default::default() };
        let mut gone: HashSet<EntityId> = HashSet::new();
        if let Some(dev) = self.runewatt.registries.devices.find(&info) {
            for e in self.runewatt.registries.entities.entities_for_device(&dev.id) {
                if e.platform == DOMAIN {
                    gone.insert(e.entity_id);
                }
            }
            let _ = self.runewatt.registries.devices.remove(&dev.id);
        }
        for id in gone {
            let _ = self.runewatt.registries.entities.remove(&id);
            self.runewatt.states.remove(&id, None);
            if let Some(people) = self.people.get()
                && id.domain() == "device_tracker"
            {
                people.drop_tracker(&id);
            }
        }
        self.sync_services();
        tracing::info!(phone = %r.device_name, "removed a phone");
        Ok(())
    }

    /// Tie new phones' trackers to their accounts' people.
    pub fn set_people(&self, people: Arc<crate::person::People>) {
        let _ = self.people.set(people);
    }

    // ---------- notifications ----------

    /// Give each phone its `notify.mobile_app_<phone>` action, and take away removed phones'.
    fn sync_services(&self) {
        let mut d = self.data.lock();
        let data = &mut *d;
        if name_services(&mut data.registrations, &mut data.given) {
            self.save(&d);
        }
        let want: HashMap<String, String> =
            d.registrations.iter().filter_map(|r| Some((r.webhook_id.clone(), r.service.clone()?))).collect();
        drop(d);
        let mut have = self.services.lock();
        for (webhook, service) in have.clone() {
            if want.get(&webhook) != Some(&service) {
                self.runewatt.services.remove("notify", &service);
                have.remove(&webhook);
            }
        }
        for (webhook, service) in want {
            if have.contains_key(&webhook) {
                continue;
            }
            if self.register_notify(&webhook, &service) {
                have.insert(webhook, service);
            }
        }
    }

    fn register_notify(&self, webhook: &str, service: &str) -> bool {
        let fields = json!({
            "message": {"required": true, "selector": {"text": {"multiline": true}}, "description": "What it says", "example": "The garage door has been open for 10 minutes."},
            "title": {"selector": {"text": {}}, "description": "Its heading", "example": "Garage"},
            "data": {"selector": {"object": {}}, "description": "Home Assistant's notification options for the app: actions, image, url, tag, group, ...", "example": {"tag": "garage"}},
        });
        let desc = ServiceDescription {
            name: Some("Send a notification to a phone".into()),
            description: Some("Send a notification to Home Assistant's app on this phone (docs/mobile-app.md).".into()),
            fields: fields.as_object().cloned().unwrap_or_default(),
            supports_response: SupportsResponse::Optional,
            ..Default::default()
        };
        let (me, webhook) = (self.me.clone(), webhook.to_owned());
        let r = self.runewatt.services.register_fn("notify", service, desc, move |call: ServiceCall| {
            let (me, webhook) = (me.clone(), webhook.clone());
            async move {
                let me = me.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                let via = me.notify(&webhook, &call.data).await?;
                Ok(call.return_response.then(|| json!({"sent": via})))
            }
        });
        if let Err(e) = &r {
            tracing::warn!("couldn't offer notify.{service}: {e}");
        }
        r.is_ok()
    }

    /// Send a notification to a phone: over its own connection when it has one open, else
    /// through Home Assistant's push relay. Says which (`local` or `relay`).
    pub async fn notify(&self, webhook_id: &str, data: &Map<String, Value>) -> Result<&'static str, ServiceError> {
        let reg = self.data.lock().registrations.iter().find(|r| r.webhook_id == webhook_id).cloned();
        let reg = reg.ok_or_else(|| ServiceError::Failed("that phone was removed".into()))?;
        let payload = notification(data).map_err(ServiceError::Validation)?;
        let channel = self.channels.lock().get(webhook_id).cloned();
        if let Some(ch) = channel
            && self.send_local(webhook_id, &ch, payload.clone()).await
        {
            return Ok("local");
        }
        self.relay(&reg, payload).await.map(|()| "relay")
    }

    async fn send_local(&self, webhook_id: &str, ch: &Channel, payload: Map<String, Value>) -> bool {
        if !ch.confirm {
            if (ch.sink)(Value::Object(payload)) {
                return true;
            }
            self.close_channel(webhook_id, ch.id);
            return false;
        }
        let id = hex::encode(rand::random::<[u8; 12]>());
        let (tx, rx) = oneshot::channel();
        self.confirms.lock().insert(id.clone(), tx);
        let mut p = payload;
        p.insert("hass_confirm_id".into(), json!(id));
        let got = if (ch.sink)(Value::Object(p)) {
            matches!(tokio::time::timeout(CONFIRM_WAIT, rx).await, Ok(Ok(())))
        } else {
            self.close_channel(webhook_id, ch.id);
            false
        };
        self.confirms.lock().remove(&id);
        got
    }

    async fn relay(&self, reg: &Registration, payload: Map<String, Value>) -> Result<(), ServiceError> {
        let field = |k: &str| reg.app_data.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
        let (Some(url), Some(token)) = (field("push_url"), field("push_token")) else {
            return Err(ServiceError::Failed(format!(
                "{} can't get notifications: allow them in Home Assistant's app on it",
                reg.device_name
            )));
        };
        if !relay_allowed(url) {
            return Err(ServiceError::Failed(format!(
                "{} asked for notifications through {url}; Runewatt only sends through Home Assistant's push relay",
                reg.device_name
            )));
        }
        let body = serde_json::to_vec(&relay_body(reg, payload, token)).unwrap_or_default();
        let resp =
            self.client.post(url).header(reqwest::header::CONTENT_TYPE, "application/json").body(body).send().await;
        let resp =
            resp.map_err(|e| ServiceError::Failed(format!("couldn't reach Home Assistant's push relay: {e}")))?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let why = resp.bytes().await.ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let why = why.and_then(|v| v["errorMessage"].as_str().map(|s| s.chars().take(200).collect::<String>()));
        Err(ServiceError::Failed(if status.as_u16() == 429 {
            format!(
                "Home Assistant's push relay has sent {} all the notifications it allows today; with the app's \
                 own connection to the home on, they don't count",
                reg.device_name
            )
        } else {
            format!(
                "Home Assistant's push relay refused it ({status}){}",
                why.map(|w| format!(": {w}")).unwrap_or_default()
            )
        }))
    }

    /// An app opened its connection for notifications. Replaces an older one.
    fn open_channel(&self, webhook_id: &str, sink: EventSink, confirm: bool) -> u64 {
        let id = self.next_channel.fetch_add(1, Ordering::Relaxed);
        self.channels.lock().insert(webhook_id.to_owned(), Channel { id, sink, confirm });
        id
    }

    fn close_channel(&self, webhook_id: &str, id: u64) {
        let mut c = self.channels.lock();
        if c.get(webhook_id).is_some_and(|ch| ch.id == id) {
            c.remove(webhook_id);
        }
    }

    /// The app got a notification sent over its connection.
    fn confirm(&self, confirm_id: &str) -> bool {
        self.confirms.lock().remove(confirm_id).is_some_and(|tx| tx.send(()).is_ok())
    }

    /// The phone `webhook_id` names, if `user` registered it.
    fn owned_by(&self, webhook_id: &str, user: &str) -> bool {
        self.data.lock().registrations.iter().any(|r| r.webhook_id == webhook_id && r.user_id == user)
    }
}

/// A notification from a notify action's data, as the apps take it: `message`, and `title` and
/// `data` when given.
fn notification(data: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let message = match data.get("message") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err("a notification needs a message".into()),
    };
    if message.chars().count() > MAX_MESSAGE {
        return Err(format!("a message can be at most {MAX_MESSAGE} characters"));
    }
    let mut out = Map::new();
    out.insert("message".into(), json!(message));
    match data.get("title") {
        None | Some(Value::Null) => {}
        Some(Value::String(t)) if t.chars().count() <= MAX_TEXT => {
            out.insert("title".into(), json!(t));
        }
        Some(_) => return Err(format!("title must be text of at most {MAX_TEXT} characters")),
    }
    match data.get("data") {
        None | Some(Value::Null) => {}
        Some(Value::Object(d)) if serde_json::to_vec(d).is_ok_and(|b| b.len() <= MAX_DATA_BYTES) => {
            out.insert("data".into(), Value::Object(d.clone()));
        }
        Some(Value::Object(_)) => return Err(format!("data can be at most {} KiB", MAX_DATA_BYTES >> 10)),
        Some(_) => return Err("data must be an object".into()),
    }
    Ok(out)
}

/// Home Assistant's push relay, over https, and nothing else.
fn relay_allowed(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.host_str() == Some(RELAY_HOST) && u.port().is_none())
}

/// What the relay takes: the notification, the app's push token, and which app it's for.
fn relay_body(reg: &Registration, mut payload: Map<String, Value>, token: &str) -> Value {
    let mut info = json!({"app_id": reg.app_id, "app_version": reg.app_version, "webhook_id": reg.webhook_id});
    if let Some(os) = &reg.os_version {
        info["os_version"] = json!(os);
    }
    payload.insert("push_token".into(), json!(token));
    payload.insert("registration_info".into(), info);
    Value::Object(payload)
}

fn remember_removed(d: &mut Data, webhook_id: String) {
    d.removed.push(webhook_id);
    let extra = d.removed.len().saturating_sub(MAX_REMOVED);
    d.removed.drain(..extra);
}

/// A sensor's own attributes from the app, if they're an object and not too big.
fn sensor_attrs(v: Option<&Value>) -> Map<String, Value> {
    match v.and_then(Value::as_object) {
        Some(a) if serde_json::to_vec(a).is_ok_and(|b| b.len() <= MAX_ATTR_BYTES) => a.clone(),
        _ => Map::new(),
    }
}

/// The attributes a phone sent, without the ones Runewatt writes itself.
fn own_attrs(a: &Map<String, Value>) -> Map<String, Value> {
    let ours = ["friendly_name", "icon", "device_class", "unit_of_measurement", "state_class", "restored"];
    a.iter().filter(|(k, _)| !ours.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

pub fn routes(apps: Arc<MobileApps>) -> Vec<RouteSpec> {
    vec![
        RouteSpec::new(
            axum::http::Method::POST,
            "/api/mobile_app/registrations",
            "mobile_app_register",
            "mobile_app",
            Need::Authenticated,
            "Register a phone running Home Assistant's app for the signed-in account",
            move || {
                let apps = apps.clone();
                axum::routing::post(move |Authed(p): Authed, body: axum::body::Bytes| {
                    let apps = apps.clone();
                    async move {
                        let v = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                        let (status, v) = apps.register(&p, &v);
                        (status, Json(v)).into_response()
                    }
                })
            },
        )
        .describe(
            "Body: app_id, app_name, app_version, device_name, manufacturer, model, os_name, and optionally device_id, \
         os_version and app_data. Answers 201 with the webhook_id the app sends everything else to \
         (/api/webhook/{webhook_id}). Registering the same device_id again replaces the old registration.",
        )
        .response(json!({"type": "object", "properties": {"webhook_id": {"type": "string"}}}))
        .not_for_agents(),
    ]
}

/// `runewatt/mobile_app/list` and `runewatt/mobile_app/remove`.
pub struct MobileAppsExt(pub Arc<MobileApps>);

impl WsExtension for MobileAppsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new("runewatt/mobile_app/list", Need::Authenticated, "Your phones (everyone's for an admin)"),
            WsCommandSpec::new("runewatt/mobile_app/remove", Need::Authenticated, "Remove a phone and its entities")
                .params(json!({"type": "object", "required": ["webhook_id"], "properties": {"webhook_id": {"type": "string"}}})),
            WsCommandSpec::new(
                "mobile_app/push_notification_channel",
                Need::Authenticated,
                "Notifications for your phone over this connection, instead of through the push relay",
            )
            .params(json!({"type": "object", "required": ["webhook_id"], "properties": {
                "webhook_id": {"type": "string"}, "support_confirm": {"type": "boolean"}}}))
            .result(json!({"type": "object", "properties": {"message": {"type": "string"}, "title": {"type": "string"},
                "data": {"type": "object"}, "hass_confirm_id": {"type": "string"}}}))
            .subscription(),
            WsCommandSpec::new(
                "mobile_app/push_notification_confirm",
                Need::Authenticated,
                "Say a notification sent over this connection arrived",
            )
            .params(json!({"type": "object", "required": ["webhook_id", "confirm_id"], "properties": {
                "webhook_id": {"type": "string"}, "confirm_id": {"type": "string"}}})),
        ]
    }

    fn subscribe(&self, ty: &str, req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        if ty != "mobile_app/push_notification_channel" {
            return None;
        }
        let Some(webhook) = req.str("webhook_id").map(str::to_owned) else {
            return Some(Err(WsError::invalid("webhook_id is required")));
        };
        if req.scopes.is_share() || !self.0.owned_by(&webhook, &req.user_id) {
            return Some(Err(WsError::not_found("No phone of yours has that webhook_id")));
        }
        let confirm = req.msg.get("support_confirm").and_then(Value::as_bool).unwrap_or(false);
        let apps = self.0.clone();
        Some(Ok(Box::new(move |sink: EventSink| {
            let id = apps.open_channel(&webhook, sink, confirm);
            /// Closes the channel when the subscription ends (unsubscribed, or the connection gone).
            struct Close(Arc<MobileApps>, String, u64);
            impl Drop for Close {
                fn drop(&mut self) {
                    self.0.close_channel(&self.1, self.2);
                }
            }
            let close = Close(apps, webhook, id);
            tokio::spawn(async move {
                let _close = close;
                std::future::pending::<()>().await;
            })
        })))
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let apps = self.0.clone();
        match ty {
            "runewatt/mobile_app/list" => Some(Box::pin(async move {
                if req.scopes.is_share() {
                    return Ok(json!([]));
                }
                Ok(apps.list(&req.user_id, req.is_admin))
            })),
            "runewatt/mobile_app/remove" => Some(Box::pin(async move {
                if req.scopes.is_share() {
                    return Err(WsError::unauthorized());
                }
                let id = req.str("webhook_id").ok_or_else(|| WsError::invalid("webhook_id is required"))?;
                apps.remove(id, &req.user_id, req.is_admin)?;
                Ok(json!({}))
            })),
            "mobile_app/push_notification_confirm" => Some(Box::pin(async move {
                let webhook = req.str("webhook_id").unwrap_or("");
                if req.scopes.is_share() || !apps.owned_by(webhook, &req.user_id) {
                    return Err(WsError::not_found("No phone of yours has that webhook_id"));
                }
                let id = req.str("confirm_id").ok_or_else(|| WsError::invalid("confirm_id is required"))?;
                if !apps.confirm(id) {
                    return Err(WsError::not_found("No notification is waiting for that confirm_id"));
                }
                Ok(json!({}))
            })),
            _ => None,
        }
    }
}

/// Name the notify action of each registration that has none yet, after its phone, with `_2`,
/// `_3`, ... when another phone has that name, or another account's phone ever had it
/// (`given`). Names already given are never changed. Answers whether it named any (or
/// remembered one it hadn't).
fn name_services(regs: &mut [Registration], given: &mut BTreeMap<String, String>) -> bool {
    let mut changed = false;
    // Names given before they were remembered.
    for r in regs.iter() {
        if let Some(s) = &r.service
            && !given.contains_key(s)
        {
            given.insert(s.clone(), r.user_id.clone());
            changed = true;
        }
    }
    let mut taken: HashSet<String> = regs.iter().filter_map(|r| r.service.clone()).collect();
    for r in regs.iter_mut().filter(|r| r.service.is_none()) {
        let base = format!("mobile_app_{}", slugify(&r.device_name));
        let mut service = base.clone();
        let mut n = 2;
        while taken.contains(&service) || given.get(&service).is_some_and(|u| *u != r.user_id) {
            service = format!("{base}_{n}");
            n += 1;
        }
        taken.insert(service.clone());
        given.insert(service.clone(), r.user_id.clone());
        r.service = Some(service);
        changed = true;
    }
    // Too many remembered: forget names no phone has, from whichever account has the most, so
    // one account renaming and registering again and again pushes out only its own.
    while given.len() > MAX_GIVEN {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for (s, u) in given.iter() {
            if !taken.contains(s) {
                *counts.entry(u.as_str()).or_default() += 1;
            }
        }
        let Some(busiest) = counts.into_iter().max_by_key(|&(_, n)| n).map(|(u, _)| u.to_owned()) else { break };
        let Some(s) = given.iter().find(|(s, u)| **u == busiest && !taken.contains(*s)).map(|(s, _)| s.clone()) else {
            break;
        };
        given.remove(&s);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(webhook: &str, user: &str, name: &str) -> Registration {
        serde_json::from_value(json!({
            "webhook_id": webhook, "user_id": user, "token_id": "t", "app_id": "a", "app_name": "a",
            "app_version": "1", "device_name": name, "manufacturer": "m", "model": "m", "os_name": "o",
            "created": "2026-11-30T00:00:00+00:00",
        }))
        .unwrap()
    }

    fn names(regs: &[Registration]) -> Vec<(&str, &str)> {
        regs.iter().map(|r| (r.webhook_id.as_str(), r.service.as_deref().unwrap())).collect()
    }

    /// A phone's notify action stays its own: another account's phone of the same name, a
    /// rename, or the owner registering the phone again doesn't hand it on (v0.4 review).
    #[test]
    fn a_phones_notify_action_is_named_once() {
        let mut given = BTreeMap::new();
        let mut regs = vec![phone("sam", "u-sam", "Sam's Pixel")];
        assert!(name_services(&mut regs, &mut given));
        // Another account's phone, renamed to match.
        regs.push(phone("mallory", "u-mal", "Sam's Pixel"));
        assert!(name_services(&mut regs, &mut given));
        assert!(!name_services(&mut regs, &mut given), "nothing new to name");
        regs[1].device_name = "Sam's Pixel".into();
        // Sam registers again: the new registration goes last and keeps Sam's name.
        let old = regs.remove(0);
        let mut again = phone("sam2", "u-sam", "Sam's Pixel");
        again.service = old.service;
        regs.push(again);
        name_services(&mut regs, &mut given);
        assert_eq!(names(&regs), [("mallory", "mobile_app_sam_s_pixel_2"), ("sam2", "mobile_app_sam_s_pixel")]);
        // Renaming a phone keeps its action.
        regs[0].device_name = "Kitchen tablet".into();
        assert!(!name_services(&mut regs, &mut given));
        assert_eq!(regs[0].service.as_deref(), Some("mobile_app_sam_s_pixel_2"));
        // Registrations saved before names were kept get theirs in order, as before.
        let mut old = vec![phone("a", "u", "Phone"), phone("b", "u", "Phone")];
        name_services(&mut old, &mut BTreeMap::new());
        assert_eq!(names(&old), [("a", "mobile_app_phone"), ("b", "mobile_app_phone_2")]);
        // Sam removes the phone: its name stays Sam's. Another account's new phone of that
        // name doesn't get it, and Sam's next one does.
        regs.retain(|r| r.webhook_id != "sam2");
        regs.push(phone("eve", "u-eve", "Sam's Pixel"));
        regs.push(phone("sam3", "u-sam", "Sam's Pixel"));
        name_services(&mut regs, &mut given);
        assert_eq!(names(&regs)[1..], [("eve", "mobile_app_sam_s_pixel_3"), ("sam3", "mobile_app_sam_s_pixel")]);
    }

    /// Remembered names are capped, and one account filling the list forgets its own.
    #[test]
    fn remembered_notify_names_are_capped_by_account() {
        let mut given = BTreeMap::new();
        let mut regs = vec![phone("sam", "u-sam", "Sam's Pixel")];
        name_services(&mut regs, &mut given);
        regs.clear();
        for i in 0..MAX_GIVEN + 50 {
            let mut one = vec![phone("m", "u-mal", &format!("burner {i}"))];
            name_services(&mut one, &mut given);
        }
        assert_eq!(given.len(), MAX_GIVEN);
        assert_eq!(given.get("mobile_app_sam_s_pixel").map(String::as_str), Some("u-sam"));
    }

    #[test]
    fn states_are_written_as_home_assistant_writes_them() {
        assert_eq!(state_text("binary_sensor", Some(&json!(true))), "on");
        assert_eq!(state_text("sensor", Some(&json!(87))), "87");
        assert_eq!(state_text("sensor", Some(&json!(null))), "unknown");
        assert_eq!(state_text("sensor", Some(&json!("Wi-Fi"))), "Wi-Fi");
    }

    #[test]
    fn notifications_go_only_to_home_assistants_relay() {
        assert!(relay_allowed("https://mobile-apps.home-assistant.io/api/sendPush/android/v1"));
        assert!(relay_allowed("https://mobile-apps.home-assistant.io/api/sendPushNotification"));
        for bad in [
            "http://mobile-apps.home-assistant.io/api/sendPush/android/v1",
            "https://mobile-apps.home-assistant.io:8443/x",
            "https://mobile-apps.home-assistant.io.evil.example/x",
            "https://127.0.0.1/x",
            "https://user@evil.example/x",
            "not a url",
        ] {
            assert!(!relay_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn notifications_are_checked_and_shaped_for_the_relay() {
        let d = |v: Value| v.as_object().unwrap().clone();
        assert!(notification(&d(json!({"title": "x"}))).is_err(), "a message is needed");
        assert!(notification(&d(json!({"message": "hi", "data": "x"}))).is_err());
        let n =
            notification(&d(json!({"message": "Door open", "title": "Garage", "data": {"tag": "g"}, "target": ["x"]})))
                .unwrap();
        assert_eq!(Value::Object(n.clone()), json!({"message": "Door open", "title": "Garage", "data": {"tag": "g"}}));
        let mut r = test_registration();
        r.os_version = Some("16".into());
        let body = relay_body(&r, n, "tok");
        assert_eq!(body["push_token"], "tok");
        assert_eq!(
            body["registration_info"],
            json!({"app_id": "a", "app_version": "1", "webhook_id": "w", "os_version": "16"})
        );
        assert_eq!(body["message"], "Door open");
    }

    fn test_registration() -> Registration {
        Registration {
            webhook_id: "w".into(),
            user_id: "u".into(),
            token_id: "t".into(),
            device_id: None,
            app_id: "a".into(),
            app_name: "a".into(),
            app_version: "1".into(),
            device_name: "Pixel 8".into(),
            manufacturer: "m".into(),
            model: "m".into(),
            os_name: "Android".into(),
            os_version: None,
            app_data: Map::new(),
            created: String::new(),
            sensors: BTreeMap::new(),
            service: None,
        }
    }

    #[test]
    fn a_sensor_name_loses_the_phone_name_in_front() {
        let r = Registration {
            webhook_id: "w".into(),
            user_id: "u".into(),
            token_id: "t".into(),
            device_id: None,
            app_id: "a".into(),
            app_name: "a".into(),
            app_version: "1".into(),
            device_name: "Pixel 8".into(),
            manufacturer: "m".into(),
            model: "m".into(),
            os_name: "Android".into(),
            os_version: None,
            app_data: Map::new(),
            created: String::new(),
            sensors: BTreeMap::new(),
            service: None,
        };
        let s = |n: &str| Sensor {
            kind: "sensor".into(),
            name: n.into(),
            device_class: None,
            unit: None,
            icon: None,
            state_class: None,
            entity_category: None,
        };
        assert_eq!(MobileApps::sensor_name(&r, &s("Pixel 8 Battery Level")), "Battery Level");
        assert_eq!(MobileApps::sensor_name(&r, &s("Battery Level")), "Battery Level");
        assert_eq!(MobileApps::sensor_name(&r, &s("Pixel 8")), "Pixel 8");
    }
}
