//! Resource policy and capability grants.

use runewatt_pkg::{Capability, LanCapability, Manifest, ShapeLimits, glob_match};
use std::net::IpAddr;
use std::time::Duration;

/// Host-wide limits. Manifest requests are clamped to these.
#[derive(Debug, Clone)]
pub struct HostPolicy {
    /// Ceiling for a plugin's linear memory, whatever the manifest asks.
    pub max_memory_bytes: usize,
    /// Fuel (≈ wasm instructions) per export call. Exhaustion traps the call.
    pub fuel_per_call: u64,
    /// Yield to the async runtime every this much fuel, so a busy plugin can't
    /// starve others on the same thread.
    pub fuel_yield_interval: u64,
    /// Wall-clock cap per export call, including time spent in host calls.
    pub call_timeout: Duration,
    /// Wall-clock cap for `init`.
    pub init_timeout: Duration,
    /// How long a caller waits for a plugin to answer a service call (capped by
    /// `call_timeout`). A late answer is discarded; queued calls whose caller has given
    /// up are skipped, so a slow plugin can't stack up waits (review H2).
    pub service_call_deadline: Duration,
    /// Service calls a plugin may have queued or running at once; more are refused
    /// immediately with `unavailable`.
    pub max_inflight_calls: usize,
    /// After this many consecutive missed service-call deadlines the instance is
    /// abandoned and restarted like a crash (and eventually disabled).
    pub max_call_timeouts: u32,
    pub max_entities: usize,
    pub max_timers: usize,
    pub min_timer_period: Duration,
    pub max_subscriptions: usize,
    pub max_storage_bytes: u64,
    pub max_storage_value: usize,
    /// Event data / service data / responses / config.
    pub max_json_bytes: usize,
    /// Attributes of one entity (HA's recorder drops attributes over 16 KiB).
    pub max_attributes_bytes: usize,
    /// Estimated host heap one entity's parsed attributes may take (gate H1-a). JSON text
    /// is bounded by `max_attributes_bytes`, but a tree of small numbers costs ~40x that.
    pub max_attributes_cost: usize,
    /// JSON values (nodes) allowed in one attributes object.
    pub max_attributes_nodes: usize,
    /// Host memory a plugin may pin through entity state: sum over its entities of the
    /// estimated heap of state + parsed attributes + a fixed per-entity overhead (review H1,
    /// gate H1-a).
    pub max_state_bytes_total: usize,
    /// The same, summed over all plugins together.
    pub max_state_bytes_global: usize,
    /// Per-plugin floor that the global budget can't take away (v0.2-rerun L-B): a plugin may
    /// always grow its own state up to this many bytes, even when other plugins have filled
    /// the global budget. Worst-case total is `max_state_bytes_global + plugins x floor`.
    pub state_bytes_floor: usize,
    /// Sustained state writes per second per plugin (token bucket refill rate).
    pub state_writes_per_sec: f64,
    /// Burst size of the state-write token bucket.
    pub state_write_burst: f64,
    /// Sustained event fires per second per plugin (gate N2: own-domain events were free and
    /// unlimited, so one plugin could fill every slow WebSocket subscriber's queue).
    pub event_fires_per_sec: f64,
    /// Burst size of the event-fire token bucket.
    pub event_fire_burst: f64,
    /// Max JSON size of the data of one fired event (smaller than `max_json_bytes`: events
    /// fan out to every subscriber).
    pub max_event_bytes: usize,
    /// Sustained log lines per second per plugin (gate L-9); excess lines are dropped and
    /// counted.
    pub log_lines_per_sec: f64,
    pub log_burst: f64,
    /// Max length of names, icons, units, device fields and other description strings.
    pub max_text_len: usize,
    /// Max JSON size of a service's `fields-schema`.
    pub max_schema_bytes: usize,
    pub max_state_len: usize,
    pub max_log_len: usize,
    pub http_max_timeout: Duration,
    pub http_max_request_body: usize,
    pub http_max_response_body: usize,
    /// Outbound WebSockets (`runewatt:websocket`) one plugin instance may hold open.
    pub websocket_max_sockets: usize,
    /// Largest WebSocket message either way. A larger received one closes the socket.
    pub websocket_max_message: usize,
    /// Received WebSocket data buffered per socket until the plugin reads it. A plugin that
    /// stops reading has its socket closed rather than growing this.
    pub websocket_receive_queue_bytes: usize,
    /// Received WebSocket messages buffered per socket.
    pub websocket_receive_queue_messages: usize,
    /// Cap on connecting, TLS and the WebSocket upgrade.
    pub websocket_connect_timeout: Duration,
    /// Cap on one SMTP session (`runewatt:smtp`): connecting, TLS, sign-in and the message.
    pub smtp_max_timeout: Duration,
    /// SMTP sessions (sends and connection checks) one plugin may start per hour, on
    /// average, and how many it may start back to back.
    pub smtp_sessions_per_hour: f64,
    pub smtp_session_burst: f64,
    /// Restart backoff: base * 2^n, capped.
    pub restart_base: Duration,
    pub restart_max: Duration,
    /// Give up (status `Disabled`) after this many consecutive failures.
    pub max_consecutive_failures: u32,
    /// Mailbox size per plugin.
    pub mailbox: usize,
    /// How plugin code is executed. See [`EngineKind`].
    pub engine: EngineKind,
    /// Run plugins built for the experimental async contract (`runewatt:plugin@0.3.0-draft`,
    /// WASI 0.3 component-model async) on a separate engine. On by default; embedders
    /// may explicitly disable it. The component must implement the declared contract.
    pub experimental_async: bool,
    /// Async plugins: how much fuel each instance gets per second of wall time (they run
    /// continuously, so the budget is a rate rather than a per-call allowance).
    pub async_fuel_per_sec: u64,
    /// Module-shape caps checked before compiling (v0.4). Clamped to
    /// [`ShapeLimits::default`] at load: a host can tighten them, never loosen them.
    pub module_limits: ShapeLimits,
    /// This machine's addresses, never reachable through `runewatt:lan`. `None` detects them
    /// from the network interfaces when the first LAN plugin loads.
    pub lan_self_ips: Option<Vec<IpAddr>>,
    /// Default gateway(s), reachable through `runewatt:lan` only via an address the user typed
    /// into a plugin's config. `None` detects them (Linux; elsewhere none are known).
    pub lan_gateways: Option<Vec<IpAddr>>,
    /// Extra hosts/addresses the operator declares part of the LAN (containers, tunnels):
    /// exact host names or IP addresses.
    pub lan_extra_hosts: Vec<String>,
    /// First port handed out to plugin listeners (stable per plugin + listener name).
    pub lan_listen_port_base: u16,
    /// Address announced in plugin mDNS records when the host can't tell its own.
    pub lan_advertise_ip: Option<IpAddr>,
    /// Reach the LAN through the LAN agent at this address (a Unix socket path or
    /// `tcp://ip:port`) instead of this machine's own network (docs/lan-deployment.md, option C).
    pub lan_agent: Option<String>,
}

