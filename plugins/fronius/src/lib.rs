//! Fronius solar inverters (Symo, Primo, Galvo, Eco, Tauro and Gen24) through their local Solar
//! API: what the panels make right now, what the home uses, what goes to and comes from the grid,
//! the battery's charge, and running energy totals for the Energy page.
//!
//! The API is plain JSON over HTTP with no sign-in, on the inverter (Gen24) or its Datamanager
//! card. `GET /solar_api/GetAPIVersion.cgi` says where it lives (`/solar_api/v1/`);
//! `GetPowerFlowRealtimeData.fcgi` is the live picture, `GetMeterRealtimeData.cgi?Scope=System`
//! the Fronius Smart Meter's import and export counters, and
//! `GetInverterRealtimeData.cgi?DataCollection=CommonInverterData` each inverter's lifetime
//! energy when the power flow doesn't carry it (Gen24 leaves it out).
//!
//! Signs follow Fronius: grid power is positive when the home draws from the grid and negative
//! when it sends power back; battery power is positive while the battery discharges.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(6);
/// Polls in a row the inverter can miss before everything shows as unavailable. Datamanagers
/// go quiet at night on some models, so this is generous.
const MISSES: u32 = 4;
/// How often (in polls) to read the meter and inverter totals.
const TOTALS_EVERY: u32 = 3;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    10
}

/// `http://host` from what was typed: `192.168.1.40`, `fronius.local:8080`, `http://10.0.0.5/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (s.to_ascii_lowercase(), r)
        }
        Some(_) => return None,
        None => ("http".to_string(), h),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("{scheme}://{authority}"))
}

/// A slug for ids: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').chars().take(64).collect()
}

/// The API's path from `GetAPIVersion.cgi`: `/solar_api/v1/`, made sure to start and end with `/`.
pub fn api_path(v: &Value) -> String {
    let p = v["BaseURL"].as_str().unwrap_or("/solar_api/v1/").trim();
    let p = if p.starts_with('/') { p.to_string() } else { format!("/{p}") };
    if p.ends_with('/') { p } else { format!("{p}/") }
}

/// Everything one poll knows, in W, Wh and %. `None` is "this system doesn't say".
#[derive(Debug, Default, PartialEq, Clone)]
pub struct Reading {
    pub solar: Option<f64>,
    pub grid: Option<f64>,
    pub home: Option<f64>,
    pub battery: Option<f64>,
    pub charge: Option<f64>,
    pub self_consumption: Option<f64>,
    pub autonomy: Option<f64>,
    pub solar_today: Option<f64>,
    pub solar_total: Option<f64>,
    pub imported: Option<f64>,
    pub exported: Option<f64>,
}

/// A number, or nothing for `null` and anything that isn't one.
fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

/// The sum of a field over every inverter, when at least one has it.
fn over_inverters(inv: &Value, key: &str) -> Option<f64> {
    let vals: Vec<f64> = inv.as_object()?.values().filter_map(|i| num(&i[key])).collect();
    (!vals.is_empty()).then(|| vals.iter().sum())
}

/// From `GetPowerFlowRealtimeData.fcgi`'s `Body.Data`.
pub fn power_flow(d: &Value) -> Reading {
    let site = &d["Site"];
    let inv = &d["Inverters"];
    Reading {
        // No sun reads as null on some firmware, which is 0 W, not "doesn't say", when there are inverters.
        solar: num(&site["P_PV"]).or_else(|| inv.as_object().filter(|o| !o.is_empty()).map(|_| 0.0)).map(f64::abs),
        grid: num(&site["P_Grid"]),
        // Fronius counts the home's use as negative.
        home: num(&site["P_Load"]).map(|p| -p).map(|p| if p.abs() < 0.5 { 0.0 } else { p }),
        battery: num(&site["P_Akku"]),
        charge: inv.as_object().and_then(|o| o.values().find_map(|i| num(&i["SOC"]))),
        self_consumption: num(&site["rel_SelfConsumption"]),
        autonomy: num(&site["rel_Autonomy"]),
        solar_today: num(&site["E_Day"]).or_else(|| over_inverters(inv, "E_Day")),
        solar_total: num(&site["E_Total"]).or_else(|| over_inverters(inv, "E_Total")),
        imported: None,
        exported: None,
    }
}

