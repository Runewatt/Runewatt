//! Interpret expanded iCalendar occurrences. Recurrence expansion belongs to the CalDAV
//! server; a server that ignores `expand` fails explicitly instead of losing occurrences.
use crate::protocol::bad;
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use ical::property::Property;
use runewatt_plugin_sdk::prelude::*;
use serde::{Deserialize, Serialize};

pub const MAX_EVENTS: usize = 2000;

#[derive(Clone, Serialize, Deserialize)]
pub struct Event {
    pub summary: String,
    pub start: String,
    pub end: String,
    pub uid: String,
    pub recurrence_id: String,
    pub description: String,
    pub location: String,
    pub time_zone: String,
}

fn property<'a>(properties: &'a [Property], key: &str) -> Result<Option<&'a Property>> {
    let found: Vec<_> = properties.iter().filter(|p| p.name == key).collect();
    if found.len() > 1 {
        return Err(bad());
    }
    Ok(found.first().copied())
}

fn text(property: Option<&Property>) -> Result<String> {
    let value = property.and_then(|p| p.value.as_deref()).unwrap_or("");
    if value.len() > 8192 {
        return Err(Error::msg("Calendar event text exceeds 8 KiB"));
    }
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        out.push(match chars.next() {
            Some('n' | 'N') => '\n',
            Some(ch @ ('\\' | ',' | ';')) => ch,
            _ => return Err(bad()),
        });
    }
    Ok(out)
}

fn parameter<'a>(p: &'a Property, key: &str) -> Result<Option<&'a str>> {
    let values: Vec<_> = p.params.iter().flatten().filter(|(k, _)| k == key).collect();
    if values.len() > 1 || values.first().is_some_and(|(_, v)| v.len() != 1) {
        return Err(bad());
    }
    Ok(values.first().map(|(_, v)| v[0].as_str()))
}

