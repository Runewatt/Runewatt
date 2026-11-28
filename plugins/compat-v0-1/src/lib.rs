//! Test fixture: a plugin built against the frozen `runewatt:plugin@0.1.0` contract, with raw
//! bindings. Hosts must keep loading it while 0.1 is the supported previous version.
//!
//! Registers `sensor.compat_ticks`, counts timer ticks into it and answers
//! `compat_v0_1.echo` (returns the call data) and `compat_v0_1.fail` (returns an error).

wit_bindgen::generate!({
    path: "../../wit/v0.1.0",
    world: "runewatt:plugin/plugin@0.1.0",
});

use exports::runewatt::plugin::{handlers, lifecycle};
use runewatt::plugin::{entities, services, timers, types as t};
use std::cell::Cell;

thread_local! {
    static TICKS: Cell<u64> = const { Cell::new(0) };
}

struct Compat;

fn update(ticks: u64) -> Result<(), String> {
    let state = t::StateUpdate { state: ticks.to_string(), attributes: "{}".into() };
    entities::update("sensor.compat_ticks", &state).map_err(|e| format!("{e:?}"))
}

impl lifecycle::Guest for Compat {
    fn init(_config: String) -> Result<(), String> {
        let desc = t::EntityDescription {
            domain: "sensor".into(),
            unique_id: "ticks".into(),
            name: Some("Compat ticks".into()),
            device_class: None,
            icon: None,
            unit_of_measurement: None,
            state_class: None,
            supported_features: 0,
            entity_category: None,
            device: None,
        };
        let initial = t::StateUpdate { state: "0".into(), attributes: "{}".into() };
        entities::register(&desc, &initial).map_err(|e| format!("{e:?}"))?;
        for service in ["echo", "fail"] {
            services::register(&t::ServiceDescription {
                domain: "compat_v0_1".into(),
                service: service.into(),
                name: None,
                description: None,
                fields_schema: None,
                response: t::ResponseMode::Optional,
            })
            .map_err(|e| format!("{e:?}"))?;
        }
        timers::set_interval(100).map_err(|e| format!("{e:?}"))?;
        Ok(())
    }
    fn shutdown() {}
}

impl handlers::Guest for Compat {
    fn on_event(_event: t::Event) -> Result<(), String> {
        Ok(())
    }
    fn on_service_call(call: t::ServiceCall) -> Result<Option<String>, String> {
        match call.service.as_str() {
            "echo" => Ok(Some(call.data)),
            _ => Err("compat fixture failed on purpose".into()),
        }
    }
    fn on_timer(_timer_id: u64) -> Result<(), String> {
        let n = TICKS.with(|c| {
            c.set(c.get() + 1);
            c.get()
        });
        update(n)
    }
}

export!(Compat);