/// The grid meter's (import, export) counters in Wh from `GetMeterRealtimeData.cgi?Scope=System`'s
/// `Body.Data`. Only a meter at the grid connection counts: one on the load side measures the
/// home, not the grid. Datamanager firmware and Gen24 name the fields differently.
pub fn grid_meter(d: &Value) -> Option<(f64, f64)> {
    let meters = d.as_object()?;
    let mut found = None;
    for m in meters.values() {
        let location = num(&m["Meter_Location_Current"]).or_else(|| num(&m["SMARTMETER_VALUE_LOCATION_U16"]));
        // Older firmware leaves the location out; a lone meter is then the grid one.
        if location.is_some_and(|l| l != 0.0) || (location.is_none() && meters.len() > 1) {
            continue;
        }
        let imported =
            num(&m["EnergyReal_WAC_Sum_Consumed"]).or_else(|| num(&m["SMARTMETER_ENERGYACTIVE_CONSUMED_SUM_F64"]));
        let exported =
            num(&m["EnergyReal_WAC_Sum_Produced"]).or_else(|| num(&m["SMARTMETER_ENERGYACTIVE_PRODUCED_SUM_F64"]));
        if let (Some(i), Some(e)) = (imported, exported) {
            found = Some((i, e));
            break;
        }
    }
    found
}

/// An inverter's lifetime energy in Wh from `CommonInverterData`'s `Body.Data`.
pub fn inverter_total(d: &Value) -> Option<f64> {
    num(&d["TOTAL_ENERGY"]["Value"])
}

