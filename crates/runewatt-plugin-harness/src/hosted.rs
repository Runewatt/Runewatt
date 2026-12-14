//! Hosted mode: run a plugin through the production host ([`PluginManager`]) over the
//! in-memory bridge, for every contract the host supports: `runewatt:plugin@0.1.0` (N-1),
//! `0.2.0`, and the experimental async draft `0.3.0-draft`.
//!
//! The main [`Harness`](crate::Harness) is a deterministic test host for 0.2 plugins: a
//! virtual clock, fake LAN devices, timers fired on demand. Hosted mode trades that for
//! coverage: real time, real host scheduling (async tasks, overlapping calls), and no fake
//! network beyond the bridge's HTTP stub. Use it to check an older or async plugin loads,
//! registers what it should and answers its services.
//!
//! ```ignore
//! let h = Hosted::new("async-hello").build()?;
//! h.wait_for("sensor.async_ticks", |s| s.state != "0", Duration::from_secs(2))?;
//! let r = h.call("async_hello.echo", &[], json!({"hi": true}))?;
//! ```

use crate::{ensure_built, load_manifest, wasm_path};
use anyhow::{Context as _, Result, anyhow, bail};
use runewatt_pkg::Package;
use runewatt_plugin_host::bridge::{Context, EntityState, Event, LogLevel, ServiceCall};
use runewatt_plugin_host::testing::MemoryBridge;
use runewatt_plugin_host::{HostPolicy, PluginManager, PluginStatus};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Builder for [`Hosted`].
pub struct HostedBuilder {
    name: String,
    config: Value,
    revoked: Vec<String>,
    policy: HostPolicy,
}

impl HostedBuilder {
    /// The plugin's config (validated against its schema by the host).
    pub fn config(mut self, c: Value) -> Self {
        self.config = c;
        self
    }

    /// Don't grant this capability (every declared capability is granted by default).
    pub fn revoke(mut self, cap: &str) -> Self {
        self.revoked.push(cap.into());
        self
    }

    /// Adjust the host policy (limits, timeouts, `max_inflight_calls`).
    pub fn policy(mut self, f: impl FnOnce(&mut HostPolicy)) -> Self {
        f(&mut self.policy);
        self
    }

    /// Build the plugin if its wasm is stale, package it unsigned and load it.
    pub fn build(self) -> Result<Hosted> {
        let manifest = load_manifest(&self.name)?;
        ensure_built(&self.name)?;
        let wasm = std::fs::read(wasm_path(&self.name)).context("reading the plugin's wasm")?;
        let api = manifest.api.to_string();
        let approved: Vec<String> =
            manifest.capabilities.iter().map(|c| c.capability.clone()).filter(|c| !self.revoked.contains(c)).collect();
        // The manifest's icon and translations travel with it, as `rwp pack` packages them.
        let mut files = BTreeMap::from([("plugin.wasm".to_string(), wasm)]);
        for path in manifest.icon.iter().chain(manifest.translations.values()) {
            let p = crate::plugin_dir(&self.name).join(path);
            files.insert(path.clone(), std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?);
        }
        let pkg = Package::build(manifest, files).map_err(|e| anyhow!("packaging {}: {e}", self.name))?;
        let id = pkg.manifest().id.clone();

        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let bridge = MemoryBridge::new();
        let mgr = {
            let _g = rt.enter();
            PluginManager::new(bridge.clone(), self.policy)?
        };
        rt.block_on(mgr.load(&pkg, &approved, self.config)).map_err(|e| anyhow!("loading {}: {e}", self.name))?;
        Ok(Hosted { rt, bridge, mgr, id, api })
    }
}

/// A plugin running in the production host. Unloaded on drop.
///
/// A blocking API with its own tokio runtime: use it from plain `#[test]`s (or threads),
/// not from inside an async runtime, where blocking on another runtime panics.
pub struct Hosted {
    rt: tokio::runtime::Runtime,
    bridge: Arc<MemoryBridge>,
    mgr: PluginManager,
    id: String,
    api: String,
}

impl Hosted {
    /// `name` is the directory under `plugins/`.
    #[allow(clippy::new_ret_no_self, reason = "starts a builder")]
    pub fn new(name: &str) -> HostedBuilder {
        let policy = HostPolicy {
            // Hosted mode exists to run the draft too; the setting only guards production.
            experimental_async: true,
            restart_base: Duration::from_millis(20),
            restart_max: Duration::from_millis(200),
            ..HostPolicy::default()
        };
        HostedBuilder { name: name.into(), config: Value::Object(Default::default()), revoked: vec![], policy }
    }

