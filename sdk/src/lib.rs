//! # runewatt-plugin-sdk
//!
//! Write Runewatt plugins in Rust. A plugin is a type implementing [`Plugin`]
//! plus one `export_plugin!(MyType)`. Build with
//! `cargo build --target wasm32-wasip2 --release`; the output is already a
//! WebAssembly component.
//!
//! ```ignore
//! use runewatt_plugin_sdk::prelude::*;
//!
//! struct Hello { sensor: Entity }
//!
//! impl Plugin for Hello {
//!     fn init(_config: Config) -> Result<Self> {
//!         let sensor = Entity::register(
//!             EntityDescription::new("sensor", "greeting").name("Greeting"),
//!             "hello", json!({}),
//!         )?;
//!         Ok(Hello { sensor })
//!     }
//! }
//!
//! export_plugin!(Hello);
//! ```
//!
//! Bindings are generated for `sdk/wit/world.wit`: the frozen
//! `runewatt:plugin/plugin@0.2.0` world plus the optional, import-only LAN
//! extension (`runewatt:lan/imports@0.1.0`). wit-component drops imports a
//! plugin never calls, so a plugin that doesn't use [`lan`] (or
//! [`http::Request::send_lan`]) produces a plain `runewatt:plugin@0.2.0`
//! component. One that does must declare `"extensions": ["runewatt:lan@0.1.0"]`
//! in its manifest. The manifest's `api` is [`API_VERSION`]. The same goes for the
//! locale extension (`runewatt:locale/imports@0.1.0`, the [`locale`] module and [`t!`]),
//! declared as `"runewatt:locale@0.1.0"`, and the UDP extension
//! (`runewatt:udp/imports@0.1.0`, the [`udp`] module), declared as `"runewatt:udp@0.1.0"`,
//! the Bluetooth extension (`runewatt:ble/imports@0.1.0`, the [`ble`] module), declared
//! as `"runewatt:ble@0.1.0"`, and the serial extension (`runewatt:serial/imports@0.1.0`,
//! the [`serial`] module), declared as `"runewatt:serial@0.1.0"`.
//!
//! Plugins that want the experimental async contract (`runewatt:plugin@0.3.0-draft`)
//! use the separate `runewatt-plugin-sdk-experimental` crate instead.

extern crate self as runewatt_plugin_sdk;

#[doc(hidden)]
pub use wit_bindgen as __wit_bindgen;

/// Raw generated bindings (for advanced use).
pub mod bindings {
    wit_bindgen::generate!({
        path: [
            "../wit/v0.2.0",
            "../wit/lan/v0.1.0",
            "../wit/locale/v0.1.0",
            "../wit/udp/v0.1.0",
            "../wit/udp/v0.2.0",
            "../wit/udp/v0.3.0",
            "../wit/ble/v0.1.0",
            "../wit/serial/v0.1.0",
            "../wit/backup/v0.1.0",
            "../wit/inventory/v0.1.0",
            "../wit/media-relay/v0.1.0",
            "../wit/http-stream/v0.1.0",
            "../wit/websocket/v0.1.0",
            "../wit/smtp/v0.1.0",
            "../wit/scan/v0.1.0",
            "wit",
        ],
        world: "runewatt:sdk/plugin",
        pub_export_macro: true,
        export_macro_name: "__export_runewatt_world",
        default_bindings_module: "::runewatt_plugin_sdk::bindings",
        runtime_path: "::runewatt_plugin_sdk::__wit_bindgen::rt",
        generate_all,
    });
}

pub mod backup;
pub mod ble;
pub mod entity;
mod error;
pub mod http;
pub mod http_stream;
pub mod inventory;
pub mod lan;
pub mod locale;
pub mod media_relay;
pub mod scan;
pub mod serial;
pub mod setup;
pub mod smtp;
pub mod task;
pub mod udp;
pub mod udp_discovery;
pub mod udp_ipv6;
pub mod util;
pub mod websocket;
pub mod ws;

pub use error::{Error, HostError, Result};
pub use serde_json::{self, Value, json};

use bindings::runewatt::plugin as host;

/// The plugin API version this SDK targets (the manifest's `api`).
pub const API_VERSION: &str = "0.2.0";
/// The LAN extension this SDK can call (list it in the manifest's `extensions`
/// if the plugin uses [`lan`] or [`http::Request::send_lan`]).
pub const LAN_EXTENSION: &str = "runewatt:lan@0.1.0";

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
    /// Deserialize into a typed struct.
    pub fn de<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.0.clone()).map_err(|e| Error::msg(format!("invalid config: {e}")))
    }
}

