//! SolarEdge inverters, their meters and their batteries, read over Modbus TCP on the local
//! network: what the panels make, what goes to and comes from the grid, what the home uses,
//! the batteries' charge and power, and running energy totals for the Energy page.
//!
//! The inverter answers SunSpec once Modbus TCP is turned on in SetApp (or on its display):
//! the common model, an inverter model (101–103) and, for each meter on its RS-485 bus, a
//! common model and a meter model (201–204), walked as a chain from register 40000 by
//! [`modbus_protocol::sunspec`]. Batteries (SolarEdge Home Battery, LG and others on a
//! StorEdge inverter) are outside SunSpec, in SolarEdge's own block at 0xE100 and 0xE200
//! ([`site`]).
//!
//! Signs: grid power is positive while the home draws from the grid; battery power is positive
//! while the batteries discharge. SolarEdge's grid meter counts export as positive and its
//! batteries count charging as positive, so both are turned around.

mod site;

use modbus_protocol::{Client, INVERTER_STATES, SunDevice, Table, sunspec};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use site::{BatteryInfo, BatteryNow, Inverter, Meter, Reading, Role, Totals};
use std::collections::BTreeMap;

/// Polls in a row the inverter can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// How long to wait before trying settings that need changing again.
const SETUP_RETRY: Duration = Duration::from_secs(30 * 60);
/// The longest gap between polls counted when adding up solar energy (ms).
const GAP_MS: u64 = 5 * 60 * 1000;
const TOTALS: &str = "totals";
const DEVICE: &str = "solaredge:inverter";

#[derive(Deserialize)]
#[serde(default)]
struct Cfg {
    host: String,
    port: u16,
    unit: u8,
    poll_seconds: u64,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg { host: String::new(), port: 1502, unit: 1, poll_seconds: 10 }
    }
}

pub fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    s.trim_matches('_').to_string()
}

enum Fail {
    /// The inverter didn't answer; try again at the next poll.
    Down(String),
    /// The settings need changing.
    Setup(String),
}

/// A model's id, first register and length.
type Model = (u16, u16, u16);

/// What the inverter has, found once per connection.
struct Found {
    inverter: SunDevice,
    model: Model,
    meters: Vec<(SunDevice, Model, Role)>,
    /// Each battery's first register and names.
    batteries: Vec<(u16, BatteryInfo)>,
}

