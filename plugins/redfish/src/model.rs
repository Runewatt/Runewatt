//! Reading Redfish resources: no I/O here.
use runewatt_plugin_sdk::{Value, json};
use std::collections::BTreeMap;

use crate::client::local_path;

/// One temperature or fan reading.
#[derive(Clone, Debug)]
pub struct Reading {
    pub name: String,
    pub value: f64,
    /// Redfish `PhysicalContext` (`CPU`, `Intake`, ...), when given.
    pub context: Option<String>,
    /// `°C`, `RPM` or `%`.
    pub unit: &'static str,
}

pub fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The `@odata.id` of `v[key]`, if it is a Redfish path.
pub fn link(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|l| l.get("@odata.id")).and_then(Value::as_str).and_then(local_path)
}

/// Paths of a collection's members.
pub fn members(v: &Value) -> Vec<String> {
    v.get("Members")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|m| m.get("@odata.id").and_then(Value::as_str)).filter_map(local_path).collect())
        .unwrap_or_default()
}

/// Members already expanded in the collection, else None.
pub fn expanded(v: &Value) -> Option<Vec<Value>> {
    let a = v.get("Members")?.as_array()?;
    a.iter().all(|m| m.as_object().is_some_and(|o| o.len() > 1)).then(|| a.clone())
}

/// Whether a sensor is installed and on (absent CPUs and fans report nulls).
fn present(v: &Value) -> bool {
    !matches!(
        v.get("Status").and_then(|s| s.get("State")).and_then(Value::as_str),
        Some("Absent" | "Disabled" | "UnavailableOffline" | "StandbyOffline")
    )
}

fn name_of(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| text(v, k)).map(|s| s.chars().take(64).collect())
}

/// `Thermal.Temperatures` (the older schema).
pub fn thermal_temperatures(v: &Value) -> Vec<Reading> {
    let Some(a) = v.get("Temperatures").and_then(Value::as_array) else { return vec![] };
    a.iter()
        .filter(|t| present(t))
        .filter_map(|t| {
            Some(Reading {
                name: name_of(t, &["Name", "MemberId"])?,
                value: t.get("ReadingCelsius")?.as_f64()?,
                context: text(t, "PhysicalContext").map(String::from),
                unit: "°C",
            })
        })
        .collect()
}

fn fan_unit(units: Option<&str>) -> &'static str {
    match units {
        Some(u) if u.eq_ignore_ascii_case("percent") || u == "%" => "%",
        _ => "RPM",
    }
}

/// `Thermal.Fans` (the older schema).
pub fn thermal_fans(v: &Value) -> Vec<Reading> {
    let Some(a) = v.get("Fans").and_then(Value::as_array) else { return vec![] };
    a.iter()
        .filter(|f| present(f))
        .filter_map(|f| {
            Some(Reading {
                name: name_of(f, &["Name", "FanName", "MemberId"])?,
                value: f.get("Reading")?.as_f64()?,
                context: None,
                unit: fan_unit(text(f, "ReadingUnits")),
            })
        })
        .collect()
}

/// `ThermalSubsystem/ThermalMetrics.TemperatureReadingsCelsius`.
pub fn metrics_temperatures(v: &Value) -> Vec<Reading> {
    let Some(a) = v.get("TemperatureReadingsCelsius").and_then(Value::as_array) else { return vec![] };
    a.iter()
        .filter_map(|t| {
            let name = name_of(t, &["DeviceName"]).or_else(|| {
                text(t, "DataSourceUri").and_then(|u| u.rsplit('/').next()).map(|s| s.chars().take(64).collect())
            })?;
            Some(Reading {
                name,
                value: t.get("Reading")?.as_f64()?,
                context: text(t, "PhysicalContext").map(String::from),
                unit: "°C",
            })
        })
        .collect()
}

/// One member of `ThermalSubsystem/Fans`.
pub fn subsystem_fan(v: &Value) -> Option<Reading> {
    if !present(v) {
        return None;
    }
    let speed = v.get("SpeedPercent")?;
    let (value, unit) = match speed.get("SpeedRPM").and_then(Value::as_f64) {
        Some(rpm) => (rpm, "RPM"),
        None => (speed.get("Reading")?.as_f64()?, "%"),
    };
    Some(Reading { name: name_of(v, &["Name", "Id"])?, value, context: None, unit })
}

/// Watts the chassis draws, from `Power` (older schema).
pub fn power_watts(v: &Value) -> Option<f64> {
    v.get("PowerControl")?.as_array()?.iter().find_map(|c| c.get("PowerConsumedWatts")?.as_f64())
}

/// Watts from `EnvironmentMetrics`.
pub fn environment_watts(v: &Value) -> Option<f64> {
    v.get("PowerWatts")?.get("Reading")?.as_f64()
}

pub fn round1(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r == 0.0 { "0".into() } else { format!("{r}") }
}

/// The three temperature summaries: CPU (hottest CPU), inlet, and the hottest of all.
pub struct Summary {
    pub cpu: Option<f64>,
    pub inlet: Option<(String, f64)>,
    pub hottest: Option<(String, f64)>,
}

fn max_of<'a>(it: impl Iterator<Item = &'a Reading>) -> Option<&'a Reading> {
    it.max_by(|a, b| a.value.total_cmp(&b.value))
}