/// The current config, as the host has it (same value `init` received).
pub fn config() -> Config {
    Config::parse(&host::config::get()).unwrap_or(Config(Value::Object(Default::default())))
}

/// Where an event came from.
pub use host::types::EventOrigin;

/// An event delivered to a subscription.
#[derive(Debug, Clone)]
pub struct Event {
    pub event_type: String,
    pub data: Value,
    pub origin: EventOrigin,
    /// RFC 3339 timestamp.
    pub time_fired: String,
    pub context_id: String,
}

impl Event {
    /// `data.entity_id`, for state and call events.
    pub fn entity_id(&self) -> Option<&str> {
        self.data.get("entity_id").and_then(Value::as_str)
    }
}

/// A service call routed to this plugin.
#[derive(Debug, Clone)]
pub struct ServiceCall {
    pub domain: String,
    pub service: String,
    /// Target entity ids (`target-entity-ids` in the contract).
    pub entity_ids: Vec<String>,
    pub data: Value,
    pub context_id: String,
    /// The user who made the call, if any (HA context `user_id`).
    pub user_id: Option<String>,
    pub return_response: bool,
}

impl ServiceCall {
    pub fn is(&self, domain: &str, service: &str) -> bool {
        self.domain == domain && self.service == service
    }
    pub fn f64(&self, key: &str) -> Option<f64> {
        self.data.get(key).and_then(Value::as_f64)
    }
    pub fn str(&self, key: &str) -> Option<&str> {
        self.data.get(key).and_then(Value::as_str)
    }
    pub fn bool(&self, key: &str) -> Option<bool> {
        self.data.get(key).and_then(Value::as_bool)
    }
    /// The error for a service this plugin doesn't handle.
    pub fn unsupported(&self) -> Error {
        Error::unsupported(format!("service {}.{}", self.domain, self.service))
    }
}

/// Implement this, then `export_plugin!(YourType)`.
///
/// Calls into a plugin are serialized by the host (one mailbox), so `&mut self`
/// is never aliased. Returning `Err` from a handler is reported to the caller
/// as a typed error (see [`Error`]); it does not crash the plugin. Panics trap
/// and the host restarts the instance.
pub trait Plugin: Sized + 'static {
    /// Called once with the user's config. Register entities and services here.
    fn init(config: Config) -> Result<Self>;
    fn shutdown(&mut self) {}
    fn on_event(&mut self, _event: Event) -> Result<()> {
        Ok(())
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        Err(call.unsupported())
    }
    /// A timer from [`timers::schedule`] fired; `timer` is the key it was scheduled with.
    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        Ok(())
    }
    /// The user saved a new config. Return `Ok` once running with it; the default
    /// (unsupported) makes the host restart the plugin with the new config instead.
    fn on_config_changed(&mut self, _config: Config) -> Result<()> {
        Err(Error::unsupported("live reconfiguration"))
    }
}

#[doc(hidden)]
pub mod __private {
    use super::*;
    use bindings::runewatt::plugin::types as t;

    pub fn event(e: t::Event) -> Event {
        Event {
            event_type: e.event_type,
            data: serde_json::from_str(&e.data).unwrap_or(Value::Null),
            origin: e.origin,
            time_fired: e.time_fired,
            context_id: e.context.id,
        }
    }

