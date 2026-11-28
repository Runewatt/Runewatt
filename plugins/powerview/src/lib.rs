//! Hunter Douglas PowerView shades over the hub's local HTTP API.
//!
//! Gen 2 hub:     GET /api/shades -> {shadeData:[{id, name(b64), positions:{posKind1, position1 0..65535}}]}
//!                PUT /api/shades/<id> {"shade":{"positions":{"posKind1":1,"position1":N}}} | {"shade":{"motion":"stop"}}
//! Gen 3 gateway: GET /home/shades -> [{id, name(b64), ptName, positions:{primary 0..1}, batteryStatus}]
//!                PUT /home/shades/positions?ids=<id> {"positions":{"primary":0.5}}; PUT /home/shades/stop?ids=<id>
//! HA position: 0 = closed, 100 = open.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::base64_decode;
use serde::Deserialize;
use std::collections::BTreeMap;

// OPEN | CLOSE | SET_POSITION | STOP
const FEATURES: u32 = 1 | 2 | 4 | 8;
const GEN2_MAX: f64 = 65535.0;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default = "auto")]
    generation: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn auto() -> String {
    "auto".into()
}
fn default_poll() -> u64 {
    30
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Gen {
    Two,
    Three,
}

#[derive(Clone, Debug)]
struct Shade {
    id: i64,
    name: String,
    position: u8,
    battery: Option<String>,
}

fn decode_name(v: &Value, fallback: &str) -> String {
    v.as_str()
        .and_then(base64_decode)
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

struct PowerView {
    host: String,
    generation: Gen,
    shades: BTreeMap<i64, (Entity, Shade)>,
    misses: u32,
}

impl PowerView {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.host)
    }

    fn get(&self, path: &str) -> Result<Value> {
        Request::get(self.url(path))
            .timeout(Duration::from_secs(5))
            .send_lan(Trust::PublicRoots)?
            .error_for_status()?
            .json()
    }

    fn put(&self, path: &str, body: &Value) -> Result<Value> {
        let r = Request::put(self.url(path))
            .timeout(Duration::from_secs(10))
            .json(body)?
            .send_lan(Trust::PublicRoots)?
            .error_for_status()?;
        Ok(r.json().unwrap_or(Value::Null))
    }

    fn detect(host: &str, pref: &str) -> Result<Gen> {
        match pref {
            "2" => return Ok(Gen::Two),
            "3" => return Ok(Gen::Three),
            _ => {}
        }
        let probe = |p: &str| {
            Request::get(format!("http://{host}{p}")).timeout(Duration::from_secs(5)).send_lan(Trust::PublicRoots)
        };
        if probe("/gateway/info").map(|r| r.ok()).unwrap_or(false) {
            return Ok(Gen::Three);
        }
        if probe("/api/fwversion").map(|r| r.ok()).unwrap_or(false) {
            return Ok(Gen::Two);
        }
        bail!("no PowerView hub (Gen 2) or gateway (Gen 3) answered at {host}")
    }

    fn list(&self) -> Result<Vec<Shade>> {
        Ok(match self.generation {
            Gen::Two => {
                let v = self.get("/api/shades")?;
                v["shadeData"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| {
                        let id = s["id"].as_i64().unwrap_or_default();
                        let pos = s["positions"]["position1"].as_f64().unwrap_or(0.0);
                        Shade {
                            id,
                            name: decode_name(&s["name"], &format!("Shade {id}")),
                            position: (pos / GEN2_MAX * 100.0).round().clamp(0.0, 100.0) as u8,
                            battery: s["batteryStrength"].as_i64().map(|b| b.to_string()),
                        }
                    })
                    .collect()
            }
            Gen::Three => {
                let v = self.get("/home/shades")?;
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| {
                        let id = s["id"].as_i64().unwrap_or_default();
                        let fallback = s["ptName"].as_str().map(String::from).unwrap_or(format!("Shade {id}"));
                        let pos = s["positions"]["primary"].as_f64().unwrap_or(0.0);
                        Shade {
                            id,
                            name: decode_name(&s["name"], &fallback),
                            position: (pos * 100.0).round().clamp(0.0, 100.0) as u8,
                            battery: s["batteryStatus"].as_i64().map(|b| {
                                match b {
                                    3 => "high",
                                    2 => "medium",
                                    1 => "low",
                                    _ => "critical",
                                }
                                .to_string()
                            }),
                        }
                    })
                    .collect()
            }
        })
    }

    fn attrs(s: &Shade) -> (&'static str, Value) {
        let mut a = json!({ "current_position": s.position, "device_class": "shade" });
        if let Some(b) = &s.battery {
            a["battery"] = json!(b);
        }
        (if s.position > 0 { "open" } else { "closed" }, a)
    }

    fn sync(&mut self) -> Result<()> {
        let dev_hub = format!("powerview:{}", self.host);
        for s in self.list()? {
            let (state, attrs) = Self::attrs(&s);
            match self.shades.get_mut(&s.id) {
                Some((e, cached)) => {
                    e.set(state, attrs)?;
                    *cached = s;
                }
                None => {
                    let dev = DeviceInfo::new(format!("powerview:shade:{}", s.id), &s.name)
                        .manufacturer("Hunter Douglas")
                        .via(&dev_hub);
                    let e = Entity::register(
                        EntityDescription::new("cover", format!("{}-{}", self.host, s.id))
                            .name(&s.name)
                            .device_class("shade")
                            .features(FEATURES)
                            .device(&dev),
                        state,
                        attrs,
                    )?;
                    self.shades.insert(s.id, (e, s));
                }
            }
        }
        Ok(())
    }

    fn move_to(&mut self, id: i64, pct: u8) -> Result<()> {
        match self.generation {
            Gen::Two => {
                let raw = (pct as f64 / 100.0 * GEN2_MAX).round() as u64;
                self.put(
                    &format!("/api/shades/{id}"),
                    &json!({ "shade": { "positions": { "posKind1": 1, "position1": raw } } }),
                )?;
            }
            Gen::Three => {
                self.put(
                    &format!("/home/shades/positions?ids={id}"),
                    &json!({ "positions": { "primary": pct as f64 / 100.0 } }),
                )?;
            }
        }
        // Optimistic: shades take seconds to travel; the next poll confirms.
        if let Some((e, s)) = self.shades.get_mut(&id) {
            s.position = pct;
            let (state, attrs) = Self::attrs(s);
            e.set(state, attrs)?;
        }
        Ok(())
    }

    fn stop(&mut self, id: i64) -> Result<()> {
        match self.generation {
            Gen::Two => self.put(&format!("/api/shades/{id}"), &json!({ "shade": { "motion": "stop" } }))?,
            Gen::Three => self.put(&format!("/home/shades/stop?ids={id}"), &json!({}))?,
        };
        Ok(())
    }
}

