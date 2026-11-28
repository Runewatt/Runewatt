//! # runewatt-plugin-sdk-experimental
//!
//! **EXPERIMENTAL.** Write async Runewatt plugins against the draft contract
//! `runewatt:plugin@0.3.0-draft` (WASI 0.3, component-model async). The draft changes without
//! notice until it is frozen as `runewatt:plugin@0.3.0`; a plugin built with this crate only
//! runs on a host with "Experimental async plugins" turned on (Settings > Plugins), and may
//! stop loading after a Runewatt update. Use `runewatt-plugin-sdk` for anything you ship.
//!
//! The model differs from the stable SDK: the plugin owns a task. [`AsyncPlugin::run`] is
//! its main loop (sleep, read event streams, call services), and service calls arrive
//! concurrently with it and with each other. Handlers take `&self`, so keep mutable state
//! in `Cell`/`RefCell` (the guest is single-threaded: tasks only interleave at `.await`).
//!
//! ```ignore
//! use runewatt_plugin_sdk_experimental::prelude::*;
//!
//! struct Hello { ticks: Cell<u64>, sensor: String }
//!
//! impl AsyncPlugin for Hello {
//!     async fn init(_config: Config) -> Result<Self> {
//!         let sensor = entities::register(&EntityDescription::new("sensor", "ticks"), "0", &json!({}))?;
//!         Ok(Hello { ticks: Cell::new(0), sensor })
//!     }
//!     async fn run(&self) -> Result<()> {
//!         loop {
//!             time::sleep(Duration::from_secs(60)).await;
//!             self.ticks.set(self.ticks.get() + 1);
//!             entities::update(&self.sensor, &self.ticks.get().to_string(), &json!({}))?;
//!         }
//!     }
//! }
//!
//! export_async_plugin!(Hello);
//! ```
//!
//! Overlapping calls stay attributed: whatever a handler does after an `.await` (state
//! writes, events, service calls), and whatever a task it [`spawn`]s does until the call
//! returns, is linked to that call in the logbook and counts toward loop protection. The
//! export macro does this for you through the draft's `call-scope` interface.
//!
//! LAN access ([`lan`]) is the draft `runewatt:lan@0.2.0-draft`: the same grants and rules as
//! the stable SDK's `lan`, with the waiting calls `async`. Using it requires
//! `"extensions": ["runewatt:lan@0.1.0"]` in the manifest.
//!
//! The manifest's `api` is [`API_VERSION`]. Build with `cargo build --target wasm32-wasip2`.

extern crate self as runewatt_plugin_sdk_experimental;

#[doc(hidden)]
pub use wit_bindgen as __wit_bindgen;

/// Raw generated bindings. Interfaces that never wait are 0.2's (`runewatt::plugin0_2_0`);
/// the async ones are the draft's (`runewatt::plugin0_3_0_draft`). LAN: `runewatt::lan0_2_0_draft`
/// (async) and `runewatt::lan0_1_0` (for what never waits).
pub mod bindings {
    wit_bindgen::generate!({
        path: [
            "../../wit/v0.2.0",
            "../../wit/experimental/v0.3.0-draft",
            "../../wit/lan/v0.1.0",
            "../../wit/lan/experimental/v0.2.0-draft",
            "wit",
        ],
        world: "runewatt:sdk-experimental/plugin",
        pub_export_macro: true,
        export_macro_name: "__export_runewatt_world",
        default_bindings_module: "::runewatt_plugin_sdk_experimental::bindings",
        runtime_path: "::runewatt_plugin_sdk_experimental::__wit_bindgen::rt",
        generate_all,
    });
}

use bindings::runewatt::plugin0_2_0 as hp;
use bindings::runewatt::plugin0_3_0_draft as draft;
pub use serde_json::{self, Value, json};
use std::fmt;

/// The contract version this crate targets (the manifest's `api`).
pub const API_VERSION: &str = "0.3.0-draft";

// ------------------------------------------------------------------ errors

/// The contract's error type (identical to 0.2's).
pub use hp::types::Error as HostError;