/// How plugin code runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum EngineKind {
    /// Cranelift compiles wasm to native code (the default; fastest).
    #[default]
    Cranelift,
    /// Cranelift compiles wasm to Pulley bytecode, run by wasmtime's portable interpreter.
    /// No native code is generated from plugin input, so native-backend lowering bugs (such
    /// as CVE-2026-115893's aarch64 `br_table`) are unreachable. Shared Cranelift IR bugs
    /// can still produce bad bytecode, so this is an extra layer, not immunity. Slower; see
    /// `docs/security.md` for measurements.
    Pulley,
}

impl std::str::FromStr for EngineKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "cranelift" => Ok(EngineKind::Cranelift),
            "pulley" => Ok(EngineKind::Pulley),
            other => Err(format!("unknown plugin engine {other:?} (expected cranelift or pulley)")),
        }
    }
}

impl Default for HostPolicy {
    fn default() -> Self {
        HostPolicy {
            max_memory_bytes: 256 << 20,
            fuel_per_call: 4_000_000_000,
            fuel_yield_interval: 10_000_000,
            call_timeout: Duration::from_secs(30),
            init_timeout: Duration::from_secs(60),
            service_call_deadline: Duration::from_secs(10),
            max_inflight_calls: 4,
            max_call_timeouts: 3,
            max_entities: 500,
            max_timers: 64,
            min_timer_period: Duration::from_millis(100),
            max_subscriptions: 32,
            max_storage_bytes: 16 << 20,
            max_storage_value: 1 << 20,
            max_json_bytes: 64 << 10,
            max_attributes_bytes: 16 << 10,
            max_attributes_cost: 128 << 10,
            max_attributes_nodes: 2048,
            max_state_bytes_total: 4 << 20,
            max_state_bytes_global: 32 << 20,
            state_bytes_floor: 512 << 10,
            state_writes_per_sec: 20.0,
            state_write_burst: 200.0,
            event_fires_per_sec: 10.0,
            event_fire_burst: 50.0,
            max_event_bytes: 16 << 10,
            log_lines_per_sec: 20.0,
            log_burst: 200.0,
            max_text_len: 255,
            max_schema_bytes: 16 << 10,
            max_state_len: 255,
            max_log_len: 4096,
            http_max_timeout: Duration::from_secs(30),
            http_max_request_body: 1 << 20,
            http_max_response_body: 4 << 20,
            websocket_max_sockets: 4,
            websocket_max_message: 1 << 20,
            websocket_receive_queue_bytes: 2 << 20,
            websocket_receive_queue_messages: 256,
            websocket_connect_timeout: Duration::from_secs(15),
            smtp_max_timeout: Duration::from_secs(60),
            smtp_sessions_per_hour: 60.0,
            smtp_session_burst: 10.0,
            restart_base: Duration::from_secs(1),
            restart_max: Duration::from_secs(300),
            max_consecutive_failures: 8,
            mailbox: 256,
            engine: EngineKind::Cranelift,
            experimental_async: true,
            async_fuel_per_sec: 1_000_000_000,
            module_limits: ShapeLimits::default(),
            lan_self_ips: None,
            lan_gateways: None,
            lan_extra_hosts: vec![],
            lan_listen_port_base: runewatt_lan::policy::LISTEN_PORT_BASE,
            lan_advertise_ip: None,
            lan_agent: None,
        }
    }
}

