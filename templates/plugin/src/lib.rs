//! A Runewatt plugin for a device with a small local HTTP API:
//!
//! - `GET  http://<host>/status` answers `{"on": true}`
//! - `POST http://<host>/set` with `{"on": false}` switches it
//!
//! It shows up as one switch. Change `status_of` and `set_body` (and the paths) to fit your
//! device; AGENTS.md explains how to find out what your device speaks.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(5);
/// Checks in a row the device can miss before it shows as unavailable.
const MISSES: u32 = 3;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default = "default_name")]
    name: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_name() -> String {
    "My device".into()
}
fn default_poll() -> u64 {
    15
}

/// Whether the device is on, from its status answer. Pure, so it's tested below.
pub fn status_of(status: &Value) -> Result<bool> {
    status["on"].as_bool().ok_or_else(|| Error::invalid(format!("no \"on\" in the device's status: {status}")))
}

/// What to send to switch the device on or off.
pub fn set_body(on: bool) -> Value {
    json!({ "on": on })
}

struct Device {
    cfg: Cfg,
    switch: Entity,
    on: bool,
    misses: u32,
}

impl Device {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.cfg.host)
    }

    fn refresh(&mut self) -> Result<()> {
        let got = Request::get(self.url("/status"))
            .timeout(TIMEOUT)
            .send_lan(Trust::PublicRoots)
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json::<Value>())
            .and_then(|v| status_of(&v));
        match got {
            Ok(on) => {
                self.misses = 0;
                self.on = on;
                self.switch.set(if on { "on" } else { "off" }, json!({}))?;
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", self.cfg.name, self.cfg.host);
                    self.switch.unavailable()?;
                }
            }
        }
        Ok(())
    }

    fn set(&mut self, on: bool) -> Result<()> {
        Request::post(self.url("/set"))
            .timeout(TIMEOUT)
            .json(&set_body(on))?
            .send_lan(Trust::PublicRoots)?
            .error_for_status()?;
        self.refresh()
    }
}

impl Plugin for Device {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let device = DeviceInfo::new(format!("my_plugin-{}", cfg.host), cfg.name.clone());
        let desc = EntityDescription::new("switch", format!("{}-power", cfg.host)).name(cfg.name.clone()).device(&device);
        let switch = Entity::register(desc, "unknown", json!({}))?;
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(2)))?;
        let mut me = Device { cfg, switch, on: false, misses: 0 };
        me.refresh()?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.refresh()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if !call.entity_ids.iter().any(|e| *e == self.switch.id) {
            return Ok(None);
        }
        match (call.domain.as_str(), call.service.as_str()) {
            ("switch", "turn_on") => self.set(true)?,
            ("switch", "turn_off") => self.set(false)?,
            ("switch", "toggle") => self.set(!self.on)?,
            _ => return Err(call.unsupported()),
        }
        Ok(None)
    }
}

export_plugin!(Device);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_status() {
        assert!(status_of(&json!({ "on": true })).unwrap());
        assert!(!status_of(&json!({ "on": false, "watts": 3 })).unwrap());
        assert!(status_of(&json!({ "power": 1 })).is_err());
    }

    #[test]
    fn switches() {
        assert_eq!(set_body(true), json!({ "on": true }));
    }
}
