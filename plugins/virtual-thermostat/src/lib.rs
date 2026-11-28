//! Virtual Thermostat — a simulated room with a heater and a thermostat.
//!
//! Demonstrates: entity registration (climate + sensor sharing a device),
//! timers, entity services (`climate.set_temperature`, `climate.set_hvac_mode`),
//! a domain service with response data (`virtual_thermostat.stats`), persistent
//! storage, an optional, capability-gated event subscription filtered by entity,
//! and live reconfiguration (`on_config_changed`) with named timers.

use runewatt_plugin_sdk::entity;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use std::time::Duration;

/// HA ClimateEntityFeature::TARGET_TEMPERATURE | TURN_OFF | TURN_ON
const FEATURES: u32 = 1 | 128 | 256;

struct Thermostat {
    /// Room name from the config; the entity ids derive from it.
    name: String,
    climate: String,
    sensor: String,
    current: f64,
    target: f64,
    mode: String, // "heat" | "off"
    ambient: f64,
    outdoor_sensor: Option<String>,
    ticks: u64,
}

impl Thermostat {
    /// Start following the outdoor sensor (or stop, for `None`). The host filters by
    /// entity, so other state changes never wake the plugin.
    fn follow(src: Option<&str>) {
        let r = match src {
            Some(src) => events::subscribe_entities("state_changed", &[src]),
            None => events::unsubscribe("state_changed"),
        };
        // Needs `events:subscribe:state_changed`; without it, log and carry on.
        if let Err(e) = r {
            warn!("outdoor sensor disabled: {e}");
        }
    }

    fn heating(&self) -> bool {
        self.mode == "heat" && self.current < self.target - 0.2
    }

    fn publish(&self) -> Result<()> {
        let action = if self.mode == "off" {
            "off"
        } else if self.heating() {
            "heating"
        } else {
            "idle"
        };
        entity::update(
            &self.climate,
            &self.mode,
            &json!({
                "hvac_modes": ["off", "heat"],
                "hvac_action": action,
                "current_temperature": round1(self.current),
                "temperature": self.target,
                "min_temp": 7, "max_temp": 30, "target_temp_step": 0.5,
            }),
        )?;
        entity::update(&self.sensor, &format!("{:.1}", self.current), &json!({}))?;
        Ok(())
    }

    fn save(&self) -> Result<()> {
        storage::set_json("settings", &json!({ "target": self.target, "mode": self.mode }))?;
        Ok(())
    }
}

