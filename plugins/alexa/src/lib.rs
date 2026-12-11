//! Amazon Alexa — SCAFFOLD.
//!
//! Status-only development preview. No credentials or network permissions are requested.
//! Protocol plans live in README.md and docs/integrations.md.
//!
//! Next steps:
//!   1. Port aioamazondevices login (OTP, register device, refresh token)
//!   2. List devices: alexa.amazon.com/api/devices-v2/device
//!   3. media_player per Echo + notify-style alexa.announce service
//!   4. Rate-limit polling; back off on 429

use runewatt_plugin_sdk::prelude::*;
struct Scaffold {
    _status: Entity,
}

impl Plugin for Scaffold {
    fn init(_config: Config) -> Result<Self> {
        let status = Entity::register(
            EntityDescription::new("sensor", "scaffold-status").name("Amazon Alexa Status").diagnostic(),
            "scaffold",
            json!({ "next_steps": ["Port aioamazondevices login (OTP, register device, refresh token)", "List devices: alexa.amazon.com/api/devices-v2/device", "media_player per Echo + notify-style alexa.announce service", "Rate-limit polling; back off on 429"] }),
        )?;
        warn!("Amazon Alexa is a nonfunctional development preview; see docs/integrations.md");
        Ok(Scaffold { _status: status })
    }
}

export_plugin!(Scaffold);
