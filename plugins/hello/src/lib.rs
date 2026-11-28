//! The spec's minimal example: one sensor, refreshed every minute.
use runewatt_plugin_sdk::prelude::*;

struct Hello {
    sensor: Entity,
    ticks: u64,
}

impl Plugin for Hello {
    fn init(_config: Config) -> Result<Self> {
        let sensor =
            Entity::register(EntityDescription::new("sensor", "greeting").name("Greeting"), "hello", json!({}))?;
        timers::every("refresh", Duration::from_secs(60))?;
        info!("hello plugin started as {}", sensor.id);
        Ok(Hello { sensor, ticks: 0 })
    }
    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.ticks += 1;
        self.sensor.set("still here", json!({ "ticks": self.ticks }))?;
        Ok(())
    }
}

export_plugin!(Hello);
