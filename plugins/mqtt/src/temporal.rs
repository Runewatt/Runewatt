//! ISO date/time controls. Wall times need an explicit zone; ambiguous times are rejected.
use super::{CommandPlan, Readings, s, tpl, triggers};
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime, SecondsFormat, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

pub fn optimistic(c: &Value) -> bool {
    c["optimistic"] == true || s(c, "state_topic").is_none()
}
/// Saved values are already normalized (datetimes are UTC), independent of report timezone.
pub fn valid_cached(component: &str, text: &str) -> bool {
    text == "unknown" || value(component, text, None).as_deref() == Some(text)
}
pub fn valid(component: &str, c: &Value) -> bool {
    s(c, "command_topic").is_some_and(|t| !t.is_empty() && t.len() <= 65535 && !t.contains(['+', '#', '\0']))
        && c.get("state_topic").is_none_or(|v| v.as_str().is_some_and(triggers::valid_filter))
        && ["optimistic", "retain"].iter().all(|k| c.get(*k).is_none_or(Value::is_boolean))
        && c.get("timezone")
            .is_none_or(|v| component == "datetime" && v.as_str().is_some_and(|z| z.parse::<Tz>().is_ok()))
}
fn date(text: &str) -> Option<NaiveDate> {
    if text.len() != 10
        || !text.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
    {
        return None;
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d").ok().filter(|d| d.year() >= 1)
}
fn time(text: &str) -> Option<NaiveTime> {
    if !(5..=15).contains(&text.len())
        || !text.bytes().enumerate().all(|(i, b)| match i {
            2 | 5 => b == b':',
            8 => b == b'.',
            _ => b.is_ascii_digit(),
        })
    {
        return None;
    }
    NaiveTime::parse_from_str(text, "%H:%M:%S%.f")
        .or_else(|_| NaiveTime::parse_from_str(text, "%H:%M"))
        .ok()
        .filter(|t| t.nanosecond() < 1_000_000_000)
}
fn wall(text: &str) -> Option<NaiveDateTime> {
    let (d, t) = text.split_once('T').or_else(|| text.split_once(' '))?;
    Some(date(d)?.and_time(time(t)?))
}
fn instant(text: &str) -> Option<DateTime<chrono::FixedOffset>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .filter(|d| (1..=9999).contains(&d.year()) && d.nanosecond() < 1_000_000_000 && d.nanosecond() % 1000 == 0)
}
fn utc(value: DateTime<impl TimeZone>) -> Option<String> {
    let value = value.with_timezone(&Utc);
    (1..=9999).contains(&value.year()).then(|| value.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}
fn value(component: &str, text: &str, zone: Option<Tz>) -> Option<String> {
    if text.len() > 64 {
        return None;
    }
    match component {
        "date" => Some(date(text)?.to_string()),
        "time" => Some(time(text)?.format("%H:%M:%S%.f").to_string()),
        "datetime" => match zone {
            Some(zone) => utc(zone.from_local_datetime(&wall(text)?).single()?),
            None => utc(instant(text)?),
        },
        _ => None,
    }
}
pub fn receive(component: &str, c: &Value, values: &mut Readings, text: &str) -> bool {
    let text = text.trim();
    let normalized = if text == "None" {
        "unknown".into()
    } else {
        let Some(value) = value(component, text, s(c, "timezone").and_then(|s| s.parse().ok())) else {
            return false;
        };
        value
    };
    values.insert("state".into(), normalized);
    true
}
pub fn render(c: &Value, values: &BTreeMap<String, String>) -> (String, Value) {
    (values.get("state").cloned().unwrap_or_else(|| "unknown".into()), json!({"assumed_state":optimistic(c)}))
}
pub fn command(component: &str, c: &Value, service: &str, data: &Value, entity_id: &str) -> Result<CommandPlan> {
    if service != "set_value"
        || data.as_object().is_none_or(|m| {
            m.keys().any(|k| {
                k != component && !matches!(k.as_str(), "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id")
            })
        })
    {
        bail!("Unsupported date/time action or field; nothing was sent");
    }
    let input = data[component].as_str().ok_or("A date/time value is required")?;
    // Command dates use the caller's explicit offset, independently of the report timezone.
    let normalized =
        value(component, input, None).ok_or("Use an ISO date, time, or date/time with an explicit UTC offset")?;
    let wire = if component == "datetime" {
        instant(input).unwrap().to_rfc3339_opts(SecondsFormat::AutoSi, false)
    } else {
        normalized.clone()
    };
    let payload = match s(c, "command_template").filter(|s| !s.is_empty()) {
        Some(t) => tpl::render_variables(t, &wire, &json!({"value":wire,"entity_id":entity_id}))
            .ok_or("Unsupported date/time command template; nothing was sent")?,
        None => wire,
    };
    if payload.is_empty() || payload == "None" {
        bail!("Date/time template produced no command; nothing was sent");
    }
    let mut updates = BTreeMap::new();
    if optimistic(c) {
        updates.insert("state".into(), normalized);
    }
    Ok(CommandPlan {
        messages: vec![(s(c, "command_topic").ok_or("Missing date/time command topic")?.into(), payload)],
        updates,
    })
}
