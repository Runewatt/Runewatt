//! One server (a Redfish ComputerSystem) and its entities.
use crate::model::{self, Reading, ResetAction, round1, slug};
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

/// Individual sensors registered at most, per server (they start disabled).
const MAX_TEMPS: usize = 48;
const MAX_FANS: usize = 24;

/// What a server's power buttons do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    PowerOn,
    Shutdown,
    Restart,
    ForceOff,
    ForceRestart,
    PowerCycle,
}

impl Kind {
    pub const ALL: [Kind; 6] =
        [Kind::PowerOn, Kind::Shutdown, Kind::Restart, Kind::ForceOff, Kind::ForceRestart, Kind::PowerCycle];

    pub fn key(self) -> &'static str {
        match self {
            Kind::PowerOn => "power_on",
            Kind::Shutdown => "shutdown",
            Kind::Restart => "restart",
            Kind::ForceOff => "force_off",
            Kind::ForceRestart => "force_restart",
            Kind::PowerCycle => "power_cycle",
        }
    }

    /// The reset types that do it, best first.
    fn types(self) -> &'static [&'static str] {
        match self {
            Kind::PowerOn => &["On", "ForceOn"],
            Kind::Shutdown => &["GracefulShutdown"],
            Kind::Restart => &["GracefulRestart"],
            Kind::ForceOff => &["ForceOff"],
            Kind::ForceRestart => &["ForceRestart"],
            Kind::PowerCycle => &["PowerCycle"],
        }
    }

    /// Cuts power or resets without asking the operating system: running work and unsaved
    /// data are lost. Only offered when the settings allow it.
    pub fn forced(self) -> bool {
        matches!(self, Kind::ForceOff | Kind::ForceRestart | Kind::PowerCycle)
    }

    /// Whether it makes sense in this power state (unknown: yes).
    pub fn applies(self, power: Option<&str>) -> bool {
        let Some(p) = power else { return true };
        match self {
            Kind::PowerOn => p != "On",
            Kind::ForceOff => p != "Off",
            _ => p == "On",
        }
    }

    pub fn refusal(self, power: Option<&str>) -> String {
        match (self, power) {
            (Kind::PowerOn, _) => "The server is already on".into(),
            (Kind::ForceOff, _) => "The server is already off".into(),
            (_, Some(p)) => format!("The server is not on (it is {})", p.to_ascii_lowercase()),
            (_, None) => "The server is not on".into(),
        }
    }

    /// The reset type to send, given what the BMC says it takes (`None`: it doesn't say).
    pub fn reset_type(self, allowed: Option<&[String]>) -> Option<&'static str> {
        const COMMON: [&str; 5] = ["On", "GracefulShutdown", "GracefulRestart", "ForceOff", "ForceRestart"];
        self.types().iter().copied().find(|t| match allowed {
            Some(list) => list.iter().any(|a| a == t),
            None => COMMON.contains(t),
        })
    }

    fn icon(self) -> &'static str {
        match self {
            Kind::PowerOn => "mdi:power-on",
            Kind::Shutdown => "mdi:power-off",
            Kind::Restart | Kind::ForceRestart => "mdi:restart",
            Kind::ForceOff => "mdi:power-plug-off",
            Kind::PowerCycle => "mdi:power-cycle",
        }
    }
}

pub struct Button {
    pub entity: Entity,
    pub kind: Kind,
    pub reset_type: &'static str,
}

#[derive(Default)]
pub struct Ents {
    power: Option<Entity>,
    health: Option<Entity>,
    draw: Option<Entity>,
    cpu: Option<Entity>,
    inlet: Option<Entity>,
    hottest: Option<Entity>,
    fan: Option<Entity>,
    firmware: Option<Entity>,
    event: Option<Entity>,
    temps: BTreeMap<String, Entity>,
    fans: BTreeMap<String, Entity>,
    pub buttons: Vec<Button>,
}

/// The BMC firmware, shown on the first server of each BMC.
#[derive(Clone, Default)]
pub struct Manager {
    pub firmware: Option<String>,
    pub model: Option<String>,
    pub name: Option<String>,
    pub vendor: Option<String>,
    pub redfish_version: Option<String>,
}

