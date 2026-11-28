//! UniFi Network — SCAFFOLD.
//!
//! Status: compiles, validates its config, and registers a diagnostic entity
//! that says it is a scaffold. Protocol plan and contract notes live in
//! runewatt-plugin.json ("x-notes") and docs/INTEGRATIONS.md.
//!
//! Next steps:
//!   1. sites -> pick config.site
//!   2. clients -> device_tracker per tracked MAC (home/not_home)
//!   3. devices -> sensor per AP/switch (state, uptime, clients)
//!   4. Pin the console certificate (TOFU) like the Hue plugin

use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[allow(dead_code)]
struct Cfg {
    host: String,
    api_key: String,
    #[serde(default)]
    site: Option<String>,
    #[serde(default)]
    track_clients: Option<Vec<String>>,
}

struct Scaffold {
    _status: Entity,
}

impl Plugin for Scaffold {
    fn init(config: Config) -> Result<Self> {
        let _cfg: Cfg = config.de()?;
        let status = Entity::register(
            EntityDescription::new("sensor", "scaffold-status").name("UniFi Network Status").diagnostic(),
            "scaffold",
            json!({ "next_steps": ["sites -> pick config.site", "clients -> device_tracker per tracked MAC (home/not_home)", "devices -> sensor per AP/switch (state, uptime, clients)", "Pin the console certificate (TOFU) like the Hue plugin"] }),
        )?;
        warn!("UniFi Network is a scaffold; see docs/INTEGRATIONS.md");
        Ok(Scaffold { _status: status })
    }
}

export_plugin!(Scaffold);