/// A reading's key, unit, device class, state class, decimals and icon.
type Row = (&'static str, &'static str, &'static str, &'static str, usize, &'static str);
const ROWS: &[Row] = &[
    ("solar_power", "W", "power", "measurement", 0, "mdi:solar-power"),
    ("grid_power", "W", "power", "measurement", 0, "mdi:transmission-tower"),
    ("home_power", "W", "power", "measurement", 0, "mdi:home-lightning-bolt"),
    ("battery_power", "W", "power", "measurement", 0, "mdi:home-battery"),
    ("battery", "%", "battery", "measurement", 0, "mdi:battery"),
    ("battery_stored", "kWh", "energy_storage", "measurement", 2, "mdi:home-battery"),
    ("inverter_power", "W", "power", "measurement", 0, "mdi:solar-power"),
    ("dc_power", "W", "power", "measurement", 0, "mdi:current-dc"),
    ("temperature", "°C", "temperature", "measurement", 1, "mdi:thermometer"),
    ("solar_energy", "kWh", "energy", "total_increasing", 3, "mdi:solar-power-variant"),
    ("inverter_energy", "kWh", "energy", "total_increasing", 3, "mdi:solar-power-variant"),
    ("grid_import", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-import"),
    ("grid_export", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-export"),
    ("home_energy", "kWh", "energy", "total_increasing", 3, "mdi:home-lightning-bolt"),
    ("battery_charged", "kWh", "energy", "total_increasing", 3, "mdi:battery-arrow-up"),
    ("battery_discharged", "kWh", "energy", "total_increasing", 3, "mdi:battery-arrow-down"),
];

/// A row's value, in the row's unit.
fn value(r: &Reading, inv: &Inverter, key: &str) -> Option<f64> {
    match key {
        "solar_power" => r.solar,
        "grid_power" => r.grid,
        "home_power" => r.home,
        "battery_power" => r.battery,
        "battery" => r.charge,
        "battery_stored" => r.stored,
        "inverter_power" => inv.ac,
        "dc_power" => inv.dc,
        "temperature" => inv.temperature,
        "solar_energy" => r.solar_total,
        "inverter_energy" => inv.energy,
        "grid_import" => r.imported,
        "grid_export" => r.exported,
        "home_energy" => r.home_total,
        "battery_charged" => r.charged,
        "battery_discharged" => r.discharged,
        _ => None,
    }
}

/// A meter's or battery's own rows: key, unit, device class, state class, decimals and icon.
const METER_ROWS: &[Row] = &[
    ("meter_power", "W", "power", "measurement", 0, "mdi:meter-electric"),
    ("meter_imported", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-import"),
    ("meter_exported", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-export"),
];
const BATTERY_ROWS: &[Row] = &[
    ("battery", "%", "battery", "measurement", 0, "mdi:battery"),
    ("battery_power", "W", "power", "measurement", 0, "mdi:home-battery"),
    ("battery_health", "%", "", "measurement", 0, "mdi:battery-heart-variant"),
    ("battery_temperature", "°C", "temperature", "measurement", 1, "mdi:thermometer"),
];

fn meter_value(m: &Meter, key: &str) -> Option<f64> {
    match key {
        "meter_power" => m.power,
        "meter_imported" => m.imported,
        "meter_exported" => m.exported,
        _ => None,
    }
}

fn battery_value(b: &BatteryNow, key: &str) -> Option<f64> {
    match key {
        "battery" => b.charge,
        "battery_power" => b.power.map(|w| -w),
        "battery_health" => b.health,
        "battery_temperature" => b.temperature,
        _ => None,
    }
}

fn attrs(unit: &str, class: &str, state_class: &str) -> Value {
    let mut a = json!({ "unit_of_measurement": unit, "state_class": state_class });
    if !class.is_empty() {
        a["device_class"] = json!(class);
    }
    a
}

fn describe(uid: String, row: &Row, device: &DeviceInfo) -> EntityDescription {
    let (key, unit, class, state_class, _, icon) = *row;
    let d = EntityDescription::new("sensor", uid).translation_key(key).device(device).unit(unit).icon(icon);
    let d = if class.is_empty() { d } else { d.device_class(class) };
    d.state_class(state_class)
}

/// Shows `rows` on their entities, registering each the first time it has a value.
fn show_rows(
    list: &mut Vec<(&'static str, Entity)>,
    rows: &'static [Row],
    prefix: &str,
    device: &DeviceInfo,
    get: impl Fn(&str) -> Option<f64>,
) -> Result<()> {
    for row in rows {
        if get(row.0).is_none() || list.iter().any(|(k, _)| *k == row.0) {
            continue;
        }
        let d = describe(format!("{prefix}_{}", row.0), row, device);
        list.push((row.0, Entity::register(d, "unknown", json!({}))?));
    }
    for (key, e) in list.iter_mut() {
        let Some((_, unit, class, state_class, dp, _)) = rows.iter().find(|r| r.0 == *key) else { continue };
        match get(key) {
            Some(v) => e.set(&format!("{v:.dp$}"), attrs(unit, class, state_class))?,
            None => e.set("unknown", json!({}))?,
        };
    }
    Ok(())
}

/// A state sensor: an enum with its options.
fn show_state(slot: &mut Option<Entity>, d: EntityDescription, options: &[&str], state: Option<&str>) -> Result<()> {
    if slot.is_none() {
        if state.is_none() {
            return Ok(());
        }
        *slot = Some(Entity::register(d.device_class("enum"), "unknown", json!({}))?);
    }
    if let Some(e) = slot.as_mut() {
        e.set(state.unwrap_or("unknown"), json!({ "device_class": "enum", "options": options }))?;
    }
    Ok(())
}

#[derive(Default)]
struct Shown {
    rows: Vec<(&'static str, Entity)>,
    state: Option<Entity>,
}

impl Shown {
    fn unavailable(&mut self) -> Result<()> {
        for (_, e) in &mut self.rows {
            e.unavailable()?;
        }
        if let Some(e) = self.state.as_mut() {
            e.unavailable()?;
        }
        Ok(())
    }
}

struct SolarEdge {
    cfg: Cfg,
    status: Entity,
    client: Option<Client>,
    found: Option<Found>,
    site: Shown,
    /// By meter or battery key.
    meters: BTreeMap<String, Shown>,
    batteries: BTreeMap<String, Shown>,
    totals: Totals,
    misses: u32,
}

impl SolarEdge {
    fn device(&self) -> DeviceInfo {
        let d = DeviceInfo::new(DEVICE, "SolarEdge inverter").manufacturer("SolarEdge");
        match &self.found {
            Some(f) => {
                let mut d = d.model(&f.inverter.model).sw_version(&f.inverter.version).address(&self.cfg.host);
                if !f.inverter.serial.is_empty() {
                    d = d.serial_number(&f.inverter.serial);
                }
                d
            }
            None => d,
        }
    }

    fn site_key(&self) -> String {
        let s = self.found.as_ref().map(|f| slug(&f.inverter.serial)).unwrap_or_default();
        if s.is_empty() { format!("{}_{}", slug(&self.cfg.host), self.cfg.unit) } else { s }
    }

    /// Opens the connection and finds the inverter's models, meters and batteries.
    fn connect(&mut self) -> Result<(), Fail> {
        let host = self.cfg.host.trim().to_string();
        if host.is_empty() {
            return Err(Fail::Setup(
                "Enter the inverter's address. It's on the router's list of devices, or in SetApp under Site Communication.".into(),
            ));
        }
        let (unit, port) = (self.cfg.unit, self.cfg.port);
        let mut c = Client::new(host.clone(), port, false);
        if let Err(e) = c.read_regs(unit, Table::Holding, 40000, 2)
            && c.last_exception.is_none()
        {
            return Err(Fail::Down(format!(
                "Nothing answers Modbus TCP at {host} port {port} ({e}). Turn on Modbus TCP in SetApp (Commissioning > Site Communication > Modbus TCP) and check the port it shows: 1502 unless it was changed. The inverter takes one Modbus connection at a time."
            )));
        }
        let devices = sunspec(&mut c, unit).map_err(|e| Fail::Down(e.to_string()))?;
        let model = |d: &SunDevice, ids: &dyn Fn(u16) -> bool| d.models.iter().copied().find(|(id, ..)| ids(*id));
        let Some((inverter, inv_model)) =
            devices.iter().find_map(|d| model(d, &|id| matches!(id, 101..=103 | 111..=113)).map(|m| (d.clone(), m)))
        else {
            return Err(Fail::Setup(format!(
                "{host} answers Modbus TCP but shows no SunSpec inverter at device ID {unit}. Check the device ID in SetApp's Modbus TCP settings (1 unless it was changed)."
            )));
        };
        let meters: Vec<_> = devices
            .iter()
            .filter_map(|d| model(d, &|id| matches!(id, 201..=204)).map(|m| (d.clone(), m, site::role(&d.options))))
            .collect();
        let mut batteries = vec![];
        for base in site::BATTERY_BASES {
            match c.read_regs(unit, Table::Holding, base + site::BATTERY_INFO.0, site::BATTERY_INFO.1) {
                Ok(regs) => {
                    if let Some(info) = site::battery_info(&regs) {
                        batteries.push((base, info));
                    }
                }
                // Inverters without a battery refuse the block.
                Err(_) if c.last_exception.is_some() => {}
                Err(e) => return Err(Fail::Down(e.to_string())),
            }
        }
        info!("SolarEdge {} at {host}: {} meter(s), {} battery(ies)", inverter.model, meters.len(), batteries.len());
        self.client = Some(c);
        self.found = Some(Found { inverter, model: inv_model, meters, batteries });
        Ok(())
    }

    /// Reads everything once and shows it.
    fn read(&mut self) -> Result<(), Fail> {
        let unit = self.cfg.unit;
        let (Some(c), Some(f)) = (self.client.as_mut(), self.found.as_ref()) else {
            return Err(Fail::Down("Not connected".into()));
        };
        let down = |e: Error| Fail::Down(e.to_string());
        let (id, start, len) = f.model;
        let inv = site::inverter(id, &c.read_regs(unit, Table::Holding, start, len.min(120)).map_err(down)?);
        let mut meters = vec![];
        for (d, (id, start, len), role) in &f.meters {
            let regs = c.read_regs(unit, Table::Holding, *start, (*len).min(120)).map_err(down)?;
            meters.push((d.clone(), *role, site::meter(*id, &regs)));
        }
        let mut batteries = vec![];
        for (base, info) in &f.batteries {
            let regs =
                c.read_regs(unit, Table::Holding, base + site::BATTERY_NOW.0, site::BATTERY_NOW.1).map_err(down)?;
            batteries.push((info.clone(), site::battery_now(&regs)));
        }
        let grid = meters.iter().find(|(_, role, _)| *role == Role::Grid).map(|(_, _, m)| *m);
        let now: Vec<BatteryNow> = batteries.iter().map(|(_, b)| b.clone()).collect();
        let mut r = site::combine(&inv, grid.as_ref(), &now);
        self.totals.update(&mut r, &inv, !now.is_empty(), timers::now_ms(), GAP_MS);
        let _ = storage::set_json(TOTALS, &self.totals);
        self.show(&r, &inv, &meters, &batteries).map_err(|e| Fail::Down(e.to_string()))
    }

    // ---- entities ----

    fn show(
        &mut self,
        r: &Reading,
        inv: &Inverter,
        meters: &[(SunDevice, Role, Meter)],
        batteries: &[(BatteryInfo, BatteryNow)],
    ) -> Result<()> {
        let key = self.site_key();
        let device = self.device();
        show_rows(&mut self.site.rows, ROWS, &key, &device, |k| value(r, inv, k))?;
        let d = EntityDescription::new("sensor", format!("{key}_inverter_state"))
            .translation_key("inverter_state")
            .device(&device)
            .icon("mdi:solar-power");
        show_state(&mut self.site.state, d, INVERTER_STATES, inv.state)?;
        for (n, (d, role, m)) in meters.iter().enumerate() {
            if *role == Role::Grid {
                continue;
            }
            let mkey = if d.serial.is_empty() { format!("meter{}", n + 1) } else { slug(&d.serial) };
            let label = if d.options.is_empty() { format!("Meter {}", n + 1) } else { format!("{} meter", d.options) };
            let mut info = DeviceInfo::new(format!("solaredge:meter:{key}_{mkey}"), &label)
                .manufacturer(&d.maker)
                .model(&d.model)
                .via(DEVICE);
            if !d.serial.is_empty() {
                info = info.serial_number(&d.serial);
            }
            let shown = self.meters.entry(mkey.clone()).or_default();
            show_rows(&mut shown.rows, METER_ROWS, &format!("{key}_meter_{mkey}"), &info, |k| meter_value(m, k))?;
        }
        for (n, (b, now)) in batteries.iter().enumerate() {
            let bkey = if b.serial.is_empty() { format!("battery{}", n + 1) } else { slug(&b.serial) };
            let name = format!("{} {}", b.maker, b.model).trim().to_string();
            let name = if name.is_empty() { format!("Battery {}", n + 1) } else { name };
            let mut info =
                DeviceInfo::new(format!("solaredge:battery:{key}_{bkey}"), &name).model(&b.model).via(DEVICE);
            if !b.maker.is_empty() {
                info = info.manufacturer(&b.maker);
            }
            if !b.serial.is_empty() {
                info = info.serial_number(&b.serial);
            }
            if !b.version.is_empty() {
                info = info.sw_version(&b.version);
            }
            let prefix = format!("{key}_battery_{bkey}");
            let shown = self.batteries.entry(bkey.clone()).or_default();
            show_rows(&mut shown.rows, BATTERY_ROWS, &prefix, &info, |k| battery_value(now, k))?;
            let d = EntityDescription::new("sensor", format!("{prefix}_state"))
                .translation_key("battery_state")
                .device(&info)
                .icon("mdi:home-battery");
            show_state(&mut shown.state, d, site::BATTERY_STATES, now.state)?;
        }
        Ok(())
    }

    fn all_unavailable(&mut self) -> Result<()> {
        self.site.unavailable()?;
        for s in self.meters.values_mut().chain(self.batteries.values_mut()) {
            s.unavailable()?;
        }
        Ok(())
    }

    fn connected(&mut self) -> Result<()> {
        let Some(f) = &self.found else { return Ok(()) };
        let a = json!({
            "model": f.inverter.model,
            "serial_number": f.inverter.serial,
            "firmware": f.inverter.version,
            "address": self.cfg.host,
            "meters": f.meters.iter().map(|(d, ..)| if d.options.is_empty() { d.model.clone() } else { d.options.clone() }).collect::<Vec<_>>(),
            "grid_meter": f.meters.iter().any(|(_, _, r)| *r == Role::Grid),
            "batteries": f.batteries.len(),
        });
        self.status.set("connected", a)?;
        Ok(())
    }

    // ---- polling ----

    fn cycle(&mut self) -> Result<(), Fail> {
        if self.found.is_none() {
            self.connect()?;
        }
        self.read()
    }

    fn poll(&mut self) -> Result<()> {
        let every = Duration::from_secs(self.cfg.poll_seconds.max(5));
        let next = match self.cycle() {
            Ok(()) => {
                if self.misses >= MISSES {
                    info!("The inverter answers again");
                }
                self.misses = 0;
                self.connected()?;
                every
            }
            Err(Fail::Setup(why)) => {
                self.found = None;
                self.client = None;
                self.all_unavailable()?;
                self.status.set("needs_setup", json!({ "error": why }))?;
                SETUP_RETRY
            }
            Err(Fail::Down(why)) => {
                self.misses += 1;
                // Find the models again next time: a firmware update can move them.
                self.found = None;
                if let Some(c) = self.client.as_mut() {
                    c.close();
                }
                if self.misses >= MISSES || self.status.state() != Some("connected") {
                    if self.misses == MISSES {
                        warn!("The inverter isn't answering: {why}");
                    }
                    self.all_unavailable()?;
                    self.status.set("unavailable", json!({ "error": why }))?;
                }
                every
            }
        };
        timers::schedule("poll", next, Some(SETUP_RETRY))
    }

    fn apply(&mut self, cfg: Cfg) {
        self.cfg = cfg;
        self.client = None;
        self.found = None;
        self.misses = 0;
    }
}

impl Plugin for SolarEdge {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("solaredge", "test_connection")
            .description("Connect to the inverter and read it.")
            .response(ResponseSupport::Optional)
            .register()?;
        let device = DeviceInfo::new(DEVICE, "SolarEdge inverter").manufacturer("SolarEdge");
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic().device(&device),
            "unavailable",
            json!({ "error": "Connecting to the inverter." }),
        )?;
        let totals = storage::get_json::<Totals>(TOTALS)?.unwrap_or_default();
        let mut me = SolarEdge {
            cfg: Cfg::default(),
            status,
            client: None,
            found: None,
            site: Shown::default(),
            meters: BTreeMap::new(),
            batteries: BTreeMap::new(),
            totals,
            misses: 0,
        };
        me.apply(cfg);
        me.poll()?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "poll" => self.poll(),
            _ => Ok(()),
        }
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        self.apply(config.de()?);
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        match (call.domain.as_str(), call.service.as_str()) {
            ("solaredge", "test_connection") => {
                self.found = None;
                self.client = None;
                self.misses = MISSES.saturating_sub(1);
                self.poll()?;
                let Some(f) = self.found.as_ref().filter(|_| self.status.state() == Some("connected")) else {
                    bail!("The inverter can't be read yet. The connection status says why.");
                };
                Ok(Some(json!({
                    "result": format!(
                        "Connected to SolarEdge {} {} ({} meter(s), {} battery(ies))",
                        f.inverter.model,
                        f.inverter.serial,
                        f.meters.len(),
                        f.batteries.len()
                    )
                })))
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(SolarEdge);