#[derive(Debug)]
pub enum Error {
    /// A typed error, from a host call or made with [`Error::invalid`] and friends. Returned
    /// from a handler, the caller sees exactly this case.
    Host(HostError),
    /// Anything else. Returned from a handler, the caller sees `internal`.
    Msg(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn msg(m: impl Into<String>) -> Self {
        Error::Msg(m.into())
    }
    pub fn invalid(m: impl Into<String>) -> Self {
        Error::Host(HostError::Invalid(m.into()))
    }
    pub fn unsupported(m: impl Into<String>) -> Self {
        Error::Host(HostError::Unsupported(m.into()))
    }
    /// A missing capability or refused target.
    pub fn is_denied(&self) -> bool {
        matches!(self, Error::Host(HostError::Denied(_)))
    }
    /// A rate limit or quota.
    pub fn is_limited(&self) -> bool {
        matches!(self, Error::Host(HostError::LimitExceeded(_)))
    }
    pub fn is_unsupported(&self) -> bool {
        matches!(self, Error::Host(HostError::Unsupported(_)))
    }
    /// A wait ran out (`lan::TcpConn::read_until`, a service call's deadline).
    pub fn is_timeout(&self) -> bool {
        matches!(self, Error::Host(HostError::Timeout(_)))
    }
    /// Transient: the device or peer went away. Retrying later may help.
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Error::Host(HostError::Unavailable(_)))
    }
    #[doc(hidden)]
    pub fn into_wire(self) -> HostError {
        match self {
            Error::Host(h) => h,
            Error::Msg(m) => HostError::Internal(m),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Host(h) => write!(f, "{h:?}"),
            Error::Msg(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

impl From<HostError> for Error {
    fn from(e: HostError) -> Self {
        Error::Host(e)
    }
}
impl From<bindings::runewatt::lan0_1_0::types::Error> for Error {
    fn from(e: bindings::runewatt::lan0_1_0::types::Error) -> Self {
        use bindings::runewatt::lan0_1_0::types::Error as L;
        Error::Host(match e {
            L::Denied(m) => HostError::Denied(m),
            L::NotFound(m) => HostError::NotFound(m),
            L::Invalid(m) => HostError::Invalid(m),
            L::Conflict(m) => HostError::Conflict(m),
            L::LimitExceeded(m) => HostError::LimitExceeded(m),
            L::Unavailable(m) => HostError::Unavailable(m),
            L::Timeout(m) => HostError::Timeout(m),
            L::Unsupported(m) => HostError::Unsupported(m),
            L::Internal(m) => HostError::Internal(m),
        })
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Msg(format!("json: {e}"))
    }
}
impl From<String> for Error {
    fn from(e: String) -> Self {
        Error::Msg(e)
    }
}
impl From<&str> for Error {
    fn from(e: &str) -> Self {
        Error::Msg(e.to_string())
    }
}

// ------------------------------------------------------------------ data

/// The user's validated configuration.
#[derive(Debug, Clone)]
pub struct Config(pub Value);

impl Config {
    pub fn parse(text: &str) -> Result<Self> {
        if text.trim().is_empty() {
            return Ok(Config(Value::Object(Default::default())));
        }
        Ok(Config(serde_json::from_str(text)?))
    }
    pub fn de<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.0.clone()).map_err(|e| Error::invalid(format!("config: {e}")))
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }
    pub fn str(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }
}

/// A service call routed to this plugin.
#[derive(Debug, Clone)]
pub struct ServiceCall {
    pub domain: String,
    pub service: String,
    pub entity_ids: Vec<String>,
    pub data: Value,
    pub context_id: String,
    pub user_id: Option<String>,
    pub return_response: bool,
}

impl ServiceCall {
    pub fn is(&self, domain: &str, service: &str) -> bool {
        self.domain == domain && self.service == service
    }
    pub fn unsupported(&self) -> Error {
        Error::unsupported(format!("service {}.{}", self.domain, self.service))
    }
}

/// An event from a subscription stream.
pub use hp::types::EventOrigin;

#[derive(Debug, Clone)]
pub struct Event {
    pub event_type: String,
    pub data: Value,
    pub origin: EventOrigin,
    pub time_fired: String,
    pub context_id: String,
}

impl Event {
    pub fn entity_id(&self) -> Option<&str> {
        self.data.get("entity_id").and_then(Value::as_str)
    }
}

#[doc(hidden)]
pub mod __private {
    use super::*;
    pub fn call(c: hp::types::ServiceCall) -> ServiceCall {
        ServiceCall {
            domain: c.domain,
            service: c.service,
            entity_ids: c.target_entity_ids,
            data: serde_json::from_str(&c.data).unwrap_or(Value::Object(Default::default())),
            context_id: c.context.id,
            user_id: c.context.user_id,
            return_response: c.return_response,
        }
    }

    /// Run a handler's future inside the scope of the call with `context_id`.
    pub fn scoped<F: Future>(context_id: &str, f: F) -> impl Future<Output = F::Output> {
        crate::scope::Scoped::new(Some(context_id.into()), f)
    }
}

/// Telling the host which incoming call the guest is working on (`call-scope` in the draft
/// WIT), so the state writes, events and service calls a handler makes are linked to the
/// call that caused them, and a service-call loop through this plugin is refused.
///
/// Every poll of a handler's future (and of a task it [`spawn`]s) is bracketed by
/// `call-scope.enter`/`leave`. The guest is single-threaded and host calls happen inside
/// polls, so every host call is attributed to the right call even with many in flight.
mod scope {
    use super::draft::call_scope;
    use std::cell::RefCell;
    use std::future::Future;
    use std::pin::Pin;
    use std::rc::Rc;
    use std::task::{Context, Poll};

    thread_local! {
        /// The scope of the future being polled right now.
        static CURRENT: RefCell<Option<Rc<str>>> = const { RefCell::new(None) };
    }

    /// The scope a new task should inherit.
    pub(crate) fn current() -> Option<Rc<str>> {
        CURRENT.with(|c| c.borrow().clone())
    }

    /// Point the host at `id` (or back at the plugin itself). False if the host refused,
    /// because that call has already finished.
    fn tell_host(id: Option<&str>) -> bool {
        match id {
            Some(id) => {
                if call_scope::enter(id).is_ok() {
                    return true;
                }
                call_scope::leave();
                false
            }
            None => {
                call_scope::leave();
                true
            }
        }
    }

    pub(crate) struct Scoped<F> {
        id: Option<Rc<str>>,
        inner: Pin<Box<F>>,
    }

    impl<F> Scoped<F> {
        pub(crate) fn new(id: Option<Rc<str>>, f: F) -> Self {
            Scoped { id, inner: Box::pin(f) }
        }
    }

    impl<F: Future> Future for Scoped<F> {
        type Output = F::Output;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
            let this = self.get_mut();
            let prev = CURRENT.with(|c| c.replace(this.id.clone()));
            let switch = prev != this.id;
            if switch && !tell_host(this.id.as_deref()) {
                // The call is over (a spawned task outlived it): carry on as the plugin.
                this.id = None;
                CURRENT.with(|c| *c.borrow_mut() = None);
            }
            let r = this.inner.as_mut().poll(cx);
            CURRENT.with(|c| *c.borrow_mut() = prev.clone());
            if switch {
                tell_host(prev.as_deref());
            }
            r
        }
    }
}