impl Plugin for PowerView {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let generation = Self::detect(&cfg.host, &cfg.generation)?;
        let mut me = PowerView { host: cfg.host, generation, shades: BTreeMap::new(), misses: 0 };
        me.sync()?;
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(10)))?;
        info!("PowerView {:?} at {} with {} shades", me.generation, me.host, me.shades.len());
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        match self.sync() {
            Ok(()) => {
                self.misses = 0;
                Ok(())
            }
            Err(e) => {
                self.misses += 1;
                if self.misses >= 3 {
                    for (ent, _) in self.shades.values_mut() {
                        ent.unavailable()?;
                    }
                }
                Err(e)
            }
        }
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let ids: Vec<i64> =
            self.shades.iter().filter(|(_, (e, _))| call.entity_ids.contains(&e.id)).map(|(id, _)| *id).collect();
        if ids.is_empty() {
            return Err(call.unsupported());
        }
        for id in ids {
            match call.service.as_str() {
                "open_cover" => self.move_to(id, 100)?,
                "close_cover" => self.move_to(id, 0)?,
                "set_cover_position" => {
                    let p = call.f64("position").ok_or("set_cover_position needs `position`")?;
                    self.move_to(id, p.clamp(0.0, 100.0).round() as u8)?;
                }
                "stop_cover" => self.stop(id)?,
                _ => return Err(call.unsupported()),
            }
        }
        Ok(None)
    }
}

export_plugin!(PowerView);