/// A reading's key, name, unit, device class, state class, decimals and icon.
type Row = (&'static str, &'static str, &'static str, &'static str, &'static str, usize, &'static str);
const ROWS: &[Row] = &[
    ("solar_power", "Solar power", "W", "power", "measurement", 0, "mdi:solar-power"),
    ("grid_power", "Grid power", "W", "power", "measurement", 0, "mdi:transmission-tower"),
    ("home_power", "Home power", "W", "power", "measurement", 0, "mdi:home-lightning-bolt"),
    ("battery_power", "Battery power", "W", "power", "measurement", 0, "mdi:home-battery"),
    ("battery", "Battery", "%", "battery", "measurement", 0, "mdi:battery"),
    ("self_consumption", "Solar used at home", "%", "", "measurement", 0, "mdi:home-percent"),
    ("autonomy", "Self-sufficiency", "%", "", "measurement", 0, "mdi:percent"),
    ("solar_today", "Solar today", "kWh", "energy", "total_increasing", 2, "mdi:solar-power-variant"),
    ("solar_energy", "Solar energy", "kWh", "energy", "total_increasing", 3, "mdi:solar-power-variant"),
    ("grid_import", "Energy from the grid", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-import"),
    ("grid_export", "Energy to the grid", "kWh", "energy", "total_increasing", 3, "mdi:transmission-tower-export"),
];

/// A row's value from a reading, in the row's unit.
fn value(r: &Reading, key: &str) -> Option<f64> {
    let kwh = |wh: Option<f64>| wh.map(|w| w / 1000.0);
    match key {
        "solar_power" => r.solar,
        "grid_power" => r.grid,
        "home_power" => r.home,
        "battery_power" => r.battery,
        "battery" => r.charge,
        "self_consumption" => r.self_consumption,
        "autonomy" => r.autonomy,
        "solar_today" => kwh(r.solar_today),
        "solar_energy" => kwh(r.solar_total),
        "grid_import" => kwh(r.imported),
        "grid_export" => kwh(r.exported),
        _ => None,
    }
}

struct Fronius {
    base: String,
    api: String,
    key: String,
    info: DeviceInfo,
    poll_seconds: u64,
    sensors: Vec<(&'static str, Entity)>,
    /// The meter and inverter totals from the last time they were read.
    totals: (Option<f64>, Option<f64>, Option<f64>),
    /// Inverter ids, for reading lifetime energy when the power flow leaves it out.
    inverters: Vec<String>,
    misses: u32,
    polls: u32,
}

impl Fronius {
    fn get(&self, path: &str) -> Result<Value> {
        let v: Value = Request::get(format!("{}{}{path}", self.base, self.api))
            .timeout(TIMEOUT)
            .send_lan(Trust::TrustOnFirstUse)?
            .error_for_status()?
            .json()?;
        let code = v["Head"]["Status"]["Code"].as_i64().unwrap_or(0);
        if code != 0 {
            let why = v["Head"]["Status"]["Reason"].as_str().filter(|s| !s.is_empty()).unwrap_or("no reason given");
            bail!("the inverter answered {path} with error {code}: {why}");
        }
        Ok(v["Body"]["Data"].clone())
    }

    /// The meter and lifetime totals: (imported, exported, solar total from the inverters).
    fn read_totals(&self, flow: &Reading) -> (Option<f64>, Option<f64>, Option<f64>) {
        let (imported, exported) = self
            .get("GetMeterRealtimeData.cgi?Scope=System")
            .ok()
            .and_then(|d| grid_meter(&d))
            .map_or((None, None), |(i, e)| (Some(i), Some(e)));
        let solar = if flow.solar_total.is_some() {
            None
        } else {
            let each: Vec<f64> = self
                .inverters
                .iter()
                .filter_map(|id| {
                    self.get(&format!(
                        "GetInverterRealtimeData.cgi?Scope=Device&DeviceId={id}&DataCollection=CommonInverterData"
                    ))
                    .ok()
                    .and_then(|d| inverter_total(&d))
                })
                .collect();
            (!each.is_empty()).then(|| each.iter().sum())
        };
        (imported, exported, solar)
    }

    fn read(&mut self) -> Result<Reading> {
        let d = self.get("GetPowerFlowRealtimeData.fcgi")?;
        if let Some(o) = d["Inverters"].as_object() {
            self.inverters = o.keys().cloned().collect();
        }
        let mut r = power_flow(&d);
        if self.polls.is_multiple_of(TOTALS_EVERY) {
            self.totals = self.read_totals(&r);
        }
        r.imported = self.totals.0;
        r.exported = self.totals.1;
        r.solar_total = r.solar_total.or(self.totals.2);
        Ok(r)
    }

    fn show(&mut self, r: &Reading) -> Result<()> {
        for (key, name, unit, class, state_class, _, icon) in ROWS {
            if value(r, key).is_none() || self.sensors.iter().any(|(k, _)| k == key) {
                continue;
            }
            let mut d = EntityDescription::new("sensor", format!("{}_{key}", self.key))
                .name(*name)
                .device(&self.info)
                .unit(unit)
                .icon(icon)
                .state_class(state_class);
            if !class.is_empty() {
                d = d.device_class(class);
            }
            self.sensors.push((key, Entity::register(d, "unknown", json!({}))?));
        }
        for (key, e) in &mut self.sensors {
            let Some((_, _, unit, class, state_class, dp, _)) = ROWS.iter().find(|row| row.0 == *key) else { continue };
            match value(r, key) {
                Some(v) => {
                    let mut a = json!({ "unit_of_measurement": unit, "state_class": state_class });
                    if !class.is_empty() {
                        a["device_class"] = json!(class);
                    }
                    e.set(&format!("{v:.dp$}"), a)?
                }
                None => e.set("unknown", json!({}))?,
            };
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        match self.read() {
            Ok(r) => {
                if self.misses >= MISSES {
                    info!("The Fronius inverter at {} answers again", self.base);
                }
                self.misses = 0;
                self.show(&r)?;
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("The Fronius inverter at {} isn't answering: {e}", self.base);
                    for (_, s) in &mut self.sensors {
                        s.unavailable()?;
                    }
                }
            }
        }
        self.polls = self.polls.wrapping_add(1);
        Ok(())
    }
}

impl Plugin for Fronius {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host)
            .ok_or_else(|| Error::invalid(format!("{:?} isn't an inverter address (like 192.168.1.40)", cfg.host)))?;
        let key = slug(base.split_once("://").map_or(base.as_str(), |(_, r)| r));
        let version: Value = Request::get(format!("{base}/solar_api/GetAPIVersion.cgi"))
            .timeout(TIMEOUT)
            .send_lan(Trust::TrustOnFirstUse)
            .map_err(|e| Error::msg(format!("Nothing answered at {base}: {e}")))?
            .error_for_status()
            .map_err(|_| {
                Error::msg(format!(
                    "{base} isn't a Fronius inverter with the Solar API: turn it on in the inverter's web page (Communication › Solar API)"
                ))
            })?
            .json()
            .map_err(|_| Error::msg(format!("{base} answered, but not like a Fronius inverter")))?;
        let api = api_path(&version);
        let info = DeviceInfo::new(format!("fronius:{key}"), "Fronius inverter")
            .manufacturer("Fronius")
            .model("Solar inverter");
        let mut me = Fronius {
            base,
            api,
            key,
            info,
            poll_seconds: cfg.poll_seconds.max(5),
            sensors: vec![],
            totals: (None, None, None),
            inverters: vec![],
            misses: 0,
            polls: 0,
        };
        let r = me.read()?;
        me.show(&r)?;
        me.polls = 1;
        info!("Fronius Solar API {} at {}", version["APIVersion"], me.base);
        timers::every("poll", Duration::from_secs(me.poll_seconds))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }
}

