//! Read-only standard appliance capabilities; no timer or stopped state implies completion.
use super::{has, val};
use chrono::{DateTime, Datelike, SecondsFormat, Timelike, Utc};
use runewatt_plugin_sdk::prelude::*;

pub const CAPS: &[&str] =
    &["washerOperatingState", "dryerOperatingState", "dishwasherOperatingState", "ovenOperatingState"];
fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
}
fn choice<'a>(v: &'a Value, allowed: &[&str]) -> Option<&'a str> {
    text(v).filter(|v| allowed.contains(v))
}
pub fn timestamp(v: &Value) -> Option<String> {
    let raw = v.as_str().filter(|s| s.len() <= 40)?;
    let instant = DateTime::parse_from_rfc3339(raw).ok()?;
    if !(1..=9999).contains(&instant.year()) || instant.nanosecond() >= 1_000_000_000 {
        return None;
    }
    Some(instant.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::AutoSi, true))
}
pub fn render(cap: &str, s: &Value, caps: &[String], component: &str) -> (String, Value) {
    let (job, modes, jobs): (&str, &str, &[&str]) = match cap {
        "washerOperatingState" => (
            "washerJobState",
            "washerMode",
            &[
                "airWash",
                "aIRinse",
                "aISpin",
                "aIWash",
                "cooling",
                "delayWash",
                "drying",
                "finish",
                "none",
                "preWash",
                "rinse",
                "spin",
                "wash",
                "weightSensing",
                "wrinklePrevent",
                "freezeProtection",
            ],
        ),
        "dryerOperatingState" => (
            "dryerJobState",
            "dryerMode",
            &[
                "cooling",
                "delayWash",
                "drying",
                "finished",
                "none",
                "refreshing",
                "weightSensing",
                "wrinklePrevent",
                "dehumidifying",
                "aIDrying",
                "sanitizing",
                "internalCare",
                "freezeProtection",
                "continuousDehumidifying",
                "thawingFrozenInside",
            ],
        ),
        "dishwasherOperatingState" => (
            "dishwasherJobState",
            "dishwasherMode",
            &[
                "airwash",
                "cooling",
                "drying",
                "finish",
                "preDrain",
                "prewash",
                "rinse",
                "spin",
                "unknown",
                "wash",
                "wrinklePrevent",
            ],
        ),
        _ => (
            "ovenJobState",
            "ovenMode",
            &[
                "cleaning",
                "cooking",
                "cooling",
                "draining",
                "preheat",
                "ready",
                "rinsing",
                "finished",
                "scheduledStart",
                "warming",
                "defrosting",
                "sensing",
                "searing",
                "fastPreheat",
                "scheduledEnd",
                "stoneHeating",
                "timeHoldPreheat",
            ],
        ),
    };
    let states = if cap == "ovenOperatingState" { &["ready", "running", "paused"] } else { &["run", "pause", "stop"] };
    let state = choice(val(s, cap, "machineState"), states).unwrap_or("unknown");
    let supported = val(s, cap, "supportedMachineStates").as_array().filter(|v| {
        v.len() <= states.len()
            && v.iter().enumerate().all(|(i, item)| choice(item, states).is_some() && !v[..i].contains(item))
    });
    let mut attrs = json!({"component_id":component,"operating_capability":cap,"options":states,
        "job_state":choice(val(s, cap, job), jobs),
        "supported_machine_states":supported,
        "completion_time":timestamp(val(s, cap, "completionTime")),
        "machine_state_reported_at":timestamp(&s[cap]["machineState"]["timestamp"]),
        "job_state_reported_at":timestamp(&s[cap][job]["timestamp"])});
    if has(caps, modes) {
        attrs["mode"] = json!(text(val(s, modes, modes)));
    }
    // Only these standard capabilities define a progress attribute. Laundry's
    // samsungce.* extensions require their own reviewed capability contract.
    if matches!(cap, "dishwasherOperatingState" | "ovenOperatingState") {
        attrs["progress"] = json!(val(s, cap, "progress").as_u64().filter(|n| *n <= 100));
    }
    if cap == "ovenOperatingState" {
        attrs["operation_time"] = json!(val(s, cap, "operationTime").as_u64());
    }
    if has(caps, "temperatureMeasurement") {
        attrs["current_temperature"] = val(s, "temperatureMeasurement", "temperature")
            .as_f64()
            .filter(|n| n.is_finite())
            .map_or(Value::Null, |n| json!(n));
        attrs["temperature_unit"] = json!(choice(&s["temperatureMeasurement"]["temperature"]["unit"], &["C", "F"]));
    }
    if has(caps, "contactSensor") {
        attrs["door"] = json!(choice(val(s, "contactSensor", "contact"), &["open", "closed"]));
    }
    (state.into(), attrs)
}