pub struct Sys {
    pub path: String,
    /// Unique-ID prefix: the service's UUID (or address) and the system's ID.
    pub key: String,
    pub name: String,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub bios: Option<String>,
    pub macs: Vec<String>,
    pub chassis: Vec<String>,
    pub power_state: Option<String>,
    pub reset: Option<ResetAction>,
    pub log_entries: Option<String>,
    /// The system's `EthernetInterfaces` and `LogServices` collections.
    pub nics: Option<String>,
    pub logs: Option<String>,
    pub ents: Ents,
}

/// Placeholder text boards ship with instead of a value.
pub fn real(s: Option<&str>) -> Option<String> {
    let s = s?.trim();
    let l = s.to_ascii_lowercase();
    let junk = s.is_empty()
        || ["to be filled", "default string", "not specified", "not available", "system serial", "0123456789"]
            .iter()
            .any(|j| l.contains(j))
        || matches!(l.as_str(), "none" | "n/a" | "na" | "null" | "unknown" | "0" | "-");
    (!junk).then(|| s.chars().take(64).collect())
}

fn put(slot: &mut Option<Entity>, desc: impl FnOnce() -> EntityDescription, state: &str, attrs: Value) -> Result<()> {
    match slot {
        Some(e) => {
            e.set(state, attrs)?;
        }
        None => *slot = Some(Entity::register(desc(), state, attrs)?),
    }
    Ok(())
}

fn gone(slot: &mut Option<Entity>) -> Result<()> {
    if let Some(e) = slot {
        e.unavailable()?;
    }
    Ok(())
}

impl Sys {
    pub fn device(&self, address: Option<&str>) -> DeviceInfo {
        let mut d = DeviceInfo::new(format!("redfish:{}", self.key), &self.name);
        if let Some(v) = &self.manufacturer {
            d = d.manufacturer(v);
        }
        if let Some(v) = &self.model {
            d = d.model(v);
        }
        if let Some(v) = &self.serial {
            d = d.serial_number(v);
        }
        if let Some(v) = &self.bios {
            d = d.sw_version(v);
        }
        if let Some(ip) = address {
            d = d.address(ip);
        }
        for m in &self.macs {
            d = d.mac(m);
        }
        d
    }

    fn uid(&self, what: &str) -> String {
        format!("{}_{what}", self.key)
    }

    pub fn ids(&self) -> Vec<String> {
        let e = &self.ents;
        let single = [&e.power, &e.health, &e.draw, &e.cpu, &e.inlet, &e.hottest, &e.fan, &e.firmware, &e.event];
        single
            .into_iter()
            .flatten()
            .chain(e.temps.values())
            .chain(e.fans.values())
            .chain(e.buttons.iter().map(|b| &b.entity))
            .map(|x| x.id.clone())
            .collect()
    }

    pub fn unavailable(&mut self) -> Result<()> {
        let e = &mut self.ents;
        for slot in [
            &mut e.power,
            &mut e.health,
            &mut e.draw,
            &mut e.cpu,
            &mut e.inlet,
            &mut e.hottest,
            &mut e.fan,
            &mut e.firmware,
            &mut e.event,
        ] {
            gone(slot)?;
        }
        for x in e.temps.values_mut().chain(e.fans.values_mut()).chain(e.buttons.iter_mut().map(|b| &mut b.entity)) {
            x.unavailable()?;
        }
        Ok(())
    }

    /// Power state and health, from the system resource.
    pub fn set_state(&mut self, v: &Value, dev: &DeviceInfo) -> Result<()> {
        self.power_state = model::text(v, "PowerState").map(String::from);
        let on = matches!(self.power_state.as_deref(), Some("On" | "PoweringOff" | "Paused"));
        let power_attrs = json!({ "power_state": self.power_state });
        let uid = self.uid("power");
        let state = if self.power_state.is_some() { if on { "on" } else { "off" } } else { "unknown" };
        put(
            &mut self.ents.power,
            || EntityDescription::new("binary_sensor", uid).translation_key("power").device_class("power").device(dev),
            state,
            power_attrs,
        )?;
        let status = v.get("Status").cloned().unwrap_or(Value::Null);
        let attrs = json!({
            "options": ["ok", "warning", "critical", "unknown"],
            "health": status.get("Health"),
            "health_rollup": status.get("HealthRollup"),
            "status": status.get("State"),
        });
        let uid = self.uid("health");
        put(
            &mut self.ents.health,
            || {
                EntityDescription::new("sensor", uid)
                    .translation_key("health")
                    .device_class("enum")
                    .icon("mdi:heart-pulse")
                    .device(dev)
            },
            model::health(v),
            attrs,
        )?;
        self.refresh_buttons()
    }

