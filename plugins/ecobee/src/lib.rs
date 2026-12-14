//! ecobee thermostats via api.ecobee.com (see auth.rs for sign-in).
//!
//! Temperatures on the wire are tenths of °F. `setHold` needs both heat and
//! cool hold temperatures, separated by at least `heatCoolMinDelta`.

mod auth;

use auth::{LoginOutcome, MfaChallenge, Tokens};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::BTreeMap;

const API: &str = "https://api.ecobee.com/1/thermostat";
// TARGET_TEMPERATURE | TARGET_TEMPERATURE_RANGE | FAN_MODE | TURN_OFF | TURN_ON
const FEATURES: u32 = 1 | 2 | 8 | 128 | 256;

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    180
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Thermostat {
    identifier: String,
    name: String,
    #[serde(default)]
    model_number: String,
    runtime: Runtime,
    settings: Settings,
    #[serde(default)]
    equipment_status: String,
    #[serde(default)]
    remote_sensors: Vec<RemoteSensor>,
}
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Runtime {
    #[serde(default = "yes")]
    connected: bool,
    actual_temperature: i64,
    #[serde(default)]
    actual_humidity: i64,
    desired_heat: i64,
    desired_cool: i64,
    #[serde(default = "auto")]
    desired_fan_mode: String,
}
fn yes() -> bool {
    true
}
fn auto() -> String {
    "auto".into()
}
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Settings {
    hvac_mode: String,
    #[serde(default = "default_delta")]
    heat_cool_min_delta: i64,
}
fn default_delta() -> i64 {
    50
}
#[derive(Deserialize, Clone, Debug)]
struct RemoteSensor {
    id: String,
    name: String,
    #[serde(default)]
    capability: Vec<Capability>,
}
#[derive(Deserialize, Clone, Debug)]
#[serde(rename = "capability")]
struct Capability {
    #[serde(rename = "type")]
    kind: String,
    value: String,
}

fn ha_mode(ecobee: &str) -> &'static str {
    match ecobee {
        "auto" => "heat_cool",
        "heat" | "auxHeatOnly" => "heat",
        "cool" => "cool",
        _ => "off",
    }
}
fn ecobee_mode(ha: &str) -> Result<&'static str> {
    Ok(match ha {
        "heat_cool" | "auto" => "auto",
        "heat" => "heat",
        "cool" => "cool",
        "off" => "off",
        other => bail!("unsupported hvac_mode {other}"),
    })
}
fn f(tenths: i64) -> f64 {
    tenths as f64 / 10.0
}

struct Ecobee {
    tokens: Option<Tokens>,
    thermostats: BTreeMap<String, Thermostat>,
    entities: BTreeMap<String, Entity>,
}

impl Ecobee {
    fn save(&self) -> Result<()> {
        if let Some(t) = &self.tokens {
            storage::set_json("tokens", t)?;
        }
        Ok(())
    }

    fn tokens(&mut self) -> Result<&Tokens> {
        let t = self.tokens.as_ref().ok_or("not signed in yet (MFA pending? call ecobee.submit_mfa_code)")?;
        if timers::now_ms() + 60_000 >= t.expires_at_ms {
            let fresh = auth::refresh(t)?;
            self.tokens = Some(fresh);
            self.save()?;
            debug!("ecobee access token refreshed");
        }
        Ok(self.tokens.as_ref().unwrap())
    }

    /// Call the API, refreshing once on ecobee's "token expired" (status 14).
    fn api(&mut self, req: impl Fn(&str) -> Result<Request>) -> Result<Value> {
        for attempt in 0..2 {
            let token = self.tokens()?.access_token.clone();
            let r = req(&token)?.send()?;
            let v: Value = r.json().unwrap_or(Value::Null);
            let code = v.pointer("/status/code").and_then(Value::as_i64).unwrap_or(if r.ok() { 0 } else { -1 });
            if (code == 14 || r.status == 401) && attempt == 0 {
                let t = self.tokens.clone().unwrap();
                self.tokens = Some(auth::refresh(&t)?);
                self.save()?;
                continue;
            }
            if code != 0 {
                let msg = v.pointer("/status/message").and_then(Value::as_str).unwrap_or("");
                bail!("ecobee API error {code} (HTTP {}): {msg}", r.status);
            }
            return Ok(v);
        }
        unreachable!()
    }

    fn fetch(&mut self) -> Result<Vec<Thermostat>> {
        let sel = json!({ "selection": {
            "selectionType": "registered", "selectionMatch": "",
            "includeRuntime": true, "includeSettings": true,
            "includeEquipmentStatus": true, "includeSensors": true
        }});
        let v =
            self.api(|tok| Ok(Request::get(API).query("format", "json").query("json", sel.to_string()).bearer(tok)))?;
        Ok(runewatt_plugin_sdk::serde_json::from_value(v.get("thermostatList").cloned().unwrap_or(json!([])))?)
    }

    fn post(&mut self, body: Value) -> Result<()> {
        self.api(|tok| Request::post(API).query("format", "json").bearer(tok).json(&body))?;
        Ok(())
    }

