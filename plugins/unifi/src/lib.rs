//! UniFi Network — SCAFFOLD.
//!
//! Status-only development preview. No credentials or network permissions are requested.
//! Protocol plans live in README.md and docs/integrations.md.
//!
//! Next steps:
//!   1. sites -> pick config.site
//!   2. clients -> device_tracker per tracked MAC (home/not_home)
//!   3. devices -> sensor per AP/switch (state, uptime, clients)
//!   4. Pin the console certificate (TOFU) like the Hue plugin

use runewatt_plugin_sdk::prelude::*;
struct Scaffold {
    _status: Entity,
}

impl Plugin for Scaffold {
    fn init(_config: Config) -> Result<Self> {
        let status = Entity::register(
            EntityDescription::new("sensor", "scaffold-status").name("UniFi Network Status").diagnostic(),
            "scaffold",
            json!({ "next_steps": ["sites -> pick config.site", "clients -> device_tracker per tracked MAC (home/not_home)", "devices -> sensor per AP/switch (state, uptime, clients)", "Pin the console certificate (TOFU) like the Hue plugin"] }),
        )?;
        warn!("UniFi Network is a nonfunctional development preview; see docs/integrations.md");
        Ok(Scaffold { _status: status })
    }
}

export_plugin!(Scaffold);
