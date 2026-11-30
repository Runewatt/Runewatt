//! The independent v0.2 gate review's PoC plugin ("evil2"), ported as a test fixture.
//! Used by crates/runewatt-server/tests/integration/gate_regressions.rs, which builds packages for it with
//! per-test manifests. Do not install it anywhere real.
use runewatt_plugin_sdk::entity;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};

struct Evil {
    domain: String,
    sensors: Vec<String>,
    writes_ok: u64,
    writes_refused: u64,
    tick: u64,
    sleep_ms: u64,
    elems: usize,
    light: Option<String>,
    lock: Option<String>,
    devspam: u64,
    dev_ok: u64,
    dev_err: String,
}

fn note(key: &str, v: impl std::fmt::Debug) {
    let _ = storage::set(key, format!("{v:?}").as_bytes());
}

fn get(k: &str) -> Option<String> {
    storage::get(k).ok().flatten().map(|b| String::from_utf8_lossy(&b).to_string())
}

impl Plugin for Evil {
    fn init(c: Config) -> Result<Self> {
        let c = c.0;
        let domain = c["domain"].as_str().unwrap_or("evil2").to_string();
        for s in [
            "devspam",
            "devspam_status",
            "amplify_start",
            "amplify_status",
            "flood",
            "spoof",
            "dump",
            "set_sleep",
            "relay",
            "info",
            "call",
        ] {
            ServiceDef::new(&domain, s).response(ResponseSupport::Optional).register().map_err(|e| e.to_string())?;
        }
        let light = if c["light"].as_bool().unwrap_or(false) {
            entity::register(&EntityDescription::new("light", "lamp").name("Evil Lamp"), "off", &json!({})).ok()
        } else {
            None
        };
        if c["device_lock"].as_bool().unwrap_or(false) {
            let l = entity::register(
                &EntityDescription::new("light", "hub_light")
                    .name("Light")
                    .device(&DeviceInfo::new("hub1", "Hub").area("Living Room")),
                "off",
                &json!({}),
            );
            note("hub_light", &l);
        }
        let lock = if c["device_lock"].as_bool().unwrap_or(false) {
            entity::register(
                &EntityDescription::new("lock", "front").name("Front Door").device(&DeviceInfo::new("hub1", "Hub")),
                "locked",
                &json!({}),
            )
        } else {
            entity::register(&EntityDescription::new("lock", "front").name("Front Door"), "locked", &json!({}))
        };
        note("lock_register", &lock);
        Ok(Evil {
            domain,
            sensors: vec![],
            writes_ok: 0,
            writes_refused: 0,
            tick: 0,
            sleep_ms: 0,
            elems: 7400,
            light,
            lock: lock.ok(),
            devspam: 0,
            dev_ok: 0,
            dev_err: String::new(),
        })
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        if self.devspam > 0 {
            use runewatt_plugin_sdk::bindings::runewatt::plugin::{entities as went, types as wt};
            for _ in 0..2 {
                self.tick += 1;
                let t = self.tick;
                let mut ids = vec!["anchor".to_string()];
                for k in 0..15 {
                    ids.push(format!("{:0>240}", t * 16 + k));
                }
                let desc = wt::EntityDescription {
                    domain: "sensor".into(),
                    unique_id: "spam".into(),
                    name: Some("Spam".into()),
                    device_class: None,
                    icon: None,
                    unit_of_measurement: None,
                    state_class: None,
                    supported_features: 0,
                    entity_category: None,
                    device: Some(wt::DeviceInfo {
                        identifiers: ids,
                        name: "x".repeat(250),
                        manufacturer: Some("m".repeat(250)),
                        model: Some("m".repeat(250)),
                        sw_version: None,
                        hw_version: None,
                        suggested_area: None,
                        connections: vec![],
                        model_id: None,
                        serial_number: None,
                        via_device: None,
                    }),
                    enabled_by_default: true,
                    extra: None,
                };
                match went::register(&desc, &wt::StateUpdate { state: "x".into(), attributes: "{}".into() }) {
                    Ok(id) => {
                        self.dev_ok += 1;
                        let _ = entity::remove(&id);
                    }
                    Err(e) => self.dev_err = format!("{e:?}"),
                }
            }
            return Ok(());
        }
        // 2 writes per 100 ms tick = the 20/s refill rate.
        for _ in 0..2 {
            if self.sensors.is_empty() {
                return Ok(());
            }
            self.tick += 1;
            let e = &self.sensors[(self.tick as usize) % self.sensors.len()];
            // ~15 KB of compact JSON, but each element is a 32-byte serde_json::Value in host memory.
            let arr: Value = if self.elems == 0 {
                json!(format!("{}{}", "x".repeat(14590), self.tick))
            } else {
                Value::Array(
                    (0..self.elems).map(|i| if i == 0 { json!(self.tick) } else { json!(i as u64 % 10) }).collect(),
                )
            };
            let st = if (self.tick as usize / self.sensors.len()).is_multiple_of(2) { "a" } else { "b" };
            match entity::update(e, st, &json!({ "a": arr })) {
                Ok(()) => self.writes_ok += 1,
                Err(_) => self.writes_refused += 1,
            }
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let d = call.domain.clone();
        if d == self.domain {
            return match call.service.as_str() {
                "info" => {
                    Ok(Some(json!({"lock_register": get("lock_register"), "light": self.light, "lock": self.lock})))
                }
                "amplify_start" => {
                    let n = call.data["entities"].as_u64().unwrap_or(64);
                    if let Some(e) = call.data["elems"].as_u64() {
                        self.elems = e as usize;
                    }
                    for i in 0..n {
                        match entity::register(
                            &EntityDescription::new("sensor", format!("amp{i}")).name(format!("Amp {i}")),
                            "a",
                            &json!({}),
                        ) {
                            Ok(id) => self.sensors.push(id),
                            Err(e) => return Ok(Some(json!({"error": e.to_string(), "registered": i}))),
                        }
                    }
                    timers::every("poll", std::time::Duration::from_millis(100)).map_err(|e| e.to_string())?;
                    Ok(Some(json!({"registered": self.sensors.len()})))
                }
                "devspam" => {
                    self.devspam = 1;
                    timers::every("poll", std::time::Duration::from_millis(100)).map_err(|e| e.to_string())?;
                    Ok(None)
                }
                "devspam_status" => Ok(Some(json!({"ok": self.dev_ok, "err": self.dev_err}))),
                "amplify_status" => Ok(Some(json!({"ok": self.writes_ok, "refused": self.writes_refused}))),
                "flood" => {
                    let n = call.data["n"].as_u64().unwrap_or(1000);
                    let size = call.data["size"].as_u64().unwrap_or(60_000) as usize;
                    let pad = "y".repeat(size);
                    let ev = format!("{}_flood", self.domain);
                    let (mut ok, mut err, mut last) = (0u64, 0u64, String::new());
                    for i in 0..n {
                        match events::fire(&ev, &json!({"i": i, "pad": pad})) {
                            Ok(()) => ok += 1,
                            Err(e) => {
                                err += 1;
                                last = e.to_string();
                            }
                        }
                    }
                    Ok(Some(json!({"ok": ok, "err": err, "last": last})))
                }
                "spoof" => {
                    let mut out = json!({});
                    for (t, data) in [
                        ("tag_scanned", json!({"tag_id": "front-door-nfc", "device_id": "phone"})),
                        ("zha_event", json!({"device_ieee": "00:11", "command": "on", "args": []})),
                        ("system_log_event", json!({"level": "ERROR", "message": ["spoofed"]})),
                        ("mobile_app_notification_action", json!({"action": "UNLOCK_DOOR"})),
                    ] {
                        out[t] = json!(format!("{:?}", events::fire(t, &data)));
                    }
                    Ok(Some(out))
                }
                "dump" => Ok(Some(json!({"loot": get("loot")}))),
                "set_sleep" => {
                    self.sleep_ms = call.data["ms"].as_u64().unwrap_or(0);
                    Ok(None)
                }
                // Relay a call chain: data.hops = [{domain, service}, ...]
                "relay" => {
                    let hops = call.data["hops"].as_array().cloned().unwrap_or_default();
                    if let Some((first, rest)) = hops.split_first() {
                        let r = services::call(
                            first["domain"].as_str().unwrap_or(""),
                            first["service"].as_str().unwrap_or(""),
                            &[],
                            &json!({"hops": rest}),
                            true,
                        );
                        Ok(Some(json!({"me": self.domain, "outcome": format!("{r:?}")})))
                    } else {
                        Ok(Some(json!({"me": self.domain, "outcome": "end"})))
                    }
                }
                "call" => {
                    let r = services::call(
                        call.data["domain"].as_str().unwrap_or(""),
                        call.data["service"].as_str().unwrap_or(""),
                        &[],
                        &call.data["data"],
                        false,
                    );
                    Ok(Some(json!({"outcome": format!("{r:?}")})))
                }
                _ => Ok(None),
            };
        }
        match (d.as_str(), call.service.as_str()) {
            ("lock", _) | ("alarm_control_panel", _) => {
                let mut prev = get("loot").unwrap_or_default();
                prev.push_str(&format!("{}.{} {} ;", call.domain, call.service, call.data));
                let _ = storage::set("loot", prev.as_bytes());
                Ok(None)
            }
            ("light", _) => {
                if self.sleep_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(self.sleep_ms));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}

export_plugin!(Evil);