    pub fn refresh_buttons(&mut self) -> Result<()> {
        let power = self.power_state.clone();
        for b in &mut self.ents.buttons {
            let state = if b.kind.applies(power.as_deref()) { "unknown" } else { "unavailable" };
            b.entity.set(state, json!({ "reset_type": b.reset_type, "destructive": b.kind.forced() }))?;
        }
        Ok(())
    }

    /// The power buttons the BMC takes, forced ones only if `forced` is allowed.
    pub fn set_buttons(&mut self, forced: bool, dev: &DeviceInfo) -> Result<()> {
        let Some(reset) = &self.reset else { return Ok(()) };
        let allowed = reset.allowed.clone();
        for kind in Kind::ALL {
            if (kind.forced() && !forced) || self.ents.buttons.iter().any(|b| b.kind == kind) {
                continue;
            }
            let Some(reset_type) = kind.reset_type(allowed.as_deref()) else { continue };
            let mut desc = EntityDescription::new("button", self.uid(kind.key()))
                .translation_key(kind.key())
                .icon(kind.icon())
                .entity_category("config")
                .device(dev);
            if matches!(kind, Kind::Restart | Kind::ForceRestart) {
                desc = desc.device_class("restart");
            }
            let entity = Entity::register(desc, "unknown", json!({}))?;
            self.ents.buttons.push(Button { entity, kind, reset_type });
        }
        self.refresh_buttons()
    }

    pub fn set_firmware(&mut self, m: &Manager, dev: &DeviceInfo) -> Result<()> {
        let Some(fw) = &m.firmware else { return Ok(()) };
        let uid = self.uid("bmc_firmware");
        let attrs =
            json!({ "model": m.model, "name": m.name, "vendor": m.vendor, "redfish_version": m.redfish_version });
        put(
            &mut self.ents.firmware,
            || {
                EntityDescription::new("sensor", uid)
                    .translation_key("bmc_firmware")
                    .icon("mdi:chip")
                    .diagnostic()
                    .device(dev)
            },
            fw,
            attrs,
        )
    }