fn event(e: hp::types::Event) -> Event {
    Event {
        event_type: e.event_type,
        data: serde_json::from_str(&e.data).unwrap_or(Value::Null),
        origin: e.origin,
        time_fired: e.time_fired,
        context_id: e.context.id,
    }
}

// ------------------------------------------------------------------ the plugin

/// Implement this, then `export_async_plugin!(YourType)`.
///
/// After `init` returns, the instance lives as long as the plugin runs, so handlers get
/// `&'static self`-like access through `&self`. `run` and every service call are separate
/// tasks: an `.await` in one lets the others make progress.
pub trait AsyncPlugin: Sized + 'static {
    /// Register entities and services. Service calls only arrive after this returns `Ok`.
    fn init(config: Config) -> impl Future<Output = Result<Self>>;

    /// The plugin's main task. Returning `Ok` is fine for a plugin that only answers calls;
    /// an `Err` (or a panic) counts as a crash and the host restarts the plugin.
    fn run(&self) -> impl Future<Output = Result<()>> {
        async { Ok(()) }
    }

    fn on_service_call(&self, call: ServiceCall) -> impl Future<Output = Result<Option<Value>>> {
        async move { Err(call.unsupported()) }
    }

    /// Return `Ok` once running with the new config; the default asks for a restart.
    fn on_config_changed(&self, _config: Config) -> impl Future<Output = Result<()>> {
        async { Err(Error::unsupported("live reconfiguration")) }
    }
}