    /// The plugin id from the manifest.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The contract the plugin was built against (`0.1.0`, `0.2.0`, `0.3.0-draft`).
    pub fn api(&self) -> &str {
        &self.api
    }

    pub fn status(&self) -> Option<PluginStatus> {
        self.mgr.status(&self.id)
    }

    /// The in-memory home the plugin talks to (states, events, logs, storage, HTTP log).
    pub fn bridge(&self) -> &MemoryBridge {
        &self.bridge
    }

    /// Call `domain.service` as a user would, with a fresh context. Waits for the answer.
    pub fn call(&self, service: &str, targets: &[&str], data: Value) -> Result<Option<Value>, String> {
        self.call_with(service, targets, data, None)
    }

    /// [`Hosted::call`] with a given context (to check what the plugin links to it).
    pub fn call_with(
        &self,
        service: &str,
        targets: &[&str],
        data: Value,
        context: Option<Context>,
    ) -> Result<Option<Value>, String> {
        let (domain, service) = service.split_once('.').ok_or_else(|| format!("{service}: expected domain.service"))?;
        let call = ServiceCall {
            domain: domain.into(),
            service: service.into(),
            data,
            target_entity_ids: targets.iter().map(ToString::to_string).collect(),
            return_response: true,
            context,
        };
        self.rt.block_on(self.bridge.call(call)).map_err(|e| e.to_string())
    }

    /// Change the config and wait for the plugin to finish applying it or restarting.
    pub fn reconfigure(&self, config: Value) -> Result<()> {
        self.rt.block_on(self.mgr.set_config(&self.id, None, config)).map_err(|e| anyhow!("{e}"))?;
        let start = Instant::now();
        loop {
            match self.status() {
                Some(PluginStatus::Running) => return Ok(()),
                Some(PluginStatus::Starting | PluginStatus::Restarting { .. } | PluginStatus::Waiting { .. })
                    if start.elapsed() < Duration::from_secs(15) => {}
                status => bail!("{} did not become ready after reconfiguration: {status:?}", self.id),
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn state(&self, entity_id: &str) -> Option<EntityState> {
        self.bridge.state(entity_id)
    }

    /// Entity ids the plugin owns.
    pub fn entity_ids(&self) -> Vec<String> {
        self.bridge.entity_ids().into_iter().filter(|e| self.bridge.owner(e).as_deref() == Some(&self.id)).collect()
    }

    /// Wait (real time) until `entity_id` exists and `pred` holds.
    pub fn wait_for(
        &self,
        entity_id: &str,
        pred: impl Fn(&EntityState) -> bool,
        timeout: Duration,
    ) -> Result<EntityState> {
        let start = Instant::now();
        loop {
            if let Some(s) = self.state(entity_id).filter(|s| pred(s)) {
                return Ok(s);
            }
            if start.elapsed() > timeout {
                bail!("{entity_id} did not reach the expected state in {timeout:?}; it is {:?}", self.state(entity_id));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Write a state as another integration (fires `state_changed`).
    pub fn set_foreign(&self, entity_id: &str, state: &str, attributes: Value) {
        self.bridge.set_external_state(entity_id, state, attributes);
    }

    /// Events fired on the bus, by anyone, oldest first.
    pub fn events(&self) -> Vec<Event> {
        self.bridge.fired_events()
    }

    /// This plugin's log lines.
    pub fn logs(&self) -> Vec<(LogLevel, String)> {
        self.bridge.logs().into_iter().filter(|(p, _, _)| *p == self.id).map(|(_, l, m)| (l, m)).collect()
    }

    /// Service calls the plugin made: ("domain.service", the incoming call it was made for).
    pub fn outbound_calls(&self) -> Vec<(String, Option<Context>)> {
        self.bridge.outgoing_calls().into_iter().filter(|(p, _, _)| *p == self.id).map(|(_, s, c)| (s, c)).collect()
    }
}

impl Drop for Hosted {
    fn drop(&mut self) {
        let _ = self.rt.block_on(self.mgr.unload(&self.id));
    }
}
