//! Runewatt core: a Home Assistant–faithful data model and runtime primitives.
//!
//! * [`EntityId`], [`State`], [`Context`] — the HA state object model, serialized byte-for-byte
//!   in the same shape Home Assistant uses on its REST and WebSocket APIs.
//! * [`StateMachine`] — concurrent store of current entity states with HA's
//!   `last_changed` / `last_updated` / `last_reported` semantics.
//! * [`EventBus`] — broadcast event bus with per-event-type filtering and listener counts.
//! * [`ServiceRegistry`] — `domain.service` actions with async handlers, response support and
//!   target (`entity_id` / `device_id` / `area_id`) expansion.
//! * [`registry`] — entity / device / area registries persisted to `<config>/.storage`.
//! * [`Runewatt`] — bundles all of the above (the moral equivalent of HA's `hass` object).

pub mod calendar;
pub mod config;
pub mod context;
pub mod device_triggers;
pub mod entity_id;
pub mod event;
pub mod guard;
pub mod registry;
pub mod reproduce;
pub mod runewatt;
pub mod service;
pub mod state;
pub mod state_machine;
pub mod storage;
pub mod time;
pub mod todo;
pub mod units;

pub use config::CoreConfig;
pub use context::Context;
pub use entity_id::{EntityId, InvalidEntityId};
pub use event::{Event, EventBus, EventOrigin, Subscription, event_types};
pub use registry::{AreaRegistry, DeviceRegistry, EntityRegistry, Registries};
pub use runewatt::Runewatt;
pub use service::{
    ServiceCall, ServiceDescription, ServiceError, ServiceHandler, ServiceRegistry, ServiceResponse, SupportsResponse,
};
pub use state::{Attributes, State};
pub use state_machine::{Customize, SetStateOptions, StateError, StateMachine};

/// The Home Assistant version string we advertise for client compatibility.
///
/// Clients (companion apps, libraries) gate features on `ha_version`; we present a recent
/// version whose API surface we track.
pub const HA_COMPAT_VERSION: &str = "2025.11.0";

/// Runewatt's own version.
pub const RUNEWATT_VERSION: &str = env!("CARGO_PKG_VERSION");
