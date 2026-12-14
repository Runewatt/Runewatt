//! Bounded iCalendar property decoding shared by calendar and task providers.
use crate::bad;
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use ical::property::Property;
use runewatt_plugin_sdk::prelude::*;

pub fn property<'a>(properties: &'a [Property], key: &str) -> Result<Option<&'a Property>> {
    let found: Vec<_> = properties.iter().filter(|p| p.name == key).collect();
    if found.len() > 1 {
        return Err(bad());
    }
    Ok(found.first().copied())
}

pub fn text(property: Option<&Property>) -> Result<String> {
    let value = property.and_then(|p| p.value.as_deref()).unwrap_or("");
    if value.len() > 8192 {
        return Err(Error::msg("Calendar event text exceeds 8 KiB"));
    }
    unescape(value, true).ok_or_else(bad)
}

/// Decode an RFC 5545 TEXT value (`\n`, `\,`, `\;`, `\\`). Strictly, any other escape is an
/// error (`None`); otherwise the backslash is dropped and the character kept, as
/// calendar apps do for a stray `\:`.
pub fn unescape(value: &str, strict: bool) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        out.push(match chars.next() {
            Some('n' | 'N') => '\n',
            Some(ch @ ('\\' | ',' | ';')) => ch,
            Some(ch) if !strict => ch,
            None if !strict => break,
            _ => return None,
        });
    }
    Some(out)
}

pub fn parameter<'a>(p: &'a Property, key: &str) -> Result<Option<&'a str>> {
    let values: Vec<_> = p.params.iter().flatten().filter(|(k, _)| k == key).collect();
    if values.len() > 1 || values.first().is_some_and(|(_, v)| v.len() != 1) {
        return Err(bad());
    }
    Ok(values.first().map(|(_, v)| v[0].as_str()))
}

pub fn date(p: &Property, zone: Tz) -> Result<(String, DateTime<Utc>, bool)> {
    let value = p.value.as_deref().ok_or_else(bad)?;
    let kind = parameter(p, "VALUE")?.unwrap_or("DATE-TIME");
    let timezone = parameter(p, "TZID")?;
    if kind == "DATE" {
        if value.len() != 8 || timezone.is_some() {
            return Err(bad());
        }
        let date = NaiveDate::parse_from_str(value, "%Y%m%d").map_err(|_| bad())?;
        let at = zone
            .from_local_datetime(&date.and_hms_opt(0, 0, 0).ok_or_else(bad)?)
            .single()
            .ok_or_else(bad)?
            .with_timezone(&Utc);
        return Ok((date.to_string(), at, true));
    }
    if kind != "DATE-TIME" {
        return Err(bad());
    }
    let at = if value.ends_with('Z') && value.len() == 16 && timezone.is_none() {
        NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%SZ").map_err(|_| bad())?.and_utc()
    } else {
        if value.len() != 15 {
            return Err(bad());
        }
        let zone = timezone
            .map(|s| {
                s.parse::<Tz>()
                    .map_err(|_| Error::msg("The calendar returned an unknown timezone instead of expanded UTC times"))
            })
            .transpose()?
            .unwrap_or(zone);
        let local = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S").map_err(|_| bad())?;
        zone.from_local_datetime(&local)
            .single()
            .ok_or_else(|| {
                Error::msg("The calendar returned an ambiguous local time; it must expand that occurrence to UTC")
            })?
            .with_timezone(&Utc)
    };
    Ok((at.to_rfc3339(), at, false))
}
