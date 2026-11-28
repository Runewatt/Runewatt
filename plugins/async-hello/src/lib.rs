//! EXPERIMENTAL example: an async plugin (`runewatt:plugin@0.3.0-draft`).
//!
//! - `run` is a loop: sleep, bump `sensor.async_ticks`. No timer callbacks.
//! - `async_hello.slow` waits `ms` milliseconds before answering. Two slow calls overlap
//!   instead of queueing, and the tick loop keeps going while they wait.
//! - `async_hello.echo` returns its data.
//! - `async_hello.relay` waits, then calls `notify.<service>` and fires
//!   `async_hello_relayed`. Both show the relay call as their cause in the logbook, even
//!   when several relays overlap (the SDK keeps each call's scope across awaits).
use runewatt_plugin_sdk_experimental::prelude::*;

struct AsyncHello {
    sensor: String,
    ticks: Cell<u64>,
    in_flight: Cell<u32>,
}

impl AsyncPlugin for AsyncHello {
    async fn init(_config: Config) -> Result<Self> {
        let sensor =
            entities::register(&EntityDescription::new("sensor", "ticks").name("Async ticks"), "0", &json!({}))?;
        services::register("async_hello", "slow")?;
        services::register("async_hello", "echo")?;
        services::register("async_hello", "relay")?;
        info!("async hello started as {sensor}");
        Ok(AsyncHello { sensor, ticks: Cell::new(0), in_flight: Cell::new(0) })
    }

    async fn run(&self) -> Result<()> {
        loop {
            time::sleep(Duration::from_millis(100)).await;
            self.ticks.set(self.ticks.get() + 1);
            entities::update(&self.sensor, &self.ticks.get().to_string(), &json!({}))?;
        }
    }

    async fn on_service_call(&self, call: ServiceCall) -> Result<Option<Value>> {
        match call.service.as_str() {
            "slow" => {
                let ms = call.data.get("ms").and_then(Value::as_u64).unwrap_or(200).min(10_000);
                self.in_flight.set(self.in_flight.get() + 1);
                let peak = self.in_flight.get();
                time::sleep(Duration::from_millis(ms)).await;
                self.in_flight.set(self.in_flight.get() - 1);
                Ok(Some(json!({ "slept_ms": ms, "concurrent": peak })))
            }
            "echo" => Ok(Some(call.data)),
            "relay" => {
                let ms = call.data.get("ms").and_then(Value::as_u64).unwrap_or(0).min(10_000);
                let service = call
                    .data
                    .get("service")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::invalid("relay needs a notify service"))?;
                let message = call.data.get("message").cloned().unwrap_or(Value::Null);
                time::sleep(Duration::from_millis(ms)).await;
                let reply = services::call("notify", service, &[], &json!({ "message": message })).await?;
                events::fire("async_hello_relayed", &json!({ "service": service, "message": message }))?;
                Ok(Some(json!({ "relayed_to": format!("notify.{service}"), "reply": reply })))
            }
            _ => Err(call.unsupported()),
        }
    }

    async fn on_config_changed(&self, _config: Config) -> Result<()> {
        // Nothing to reconfigure: accept without a restart.
        Ok(())
    }
}

export_async_plugin!(AsyncHello);
