//! SmartThings via the official API.
//!
//! ```text
//! Auth:     normal Setup uses authorize + a saved, state-checked Callback URL.
//!           smartthings.finish {"code"} remains an advanced compatibility service.
//!           POST /oauth/token (Basic client_id:secret), 24 h access tokens,
//!           refresh tokens rotate and are persisted every time.
//! Devices:  GET /v1/devices (paged), GET /v1/devices/{id}/status
//! Commands: POST /v1/devices/{id}/commands {"commands":[{component,capability,command,arguments}]}
//! ```
//! Main components and named appliance components are mapped by capability to one HA entity
//! (plus battery/power/energy/humidity sensors where present).

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::util::percent_encode;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod appliance;
mod auth;

const API: &str = "https://api.smartthings.com/v1";
const SCOPES: &str = "r:devices:* x:devices:* r:locations:*";

#[derive(Default, Deserialize)]
#[serde(default)]
struct Cfg {
    client_id: String,
    client_secret: String,
    redirect_uri: String,
    callback_url: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    30
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct Tokens {
    access: String,
    refresh: String,
    expires_at_ms: u64,
    #[serde(default)]
    binding: String,
    #[serde(default)]
    installed_app_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Light,
    Switch,
    Tv,
    Climate,
    Lock,
    Binary(&'static str, &'static str, &'static str), // capability, attribute, on-value
    Sensor(&'static str, &'static str),               // capability, attribute
    Appliance(&'static str),                          // operating-state capability
}

struct Device {
    id: String,
    component: String,
    caps: Vec<String>,
    kind: Kind,
    entity: Entity,
    extras: Vec<(&'static str, &'static str, Entity)>,
    status: Value,
}

struct St {
    cfg: Cfg,
    tokens: Option<Tokens>,
    devices: BTreeMap<String, Device>,
    retry_at_ms: u64,
    started: bool,
    setup: Entity,
    failures: u32,
}

fn has(caps: &[String], c: &str) -> bool {
    caps.iter().any(|x| x == c)
}

fn classify(caps: &[String], ocf_type: Option<&str>) -> Option<(Kind, &'static str, u32, Option<&'static str>)> {
    // (kind, domain, supported_features, device_class)
    if ocf_type == Some("oic.d.tv")
        || (has(caps, "audioVolume") && (has(caps, "mediaInputSource") || has(caps, "tvChannel")))
    {
        // TURN_ON|TURN_OFF|VOLUME_SET|VOLUME_MUTE|VOLUME_STEP|SELECT_SOURCE
        return Some((Kind::Tv, "media_player", 128 | 256 | 4 | 8 | 1024 | 2048, Some("tv")));
    }
    if has(caps, "thermostatMode") || has(caps, "thermostatHeatingSetpoint") || has(caps, "thermostatCoolingSetpoint") {
        return Some((Kind::Climate, "climate", 1 | 2 | 128 | 256, None));
    }
    if has(caps, "lock") {
        return Some((Kind::Lock, "lock", 0, None));
    }
    for &cap in appliance::CAPS {
        if has(caps, cap) {
            return Some((Kind::Appliance(cap), "sensor", 0, Some("enum")));
        }
    }
    if has(caps, "switch") && (has(caps, "switchLevel") || has(caps, "colorTemperature") || has(caps, "colorControl")) {
        return Some((Kind::Light, "light", 32, None));
    }
    if has(caps, "switch") {
        return Some((Kind::Switch, "switch", 0, None));
    }
    for (cap, attr, on, class) in [
        ("contactSensor", "contact", "open", "door"),
        ("motionSensor", "motion", "active", "motion"),
        ("presenceSensor", "presence", "present", "presence"),
        ("waterSensor", "water", "wet", "moisture"),
        ("smokeDetector", "smoke", "detected", "smoke"),
    ] {
        if has(caps, cap) {
            return Some((Kind::Binary(cap, attr, on), "binary_sensor", 0, Some(class)));
        }
    }
    if has(caps, "temperatureMeasurement") {
        return Some((Kind::Sensor("temperatureMeasurement", "temperature"), "sensor", 0, Some("temperature")));
    }
    None
}

fn val<'a>(status: &'a Value, cap: &str, attr: &str) -> &'a Value {
    &status[cap][attr]["value"]
}
fn unit(status: &Value, cap: &str, attr: &str) -> Option<String> {
    status[cap][attr]["unit"].as_str().map(String::from)
}

impl St {
    // ---- devices --------------------------------------------------------

