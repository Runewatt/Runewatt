//! Interpret expanded iCalendar occurrences. Recurrence expansion belongs to the CalDAV
//! server; a server that ignores `expand` fails explicitly instead of losing occurrences.
use crate::protocol::bad;
use caldav_common::event::{Event, MAX_EVENTS, duration};
use caldav_common::values::{date, property, text};
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use runewatt_plugin_sdk::prelude::*;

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
                    transparency: (text(property(props, "TRANSP")?)? == "TRANSPARENT").then(|| "transparent".into()),
                },
            ));
        }
    }
    events.sort_by_key(|(at, _)| *at);
    Ok(events.into_iter().map(|(_, e)| e).collect())
}