/// Export an [`AsyncPlugin`] as the component's `lifecycle` and `handlers`.
#[macro_export]
macro_rules! export_async_plugin {
    ($ty:ty) => {
        const _: () = {
            use $crate::bindings::exports::runewatt::plugin0_3_0_draft::{handlers, lifecycle};
            use $crate::bindings::runewatt::plugin0_2_0::types as t;

            ::std::thread_local! {
                static INSTANCE: ::std::cell::OnceCell<&'static $ty> = const { ::std::cell::OnceCell::new() };
            }

            fn get() -> Result<&'static $ty, t::Error> {
                INSTANCE
                    .with(|c| c.get().copied())
                    .ok_or_else(|| t::Error::Unavailable("plugin not initialized".to_string()))
            }

            struct Shim;

            impl lifecycle::Guest for Shim {
                async fn init(config: String) -> Result<(), t::Error> {
                    let cfg = $crate::Config::parse(&config).map_err(|e| t::Error::Invalid(e.to_string()))?;
                    let p = <$ty as $crate::AsyncPlugin>::init(cfg).await.map_err($crate::Error::into_wire)?;
                    // Lives until the host drops the instance.
                    let p: &'static $ty = ::std::boxed::Box::leak(::std::boxed::Box::new(p));
                    INSTANCE.with(|c| c.set(p)).map_err(|_| t::Error::Conflict("init called twice".to_string()))
                }
                async fn run() -> Result<(), t::Error> {
                    <$ty as $crate::AsyncPlugin>::run(get()?).await.map_err($crate::Error::into_wire)
                }
            }

            impl handlers::Guest for Shim {
                async fn on_service_call(call: t::ServiceCall) -> Result<Option<String>, t::Error> {
                    let p = get()?;
                    let call = $crate::__private::call(call);
                    let id = call.context_id.clone();
                    $crate::__private::scoped(&id, <$ty as $crate::AsyncPlugin>::on_service_call(p, call))
                        .await
                        .map(|o| o.map(|v| v.to_string()))
                        .map_err($crate::Error::into_wire)
                }
                async fn on_config_changed(config: String) -> Result<(), t::Error> {
                    let cfg = $crate::Config::parse(&config).map_err(|e| t::Error::Invalid(e.to_string()))?;
                    <$ty as $crate::AsyncPlugin>::on_config_changed(get()?, cfg).await.map_err($crate::Error::into_wire)
                }
            }

    $crate::bindings::__export_runewatt_world!(Shim with_types_in $crate::bindings);
        };
    };
}

// ------------------------------------------------------------------ host calls

/// Start another task in this instance (e.g. one loop per device). It runs until it
/// finishes or the plugin stops.
///
/// A task spawned while handling a service call stays linked to that call (its state
/// writes and service calls show it as the cause) until the call has returned; after that,
/// and for tasks spawned from `run`, it acts as the plugin.
pub fn spawn<T: 'static>(f: impl Future<Output = T> + 'static) -> JoinHandle<T> {
    wit_bindgen::spawn_local(scope::Scoped::new(scope::current(), f))
}

pub use wit_bindgen::JoinHandle;

/// Entities (the same calls as 0.2: they never wait).
pub mod entities {
    use super::*;
    use hp::types as t;

    /// Builder for an entity description.
    #[derive(Debug, Clone)]
    pub struct EntityDescription(pub t::EntityDescription);

    impl EntityDescription {
        pub fn new(domain: &str, unique_id: &str) -> Self {
            Self(t::EntityDescription {
                domain: domain.into(),
                unique_id: unique_id.into(),
                name: None,
                device_class: None,
                icon: None,
                unit_of_measurement: None,
                state_class: None,
                supported_features: 0,
                entity_category: None,
                device: None,
                enabled_by_default: true,
                extra: None,
            })
        }
        pub fn name(mut self, v: &str) -> Self {
            self.0.name = Some(v.into());
            self
        }
        pub fn device_class(mut self, v: &str) -> Self {
            self.0.device_class = Some(v.into());
            self
        }
        pub fn unit(mut self, v: &str) -> Self {
            self.0.unit_of_measurement = Some(v.into());
            self
        }
        pub fn icon(mut self, v: &str) -> Self {
            self.0.icon = Some(v.into());
            self
        }
        pub fn state_class(mut self, v: &str) -> Self {
            self.0.state_class = Some(v.into());
            self
        }
    }

    fn attrs(v: &Value) -> String {
        if v.is_null() { "{}".into() } else { v.to_string() }
    }

    pub fn register(desc: &EntityDescription, state: &str, attributes: &Value) -> Result<String> {
        Ok(hp::entities::register(&desc.0, &t::StateUpdate { state: state.into(), attributes: attrs(attributes) })?)
    }
    pub fn update(entity_id: &str, state: &str, attributes: &Value) -> Result<()> {
        Ok(hp::entities::update(entity_id, &t::StateUpdate { state: state.into(), attributes: attrs(attributes) })?)
    }
}

/// Services: register is immediate, calling another service waits.
pub mod services {
    use super::*;