/// What a specific plugin may do: requested ∩ approved, plus limits.
#[derive(Debug, Clone)]
pub struct Grants {
    pub domains: Vec<String>,
    /// Entity domains the manifest declares (and the user saw on the consent sheet).
    pub entity_domains: Vec<String>,
    pub capabilities: Vec<Capability>,
    pub network_allow: Vec<String>,
    pub network_defaults: serde_json::Value,
    pub allow_insecure_http: bool,
    pub memory_bytes: usize,
    pub storage_bytes: u64,
    /// The manifest declares the `runewatt:lan@0.1.0` extension.
    pub lan_extension: bool,
    /// The manifest declares the `runewatt:udp@0.1.0` extension.
    pub udp_extension: bool,
    /// The manifest declares the `runewatt:ble@0.1.0` extension.
    pub ble_extension: bool,
    /// The manifest declares the `runewatt:serial@0.1.0` extension.
    pub serial_extension: bool,
}

impl Grants {
    /// Grants for a manifest given the user's approved capability strings.
    /// Approvals for capabilities the manifest didn't request are ignored.
    pub fn from_manifest(m: &Manifest, approved: &[String], policy: &HostPolicy) -> Self {
        let capabilities: Vec<Capability> = m
            .capabilities
            .iter()
            .filter(|r| approved.contains(&r.capability))
            .filter_map(|r| r.capability.parse().ok())
            .collect();
        let net = capabilities.contains(&Capability::NetworkHttp);
        Grants {
            domains: m.domains.clone(),
            entity_domains: crate::compat::entity_domains(m),
            network_allow: if net { m.network.allow.clone() } else { vec![] },
            network_defaults: runewatt_pkg::config_schema::with_defaults(
                m.config_schema.as_ref(),
                &serde_json::json!({}),
            ),
            allow_insecure_http: net && m.network.allow_insecure_http,
            lan_extension: m.has_extension(runewatt_lan::EXTENSION),
            udp_extension: m.has_extension(runewatt_lan::UDP_EXTENSION),
            ble_extension: m.has_extension(runewatt_lan::BLE_EXTENSION),
            serial_extension: m.has_extension(runewatt_lan::SERIAL_EXTENSION),
            capabilities,
            memory_bytes: ((m.limits.memory_mb as usize) << 20).min(policy.max_memory_bytes),
            storage_bytes: ((m.limits.storage_kb as u64) << 10).min(policy.max_storage_bytes),
        }
    }

    pub fn owns_domain(&self, domain: &str) -> bool {
        !crate::compat::is_reserved_domain(domain) && self.domains.iter().any(|d| d == domain)
    }

