//! One car: its entities, and turning the Fleet API's vehicle data into their states.
//!
//! The Fleet API reports distances in miles, tire pressures in bar and temperatures in °C,
//! whatever the car shows. Distances and pressures are shown in the units the car's own screen
//! uses (its `gui_settings`); temperatures stay in °C and Runewatt converts them to the home's
//! units.
use crate::command::Command;
use runewatt_plugin_sdk::host_info;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json::Map;
use std::collections::BTreeMap;

/// The ways the plugin reads a car. Sections of a later read replace the same sections of an
/// earlier one, so a free cached read keeps the location from the last full read.
pub const SECTIONS: [&str; 6] =
    ["charge_state", "climate_state", "drive_state", "vehicle_state", "gui_settings", "vehicle_config"];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Units {
    pub km: bool,
    pub psi: bool,
}

impl Units {
    pub fn from_data(data: &Value, before: Units) -> Units {
        let gui = &data["gui_settings"];
        Units {
            km: gui["gui_distance_units"].as_str().map_or(before.km, |u| u.to_ascii_lowercase().starts_with("km")),
            psi: gui["gui_tirepressure_units"].as_str().map_or(before.psi, |u| u.eq_ignore_ascii_case("psi")),
        }
    }
    fn distance(self) -> &'static str {
        if self.km { "km" } else { "mi" }
    }
    fn pressure(self) -> &'static str {
        if self.psi { "psi" } else { "bar" }
    }
}

/// Every entity a car gets: (key, platform). Keys are unique across platforms.
pub const ENTITIES: [(&str, &str); 34] = [
    ("battery", "sensor"),
    ("range", "sensor"),
    ("charging_state", "sensor"),
    ("charger_power", "sensor"),
    ("inside_temperature", "sensor"),
    ("outside_temperature", "sensor"),
    ("odometer", "sensor"),
    ("tire_pressure_front_left", "sensor"),
    ("tire_pressure_front_right", "sensor"),
    ("tire_pressure_rear_left", "sensor"),
    ("tire_pressure_rear_right", "sensor"),
    ("vehicle_state", "sensor"),
    ("last_command", "sensor"),
    ("plugged_in", "binary_sensor"),
    ("doors", "binary_sensor"),
    ("windows", "binary_sensor"),
    ("trunk", "binary_sensor"),
    ("frunk", "binary_sensor"),
    ("charge_port", "binary_sensor"),
    ("location", "device_tracker"),
    ("lock", "lock"),
    ("climate", "climate"),
    ("charging", "switch"),
    ("sentry_mode", "switch"),
    ("charge_limit", "number"),
    ("charging_amps", "number"),
    ("honk", "button"),
    ("flash_lights", "button"),
    ("open_charge_port", "button"),
    ("open_trunk", "button"),
    ("open_frunk", "button"),
    ("wake_up", "button"),
    ("refresh", "button"),
    ("software_update", "update"),
];

/// The distance and pressure entities: registered again when the car's units change.
pub fn uses_units(key: &str) -> bool {
    matches!(key, "range" | "odometer") || key.starts_with("tire_pressure_")
}

/// Climate: target temperature, turn off, turn on.
const CLIMATE_FEATURES: u32 = 1 | 128 | 256;
pub const CHARGING_STATES: [&str; 6] = ["disconnected", "charging", "complete", "stopped", "starting", "no_power"];

/// The model, from the VIN's fourth character.
pub fn model(vin: &str) -> &'static str {
    match vin.as_bytes().get(3) {
        Some(b'S') => "Model S",
        Some(b'3') => "Model 3",
        Some(b'X') => "Model X",
        Some(b'Y') => "Model Y",
        Some(b'C') => "Cybertruck",
        _ => "Tesla",
    }
}

pub fn device(vin: &str, name: &str) -> DeviceInfo {
    DeviceInfo::new(format!("tesla:{vin}"), name).manufacturer("Tesla").model(model(vin)).serial_number(vin)
}

