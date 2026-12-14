//! Timezones of event times: UTC, floating (the calendar's own zone), IANA names, common
//! Windows zone names, and VTIMEZONE definitions a feed carries for names we don't know.
use crate::ics::{Component, Prop};
use crate::rrule;
use chrono::{DateTime, Duration, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use std::collections::HashMap;
use std::sync::Arc;

/// Transitions computed per VTIMEZONE observance; rules are expanded to this year.
const LAST_YEAR: i32 = 2200;
const MAX_TRANSITIONS: usize = 4096;

#[derive(Clone, Debug)]
pub enum Zone {
    Utc,
    /// No zone: the wall time in the calendar's timezone (RFC 5545 "floating").
    Floating,
    Named(Tz),
    Custom(Arc<Custom>),
}

/// A VTIMEZONE as UTC instants (seconds) where the offset (seconds east of UTC) changes.
#[derive(Debug, PartialEq)]
pub struct Custom {
    initial: i32,
    transitions: Vec<(i64, i32)>,
}

impl Custom {
    fn offset_at(&self, utc: i64) -> i32 {
        match self.transitions.partition_point(|(at, _)| *at <= utc) {
            0 => self.initial,
            i => self.transitions[i - 1].1,
        }
    }
}

impl Zone {
    /// A wall time in this zone as a UTC instant. Ambiguous times take the earlier
    /// instant; times skipped by a forward shift use the offset from before the shift
    /// (RFC 5545 section 3.3.5).
    pub fn to_utc(&self, local: NaiveDateTime, calendar: Tz) -> Option<DateTime<Utc>> {
        match self {
            Zone::Utc => Some(local.and_utc()),
            Zone::Floating => named(calendar, local),
            Zone::Named(tz) => named(*tz, local),
            Zone::Custom(custom) => {
                let guess = local.and_utc().timestamp();
                let before = custom.offset_at(guess - 86_400);
                let after = custom.offset_at(guess + 86_400);
                let valid = [before, after]
                    .into_iter()
                    .map(|o| guess - i64::from(o))
                    .filter(|u| i64::from(custom.offset_at(*u)) == guess - u)
                    .min();
                DateTime::from_timestamp(valid.unwrap_or(guess - i64::from(before)), 0)
            }
        }
    }

    /// A UTC instant as the wall time of this zone (floating: the calendar's).
    pub fn to_local(&self, at: DateTime<Utc>, calendar: Tz) -> NaiveDateTime {
        match self {
            Zone::Utc => at.naive_utc(),
            Zone::Floating => at.with_timezone(&calendar).naive_local(),
            Zone::Named(tz) => at.with_timezone(tz).naive_local(),
            Zone::Custom(custom) => at.naive_utc() + Duration::seconds(custom.offset_at(at.timestamp()).into()),
        }
    }
}

fn named(tz: Tz, local: NaiveDateTime) -> Option<DateTime<Utc>> {
    match tz.from_local_datetime(&local) {
        LocalResult::Single(t) => Some(t.with_timezone(&Utc)),
        LocalResult::Ambiguous(a, b) => Some(a.min(b).with_timezone(&Utc)),
        LocalResult::None => {
            let before = tz.offset_from_utc_datetime(&(local - Duration::days(1))).fix();
            Some((local - Duration::seconds(before.local_minus_utc().into())).and_utc())
        }
    }
}

/// Resolve TZID names for one feed.
pub struct Zones {
    defined: HashMap<String, Component>,
    resolved: HashMap<String, Option<Zone>>,
}

impl Zones {
    pub fn new(definitions: Vec<Component>) -> Self {
        let mut defined = HashMap::new();
        for zone in definitions {
            if let Some(id) = zone.prop("TZID").map(|p| p.value.trim().to_owned()) {
                defined.entry(id).or_insert(zone);
            }
        }
        Self { defined, resolved: HashMap::new() }
    }

    /// The zone a TZID names, or `None` when neither a known name nor a usable
    /// definition in the feed.
    pub fn get(&mut self, tzid: &str) -> Option<Zone> {
        let tzid = tzid.trim();
        if let Some(zone) = self.resolved.get(tzid) {
            return zone.clone();
        }
        let zone = known(tzid).map(Zone::Named).or_else(|| {
            let custom = self.defined.get(tzid).and_then(custom)?;
            Some(Zone::Custom(Arc::new(custom)))
        });
        self.resolved.insert(tzid.to_owned(), zone.clone());
        zone
    }
}

/// An IANA name, a Windows zone name, or a name with an IANA name at its end (some
/// exporters prefix theirs, as in `/vendor.example/20050126_1/America/New_York`).
pub fn known(tzid: &str) -> Option<Tz> {
    let tzid = tzid.trim().trim_matches('"');
    if tzid.is_empty() || tzid.len() > 128 {
        return None;
    }
    if let Ok(tz) = tzid.parse::<Tz>() {
        return Some(tz);
    }
    if let Some(tz) = crate::windows_zones::lookup(tzid) {
        return Some(tz);
    }
    let mut rest = tzid;
    while let Some((_, tail)) = rest.split_once('/') {
        if tail.contains('/')
            && let Ok(tz) = tail.parse::<Tz>()
        {
            return Some(tz);
        }
        rest = tail;
    }
    None
}

/// `+0100`, `-0530`, `+013045`.
fn offset(prop: Option<&Prop>) -> Option<i32> {
    let value = prop?.value.trim();
    let (sign, digits) = match value.as_bytes().first()? {
        b'+' => (1, &value[1..]),
        b'-' => (-1, &value[1..]),
        _ => return None,
    };
    if !(digits.len() == 4 || digits.len() == 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| digits.get(r).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
    let (h, m, s) = (n(0..2), n(2..4), n(4..6));
    (h < 24 && m < 60 && s < 60).then_some(sign * (h * 3600 + m * 60 + s))
}

/// Onsets of every STANDARD and DAYLIGHT observance, from their DTSTART, RRULE and RDATE.
fn custom(definition: &Component) -> Option<Custom> {
    let mut transitions = Vec::new();
    let mut earliest: Option<(i64, i32)> = None;
    let end = NaiveDate::from_ymd_opt(LAST_YEAR, 1, 1)?.and_hms_opt(0, 0, 0)?;
    for observance in &definition.children {
        let (Some(from), Some(to)) = (offset(observance.prop("TZOFFSETFROM")), offset(observance.prop("TZOFFSETTO")))
        else {
            continue;
        };
        let Some(start) = observance.prop("DTSTART").and_then(|p| local_time(&p.value)) else {
            continue;
        };
        let mut onsets = Vec::new();
        match observance.prop("RRULE").and_then(|p| rrule::Rule::parse(&p.value).ok()) {
            Some(rule) => {
                let mut budget = 200_000u64;
                let until = rule.until.as_ref().map(|u| u.local(|at| at.naive_utc() + Duration::seconds(from.into())));
                // DTSTART comes first; a rule this long only runs out its budget.
                let _ = rule.expand(start, until, start, end, &mut budget, &mut |at| {
                    onsets.push(at);
                    onsets.len() < 1024
                });
            }
            None => onsets.push(start),
        }
        for rdate in observance.all("RDATE") {
            onsets.extend(rdate.value.split(',').filter_map(local_time).take(256));
        }
        for local in onsets {
            let at = (local - Duration::seconds(from.into())).and_utc().timestamp();
            if earliest.is_none_or(|(e, _)| at < e) {
                earliest = Some((at, from));
            }
            transitions.push((at, to));
            if transitions.len() > MAX_TRANSITIONS {
                return None;
            }
        }
    }
    transitions.sort_unstable();
    transitions.dedup_by_key(|(at, _)| *at);
    let (_, initial) = earliest?;
    Some(Custom { initial, transitions })
}

/// A VTIMEZONE onset: local `YYYYMMDDTHHMMSS`.
fn local_time(value: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(value.trim(), "%Y%m%dT%H%M%S").ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ics;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }
    fn local(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    #[test]
    fn names_resolve_through_iana_windows_and_prefixes() {
        assert_eq!(known("America/New_York"), Some(chrono_tz::America::New_York));
        assert_eq!(known("Eastern Standard Time"), Some(chrono_tz::America::New_York));
        assert_eq!(known("w. europe standard time"), Some(chrono_tz::Europe::Berlin));
        assert_eq!(known("/vendor.example/20050126_1/America/New_York"), Some(chrono_tz::America::New_York));
        assert_eq!(known("\"Europe/London\""), Some(chrono_tz::Europe::London));
        assert_eq!(known("Mars/Olympus_Mons"), None);
        assert_eq!(known(""), None);
    }

    #[test]
    fn gaps_and_overlaps_follow_rfc_5545() {
        let ny = Zone::Named(chrono_tz::America::New_York);
        let utc = chrono_tz::UTC;
        // 2026-03-08 02:30 doesn't exist: read with the offset before the gap (-05:00).
        assert_eq!(ny.to_utc(local("2026-03-08T02:30"), utc), Some(at("2026-03-08T07:30:00Z")));
        // 2026-11-01 01:30 happens twice: the first one.
        assert_eq!(ny.to_utc(local("2026-11-01T01:30"), utc), Some(at("2026-11-01T05:30:00Z")));
        assert_eq!(
            Zone::Floating.to_utc(local("2026-07-01T09:00"), chrono_tz::Europe::Paris),
            Some(at("2026-07-01T07:00:00Z"))
        );
        assert_eq!(
            Zone::Utc.to_utc(local("2026-07-01T09:00"), chrono_tz::Europe::Paris),
            Some(at("2026-07-01T09:00:00Z"))
        );
    }

    const CUSTOM: &str = "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:Company Time\r\nBEGIN:STANDARD\r\nDTSTART:19701101T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\r\nTZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:19700308T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0400\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\nEND:VCALENDAR\r\n";

    #[test]
    fn vtimezone_definitions_match_the_iana_rules_they_describe() {
        let mut zones = Zones::new(ics::parse(CUSTOM).unwrap().zones);
        let zone = zones.get("Company Time").unwrap();
        assert!(matches!(zone, Zone::Custom(_)));
        let ny = Zone::Named(chrono_tz::America::New_York);
        for t in [
            "2026-01-15T09:00",
            "2026-03-08T02:30",
            "2026-03-08T03:30",
            "2026-07-01T12:00",
            "2026-11-01T01:30",
            "2026-11-01T02:30",
            "2027-12-31T23:59",
        ] {
            assert_eq!(zone.to_utc(local(t), chrono_tz::UTC), ny.to_utc(local(t), chrono_tz::UTC), "{t}");
        }
        assert_eq!(zone.to_local(at("2026-07-01T16:00:00Z"), chrono_tz::UTC), local("2026-07-01T12:00"));
        assert!(zones.get("Unknown").is_none());
        // Known names win over a definition with the same name.
        let feed = CUSTOM.replace("Company Time", "Europe/Berlin");
        assert!(matches!(Zones::new(ics::parse(&feed).unwrap().zones).get("Europe/Berlin"), Some(Zone::Named(_))));
    }

    #[test]
    fn broken_definitions_resolve_to_nothing() {
        for (from, to) in [("+0100", "+0100"), ("0100", "+0200"), ("+2500", "+0100")] {
            let feed = format!(
                "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:{from}\r\nTZOFFSETTO:{to}\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nEND:VCALENDAR\r\n"
            );
            let ok = Zones::new(ics::parse(&feed).unwrap().zones).get("X").is_some();
            assert_eq!(ok, from == "+0100", "{from} {to}");
        }
    }
}