    pub fn call(c: t::ServiceCall) -> ServiceCall {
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
}

/// Export a [`Plugin`] implementation as the component's `lifecycle` and
/// `handlers` interfaces.
#[macro_export]
macro_rules! export_plugin {
    ($ty:ty) => {
        const _: () = {
            use ::std::cell::RefCell;
            use $crate::bindings::exports::runewatt::plugin::{handlers, lifecycle};
            use $crate::bindings::runewatt::plugin::types as t;

            ::std::thread_local! {
                static INSTANCE: RefCell<Option<$ty>> = const { RefCell::new(None) };
            }

            fn with<R>(f: impl FnOnce(&mut $ty) -> $crate::Result<R>) -> Result<R, t::Error> {
                INSTANCE.with(|cell| match cell.borrow_mut().as_mut() {
                    Some(p) => f(p).map_err($crate::Error::into_wire),
                    None => Err(t::Error::Unavailable("plugin not initialized".to_string())),
                })
            }

            struct Shim;

            impl lifecycle::Guest for Shim {
                fn init(config: String) -> Result<(), t::Error> {
                    let cfg = $crate::Config::parse(&config).map_err(|e| t::Error::Invalid(e.to_string()))?;
                    let p = <$ty as $crate::Plugin>::init(cfg).map_err($crate::Error::into_wire)?;
                    INSTANCE.with(|cell| *cell.borrow_mut() = Some(p));
                    Ok(())
                }
                fn shutdown() {
                    let taken = INSTANCE.with(|cell| cell.borrow_mut().take());
                    if let Some(mut p) = taken {
                        <$ty as $crate::Plugin>::shutdown(&mut p);
                    }
                }
            }

            impl handlers::Guest for Shim {
                fn on_event(event: t::Event) -> Result<(), t::Error> {
                    with(|p| <$ty as $crate::Plugin>::on_event(p, $crate::__private::event(event)))
                }
                fn on_service_call(call: t::ServiceCall) -> Result<Option<String>, t::Error> {
                    with(|p| {
                        <$ty as $crate::Plugin>::on_service_call(p, $crate::__private::call(call))
                            .map(|o| o.map(|v| v.to_string()))
                    })
                }
                fn on_timer(timer: String) -> Result<(), t::Error> {
                    with(|p| <$ty as $crate::Plugin>::on_timer(p, &timer))
                }
                fn on_config_changed(config: String) -> Result<(), t::Error> {
                    let cfg = $crate::Config::parse(&config).map_err(|e| t::Error::Invalid(e.to_string()))?;
                    with(|p| <$ty as $crate::Plugin>::on_config_changed(p, cfg))
                }
            }

    $crate::bindings::__export_runewatt_world!(Shim with_types_in $crate::bindings);
        };
    };
}

/// Services: register under your own domains, or call others (needs a grant).
pub mod services {
    use super::*;
    /// Whether a service returns data (`response-mode` in the contract).
    pub use host::types::ResponseMode as ResponseSupport;

    pub struct ServiceDef(host::types::ServiceDescription);

    impl ServiceDef {
        pub fn new(domain: &str, service: &str) -> Self {
            Self(host::types::ServiceDescription {
                domain: domain.into(),
                service: service.into(),
                name: None,
                description: None,
                fields_schema: None,
                response: ResponseSupport::None,
            })
        }
        pub fn name(mut self, v: &str) -> Self {
            self.0.name = Some(v.into());
            self
        }
        pub fn description(mut self, v: &str) -> Self {
            self.0.description = Some(v.into());
            self
        }
        /// JSON Schema for the call's `data`.
        pub fn schema(mut self, v: Value) -> Self {
            self.0.fields_schema = Some(v.to_string());
            self
        }
        pub fn response(mut self, v: ResponseSupport) -> Self {
            self.0.response = v;
            self
        }
        pub fn register(self) -> Result<()> {
            Ok(host::services::register(&self.0)?)
        }
    }

    /// Call a service. `targets` are entity ids. Needs a `services:call:` grant.
    pub fn call(
        domain: &str,
        service: &str,
        targets: &[&str],
        data: &Value,
        return_response: bool,
    ) -> Result<Option<Value>> {
        let call = host::types::OutgoingCall {
            domain: domain.into(),
            service: service.into(),
            data: if data.is_null() { "{}".into() } else { data.to_string() },
            target_entity_ids: targets.iter().map(|s| s.to_string()).collect(),
            return_response,
        };
        let out = host::services::call(&call)?;
        Ok(out.map(|s| serde_json::from_str(&s).unwrap_or(Value::Null)))
    }
}

pub mod events {
    use super::*;
    pub fn fire(event_type: &str, data: &Value) -> Result<()> {
        Ok(host::events::fire(event_type, &data.to_string())?)
    }
    /// Subscribe to an event type (needs an `events:subscribe:` grant). Events
    /// arrive in [`Plugin::on_event`].
    pub fn subscribe(event_type: &str) -> Result<()> {
        subscribe_entities(event_type, &[])
    }
    /// Subscribe to an event type, but only for these entities (exact ids or globs like
    /// `sensor.*_temperature`, matched against `data.entity_id`). The host filters, so
    /// unrelated events never wake the plugin. Subscribing again replaces the filter.
    pub fn subscribe_entities(event_type: &str, entity_ids: &[&str]) -> Result<()> {
        Ok(host::events::subscribe(&host::types::Subscription {
            event_type: event_type.into(),
            entity_ids: entity_ids.iter().map(|s| s.to_string()).collect(),
        })?)
    }
    pub fn unsubscribe(event_type: &str) -> Result<()> {
        Ok(host::events::unsubscribe(event_type)?)
    }
}

/// Private key/value storage.
pub mod storage {
    use super::*;
    pub fn get(key: &str) -> Result<Option<Vec<u8>>> {
        Ok(host::storage::get(key)?)
    }
    pub fn set(key: &str, value: &[u8]) -> Result<()> {
        Ok(host::storage::set(key, value)?)
    }
    pub fn delete(key: &str) -> Result<()> {
        Ok(host::storage::delete(key)?)
    }
    pub fn list_keys(prefix: &str) -> Result<Vec<String>> {
        Ok(host::storage::list_keys(prefix)?)
    }
    pub fn get_string(key: &str) -> Result<Option<String>> {
        Ok(get(key)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }
    pub fn set_string(key: &str, value: &str) -> Result<()> {
        set(key, value.as_bytes())
    }
    pub fn get_json<T: serde::de::DeserializeOwned>(key: &str) -> Result<Option<T>> {
        match get(key)? {
            Some(b) => Ok(Some(serde_json::from_slice(&b)?)),
            None => Ok(None),
        }
    }
    pub fn set_json<T: serde::Serialize>(key: &str, value: &T) -> Result<()> {
        set(key, &serde_json::to_vec(value)?)
    }
}

/// Named timers. Each fires [`Plugin::on_timer`] with its key.
pub mod timers {
    use super::*;
    use std::time::Duration;