/// How an entity is described.
pub fn describe(vin: &str, key: &str, platform: &str, units: Units, dev: &DeviceInfo) -> EntityDescription {
    let d = EntityDescription::new(platform, format!("{vin}-{key}")).translation_key(key).device(dev);
    let tire = || d.clone().device_class("pressure").unit(units.pressure()).state_class("measurement");
    match key {
        "battery" => d.device_class("battery").unit("%").state_class("measurement"),
        "range" => {
            d.device_class("distance").unit(units.distance()).state_class("measurement").icon("mdi:map-marker-distance")
        }
        "charging_state" => d.device_class("enum").icon("mdi:ev-station"),
        "charger_power" => d.device_class("power").unit("kW").state_class("measurement"),
        "inside_temperature" | "outside_temperature" => {
            d.device_class("temperature").unit("°C").state_class("measurement")
        }
        "odometer" => {
            d.device_class("distance").unit(units.distance()).state_class("total_increasing").icon("mdi:counter")
        }
        k if k.starts_with("tire_pressure_") => tire().diagnostic(),
        "vehicle_state" => d.device_class("enum").icon("mdi:car-info").diagnostic(),
        "last_command" => d.device_class("enum").icon("mdi:console").diagnostic(),
        "plugged_in" => d.device_class("plug"),
        "doors" => d.device_class("door"),
        "windows" => d.device_class("window"),
        "trunk" | "frunk" | "charge_port" => d.device_class("opening"),
        "location" => {
            let d = d.icon("mdi:car");
            if host_info::has_feature("tracker-location") { d.resolve_tracker_location(true) } else { d }
        }
        "climate" => d.features(CLIMATE_FEATURES),
        "charging" => d.icon("mdi:ev-station"),
        "sentry_mode" => d.icon("mdi:cctv"),
        "charge_limit" => d.icon("mdi:battery-charging-high"),
        "charging_amps" => d.device_class("current").unit("A").icon("mdi:current-ac"),
        "honk" => d.icon("mdi:bullhorn"),
        "flash_lights" => d.icon("mdi:car-light-high"),
        "open_charge_port" => d.icon("mdi:ev-plug-tesla"),
        "open_trunk" => d.icon("mdi:car-back"),
        "open_frunk" => d.icon("mdi:car"),
        "wake_up" => d.icon("mdi:sleep-off").diagnostic(),
        "refresh" => d.icon("mdi:refresh").diagnostic(),
        "software_update" => d.device_class("firmware"),
        _ => d,
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite())
}

fn round(v: f64, places: i32) -> f64 {
    let p = 10f64.powi(places);
    (v * p).round() / p
}

fn shown(v: Option<f64>) -> String {
    v.map_or_else(|| "unknown".into(), |v| v.to_string())
}

fn on(b: Option<bool>) -> String {
    match b {
        Some(true) => "on".into(),
        Some(false) => "off".into(),
        None => "unknown".into(),
    }
}

/// A door, window or trunk value: 0 closed, anything else open.
fn open(v: &Value) -> Option<bool> {
    num(v).map(|n| n != 0.0)
}

