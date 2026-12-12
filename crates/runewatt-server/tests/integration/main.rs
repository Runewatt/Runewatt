//! The server's integration tests, as one test binary: each file used to be its own binary,
//! and linking 23 of them (each with wasmtime) took most of CI's build time. Tests that change
//! the whole process (proxy variables, the open-file limit), crash it, or that workflows run by
//! name (`crash`, `soak`, `plugins_e2e`) stay separate files in `tests/`.
//!
//! One file: `cargo test -p runewatt-server --test integration accounts::`.

#[path = "../support/mod.rs"]
mod support;

mod accounts;
mod adhoc;
mod api;
mod automations;
mod backup;
mod calendar;
mod cameras;
mod connections;
mod dashboards;
mod gate_regressions;
mod ha_bridge;
mod ha_import;
mod helpers;
mod infrared_entities;
mod logbook;
mod mobile_app;
mod notify_entities;
mod phone_scope;
mod registry;
mod resilience;
mod review_regressions;
mod scenes;
mod scopes;
mod scripts;
mod share_links;
mod statistics;
mod templates;
mod todo;
mod update_entities;
mod weather;