    fn discover(&mut self) -> Result<()> {
        // Collect a complete bounded inventory before registering anything. Failed or
        // cyclic pages must not partially replace an otherwise working inventory.
        let mut next = Some("/devices".to_string());
        let mut visited = BTreeSet::new();
        let mut inventory = vec![];
        while let Some(path) = next.take() {
            if !visited.insert(path.clone()) || visited.len() > 32 {
                bail!("SmartThings device pages are repeated or exceed the limit");
            }
            let page = self.api("GET", &path, None)?;
            let items = page["items"].as_array().ok_or("SmartThings device inventory is invalid")?;
            inventory.extend(items.iter().cloned());
            if inventory.len() > 1024 {
                bail!("SmartThings device inventory exceeds the limit");
            }
            next = page.pointer("/_links/next/href").and_then(Value::as_str).map(String::from);
        }
        for d in inventory {
            let Some(id) = d["deviceId"].as_str().filter(|v| {
                !v.is_empty()
                    && v.len() <= 128
                    && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            }) else {
                continue;
            };
            let label = d["label"].as_str().or(d["name"].as_str()).unwrap_or("SmartThings device");
            let mut dev = DeviceInfo::new(format!("smartthings:{id}"), label)
                .manufacturer(d["manufacturerName"].as_str().unwrap_or("SmartThings"));
            if let Some(model) =
                d["deviceModel"].as_str().or_else(|| d.pointer("/ocf/modelNumber").and_then(Value::as_str))
            {
                dev = dev.model(model);
            }
            for component in d["components"].as_array().into_iter().flatten().take(64) {
                let Some(component_id) = component["id"]
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
                else {
                    continue;
                };
                // Main IDs stay byte-for-byte compatible with existing automations.
                // Named IDs use a reserved prefix and escaped fields, so component
                // separators cannot collide with a main device or another component.
                let key = if component_id == "main" {
                    id.to_string()
                } else {
                    format!("component:{}:{}", percent_encode(id), percent_encode(component_id))
                };
                if self.devices.contains_key(&key) {
                    continue;
                }
                let caps: Vec<String> = component["capabilities"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c["id"].as_str().map(String::from))
                    .collect();
                let Some((kind, domain, features, class)) = classify(
                    &caps,
                    if component_id == "main" { d.pointer("/ocf/deviceType").and_then(Value::as_str) } else { None },
                ) else {
                    continue;
                };
                if component_id != "main" && !matches!(kind, Kind::Appliance(_)) {
                    continue;
                }
                let name = if component_id == "main" {
                    label.to_string()
                } else {
                    format!("{label} {}", component["label"].as_str().filter(|v| !v.is_empty()).unwrap_or(component_id))
                };
                let mut desc = EntityDescription::new(domain, &key).name(&name).features(features).device(&dev);
                if let Some(c) = class {
                    desc = desc.device_class(c);
                }
                let entity = Entity::register(desc, "unknown", json!({}))?;
                let mut extras: Vec<(&'static str, &'static str, Entity)> = vec![];
                for (cap, attr, suffix, class, unit) in [
                    ("battery", "battery", "Battery", "battery", "%"),
                    ("powerMeter", "power", "Power", "power", "W"),
                    ("energyMeter", "energy", "Energy", "energy", "kWh"),
                    ("relativeHumidityMeasurement", "humidity", "Humidity", "humidity", "%"),
                ] {
                    if has(&caps, cap) {
                        let registered = Entity::register(
                            EntityDescription::new(
                                "sensor",
                                if component_id == "main" {
                                    format!("{key}-{attr}")
                                } else {
                                    format!("{key}:attribute:{attr}")
                                },
                            )
                            .name(format!("{name} {suffix}"))
                            .device_class(class)
                            .unit(unit)
                            .device(&dev),
                            "unknown",
                            json!({}),
                        );
                        let e = match registered {
                            Ok(entity) => entity,
                            Err(error) => {
                                // A component is either fully tracked or removed. Otherwise
                                // failed extras would leave orphaned live/unknown entities.
                                let _ = runewatt_plugin_sdk::entity::remove(&entity.id);
                                for (_, _, extra) in &extras {
                                    let _ = runewatt_plugin_sdk::entity::remove(&extra.id);
                                }
                                return Err(error);
                            }
                        };
                        extras.push((cap, attr, e));
                    }
                }
                self.devices.insert(
                    key,
                    Device {
                        id: id.into(),
                        component: component_id.into(),
                        caps,
                        kind,
                        entity,
                        extras,
                        status: Value::Null,
                    },
                );
            }
        }
        Ok(())
    }