    /// Wall clock, milliseconds since the Unix epoch.
    pub fn now_ms() -> u64 {
        host::timers::now_ms()
    }
    /// Fire `key` after `delay`, then every `repeat` if given. Scheduling a key that is
    /// already scheduled replaces it, so `schedule("poll", ...)` from anywhere is safe.
    pub fn schedule(key: &str, delay: Duration, repeat: Option<Duration>) -> Result<()> {
        Ok(host::timers::schedule(key, delay.as_millis() as u64, repeat.map(|r| r.as_millis() as u64))?)
    }
    /// Fire `key` every `period`, starting one period from now.
    pub fn every(key: &str, period: Duration) -> Result<()> {
        schedule(key, period, Some(period))
    }
    /// Fire `key` once, after `delay`.
    pub fn after(key: &str, delay: Duration) -> Result<()> {
        schedule(key, delay, None)
    }
    /// Cancel a timer. Unknown keys are ignored; always `Ok`.
    pub fn cancel(key: &str) -> Result<()> {
        host::timers::cancel(key);
        Ok(())
    }
    /// A repeating timer under the key `"interval"` (one per plugin).
    #[deprecated(note = "use timers::every with a key of your own")]
    pub fn set_interval(period: Duration) -> Result<String> {
        every("interval", period)?;
        Ok("interval".into())
    }
    /// A one-shot timer under the key `"timeout"` (one per plugin).
    #[deprecated(note = "use timers::after with a key of your own")]
    pub fn set_timeout(delay: Duration) -> Result<String> {
        after("timeout", delay)?;
        Ok("timeout".into())
    }
}

/// What the host running this plugin is and allows.
pub mod host_info {
    use super::*;
    /// The contract version, host build and optional features (`host-info` in the contract).
    pub fn info() -> host::types::HostInfo {
        host::host::info()
    }
    /// Whether the host offers an optional feature, e.g. `"config-reload"`.
    pub fn has_feature(name: &str) -> bool {
        info().features.iter().any(|f| f == name)
    }
    /// The capabilities the user granted this plugin.
    pub fn capabilities() -> Vec<String> {
        host::host::capabilities()
    }
}

pub mod log {
    use super::host;
    pub use host::types::LogLevel;
    pub fn write(level: LogLevel, msg: &str) {
        host::log::log(level, msg);
    }
    #[macro_export]
    macro_rules! debug { ($($t:tt)*) => { $crate::log::write($crate::log::LogLevel::Debug, &format!($($t)*)) } }
    #[macro_export]
    macro_rules! info { ($($t:tt)*) => { $crate::log::write($crate::log::LogLevel::Info, &format!($($t)*)) } }
    #[macro_export]
    macro_rules! warn { ($($t:tt)*) => { $crate::log::write($crate::log::LogLevel::Warn, &format!($($t)*)) } }
    #[macro_export]
    macro_rules! error { ($($t:tt)*) => { $crate::log::write($crate::log::LogLevel::Error, &format!($($t)*)) } }
}

pub mod prelude {
    pub use crate::entity::{DeviceInfo, Entity, EntityDescription};
    pub use crate::http::{Request, Response};
    pub use crate::{
        Config, Error, Event, EventOrigin, HostError, Plugin, Result, ServiceCall, Value, bail, export_plugin, invalid,
        json,
    };
    pub use crate::{debug, error, info, warn};
    pub use crate::{events, locale, services, storage, timers};
    pub use std::time::Duration;
}