    /// Entity creation is limited to the declared `entity_domains` (review H2).
    pub fn may_create_entity(&self, domain: &str) -> bool {
        self.entity_domains.iter().any(|d| d == domain)
    }

    pub fn can_read(&self, entity_id: &str) -> bool {
        self.capabilities.iter().any(|c| c.allows_read(entity_id))
    }

    pub fn can_call(&self, domain: &str, service: &str) -> bool {
        self.capabilities.iter().any(|c| c.allows_call(domain, service))
    }

    pub fn can_subscribe(&self, event_type: &str) -> bool {
        self.capabilities.iter().any(|c| c.allows_subscribe(event_type))
    }

    /// Own-domain events (`<domain>` or `<domain>_*`) are allowed without a grant, except
    /// core event types (`call_service`, `*_registry_updated`, ...), which can never be
    /// claimed through a domain name (review M2). An explicit `events:fire:<type>` grant
    /// is required for anything else; `state_changed`/`state_reported` are refused even then.
    pub fn can_fire(&self, event_type: &str) -> bool {
        if matches!(event_type, "state_changed" | "state_reported") {
            return false;
        }
        let own = self
            .domains
            .iter()
            .filter(|d| !crate::compat::is_reserved_domain(d))
            .any(|d| event_type == d || event_type.strip_prefix(d.as_str()).is_some_and(|r| r.starts_with('_')));
        (own && !crate::compat::is_core_event(event_type))
            || self.capabilities.iter().any(|c| c.allows_fire(event_type))
    }

    pub fn has_network(&self) -> bool {
        self.capabilities.contains(&Capability::NetworkHttp)
    }

    /// Granted `lan:*` capabilities.
    pub fn lan(&self) -> Vec<LanCapability> {
        self.capabilities.iter().filter_map(|c| c.as_lan().cloned()).collect()
    }

    /// Granted `ble:*` capabilities.
    pub fn ble(&self) -> Vec<runewatt_pkg::ble::BleCapability> {
        self.capabilities.iter().filter_map(|c| c.as_ble().cloned()).collect()
    }

    /// Granted `dev:serial:*` capabilities.
    pub fn serial(&self) -> Vec<runewatt_pkg::serial::SerialCapability> {
        self.capabilities.iter().filter_map(|c| c.as_serial().cloned()).collect()
    }

    pub fn host_allowed(&self, host: &str) -> bool {
        self.host_allowed_with_config(host, &serde_json::Value::Null)
    }

    pub fn host_allowed_with_config(&self, host: &str, config: &serde_json::Value) -> bool {
        let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
        let mut settings = self.network_defaults.clone();
        if let (Some(defaults), Some(values)) = (settings.as_object_mut(), config.as_object()) {
            defaults.extend(values.clone());
        }
        runewatt_pkg::manifest::resolve_network_allow(&self.network_allow, &settings)
            .iter()
            .any(|p| glob_match(p, &host))
    }
}

/// Lowercase identifier: `[a-z][a-z0-9_]*`, ≤ 64.
pub(crate) fn is_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod network_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn configured_network_grants_follow_settings_and_cannot_add_wildcards() {
        let manifest: Manifest = serde_json::from_value(json!({"manifest_version":1,"id":"test.network","name":"Network","version":"1.0.0","api":"0.2.0","domains":["test_network"],
            "capabilities":[{"capability":"network:http","reason":"Chosen server"}],"network":{"allow":["{config.server}"]},
            "config_schema":{"type":"object","properties":{"server":{"type":"string","default":"https://ntfy.sh"}}}})).unwrap();
        let g = Grants::from_manifest(&manifest, &["network:http".into()], &HostPolicy::default());
        assert!(g.host_allowed("ntfy.sh"));
        let changed = json!({"server":"https://notify.example.com:8443"});
        assert!(g.host_allowed_with_config("notify.example.com", &changed));
        assert!(!g.host_allowed_with_config("ntfy.sh", &changed));
        assert!(!g.host_allowed_with_config("child.notify.example.com", &changed));
        assert!(!g.host_allowed_with_config("anything.example.com", &json!({"server":"*.example.com"})));
        let denied = Grants::from_manifest(&manifest, &[], &HostPolicy::default());
        assert!(!denied.host_allowed_with_config("notify.example.com", &changed));
    }
}
