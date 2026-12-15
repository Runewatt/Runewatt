//! # runewatt-plugin-host
//!
//! Runs Runewatt plugins — WebAssembly components targeting `runewatt:plugin` —
//! inside wasmtime with:
//!
//! * **no ambient authority**: WASI is linked with no filesystem, environment,
//!   arguments or sockets; every effect goes through capability-checked
//!   `runewatt:plugin` imports and then the [`HostBridge`];
//! * **CPU limits** via fuel (per call) plus a wall-clock timeout;
//! * **memory limits** via a per-store resource limiter;
//! * **crash isolation**: a trap kills only that plugin's instance, which is
//!   restarted with exponential backoff;
//! * **versioned API**: bindings per frozen WIT version (`v0_1`, ...), chosen
//!   from the manifest's `api` field.

mod backup_v0_1;
mod ble_v0_1;
pub mod bridge;
pub mod compat;
pub mod compiled_cache;
mod draft_v0_3;
mod host_call;
mod http_stream;
mod http_stream_v0_1;
mod inventory_v0_1;
#[doc(hidden)]
pub mod ipc;
mod lan_draft;
mod lan_ops;
mod lan_v0_1;
mod locale_v0_1;
pub mod manager;
mod media_relay_v0_1;
pub mod memcost;
pub mod policy;
mod runtime;
mod scan_v0_1;
mod serial_v0_1;
pub mod smtp;
mod smtp_v0_1;
pub mod testing;
mod udp_ipv6;
mod udp_v0_1;
mod udp_v0_2;
mod udp_v0_3;
mod v0_1;
mod v0_2;
mod websocket;
mod websocket_v0_1;

pub use bridge::{BridgeError, BridgeResult, HostBridge, PluginHandler, StopReason};
pub use ipc::WorkerTier;
pub use manager::{
    ApiVersion, BleRadioFactory, EXPERIMENTAL_API, HostError, LAN_READY_EVENT, LanNetworkFactory, NOT_SET_UP,
    PluginInfo, PluginManager, PluginStatus, SETUP_RECHECK, SUPPORTED_API, SerialFactory, StatsSnapshot, supported_api,
    waits_for_setup,
};
/// The checks a `runewatt:media-relay` source passes before it is published.
pub use media_relay_v0_1::check as check_media_source;
pub use policy::{EngineKind, Grants, HostPolicy};
pub use runewatt_lan;
pub use runewatt_pkg::ShapeLimits;
/// Limits and feature names the 0.2 contract exposes, for test hosts that mirror production.
pub use runtime::{MAX_SUBSCRIPTION_FILTERS, MAX_TIMER_KEY, MAX_UPDATE_BATCH, check_subscription};
pub use v0_2::FEATURES as API_FEATURES;
