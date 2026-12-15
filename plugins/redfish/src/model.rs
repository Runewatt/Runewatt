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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, value: f64, context: Option<&str>) -> Reading {
        Reading { name: name.into(), value, context: context.map(String::from), unit: "°C" }
    }

    #[test]
    fn collections_list_members_and_tell_expanded_ones() {
        let listed = json!({"Members": [
            {"@odata.id": "/redfish/v1/Systems/1"},
            {"@odata.id": "https://10.0.0.2/redfish/v1/Systems/2"},
            {"@odata.id": "/other/3"}
        ]});
        assert_eq!(members(&listed), ["/redfish/v1/Systems/1", "/redfish/v1/Systems/2"]);
        assert!(expanded(&listed).is_none());
        let full = json!({"Members": [{"@odata.id": "/redfish/v1/Systems/1", "PowerState": "On"}]});
        assert_eq!(expanded(&full).unwrap().len(), 1);
        assert!(expanded(&json!({})).is_none());
        assert!(members(&json!({"Members": "x"})).is_empty());
    }

    #[test]
    fn health_prefers_the_rollup() {
        assert_eq!(health(&json!({"Status": {"Health": "OK", "HealthRollup": "Critical"}})), "critical");
        assert_eq!(health(&json!({"Status": {"Health": "Warning"}})), "warning");
        assert_eq!(health(&json!({"Status": {"Health": "ok"}})), "ok");
        assert_eq!(health(&json!({})), "unknown");
    }

    #[test]
    fn readings_skip_absent_sensors_and_nulls() {
        let t = json!({"Temperatures": [
            {"Name": "CPU1 Temp", "ReadingCelsius": 51, "PhysicalContext": "CPU"},
            {"Name": "CPU2 Temp", "ReadingCelsius": null, "Status": {"State": "Absent"}},
            {"MemberId": "7", "ReadingCelsius": 24.5}
        ], "Fans": [
            {"Name": "FAN1", "Reading": 3200},
            {"FanName": "FAN2", "Reading": 40, "ReadingUnits": "Percent"},
            {"Name": "FAN3", "Reading": 0, "Status": {"State": "Absent"}}
        ]});
        let temps = thermal_temperatures(&t);
        assert_eq!(temps.len(), 2);
        assert_eq!((temps[1].name.as_str(), temps[1].value), ("7", 24.5));
        let fans = thermal_fans(&t);
        assert_eq!(fans.iter().map(|f| f.unit).collect::<Vec<_>>(), ["RPM", "%"]);
        assert_eq!(fan_average(&fans), Some((3200.0, "RPM")));
        let fan = json!({"Name": "Fan 1", "SpeedPercent": {"Reading": 35, "SpeedRPM": 4100}});
        assert_eq!(subsystem_fan(&fan).map(|f| (f.value, f.unit)), Some((4100.0, "RPM")));
        let m = json!({"TemperatureReadingsCelsius": [{"DataSourceUri": "/redfish/v1/Chassis/1/Sensors/Inlet", "Reading": 22}]});
        assert_eq!(metrics_temperatures(&m)[0].name, "Inlet");
        assert_eq!(power_watts(&json!({"PowerControl": [{}, {"PowerConsumedWatts": 180}]})), Some(180.0));
        assert_eq!(environment_watts(&json!({"PowerWatts": {"Reading": 95.5}})), Some(95.5));
    }

    #[test]
    fn summaries_find_cpu_inlet_and_hottest() {
        let by_name = [temp("CPU1 Temp", 55.0, None), temp("CPU VRM", 70.0, None), temp("Inlet Temp", 21.0, None)];
        let s = summarize(&by_name);
        assert_eq!(s.cpu, Some(55.0));
        assert_eq!(s.inlet, Some(("Inlet Temp".into(), 21.0)));
        assert_eq!(s.hottest, Some(("CPU VRM".into(), 70.0)));
        let by_context =
            [temp("P0", 60.0, Some("CPU")), temp("CPU Board", 80.0, None), temp("Front", 19.0, Some("Intake"))];
        let s = summarize(&by_context);
        assert_eq!(s.cpu, Some(60.0));
        assert_eq!(s.inlet, Some(("Front".into(), 19.0)));
        assert_eq!(round1(54.96), "55");
        assert_eq!(round1(-0.01), "0");
        assert_eq!(readings_attr(&by_name)["CPU1 Temp"], json!(55.0));
    }

    #[test]
    fn reset_actions_and_event_logs_are_found() {
        let system = json!({"Actions": {"#ComputerSystem.Reset": {
            "target": "/redfish/v1/Systems/1/Actions/ComputerSystem.Reset",
            "ResetType@Redfish.AllowableValues": ["On", "GracefulShutdown", 3]
        }}});
        let a = reset_action(&system).unwrap();
        assert_eq!(a.target, "/redfish/v1/Systems/1/Actions/ComputerSystem.Reset");
        assert_eq!(a.allowed.unwrap(), ["On", "GracefulShutdown"]);
        assert!(a.info.is_none());
        let info = json!({"Parameters": [{"Name": "ResetType", "AllowableValues": ["ForceOff"]}]});
        assert_eq!(action_info_reset_types(&info).unwrap(), ["ForceOff"]);
        let services = [
            json!({"Id": "Audit", "Entries": {"@odata.id": "/redfish/v1/Managers/1/LogServices/Audit/Entries"}}),
            json!({"Id": "Log1", "LogEntryType": "SEL", "Entries": {"@odata.id": "/redfish/v1/Systems/1/LogServices/Log1/Entries"}}),
        ];
        assert_eq!(event_log_entries(&services).unwrap(), "/redfish/v1/Systems/1/LogServices/Log1/Entries");
        let page = json!({"Members": [{"@odata.id": "/redfish/v1/e/1"}, {"@odata.id": "/redfish/v1/e/9"}]});
        assert_eq!(newest_candidates(&page), ["/redfish/v1/e/1", "/redfish/v1/e/9"]);
        let mut paged = page.clone();
        paged["Members@odata.nextLink"] = json!("/redfish/v1/e?$skip=2");
        assert_eq!(newest_candidates(&paged), ["/redfish/v1/e/1"]);
        let (old, new) = (json!({"Created": "2026-01-02T00:00:00Z"}), json!({"Created": "2026-03-01T00:00:00Z"}));
        assert_eq!(newer(&old, &new), &new);
        assert_eq!(newer(&new, &old), &new);
    }

    #[test]
    fn slugs_and_macs() {
        assert_eq!(slug("CPU1 Temp (°C)"), "cpu1_temp_c");
        assert_eq!(slug("--"), "x");
        assert_eq!(slug(&"a".repeat(60)).len(), 48);
        assert_eq!(mac("AC-1F-6B-00-11-22").as_deref(), Some("ac:1f:6b:00:11:22"));
        assert_eq!(mac("ac1f.6b00.1122").as_deref(), Some("ac:1f:6b:00:11:22"));
        assert_eq!(mac("00:00:00:00:00:00"), None);
        assert_eq!(mac("ff:ff:ff:ff:ff:ff"), None);
        assert_eq!(mac("ac:1f:6b:00:11"), None);
        assert_eq!(mac("zz:1f:6b:00:11:22:33"), None);
    }
}