    fn publish(d: &mut Device) -> Result<()> {
        let s = &d.status;
        let on = val(s, "switch", "switch") == "on";
        let (state, attrs): (String, Value) = match &d.kind {
            Kind::Light => {
                let mut a = json!({ "supported_color_modes": [if has(&d.caps, "colorTemperature") { "color_temp" } else { "brightness" }] });
                if on {
                    if let Some(l) = val(s, "switchLevel", "level").as_f64() {
                        a["brightness"] = json!((l * 255.0 / 100.0).round() as i64);
                    }
                    if let Some(k) = val(s, "colorTemperature", "colorTemperature").as_f64() {
                        a["color_temp_kelvin"] = json!(k as i64);
                        a["color_mode"] = json!("color_temp");
                    } else {
                        a["color_mode"] = json!("brightness");
                    }
                }
                ((if on { "on" } else { "off" }).into(), a)
            }
            Kind::Switch => ((if on { "on" } else { "off" }).into(), json!({})),
            Kind::Tv => {
                let a = json!({
                    "device_class": "tv",
                    "volume_level": val(s, "audioVolume", "volume").as_f64().map(|v| v / 100.0),
                    "is_volume_muted": val(s, "audioMute", "mute") == "muted",
                    "source": val(s, "mediaInputSource", "inputSource"),
                    "source_list": val(s, "mediaInputSource", "supportedInputSources"),
                });
                ((if on { "on" } else { "off" }).into(), a)
            }
            Kind::Climate => {
                let mode = match val(s, "thermostatMode", "thermostatMode").as_str().unwrap_or("off") {
                    "auto" => "heat_cool",
                    "heat" | "emergency heat" | "auxheatonly" => "heat",
                    "cool" => "cool",
                    _ => "off",
                };
                let action = match val(s, "thermostatOperatingState", "thermostatOperatingState").as_str().unwrap_or("")
                {
                    "heating" | "pending heat" => "heating",
                    "cooling" | "pending cool" => "cooling",
                    "fan only" => "fan",
                    _ if mode == "off" => "off",
                    _ => "idle",
                };
                let mut a = json!({
                    "hvac_modes": ["heat_cool", "heat", "cool", "off"],
                    "hvac_action": action,
                    "current_temperature": val(s, "temperatureMeasurement", "temperature"),
                    "temperature_unit": unit(s, "temperatureMeasurement", "temperature").map(|u| format!("°{u}")),
                });
                let heat = val(s, "thermostatHeatingSetpoint", "heatingSetpoint").clone();
                let cool = val(s, "thermostatCoolingSetpoint", "coolingSetpoint").clone();
                match mode {
                    "heat" => a["temperature"] = heat,
                    "cool" => a["temperature"] = cool,
                    "heat_cool" => {
                        a["target_temp_low"] = heat;
                        a["target_temp_high"] = cool;
                    }
                    _ => {}
                }
                (mode.into(), a)
            }
            Kind::Lock => (val(s, "lock", "lock").as_str().unwrap_or("unknown").into(), json!({})),
            Kind::Binary(cap, attr, on_value) => {
                ((if val(s, cap, attr) == *on_value { "on" } else { "off" }).into(), json!({}))
            }
            Kind::Sensor(cap, attr) => (
                val(s, cap, attr).to_string().trim_matches('"').into(),
                json!({ "unit_of_measurement": unit(s, cap, attr).map(|u| format!("°{u}")) }),
            ),
            Kind::Appliance(cap) => appliance::render(cap, s, &d.caps, &d.component),
        };
        d.entity.set(&state, attrs)?;
        for (cap, attr, e) in d.extras.iter_mut() {
            let v = val(s, cap, attr);
            if v.as_f64().is_some_and(f64::is_finite) {
                e.set(&v.to_string(), json!({}))?;
            } else {
                e.set("unknown", json!({}))?;
            }
        }
        Ok(())
    }