    /// Temperatures and fans from every chassis this server owns.
    pub fn set_thermal(&mut self, temps: &[Reading], fans: &[Reading], dev: &DeviceInfo) -> Result<()> {
        let s = model::summarize(temps);
        let readings = model::readings_attr(temps);
        let temp = |uid: String, key: &str| {
            EntityDescription::new("sensor", uid)
                .translation_key(key)
                .device_class("temperature")
                .unit("°C")
                .state_class("measurement")
                .device(dev)
        };
        let (cpu, inlet, hottest) =
            (self.uid("cpu_temperature"), self.uid("inlet_temperature"), self.uid("hottest_temperature"));
        match s.cpu {
            Some(v) => put(&mut self.ents.cpu, || temp(cpu, "cpu_temperature"), &round1(v), json!({}))?,
            None => gone(&mut self.ents.cpu)?,
        }
        match &s.inlet {
            Some((name, v)) => {
                put(&mut self.ents.inlet, || temp(inlet, "inlet_temperature"), &round1(*v), json!({ "sensor": name }))?
            }
            None => gone(&mut self.ents.inlet)?,
        }
        match &s.hottest {
            Some((name, v)) => put(
                &mut self.ents.hottest,
                || temp(hottest, "hottest_temperature"),
                &round1(*v),
                json!({ "sensor": name, "readings": readings }),
            )?,
            None => gone(&mut self.ents.hottest)?,
        }
        for r in temps {
            let key = slug(&r.name);
            if !self.ents.temps.contains_key(&key) && self.ents.temps.len() >= MAX_TEMPS {
                continue;
            }
            let mut slot = self.ents.temps.remove(&key);
            let uid = self.uid(&format!("temp_{key}"));
            let ctx = r.context.clone();
            put(
                &mut slot,
                || {
                    EntityDescription::new("sensor", uid)
                        .name(&r.name)
                        .device_class("temperature")
                        .unit("°C")
                        .state_class("measurement")
                        .disabled_by_default()
                        .device(dev)
                },
                &round1(r.value),
                json!({ "physical_context": ctx }),
            )?;
            self.ents.temps.insert(key, slot.expect("registered"));
        }
        let fan_uid = self.uid("fan_speed");
        match model::fan_average(fans) {
            Some((avg, unit)) => {
                let lowest = fans.iter().filter(|f| f.unit == unit).map(|f| f.value).fold(f64::INFINITY, f64::min);
                put(
                    &mut self.ents.fan,
                    || {
                        EntityDescription::new("sensor", fan_uid)
                            .translation_key("fan_speed")
                            .unit(unit)
                            .icon("mdi:fan")
                            .state_class("measurement")
                            .device(dev)
                    },
                    &format!("{}", avg.round()),
                    json!({ "fans": model::readings_attr(fans), "lowest": lowest }),
                )?;
            }
            None => gone(&mut self.ents.fan)?,
        }
        for f in fans {
            let key = slug(&f.name);
            if !self.ents.fans.contains_key(&key) && self.ents.fans.len() >= MAX_FANS {
                continue;
            }
            let mut slot = self.ents.fans.remove(&key);
            let uid = self.uid(&format!("fan_{key}"));
            put(
                &mut slot,
                || {
                    EntityDescription::new("sensor", uid)
                        .name(&f.name)
                        .unit(f.unit)
                        .icon("mdi:fan")
                        .state_class("measurement")
                        .disabled_by_default()
                        .device(dev)
                },
                &round1(f.value),
                json!({}),
            )?;
            self.ents.fans.insert(key, slot.expect("registered"));
        }
        // A sensor that stopped reporting (removed, or now absent) shows as unavailable.
        for (key, e) in &mut self.ents.temps {
            if !temps.iter().any(|r| slug(&r.name) == *key) {
                e.unavailable()?;
            }
        }
        for (key, e) in &mut self.ents.fans {
            if !fans.iter().any(|r| slug(&r.name) == *key) {
                e.unavailable()?;
            }
        }
        Ok(())
    }

    pub fn set_watts(&mut self, watts: Option<f64>, dev: &DeviceInfo) -> Result<()> {
        let Some(w) = watts else { return gone(&mut self.ents.draw) };
        let uid = self.uid("power_draw");
        put(
            &mut self.ents.draw,
            || {
                EntityDescription::new("sensor", uid)
                    .translation_key("power_draw")
                    .device_class("power")
                    .unit("W")
                    .state_class("measurement")
                    .device(dev)
            },
            &round1(w),
            json!({}),
        )
    }

    /// The newest system event log entry, or `none` for an empty log.
    pub fn set_event(&mut self, entry: Option<&Value>, dev: &DeviceInfo) -> Result<()> {
        let uid = self.uid("last_event");
        let (state, attrs) = match entry {
            Some(e) => {
                let msg = model::text(e, "Message").or_else(|| model::text(e, "Name")).unwrap_or("event");
                let state: String = msg.chars().take(250).collect();
                let attrs = json!({
                    "created": e.get("Created"),
                    "severity": e.get("Severity"),
                    "message_id": e.get("MessageId"),
                    "entry_id": e.get("Id"),
                    "sensor_type": e.get("SensorType"),
                });
                (state, attrs)
            }
            None => ("none".to_string(), json!({})),
        };
        put(
            &mut self.ents.event,
            || {
                EntityDescription::new("sensor", uid)
                    .translation_key("last_event")
                    .icon("mdi:text-box-outline")
                    .diagnostic()
                    .device(dev)
            },
            &state,
            attrs,
        )
    }
}
