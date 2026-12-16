//! Native Matter controller (work in progress, not in the catalog).
pub mod attest;
pub mod controller;
pub mod fabric;
pub mod net;
pub mod paa;
pub mod plugin;
pub mod resolve;
pub mod rng;
pub mod setup;
#[cfg(test)]
pub(crate) mod testbed;
pub mod time;
pub mod worker;