/// `"NoPower"` → `"no_power"`.
pub fn charging_state(raw: &str) -> String {
    let mut out = String::new();
    for (i, c) in raw.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

pub fn is_button(key: &str) -> bool {
    ENTITIES.iter().any(|(k, p)| *k == key && *p == "button")
}

/// The car is doing something worth reading often: driving, charging or running its climate.
pub fn is_active(data: &Value) -> bool {
    let driving = data["drive_state"]["shift_state"].as_str().is_some_and(|s| matches!(s, "D" | "R" | "N"));
    let charging =
        data["charge_state"]["charging_state"].as_str().is_some_and(|s| matches!(s, "Charging" | "Starting"));
    driving || charging || data["climate_state"]["is_climate_on"] == true
}

/// Put a read's sections over what was known.
pub fn merge(into: &mut Value, read: &Value) {
    if !into.is_object() {
        *into = Value::Object(Map::new());
    }
    for s in SECTIONS {
        if read[s].is_object() {
            into[s] = read[s].clone();
        }
    }
}

/// What a command the car carried out changes, shown until the next read confirms it.
pub fn apply(data: &mut Value, cmd: Command) {
    if !data.is_object() {
        *data = json!({});
    }
    let mut set = |section: &str, field: &str, v: Value| {
        if !data[section].is_object() {
            data[section] = json!({});
        }
        data[section][field] = v;
    };
    match cmd {
        Command::Lock => set("vehicle_state", "locked", json!(true)),
        Command::Unlock => set("vehicle_state", "locked", json!(false)),
        Command::ClimateOn => set("climate_state", "is_climate_on", json!(true)),
        Command::ClimateOff => set("climate_state", "is_climate_on", json!(false)),
        Command::SetTemp(c) => {
            set("climate_state", "driver_temp_setting", json!(c));
            set("climate_state", "passenger_temp_setting", json!(c));
        }
        Command::ChargeStart => set("charge_state", "charging_state", json!("Starting")),
        Command::ChargeStop => set("charge_state", "charging_state", json!("Stopped")),
        Command::ChargeLimit(p) => set("charge_state", "charge_limit_soc", json!(p)),
        Command::ChargingAmps(a) => set("charge_state", "charge_current_request", json!(a)),
        Command::ChargePortOpen => set("charge_state", "charge_port_door_open", json!(true)),
        Command::Sentry(on) => set("vehicle_state", "sentry_mode", json!(on)),
        Command::Honk | Command::Flash | Command::Trunk | Command::Frunk => {}
    }
}

/// Commands waiting or running, shown before the car confirms them.
#[derive(Default, Clone)]
pub struct Optimistic {
    pub lock: Option<bool>,
}

/// Every entity's state and attributes, from what's known about the car.
pub fn render(
    data: &Value,
    units: Units,
    state: &str,
    opt: &Optimistic,
    last: &(String, Value),
) -> BTreeMap<&'static str, (String, Value)> {
    let mut out: BTreeMap<&'static str, (String, Value)> = BTreeMap::new();
    let cs = &data["charge_state"];
    let cl = &data["climate_state"];
    let ds = &data["drive_state"];
    let vs = &data["vehicle_state"];
    let none = json!({});
    let km = |mi: Option<f64>| mi.map(|m| round(if units.km { m * 1.609_344 } else { m }, 1));
    let pressure = |bar: Option<f64>| bar.map(|b| if units.psi { round(b * 14.503_774, 1) } else { round(b, 2) });

    out.insert("battery", (shown(num(&cs["battery_level"])), none.clone()));
    out.insert(
        "range",
        (shown(km(num(&cs["battery_range"]))), json!({ "estimated": km(num(&cs["est_battery_range"])) })),
    );
    let charging = cs["charging_state"].as_str().map(charging_state);
    out.insert(
        "charging_state",
        (charging.clone().unwrap_or_else(|| "unknown".into()), json!({ "options": CHARGING_STATES })),
    );
    out.insert("charger_power", (shown(num(&cs["charger_power"])), none.clone()));
    out.insert("inside_temperature", (shown(num(&cl["inside_temp"])), none.clone()));
    out.insert("outside_temperature", (shown(num(&cl["outside_temp"])), none.clone()));
    out.insert("odometer", (shown(km(num(&vs["odometer"]))), none.clone()));
    for (key, field) in [
        ("tire_pressure_front_left", "tpms_pressure_fl"),
        ("tire_pressure_front_right", "tpms_pressure_fr"),
        ("tire_pressure_rear_left", "tpms_pressure_rl"),
        ("tire_pressure_rear_right", "tpms_pressure_rr"),
    ] {
        out.insert(key, (shown(pressure(num(&vs[field]))), none.clone()));
    }
    out.insert("vehicle_state", (state.to_owned(), json!({ "options": ["online", "asleep", "offline", "unknown"] })));
    out.insert("last_command", last.clone());

    let cable = cs["conn_charge_cable"].as_str();
    let plugged = match (cable, charging.as_deref()) {
        (_, Some(s)) if s != "disconnected" => Some(true),
        (Some(c), _) => Some(!c.is_empty() && c != "<invalid>"),
        (None, Some(_)) => Some(false),
        (None, None) => None,
    };
    out.insert("plugged_in", (on(plugged), json!({ "cable": cable })));
    let doors: Vec<(&str, Option<bool>)> =
        [("front_left", "df"), ("front_right", "pf"), ("rear_left", "dr"), ("rear_right", "pr")]
            .into_iter()
            .map(|(name, f)| (name, open(&vs[f])))
            .collect();
    let windows: Vec<(&str, Option<bool>)> = [
        ("front_left", "fd_window"),
        ("front_right", "fp_window"),
        ("rear_left", "rd_window"),
        ("rear_right", "rp_window"),
    ]
    .into_iter()
    .map(|(name, f)| (name, open(&vs[f])))
    .collect();
    let any = |parts: &[(&str, Option<bool>)]| {
        if parts.iter().any(|(_, o)| *o == Some(true)) {
            Some(true)
        } else if parts.iter().all(|(_, o)| o.is_some()) {
            Some(false)
        } else {
            None
        }
    };
    let detail =
        |parts: &[(&str, Option<bool>)]| Value::Object(parts.iter().map(|(n, o)| (n.to_string(), json!(o))).collect());
    out.insert("doors", (on(any(&doors)), detail(&doors)));
    out.insert("windows", (on(any(&windows)), detail(&windows)));
    out.insert("trunk", (on(open(&vs["rt"])), none.clone()));
    out.insert("frunk", (on(open(&vs["ft"])), none.clone()));
    out.insert("charge_port", (on(cs["charge_port_door_open"].as_bool()), none.clone()));

    let (lat, lon) = (num(&ds["latitude"]), num(&ds["longitude"]));
    let mut where_ = json!({ "source_type": "gps" });
    if let (Some(lat), Some(lon)) = (lat, lon) {
        where_["latitude"] = json!(lat);
        where_["longitude"] = json!(lon);
        where_["gps_accuracy"] = json!(0);
        if let Some(h) = num(&ds["heading"]) {
            where_["heading"] = json!(h);
        }
        if let Some(s) = num(&ds["speed"]) {
            where_["speed"] = json!(s);
        }
    }
    out.insert("location", ("unknown".into(), where_));

    let locked = vs["locked"].as_bool();
    let lock_state = match (opt.lock, locked) {
        (Some(true), Some(l)) if !l => "locking",
        (Some(false), Some(l)) if l => "unlocking",
        (_, Some(true)) => "locked",
        (_, Some(false)) => "unlocked",
        (_, None) => "unknown",
    };
    out.insert("lock", (lock_state.into(), none.clone()));

    let climate_on = cl["is_climate_on"].as_bool();
    out.insert(
        "climate",
        (
            match climate_on {
                Some(true) => "heat_cool".into(),
                Some(false) => "off".into(),
                None => "unknown".into(),
            },
            json!({
                "hvac_modes": ["off", "heat_cool"],
                "current_temperature": num(&cl["inside_temp"]),
                "temperature": num(&cl["driver_temp_setting"]),
                "min_temp": num(&cl["min_avail_temp"]).unwrap_or(15.0),
                "max_temp": num(&cl["max_avail_temp"]).unwrap_or(28.0),
                "target_temp_step": 0.5,
                "temperature_unit": "°C",
            }),
        ),
    );
    let is_charging = charging.as_deref().map(|s| matches!(s, "charging" | "starting"));
    out.insert("charging", (on(is_charging), none.clone()));
    out.insert("sentry_mode", (on(vs["sentry_mode"].as_bool()), none.clone()));
    out.insert(
        "charge_limit",
        (
            shown(num(&cs["charge_limit_soc"])),
            json!({
                "min": num(&cs["charge_limit_soc_min"]).unwrap_or(50.0),
                "max": num(&cs["charge_limit_soc_max"]).unwrap_or(100.0),
                "step": 1, "mode": "slider", "unit_of_measurement": "%",
            }),
        ),
    );
    let amps = num(&cs["charge_current_request"]).or_else(|| num(&cs["charge_amps"]));
    out.insert(
        "charging_amps",
        (
            shown(amps),
            json!({
                "min": 0, "max": num(&cs["charge_current_request_max"]).unwrap_or(48.0),
                "step": 1, "mode": "slider", "unit_of_measurement": "A",
            }),
        ),
    );
    for key in ["honk", "flash_lights", "open_charge_port", "open_trunk", "open_frunk", "wake_up", "refresh"] {
        out.insert(key, ("unknown".into(), none.clone()));
    }

    let installed = vs["car_version"].as_str().and_then(|v| v.split_whitespace().next()).map(str::to_owned);
    let su = &vs["software_update"];
    let status = su["status"].as_str().unwrap_or("");
    let offered = su["version"].as_str().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    let pending = !status.is_empty() && offered.is_some();
    let latest = if pending { offered.clone() } else { installed.clone() };
    let installing = status == "installing";
    out.insert(
        "software_update",
        (
            if installed.is_none() { "unknown".into() } else { on(Some(pending)) },
            json!({
                "installed_version": installed,
                "latest_version": latest,
                "in_progress": installing,
                "update_percentage": if installing { num(&su["install_perc"]) } else { None },
                "title": "Tesla software",
                "status": status,
                "download_percentage": num(&su["download_perc"]),
            }),
        ),
    );
    out
}

#[cfg(test)]
#[path = "vehicle_tests.rs"]
mod tests;