export_plugin!(Fronius);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.40").as_deref(), Some("http://192.168.1.40"));
        assert_eq!(base_url("http://fronius.local:8080/").as_deref(), Some("http://fronius.local:8080"));
        assert_eq!(base_url("ftp://x"), None);
        assert_eq!(api_path(&json!({ "APIVersion": 1, "BaseURL": "/solar_api/v1/" })), "/solar_api/v1/");
        assert_eq!(api_path(&json!({ "BaseURL": "solar_api/v1" })), "/solar_api/v1/");
        assert_eq!(api_path(&json!({})), "/solar_api/v1/");
    }

    #[test]
    fn reads_the_power_flow() {
        let d = json!({
            "Site": { "Mode": "bidirectional", "P_Grid": -1520.3, "P_Load": -812.4, "P_Akku": -400.0, "P_PV": 2733.1,
                "rel_SelfConsumption": 44.4, "rel_Autonomy": 100.0, "E_Day": null, "E_Year": null, "E_Total": null },
            "Inverters": { "1": { "DT": 1, "P": 2333, "SOC": 63.5, "E_Day": null, "E_Total": null } },
            "Version": "12"
        });
        let r = power_flow(&d);
        assert_eq!(r.solar, Some(2733.1));
        assert_eq!(r.grid, Some(-1520.3));
        assert_eq!(r.home, Some(812.4));
        assert_eq!(r.battery, Some(-400.0));
        assert_eq!(r.charge, Some(63.5));
        assert_eq!(r.solar_total, None, "Gen24 leaves the totals out");

        // A Datamanager at night: no PV reading, totals on the site and each inverter.
        let d = json!({
            "Site": { "Mode": "meter", "P_Grid": 412.0, "P_Load": -412.0, "P_Akku": null, "P_PV": null,
                "rel_SelfConsumption": null, "rel_Autonomy": 0.0, "E_Day": 18234.0, "E_Total": 31_500_000.0 },
            "Inverters": { "1": { "P": 0, "E_Day": 9000.0, "E_Total": 15_000_000.0 }, "2": { "P": 0, "E_Day": 9234.0, "E_Total": 16_500_000.0 } }
        });
        let r = power_flow(&d);
        assert_eq!(r.solar, Some(0.0));
        assert_eq!(r.battery, None);
        assert_eq!(r.charge, None);
        assert_eq!(r.solar_today, Some(18234.0));
        assert_eq!(r.solar_total, Some(31_500_000.0));
        assert_eq!(value(&r, "solar_energy"), Some(31_500.0));
        // Totals only on the inverters are summed.
        let d = json!({ "Site": { "E_Total": null }, "Inverters": { "1": { "E_Total": 1000.0 }, "2": { "E_Total": 500.0 } } });
        assert_eq!(power_flow(&d).solar_total, Some(1500.0));
    }

    #[test]
    fn reads_the_grid_meter() {
        let datamanager = json!({ "0": { "Meter_Location_Current": 0, "EnergyReal_WAC_Sum_Consumed": 4_200_000, "EnergyReal_WAC_Sum_Produced": 9_100_000, "PowerReal_P_Sum": 412 } });
        assert_eq!(grid_meter(&datamanager), Some((4_200_000.0, 9_100_000.0)));
        let gen24 = json!({
            "1": { "SMARTMETER_VALUE_LOCATION_U16": 1, "SMARTMETER_ENERGYACTIVE_CONSUMED_SUM_F64": 1.0, "SMARTMETER_ENERGYACTIVE_PRODUCED_SUM_F64": 2.0 },
            "0": { "SMARTMETER_VALUE_LOCATION_U16": 0, "SMARTMETER_ENERGYACTIVE_CONSUMED_SUM_F64": 812_345.5, "SMARTMETER_ENERGYACTIVE_PRODUCED_SUM_F64": 2_345_678.0 }
        });
        assert_eq!(grid_meter(&gen24), Some((812_345.5, 2_345_678.0)), "the load-side meter is skipped");
        assert_eq!(grid_meter(&json!({})), None);
        assert_eq!(inverter_total(&json!({ "TOTAL_ENERGY": { "Unit": "Wh", "Value": 123456.7 } })), Some(123456.7));
    }
}