    fn ensure(&mut self, key: String, desc: EntityDescription) -> Result<&mut Entity> {
        if !self.entities.contains_key(&key) {
            let e = Entity::register(desc, "unknown", json!({}))?;
            self.entities.insert(key.clone(), e);
        }
        Ok(self.entities.get_mut(&key).unwrap())
    }

    fn publish(&mut self, list: Vec<Thermostat>) -> Result<()> {
        for t in list {
            let dev = DeviceInfo::new(format!("ecobee:{}", t.identifier), &t.name)
                .manufacturer("ecobee")
                .model(&t.model_number);
            let mode = ha_mode(&t.settings.hvac_mode);
            let eq = t.equipment_status.as_str();
            let action = if mode == "off" {
                "off"
            } else if eq.contains("heatPump") || eq.contains("auxHeat") {
                "heating"
            } else if eq.contains("compCool") {
                "cooling"
            } else if eq.contains("fan") {
                "fan"
            } else {
                "idle"
            };
            let mut a = json!({
                "hvac_modes": ["heat_cool", "heat", "cool", "off"],
                "hvac_action": action,
                "current_temperature": f(t.runtime.actual_temperature),
                "current_humidity": t.runtime.actual_humidity,
                "fan_mode": t.runtime.desired_fan_mode,
                "fan_modes": ["auto", "on"],
                "min_temp": 45, "max_temp": 92, "target_temp_step": 0.5,
                "temperature_unit": "°F",
            });
            match mode {
                "heat" => a["temperature"] = json!(f(t.runtime.desired_heat)),
                "cool" => a["temperature"] = json!(f(t.runtime.desired_cool)),
                "heat_cool" => {
                    a["target_temp_low"] = json!(f(t.runtime.desired_heat));
                    a["target_temp_high"] = json!(f(t.runtime.desired_cool));
                }
                _ => {}
            }
            let id = t.identifier.clone();
            let connected = t.runtime.connected;
            let e = self.ensure(
                format!("{id}:climate"),
                EntityDescription::new("climate", &id).name(&t.name).features(FEATURES).device(&dev),
            )?;
            if connected {
                e.set(mode, a)?
            } else {
                e.unavailable()?
            };

            let h = self.ensure(
                format!("{id}:humidity"),
                EntityDescription::new("sensor", format!("{id}-humidity"))
                    .name(format!("{} Humidity", t.name))
                    .device_class("humidity")
                    .unit("%")
                    .device(&dev),
            )?;
            h.set(
                &t.runtime.actual_humidity.to_string(),
                json!({ "unit_of_measurement": "%", "device_class": "humidity" }),
            )?;

            for s in &t.remote_sensors {
                for c in &s.capability {
                    let key = format!("{id}:{}:{}", s.id, c.kind);
                    match c.kind.as_str() {
                        "temperature" => {
                            let v = c
                                .value
                                .parse::<i64>()
                                .map(|x| format!("{:.1}", f(x)))
                                .unwrap_or_else(|_| "unknown".into());
                            let e = self.ensure(
                                key,
                                EntityDescription::new("sensor", format!("{id}-{}-temp", s.id))
                                    .name(format!("{} Temperature", s.name))
                                    .device_class("temperature")
                                    .unit("°F")
                                    .device(&dev),
                            )?;
                            e.set(&v, json!({ "unit_of_measurement": "°F", "device_class": "temperature" }))?;
                        }
                        "occupancy" => {
                            let e = self.ensure(
                                key,
                                EntityDescription::new("binary_sensor", format!("{id}-{}-occ", s.id))
                                    .name(format!("{} Occupancy", s.name))
                                    .device_class("occupancy")
                                    .device(&dev),
                            )?;
                            e.set(if c.value == "true" { "on" } else { "off" }, json!({}))?;
                        }
                        _ => {}
                    }
                }
            }
            self.thermostats.insert(id, t);
        }
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let list = self.fetch()?;
        self.publish(list)
    }

    fn thermostat_for(&self, entity_id: &str) -> Option<Thermostat> {
        let (key, _) = self.entities.iter().find(|(k, e)| e.id == entity_id && k.ends_with(":climate"))?;
        self.thermostats.get(key.trim_end_matches(":climate")).cloned()
    }

    fn selection(t: &Thermostat) -> Value {
        json!({ "selectionType": "thermostats", "selectionMatch": t.identifier })
    }

    fn hold(&mut self, t: &Thermostat, heat: i64, cool: i64, fan: Option<&str>) -> Result<()> {
        let delta = t.settings.heat_cool_min_delta;
        if cool - heat < delta {
            bail!("heat and cool set points must be at least {}°F apart", f(delta));
        }
        let mut params = json!({ "holdType": "nextTransition", "heatHoldTemp": heat, "coolHoldTemp": cool });
        if let Some(fm) = fan {
            params["fan"] = json!(fm);
        }
        self.post(json!({ "selection": Self::selection(t), "functions": [{ "type": "setHold", "params": params }] }))
    }