    pub fn register(domain: &str, service: &str) -> Result<()> {
        Ok(draft::services::register(&hp::types::ServiceDescription {
            domain: domain.into(),
            service: service.into(),
            name: None,
            description: None,
            fields_schema: None,
            response: hp::types::ResponseMode::Optional,
        })?)
    }

    /// Call a service (needs a `services:call:` grant). Other tasks keep running meanwhile.
    pub async fn call(domain: &str, service: &str, targets: &[&str], data: &Value) -> Result<Option<Value>> {
        let call = hp::types::OutgoingCall {
            domain: domain.into(),
            service: service.into(),
            data: if data.is_null() { "{}".into() } else { data.to_string() },
            target_entity_ids: targets.iter().map(|s| s.to_string()).collect(),
            return_response: false,
        };
        let out = draft::services::call(call).await?;
        Ok(out.map(|s| serde_json::from_str(&s).unwrap_or(Value::Null)))
    }
}

/// The event bus. Subscriptions are streams.
pub mod events {
    use super::*;

    pub fn fire(event_type: &str, data: &Value) -> Result<()> {
        Ok(draft::events::fire(event_type, &data.to_string())?)
    }

    /// Matching events from now on (needs an `events:subscribe:` grant). `entity_ids` filters
    /// on `data.entity_id` (exact ids or globs); empty means all. Drop the stream to unsubscribe.
    pub async fn subscribe(event_type: &str, entity_ids: &[&str]) -> Result<EventStream> {
        let s = hp::types::Subscription {
            event_type: event_type.into(),
            entity_ids: entity_ids.iter().map(|s| s.to_string()).collect(),
        };
        Ok(EventStream(draft::events::subscribe(s).await?))
    }

    pub struct EventStream(wit_bindgen::StreamReader<hp::types::Event>);

    impl EventStream {
        /// The next event; `None` once the host ends the subscription.
        pub async fn next(&mut self) -> Option<Event> {
            self.0.next().await.map(event)
        }
    }
}

/// Time.
pub mod time {
    use std::time::Duration;

    /// Wall clock, milliseconds since the Unix epoch.
    pub fn now_ms() -> u64 {
        super::draft::timers::now_ms()
    }
    /// Wait at least `d`. Other tasks run meanwhile.
    pub async fn sleep(d: Duration) {
        super::draft::timers::sleep(d.as_millis() as u64).await
    }
}

/// Outbound HTTP (same allowlist as 0.2: `network:http` plus the manifest's hosts).
pub mod http {
    use super::*;
    pub use hp::types::{HttpRequest, HttpResponse};

    pub async fn fetch(request: HttpRequest) -> Result<HttpResponse> {
        Ok(draft::http::fetch(request).await?)
    }
    pub async fn get(url: &str) -> Result<HttpResponse> {
        fetch(HttpRequest { method: "GET".into(), url: url.into(), headers: vec![], body: None, timeout_ms: None })
            .await
    }
}

pub mod lan;

/// Private key/value storage (0.2's, synchronous).
pub mod storage {
    use super::*;
    pub fn get(key: &str) -> Result<Option<Vec<u8>>> {
        Ok(hp::storage::get(key)?)
    }
    pub fn set(key: &str, value: &[u8]) -> Result<()> {
        Ok(hp::storage::set(key, value)?)
    }
}

/// What the host is and allows.
pub mod host_info {
    pub fn info() -> super::hp::types::HostInfo {
        super::hp::host::info()
    }
}

pub mod log {
    pub use super::hp::types::LogLevel;
    pub fn write(level: LogLevel, msg: &str) {
        super::hp::log::log(level, msg);
    }
    #[macro_export]
    macro_rules! info { ($($t:tt)*) => { $crate::log::write($crate::log::LogLevel::Info, &format!($($t)*)) } }
    #[macro_export]
    macro_rules! warn { ($($t:tt)*) => { $crate::log::write($crate::log::LogLevel::Warn, &format!($($t)*)) } }
    #[macro_export]
    macro_rules! debug { ($($t:tt)*) => { $crate::log::write($crate::log::LogLevel::Debug, &format!($($t)*)) } }
}

pub mod prelude {
    pub use crate::entities::{self, EntityDescription};
    pub use crate::{AsyncPlugin, Config, Error, Event, Result, ServiceCall, Value, export_async_plugin, json};
    pub use crate::{debug, info, warn};
    pub use crate::{events, http, lan, services, spawn, storage, time};
    pub use std::cell::{Cell, RefCell};
    pub use std::time::Duration;
}