pub fn summarize(temps: &[Reading]) -> Summary {
    let ctx = |r: &Reading, c: &str| r.context.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(c));
    let lower = |r: &Reading| r.name.to_ascii_lowercase();
    let by_context = temps.iter().any(|r| ctx(r, "CPU"));
    let cpu = max_of(temps.iter().filter(|r| {
        if by_context {
            ctx(r, "CPU")
        } else {
            let n = lower(r);
            n.contains("cpu") && !n.contains("vrm") && !n.contains("vr ")
        }
    }))
    .map(|r| r.value);
    let inlet = temps
        .iter()
        .find(|r| ctx(r, "Intake"))
        .or_else(|| temps.iter().find(|r| ["inlet", "intake", "ambient"].iter().any(|k| lower(r).contains(k))))
        .map(|r| (r.name.clone(), r.value));
    let hottest = max_of(temps.iter()).map(|r| (r.name.clone(), r.value));
    Summary { cpu, inlet, hottest }
}

/// Readings as an attribute map, name to value.
pub fn readings_attr(rs: &[Reading]) -> Value {
    let m: BTreeMap<&str, f64> = rs.iter().map(|r| (r.name.as_str(), (r.value * 10.0).round() / 10.0)).collect();
    json!(m)
}

/// Average speed of the fans that report in the first fan's unit.
pub fn fan_average(fans: &[Reading]) -> Option<(f64, &'static str)> {
    let unit = fans.first()?.unit;
    let same: Vec<f64> = fans.iter().filter(|f| f.unit == unit).map(|f| f.value).collect();
    Some((same.iter().sum::<f64>() / same.len() as f64, unit))
}

/// `ok`, `warning`, `critical` or `unknown`, from `Status` (the rollup, which counts the
/// parts, first).
pub fn health(v: &Value) -> &'static str {
    let s = v.get("Status");
    let h = s
        .and_then(|s| s.get("HealthRollup"))
        .and_then(Value::as_str)
        .or_else(|| s.and_then(|s| s.get("Health")).and_then(Value::as_str));
    match h.map(str::to_ascii_lowercase).as_deref() {
        Some("ok") => "ok",
        Some("warning") => "warning",
        Some("critical") => "critical",
        _ => "unknown",
    }
}

/// `ComputerSystem.Reset`: its target, the reset types it says it takes (if it says), and its
/// `@Redfish.ActionInfo` when the list is there instead.
pub struct ResetAction {
    pub target: String,
    pub allowed: Option<Vec<String>>,
    pub info: Option<String>,
}

pub fn reset_action(system: &Value) -> Option<ResetAction> {
    let a = system.get("Actions")?.get("#ComputerSystem.Reset")?;
    let target = a.get("target").and_then(Value::as_str).and_then(local_path)?;
    let allowed = a.get("ResetType@Redfish.AllowableValues").and_then(Value::as_array).map(|l| strings(l));
    let info = a.get("@Redfish.ActionInfo").and_then(Value::as_str).and_then(local_path);
    Some(ResetAction { target, allowed, info })
}

fn strings(a: &[Value]) -> Vec<String> {
    a.iter().filter_map(Value::as_str).map(String::from).take(32).collect()
}

/// `AllowableValues` of the `ResetType` parameter in an ActionInfo resource.
pub fn action_info_reset_types(v: &Value) -> Option<Vec<String>> {
    v.get("Parameters")?
        .as_array()?
        .iter()
        .find(|p| p.get("Name").and_then(Value::as_str) == Some("ResetType"))?
        .get("AllowableValues")?
        .as_array()
        .map(|l| strings(l))
}

/// The log service whose entries are the system event log, from expanded `LogServices`.
pub fn event_log_entries(services: &[Value]) -> Option<String> {
    let entries = |s: &Value| link(s, "Entries");
    let lower = |s: &Value, k: &str| text(s, k).map(str::to_ascii_lowercase).unwrap_or_default();
    services
        .iter()
        .find(|s| text(s, "LogEntryType").is_some_and(|t| t.eq_ignore_ascii_case("SEL")))
        .or_else(|| {
            services.iter().find(|s| {
                let (id, name) = (lower(s, "Id"), lower(s, "Name"));
                id.contains("sel") || name.contains("event") || name.contains("sel")
            })
        })
        .or_else(|| services.first())
        .and_then(entries)
}

/// Which members of a log's entry collection may be the newest: services list them
/// oldest-first or newest-first, so the first and, on a single page, the last.
pub fn newest_candidates(entries: &Value) -> Vec<String> {
    let all = members(entries);
    let mut out: Vec<String> = all.first().cloned().into_iter().collect();
    if entries.get("Members@odata.nextLink").is_none()
        && let Some(last) = all.last()
        && all.len() > 1
    {
        out.push(last.clone());
    }
    out
}

/// The newer of two log entries by `Created` (RFC 3339, compared as text).
pub fn newer<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if text(b, "Created").unwrap_or("") > text(a, "Created").unwrap_or("") { b } else { a }
}

/// A sensor slug for a unique ID: lowercase letters, digits and `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let t = out.trim_matches('_');
    if t.is_empty() { "x".into() } else { t.chars().take(48).collect() }
}

/// A MAC address as `aa:bb:cc:dd:ee:ff`, if it is a real one.
pub fn mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(char::is_ascii_hexdigit).collect();
    let ok = hex.len() == 12
        && s.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '-' | '.'))
        && hex.chars().any(|c| c != '0')
        && !hex.eq_ignore_ascii_case("ffffffffffff");
    ok.then(|| {
        hex.to_ascii_lowercase()
            .as_bytes()
            .chunks(2)
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect::<Vec<_>>()
            .join(":")
    })
}