    fn signed_in(&mut self, t: Tokens) -> Result<()> {
        self.tokens = Some(t);
        self.save()?;
        storage::delete("mfa")?;
        self.refresh()?;
        info!("signed in to ecobee; {} thermostat(s)", self.thermostats.len());
        Ok(())
    }
}

impl Plugin for Ecobee {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("ecobee_cloud", "submit_mfa_code")
            .description("Finish signing in with the code from your authenticator app or SMS.")
            .schema(json!({"type":"object","required":["code"],"properties":{"code":{"type":"string"}}}))
            .register()?;
        ServiceDef::new("ecobee_cloud", "resume_program")
            .description("Cancel holds and resume the schedule.")
            .register()?;
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(60)))?;
        let mut me =
            Ecobee { tokens: storage::get_json("tokens")?, thermostats: BTreeMap::new(), entities: BTreeMap::new() };
        if me.tokens.is_none() {
            if let Some(rt) = cfg.refresh_token.clone().filter(|s| !s.is_empty()) {
                me.tokens = Some(Tokens { access_token: String::new(), refresh_token: rt, expires_at_ms: 0 });
            } else {
                let (Some(u), Some(p)) = (cfg.username.as_deref(), cfg.password.as_deref()) else {
                    return Err(Error::invalid(
                        "not set up yet: enter your ecobee account's email and password in the plugin's settings",
                    ));
                };
                match auth::login(u, p)? {
                    LoginOutcome::Tokens(t) => me.tokens = Some(t),
                    LoginOutcome::Mfa(ch) => {
                        storage::set_json("mfa", &ch)?;
                        warn!(
                            "ecobee requires a {} code: call ecobee.submit_mfa_code {{\"code\": \"123456\"}}",
                            ch.kind
                        );
                        return Ok(me);
                    }
                }
            }
            me.save()?;
        }
        if let Err(e) = me.refresh() {
            if e.is_needs_setup() {
                // Forget a sign-in ecobee turned down, so the next start signs in again.
                storage::delete("tokens")?;
            }
            return Err(e);
        }
        info!("ecobee ready with {} thermostat(s)", me.thermostats.len());
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        if self.tokens.is_none() {
            return Ok(());
        }
        self.refresh()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("ecobee_cloud", "submit_mfa_code") {
            let ch: MfaChallenge = storage::get_json("mfa")?.ok_or("no sign-in is waiting for an MFA code")?;
            let code = call.str("code").ok_or("missing code")?.trim().to_string();
            let t = auth::submit_mfa(&ch, &code)?;
            self.signed_in(t)?;
            return Ok(None);
        }
        let targets: Vec<Thermostat> = call.entity_ids.iter().filter_map(|e| self.thermostat_for(e)).collect();
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        for t in targets {
            let (heat, cool) = (t.runtime.desired_heat, t.runtime.desired_cool);
            match (call.domain.as_str(), call.service.as_str()) {
                ("climate", "set_hvac_mode") => {
                    let m = ecobee_mode(call.str("hvac_mode").ok_or("missing hvac_mode")?)?;
                    self.post(
                        json!({ "selection": Self::selection(&t), "thermostat": { "settings": { "hvacMode": m } } }),
                    )?;
                }
                ("climate", "turn_off") => self.post(
                    json!({ "selection": Self::selection(&t), "thermostat": { "settings": { "hvacMode": "off" } } }),
                )?,
                ("climate", "turn_on") => self.post(
                    json!({ "selection": Self::selection(&t), "thermostat": { "settings": { "hvacMode": "auto" } } }),
                )?,
                ("climate", "set_temperature") => {
                    let tenths = |v: f64| (v * 10.0).round() as i64;
                    let (h, c) =
                        match (call.f64("target_temp_low"), call.f64("target_temp_high"), call.f64("temperature")) {
                            (Some(lo), Some(hi), _) => (tenths(lo), tenths(hi)),
                            (_, _, Some(x)) => match ha_mode(&t.settings.hvac_mode) {
                                "cool" => (heat.min(tenths(x) - t.settings.heat_cool_min_delta), tenths(x)),
                                _ => (tenths(x), cool.max(tenths(x) + t.settings.heat_cool_min_delta)),
                            },
                            _ => bail!("set_temperature needs temperature or target_temp_low/high"),
                        };
                    self.hold(&t, h, c, None)?;
                }
                ("climate", "set_fan_mode") => {
                    let fm = call.str("fan_mode").ok_or("missing fan_mode")?;
                    if fm != "auto" && fm != "on" {
                        bail!("fan_mode must be auto or on");
                    }
                    self.hold(&t, heat, cool, Some(fm))?;
                }
                ("ecobee_cloud", "resume_program") => {
                    self.post(json!({ "selection": Self::selection(&t), "functions": [{ "type": "resumeProgram", "params": { "resumeAll": true } }] }))?;
                }
                _ => return Err(call.unsupported()),
            }
        }
        self.refresh()?;
        Ok(None)
    }
}

export_plugin!(Ecobee);