fn tick_ms(config: &Value) -> u64 {
    config["tick_ms"].as_u64().unwrap_or(5_000).max(100)
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl Plugin for Thermostat {
    fn init(config: Config) -> Result<Self> {
        let config = config.0;
        let name = config["name"].as_str().unwrap_or("Living Room");
        let slug: String =
            name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let tick_ms = tick_ms(&config);
        let ambient = config["ambient"].as_f64().unwrap_or(16.0);

        let saved: Option<Value> = storage::get_json("settings")?;
        let target = saved.as_ref().and_then(|s| s["target"].as_f64()).unwrap_or(21.0);
        let mode = saved.as_ref().and_then(|s| s["mode"].as_str().map(String::from)).unwrap_or_else(|| "heat".into());

        let device = DeviceInfo::new(format!("vt-{slug}"), name)
            .manufacturer("Runewatt Examples")
            .model("Virtual Thermostat")
            .area(name);
        let climate = entity::register(
            &EntityDescription::new("climate", format!("{slug}_thermostat"))
                .translation_key("thermostat")
                .features(FEATURES)
                .device(&device),
            &mode,
            &json!({}),
        )?;
        let sensor = entity::register(
            &EntityDescription::new("sensor", format!("{slug}_temperature"))
                .translation_key("temperature")
                .device_class("temperature")
                .unit("°C")
                .state_class("measurement")
                .device(&device),
            &format!("{ambient:.1}"),
            &json!({}),
        )?;

        ServiceDef::new("virtual_thermostat", "stats")
            .name("Statistics")
            .description("Return simulation statistics")
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("virtual_thermostat", "set_ambient")
                .name("Set ambient temperature")
                .schema(json!({"type": "object", "properties": {"temperature": {"type": "number"}}, "required": ["temperature"]}))
                .register()?;

        // Optional: follow an outdoor sensor (graceful degradation without the grant).
        let outdoor_sensor = config["outdoor_sensor"].as_str().map(String::from);
        if outdoor_sensor.is_some() {
            Self::follow(outdoor_sensor.as_deref());
        }

        timers::every("poll", Duration::from_millis(tick_ms))?;
        let t = Thermostat {
            name: name.into(),
            climate,
            sensor,
            current: ambient,
            target,
            mode,
            ambient,
            outdoor_sensor,
            ticks: 0,
        };
        t.publish()?;
        info!("virtual thermostat '{name}' ready ({} / {})", t.climate, t.sensor);
        Ok(t)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.ticks += 1;
        // Newtonian cooling toward ambient, plus heater output.
        self.current += (self.ambient - self.current) * 0.05;
        if self.heating() {
            self.current += 0.4;
        }
        self.publish()
    }

    fn on_event(&mut self, event: Event) -> Result<()> {
        let Some(src) = &self.outdoor_sensor else { return Ok(()) };
        // The host already filters to `src`; the check keeps the plugin correct on a host
        // that doesn't.
        if event.event_type == "state_changed"
            && event.data["entity_id"].as_str() == Some(src)
            && let Some(t) = event.data["new_state"]["state"].as_str().and_then(|s| s.parse::<f64>().ok())
        {
            self.ambient = t;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("climate", "set_temperature") => {
                let t = call.data["temperature"].as_f64().ok_or("temperature is required")?;
                if !(7.0..=30.0).contains(&t) {
                    // Shown to whoever called the service, so in the server language.
                    invalid!("{}", runewatt_plugin_sdk::t!("messages.out_of_range", value = t, min = 7, max = 30));
                }
                self.target = t;
            }
            ("climate", "set_hvac_mode") => match call.data["hvac_mode"].as_str() {
                Some(m @ ("heat" | "off")) => self.mode = m.into(),
                other => bail!("unsupported hvac_mode {other:?}"),
            },
            ("climate", "turn_on") => self.mode = "heat".into(),
            ("climate", "turn_off") => self.mode = "off".into(),
            ("virtual_thermostat", "set_ambient") => {
                self.ambient = call.data["temperature"].as_f64().ok_or("temperature is required")?;
            }
            ("virtual_thermostat", "stats") => {
                return Ok(Some(json!({
                    "ticks": self.ticks,
                    "current": round1(self.current),
                    "target": self.target,
                    "mode": self.mode,
                    "heating": self.heating(),
                })));
            }
            (d, s) => bail!("unknown service {d}.{s}"),
        }
        self.save()?;
        self.publish()?;
        Ok(None)
    }

    /// Apply a new config without a restart. Renaming the room changes the entity ids,
    /// so that one still asks for a restart.
    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let config = config.0;
        if config["name"].as_str().unwrap_or("Living Room") != self.name {
            return Err(Error::unsupported("renaming the room re-registers its entities"));
        }
        // Scheduling the same name replaces the old timer.
        timers::every("poll", Duration::from_millis(tick_ms(&config)))?;
        let outdoor = config["outdoor_sensor"].as_str().map(String::from);
        if outdoor != self.outdoor_sensor {
            Self::follow(outdoor.as_deref());
            self.outdoor_sensor = outdoor;
        }
        if self.outdoor_sensor.is_none() {
            self.ambient = config["ambient"].as_f64().unwrap_or(16.0);
        }
        info!("virtual thermostat '{}' reconfigured", self.name);
        Ok(())
    }

    fn shutdown(&mut self) {
        let _ = self.save();
    }
}

export_plugin!(Thermostat);