    fn unavailable(&mut self, id: &str) -> Result<()> {
        for d in self.devices.values_mut().filter(|d| d.id == id) {
            d.status = Value::Null;
            d.entity.unavailable()?;
            for (_, _, entity) in &mut d.extras {
                entity.unavailable()?;
            }
        }
        Ok(())
    }
    fn poll(&mut self) -> Result<()> {
        let ids: BTreeSet<String> = self.devices.values().map(|d| d.id.clone()).collect();
        let mut failed = false;
        for id in ids {
            if self.tokens.is_none() || timers::now_ms() < self.retry_at_ms {
                self.unavailable(&id)?;
                failed = true;
                continue;
            }
            // Health is cloud connectivity evidence, not proof of a fresh appliance
            // reading. Do not turn an offline cached job into a live cycle report.
            if self.devices.values().any(|d| d.id == id && matches!(d.kind, Kind::Appliance(_))) {
                match self.api("GET", &format!("/devices/{id}/health"), None) {
                    Ok(health) if health["state"] == "ONLINE" => {}
                    Ok(_) => {
                        self.unavailable(&id)?;
                        failed = true;
                        continue;
                    }
                    Err(e) => {
                        warn!("health for {id} failed: {e}");
                        self.unavailable(&id)?;
                        failed = true;
                        continue;
                    }
                }
            }
            let status = match self.api("GET", &format!("/devices/{id}/status"), None) {
                Ok(s) => s,
                Err(e) => {
                    warn!("status for {id} failed: {e}");
                    self.unavailable(&id)?;
                    failed = true;
                    continue;
                }
            };
            for d in self.devices.values_mut().filter(|d| d.id == id) {
                if !status["components"][&d.component].is_object() {
                    failed = true;
                    d.status = Value::Null;
                    d.entity.unavailable()?;
                    for (_, _, entity) in &mut d.extras {
                        entity.unavailable()?;
                    }
                    continue;
                }
                d.status = status["components"][&d.component].clone();
                Self::publish(d)?;
            }
        }
        if self.tokens.is_some() {
            self.status(if failed { "unavailable" } else { "connected" }, if failed {
                "Some SmartThings devices are unavailable or could not be read. Monitoring will retry automatically."
            } else { "SmartThings is connected. Devices reflect their reported capabilities." })?;
        }
        Ok(())
    }

    fn command(&mut self, id: &str, cap: &str, cmd: &str, args: Value) -> Result<()> {
        let d = self.devices.get(id).ok_or("SmartThings entity no longer exists")?;
        let device_id = d.id.clone();
        let component = d.component.clone();
        let body =
            json!({ "commands": [{ "component": component, "capability": cap, "command": cmd, "arguments": args }] });
        let r = self.api("POST", &format!("/devices/{device_id}/commands"), Some(&body))?;
        if let Some(bad) = r["results"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|x| x["status"] != "ACCEPTED" && x["status"] != "COMPLETED")
        {
            bail!("SmartThings rejected {cap}.{cmd}: {}", bad["status"]);
        }
        Ok(())
    }

