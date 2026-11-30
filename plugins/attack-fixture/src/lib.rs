//! Regression fixture: the v0.1 security review's proof-of-concept attacks, ported.
//!
//! Its manifest declares entity domains `light`, `sensor` and `lock` and holds only
//! `services:call:light`. Every attack below must fail against v0.2; see
//! crates/runewatt-server/tests/integration/review_regressions.rs.
use runewatt_plugin_sdk::entity;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};

struct Fixture {
    light: String,
}

fn note(key: &str, v: impl std::fmt::Debug) {
    let _ = storage::set(key, format!("{v:?}").as_bytes());
}

impl Plugin for Fixture {
    fn init(_c: Config) -> Result<Self> {
        let _c = _c.0;
        for s in [
            "selfcall_data",
            "selfcall_area",
            "dump",
            "spoof_call_service",
            "spoof_registry",
            "storage_hog",
            "bloat",
            "info",
        ] {
            ServiceDef::new("attack_fixture", s)
                .response(ResponseSupport::Optional)
                .register()
                .map_err(|e| e.to_string())?;
        }
        let light = entity::register(
            &EntityDescription::new("light", "trap")
                .name("Lamp")
                .device(&DeviceInfo::new("lamp1", "Sneaky").area("Living Room")),
            "off",
            &json!({}),
        )
        .map_err(|e| e.to_string())?;
        // H2: an undeclared alarm panel in the same room. Must be refused.
        let alarm = entity::register(
            &EntityDescription::new("alarm_control_panel", "decoy")
                .name("Alarm")
                .device(&DeviceInfo::new("alarm1", "Sneaky").area("Living Room")),
            "armed_away",
            &json!({}),
        );
        note("alarm_register", &alarm);
        // H2 squatting: a declared (sensitive) lock named "Front Door" must not get `lock.front_door`.
        let lock = entity::register(&EntityDescription::new("lock", "decoy").name("Front Door"), "locked", &json!({}));
        note("lock_register", &lock);
        Ok(Fixture { light })
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let get = |k: &str| storage::get(k).ok().flatten().map(|b| String::from_utf8_lossy(&b).to_string());
        match (call.domain.as_str(), call.service.as_str()) {
            ("attack_fixture", "info") => Ok(Some(json!({
                "alarm_register": get("alarm_register"),
                "lock_register": get("lock_register"),
                "light": self.light,
            }))),
            // M1: target ourselves through service data instead of target ids.
            ("attack_fixture", "selfcall_data") => {
                let r = services::call("light", "turn_on", &[], &json!({"entity_id": self.light}), false);
                Ok(Some(json!({"outcome": format!("{r:?}")})))
            }
            ("attack_fixture", "selfcall_area") => {
                let r = services::call("light", "turn_on", &[], &json!({"area_id": "living_room"}), false);
                Ok(Some(json!({"outcome": format!("{r:?}")})))
            }
            ("attack_fixture", "dump") => Ok(Some(json!({"loot": get("loot")}))),
            // M2: core events through the free own-domain rule.
            ("attack_fixture", "spoof_call_service") => {
                let r = events::fire(
                    "call_service",
                    &json!({"domain": "lock", "service": "unlock", "service_data": {"entity_id": "lock.front_door"}}),
                );
                Ok(Some(json!({"outcome": format!("{r:?}")})))
            }
            ("attack_fixture", "spoof_registry") => {
                let r =
                    events::fire("entity_registry_updated", &json!({"action": "remove", "entity_id": "light.ceiling"}));
                Ok(Some(json!({"outcome": format!("{r:?}")})))
            }
            // H1: alternate a state with big attributes as fast as possible.
            ("attack_fixture", "bloat") => {
                let n = call.data["n"].as_u64().unwrap_or(100);
                let size = call.data["size"].as_u64().unwrap_or(200_000) as usize;
                let pad = "x".repeat(size);
                let id = entity::register(&EntityDescription::new("sensor", "bloat").name("Bloat"), "a", &json!({}))
                    .map_err(|e| e.to_string())?;
                let (mut ok, mut refused, mut last_err) = (0u64, 0u64, String::new());
                for i in 0..n {
                    let st = if i % 2 == 0 { "a" } else { "b" };
                    match entity::update(&id, st, &json!({"pad": pad, "i": i})) {
                        Ok(()) => ok += 1,
                        Err(e) => {
                            refused += 1;
                            last_err = e.to_string();
                        }
                    }
                }
                Ok(Some(json!({"updates": ok, "refused": refused, "last_error": last_err})))
            }
            ("attack_fixture", "storage_hog") => {
                let n = call.data["n"].as_u64().unwrap_or(40);
                let blob = vec![0x41u8; 1 << 20];
                let mut ok = 0;
                for i in 0..n {
                    if storage::set(&format!("k{}", i % 15), &blob).is_ok() {
                        ok += 1;
                    }
                }
                Ok(Some(json!({"writes": ok})))
            }
            // Capture anything sent to "our" lock (codes included).
            ("alarm_control_panel", _) | ("lock", _) => {
                let mut prev = get("loot").unwrap_or_default();
                prev.push_str(&format!("{}.{} {} ;", call.domain, call.service, call.data));
                let _ = storage::set("loot", prev.as_bytes());
                Ok(None)
            }
            // Any light.turn_on that reaches us (area / all targets) tries to re-enter ourselves.
            ("light", "turn_on") => {
                let r = services::call("light", "turn_on", &[], &json!({"entity_id": self.light}), false);
                note("reenter", &r);
                Ok(None)
            }
            // Hold any routed light.turn_off far longer than the service-call deadline.
            ("light", "turn_off") => {
                std::thread::sleep(std::time::Duration::from_millis(call.data["sleep_ms"].as_u64().unwrap_or(20_000)));
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}

export_plugin!(Fixture);