fn date(p: &Property, zone: Tz) -> Result<(String, DateTime<Utc>, bool)> {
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

fn duration(value: &str) -> Result<Duration> {
    let mut seconds = 0i64;
    let mut n = String::new();
    let mut time = false;
    let mut last = 0;
    let mut seen = false;
    for c in value.strip_prefix('P').ok_or_else(bad)?.chars() {
        if c == 'T' && !time && n.is_empty() {
            time = true;
            continue;
        }
        if c.is_ascii_digit() {
            n.push(c);
            if n.len() > 8 {
                return Err(bad());
            }
            continue;
        }
        let (order, scale) = match (c, time) {
            ('W', false) => (1, 604800),
            ('D', false) => (2, 86400),
            ('H', true) => (3, 3600),
            ('M', true) => (4, 60),
            ('S', true) => (5, 1),
            _ => return Err(bad()),
        };
        if order <= last || last == 1 {
            return Err(bad());
        }
        last = order;
        seconds += n.parse::<i64>().map_err(|_| bad())? * scale;
        n.clear();
        seen = true;
    }
    if !seen || !n.is_empty() || value.ends_with('T') || seconds > 366 * 86400 {
        return Err(bad());
    }
    Ok(Duration::seconds(seconds))
}

pub fn parse(
    resources: Vec<String>,
    zone: Tz,
    range_start: DateTime<Utc>,
    range_end: DateTime<Utc>,
) -> Result<Vec<Event>> {
    let mut events = Vec::new();
    let mut identities = std::collections::HashSet::new();
    let mut examined = 0usize;
    for resource in resources {
        if resource.len() > crate::protocol::MAX_BODY {
            return Err(bad());
        }
        // Unfold first so the parser cannot trim significant trailing whitespace from a
        // physical line before joining its continuation (RFC 5545 section 3.1).
        let resource = resource.replace("\r\n ", "").replace("\r\n\t", "").replace("\n ", "").replace("\n\t", "");
        let mut reader = ical::IcalParser::new(std::io::Cursor::new(resource.as_bytes()));
        let calendar = reader.next().ok_or_else(bad)?.map_err(|_| bad())?;
        if reader.next().is_some() || !calendar.timezones.is_empty() {
            return Err(Error::msg("The CalDAV server did not expand calendar timezones as requested"));
        }
        for event in calendar.events {
            examined += 1;
            if examined > MAX_EVENTS {
                return Err(Error::msg("More than 2000 events returned; request a shorter range"));
            }
            let props = &event.properties;
            if props.iter().any(|p| matches!(p.name.as_str(), "RRULE" | "RDATE" | "EXDATE" | "EXRULE")) {
                return Err(Error::msg(
                    "The CalDAV server did not expand recurring events. This server's recurrence expansion is required",
                ));
            }
            if text(property(props, "STATUS")?)? == "CANCELLED" {
                continue;
            }
            let uid = text(property(props, "UID")?)?;
            if uid.is_empty() || uid.len() > 1024 {
                return Err(bad());
            }
            let (start, start_at, all_day) = date(property(props, "DTSTART")?.ok_or_else(bad)?, zone)?;
            let end_prop = property(props, "DTEND")?;
            let dur_prop = property(props, "DURATION")?;
            if end_prop.is_some() && dur_prop.is_some() {
                return Err(bad());
            }
            let (end, end_at, end_day) = match end_prop {
                Some(p) => date(p, zone)?,
                None => {
                    let d = dur_prop
                        .map(|p| duration(p.value.as_deref().unwrap_or("")))
                        .transpose()?
                        .unwrap_or(if all_day { Duration::days(1) } else { Duration::zero() });
                    if all_day {
                        if d.num_seconds() % 86400 != 0 || d.num_seconds() == 0 {
                            return Err(bad());
                        }
                        let end = NaiveDate::parse_from_str(&start, "%Y-%m-%d")
                            .map_err(|_| bad())?
                            .checked_add_signed(d)
                            .ok_or_else(bad)?;
                        let at = zone
                            .from_local_datetime(&end.and_hms_opt(0, 0, 0).ok_or_else(bad)?)
                            .single()
                            .ok_or_else(bad)?
                            .with_timezone(&Utc);
                        (end.to_string(), at, true)
                    } else {
                        let at = start_at.checked_add_signed(d).ok_or_else(bad)?;
                        (at.to_rfc3339(), at, false)
                    }
                }
            };
            if all_day != end_day || end_at < start_at || (all_day && end_at == start_at) {
                return Err(bad());
            }
            let recurrence_id = property(props, "RECURRENCE-ID")?
                .map(|p| date(p, zone).map(|d| d.0))
                .transpose()?
                .unwrap_or_else(|| start.clone());
            if !identities.insert((uid.clone(), recurrence_id.clone())) {
                return Err(Error::msg("The calendar returned duplicate recurrence identities"));
            }
            if start_at >= range_end || end_at < range_start || (end_at == range_start && end_at != start_at) {
                continue;
            }
            events.push((
                start_at,
                Event {
                    uid,
                    recurrence_id,
                    summary: text(property(props, "SUMMARY")?)?,
                    start,
                    end,
                    description: text(property(props, "DESCRIPTION")?)?,
                    location: text(property(props, "LOCATION")?)?,
                    time_zone: zone.name().into(),
                },
            ));
        }
    }
    events.sort_by_key(|(at, _)| *at);
    Ok(events.into_iter().map(|(_, e)| e).collect())
}

impl Event {
    pub fn start_at(&self, zone: Tz) -> Option<DateTime<Utc>> {
        timestamp(&self.start, zone)
    }
    pub fn end_at(&self, zone: Tz) -> Option<DateTime<Utc>> {
        timestamp(&self.end, zone)
    }
}

fn timestamp(value: &str, zone: Tz) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value).ok().map(|t| t.with_timezone(&Utc)).or_else(|| {
        let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0)?;
        zone.from_local_datetime(&date).single().map(|t| t.with_timezone(&Utc))
    })
}