    fn start(&mut self) -> Result<()> {
        self.started = false;
        if let Err(error) = self.discover().and_then(|_| self.poll()) {
            self.all_unavailable()?;
            self.transient(&error.to_string())?;
            return Err(error);
        }
        self.started = true;
        self.failures = 0;
        info!("SmartThings: {} components", self.devices.len());
        Ok(())
    }
}

impl Plugin for St {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("smartthings", "authorize")
            .description("Returns the URL to approve Runewatt on your SmartThings account.")
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("smartthings", "finish")
            .description("Advanced compatibility service: exchange a code after the caller validates the OAuth callback/state. Normal setup uses complete_sign_in.")
            .schema(json!({"type":"object","required":["code"],"properties":{"code":{"type":"string"}}}))
            .register()?;
        for (service, description) in [
            ("complete_sign_in", "Finish sign-in using the state-checked Callback URL saved in Settings."),
            ("test_connection", "Check SmartThings authorization and refresh device monitoring."),
        ] {
            ServiceDef::new("smartthings", service).description(description).register()?;
        }
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(15)))?;
        let setup = Entity::register(
            EntityDescription::new("sensor", "connection").name("SmartThings connection").diagnostic(),
            "needs_setup",
            json!({"error":"Enter your SmartThings client credentials and your own registered redirect URL, then start sign-in."}),
        )?;
        let mut me =
            St { cfg, tokens: None, devices: BTreeMap::new(), retry_at_ms: 0, started: false, setup, failures: 0 };
        me.load_tokens()?;
        if me.tokens.is_some() {
            if let Err(error) = me.start() {
                warn!("SmartThings connection failed; authorization can be retried: {error}");
            }
        } else {
            info!("SmartThings needs authorization. Open the plugin Setup panel to sign in.");
        }
        me.present_pending()?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        if self.tokens.is_some() && timers::now_ms() >= self.retry_at_ms {
            let result = if !self.started || self.devices.is_empty() { self.start() } else { self.poll() };
            if let Err(error) = result {
                warn!("SmartThings monitoring failed: {error}");
            }
        }
        self.present_pending()
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let cfg: Cfg = config.de()?;
        let changed = cfg.binding() != self.cfg.binding();
        let seed_changed = cfg.refresh_token != self.cfg.refresh_token;
        self.cfg = cfg;
        timers::every("poll", Duration::from_secs(self.cfg.poll_seconds.max(15)))?;
        if changed || seed_changed {
            self.all_unavailable()?;
            self.devices.clear();
            self.started = false;
            self.tokens = None;
            self.retry_at_ms = 0;
            self.failures = 0;
            storage::delete("tokens")?;
            storage::delete("pending")?;
            self.status(
                "needs_setup",
                "SmartThings credentials changed. Start sign-in again or supply a valid refresh token.",
            )?;
            self.load_tokens()?;
            if self.tokens.is_some()
                && let Err(error) = self.start()
            {
                warn!("SmartThings connection failed: {error}");
            }
        }
        self.present_pending()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("smartthings", "authorize") => {
                return self.authorize().map(Some);
            }
            ("smartthings", "finish") => {
                let code = call.str("code").ok_or("missing code")?.to_string();
                self.finish_code(&code)?;
                return Ok(None);
            }
            ("smartthings", "complete_sign_in") => {
                self.complete_callback()?;
                return Ok(None);
            }
            ("smartthings", "test_connection") => {
                if self.tokens.is_none() {
                    bail!("Start sign-in and finish it before testing the connection.");
                }
                if timers::now_ms() < self.retry_at_ms {
                    bail!("SmartThings is waiting before retrying. Test again later.");
                }
                if self.started {
                    self.poll()?;
                } else {
                    self.start()?;
                }
                self.present_pending()?;
                return Ok(None);
            }
            _ => {}
        }
        let targets: Vec<(String, Kind, Value)> = self
            .devices
            .iter()
            .filter(|(_, d)| call.entity_ids.contains(&d.entity.id))
            .map(|(key, d)| (key.clone(), d.kind.clone(), d.status.clone()))
            .collect();
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        for (id, kind, status) in targets {
            match (kind, call.service.as_str()) {
                (Kind::Light | Kind::Switch | Kind::Tv, "turn_off") => self.command(&id, "switch", "off", json!([]))?,
                (Kind::Light, "turn_on") => {
                    self.command(&id, "switch", "on", json!([]))?;
                    if let Some(b) =
                        call.f64("brightness").map(|b| (b * 100.0 / 255.0).round()).or(call.f64("brightness_pct"))
                    {
                        self.command(&id, "switchLevel", "setLevel", json!([b as i64]))?;
                    }
                    if let Some(k) = call.f64("color_temp_kelvin") {
                        self.command(&id, "colorTemperature", "setColorTemperature", json!([k as i64]))?;
                    }
                }
                (Kind::Switch | Kind::Tv, "turn_on") => self.command(&id, "switch", "on", json!([]))?,
                (Kind::Tv, "volume_set") => self.command(
                    &id,
                    "audioVolume",
                    "setVolume",
                    json!([(call.f64("volume_level").ok_or("volume_level")? * 100.0).round() as i64]),
                )?,
                (Kind::Tv, "volume_up") => self.command(&id, "audioVolume", "volumeUp", json!([]))?,
                (Kind::Tv, "volume_down") => self.command(&id, "audioVolume", "volumeDown", json!([]))?,
                (Kind::Tv, "volume_mute") => self.command(
                    &id,
                    "audioMute",
                    if call.bool("is_volume_muted").unwrap_or(true) { "mute" } else { "unmute" },
                    json!([]),
                )?,
                (Kind::Tv, "select_source") => self.command(
                    &id,
                    "mediaInputSource",
                    "setInputSource",
                    json!([call.str("source").ok_or("source")?]),
                )?,
                (Kind::Lock, "lock") => self.command(&id, "lock", "lock", json!([]))?,
                (Kind::Lock, "unlock") => self.command(&id, "lock", "unlock", json!([]))?,
                (Kind::Climate, "set_hvac_mode") => {
                    let m = match call.str("hvac_mode").ok_or("hvac_mode")? {
                        "heat_cool" => "auto",
                        m @ ("heat" | "cool" | "off") => m,
                        other => bail!("unsupported hvac_mode {other}"),
                    };
                    self.command(&id, "thermostatMode", "setThermostatMode", json!([m]))?;
                }
                (Kind::Climate, "set_temperature") => {
                    let mode = val(&status, "thermostatMode", "thermostatMode").as_str().unwrap_or("").to_string();
                    if let (Some(lo), Some(hi)) = (call.f64("target_temp_low"), call.f64("target_temp_high")) {
                        self.command(&id, "thermostatHeatingSetpoint", "setHeatingSetpoint", json!([lo]))?;
                        self.command(&id, "thermostatCoolingSetpoint", "setCoolingSetpoint", json!([hi]))?;
                    } else if let Some(t) = call.f64("temperature") {
                        let (cap, cmd) = if mode == "cool" {
                            ("thermostatCoolingSetpoint", "setCoolingSetpoint")
                        } else {
                            ("thermostatHeatingSetpoint", "setHeatingSetpoint")
                        };
                        self.command(&id, cap, cmd, json!([t]))?;
                    } else {
                        bail!("set_temperature needs temperature or target_temp_low/high");
                    }
                }
                (Kind::Climate, "turn_off") => {
                    self.command(&id, "thermostatMode", "setThermostatMode", json!(["off"]))?
                }
                (Kind::Climate, "turn_on") => {
                    self.command(&id, "thermostatMode", "setThermostatMode", json!(["auto"]))?
                }
                _ => return Err(call.unsupported()),
            }
            let device_id = self.devices[&id].id.clone();
            let status = self.api("GET", &format!("/devices/{device_id}/status"), None)?;
            let d = self.devices.get_mut(&id).unwrap();
            d.status = status["components"][&d.component].clone();
            Self::publish(d)?;
        }
        Ok(None)
    }
}

export_plugin!(St);
