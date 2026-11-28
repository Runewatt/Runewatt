//! Amazon Alexa — SCAFFOLD.
//!
//! Status: compiles, validates its config, and registers a diagnostic entity
//! that says it is a scaffold. Protocol plan and contract notes live in
//! runewatt-plugin.json ("x-notes") and docs/INTEGRATIONS.md.
//!
//! Next steps:
//!   1. Port aioamazondevices login (OTP, register device, refresh token)
//!   2. List devices: alexa.amazon.com/api/devices-v2/device
//!   3. media_player per Echo + notify-style alexa.announce service
//!   4. Rate-limit polling; back off on 429

use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[allow(dead_code)]
struct Cfg {
    email: String,
    password: String,
    #[serde(default)]
    otp_secret: Option<String>,
    #[serde(default)]
    region: Option<String>,
}

struct Scaffold {
    _status: Entity,
}

impl Plugin for Scaffold {
    fn init(config: Config) -> Result<Self> {
        let _cfg: Cfg = config.de()?;
        let status = Entity::register(
            EntityDescription::new("sensor", "scaffold-status").name("Amazon Alexa Status").diagnostic(),
            "scaffold",
            json!({ "next_steps": ["Port aioamazondevices login (OTP, register device, refresh token)", "List devices: alexa.amazon.com/api/devices-v2/device", "media_player per Echo + notify-style alexa.announce service", "Rate-limit polling; back off on 429"] }),
        )?;
        warn!("Amazon Alexa is a scaffold; see docs/INTEGRATIONS.md");
        Ok(Scaffold { _status: status })
    }
}

export_plugin!(Scaffold);
