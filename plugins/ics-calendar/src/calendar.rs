//! A feed's events, expanded into the occurrences a range read asks for: recurrence rules,
//! RDATE and EXDATE, RECURRENCE-ID overrides and cancelled instances. Output is the
//! shared calendar event model, the same one CalDAV calendars answer with.
use crate::ics::{self, Component, Prop};
use crate::rrule::{self, Rule};
use crate::zone::{Zone, Zones};
use caldav_common::event::{Event, MAX_EVENTS, duration, in_range, timestamp};
use caldav_common::values::unescape;
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Tz;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

/// Expansion work one read may do (periods and candidates examined, across every event).
pub const READ_BUDGET: u64 = 5_000_000;
const MAX_SUMMARY: usize = 1024;
const MAX_LOCATION: usize = 1024;
const MAX_DESCRIPTION: usize = 8192;
const MAX_UID: usize = 1024;
/// Dates one RDATE or EXDATE list may hold per event.
const MAX_DATES: usize = 5000;

#[derive(Clone, Debug)]
pub enum Time {
    Date(NaiveDate),
    At(NaiveDateTime, Zone),
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Date(NaiveDate),
    Instant(i64),
}

impl Time {
    fn utc(&self, calendar: Tz) -> Option<DateTime<Utc>> {
        match self {
            Time::Date(d) => timestamp(&d.to_string(), calendar),
            Time::At(local, zone) => zone.to_utc(*local, calendar),
        }
    }
    fn key(&self, calendar: Tz) -> Option<Key> {
        match self {
            Time::Date(d) => Some(Key::Date(*d)),
            Time::At(..) => Some(Key::Instant(self.utc(calendar)?.timestamp())),
        }
    }
    /// How the read API writes a start or a recurrence identity.
    fn text(&self, calendar: Tz) -> Option<String> {
        match self {
            Time::Date(d) => Some(d.to_string()),
            Time::At(..) => Some(self.utc(calendar)?.to_rfc3339()),
        }
    }
}

#[derive(Clone, Debug)]
enum End {
    None,
    At(Time),
    Duration(Duration),
}

#[derive(Clone, Debug)]
struct Item {
    uid: String,
    summary: String,
    description: String,
    location: String,
    start: Time,
    end: End,
    rules: Vec<Rule>,
    rdates: Vec<Time>,
    exdates: Vec<Time>,
    recurrence_id: Option<Time>,
    transparent: bool,
    cancelled: bool,
}

/// What reading a feed found, shown on its calendar entity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub events: usize,
    /// Events without a readable start, skipped.
    pub unreadable: usize,
    /// Events whose timezone is neither known nor defined in the feed, skipped.
    pub unknown_zones: usize,
    /// Recurring events whose rule isn't supported; only their first occurrence shows.
    pub unsupported_rules: usize,
    /// Repeated event identities; the first one is kept.
    pub duplicates: usize,
}

#[derive(Debug, Default)]
pub struct Feed {
    masters: Vec<Item>,
    overrides: Vec<Item>,
    pub stats: Stats,
}

enum Bad {
    Invalid,
    UnknownZone,
}

fn time(value: &str, prop: &Prop, zones: &mut Zones) -> Result<Time, Bad> {
    let value = value.trim();
    let date = prop.param("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE"));
    if date || (value.len() == 8 && !value.contains('T')) {
        return NaiveDate::parse_from_str(value, "%Y%m%d").map(Time::Date).map_err(|_| Bad::Invalid);
    }
    if let Some(utc) = value.strip_suffix('Z').or_else(|| value.strip_suffix('z')) {
        let at = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").map_err(|_| Bad::Invalid)?;
        return Ok(Time::At(at, Zone::Utc));
    }
    let at = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S").map_err(|_| Bad::Invalid)?;
    let zone = match prop.param("TZID") {
        Some(id) => zones.get(id).ok_or(Bad::UnknownZone)?,
        None => Zone::Floating,
    };
    Ok(Time::At(at, zone))
}

/// RDATE and EXDATE lists; PERIOD values count from their start. Unreadable values are
/// skipped.
fn times(component: &Component, name: &str, zones: &mut Zones) -> Vec<Time> {
    component
        .all(name)
        .flat_map(|p| p.value.split(',').map(move |v| (p, v)))
        .take(MAX_DATES)
        .filter_map(|(p, v)| time(v.split('/').next().unwrap_or(v), p, zones).ok())
        .collect()
}

fn clip(mut text: String, max: usize) -> String {
    if let Some((i, _)) = text.char_indices().nth(max) {
        text.truncate(i);
    }
    text
}

fn text(component: &Component, name: &str, max: usize) -> String {
    let raw = component.prop(name).map(|p| p.value.as_str()).unwrap_or("");
    clip(unescape(raw, false).unwrap_or_default(), max)
}

fn item(event: &Component, zones: &mut Zones, stats: &mut Stats) -> Result<Item, Bad> {
    let start_prop = event.prop("DTSTART").ok_or(Bad::Invalid)?;
    let start = time(&start_prop.value, start_prop, zones)?;
    let all_day = matches!(start, Time::Date(_));
    let end = match (event.prop("DTEND"), event.prop("DURATION")) {
        (Some(p), _) => match time(&p.value, p, zones) {
            Ok(end) if matches!(end, Time::Date(_)) == all_day => End::At(end),
            Err(Bad::UnknownZone) => return Err(Bad::UnknownZone),
            _ => End::None,
        },
        (None, Some(p)) => duration(p.value.trim()).map(End::Duration).unwrap_or(End::None),
        (None, None) => End::None,
    };
    let mut rules = Vec::new();
    for rule in event.all("RRULE") {
        match Rule::parse(&rule.value) {
            Ok(rule) => rules.push(rule),
            Err(_) => stats.unsupported_rules += 1,
        }
    }
    if event.prop("EXRULE").is_some() {
        stats.unsupported_rules += 1;
    }
    let recurrence_id = match event.prop("RECURRENCE-ID") {
        Some(p) => Some(time(&p.value, p, zones)?),
        None => None,
    };
    let summary = text(event, "SUMMARY", MAX_SUMMARY);
    let mut uid = clip(text(event, "UID", MAX_UID).trim().to_owned(), MAX_UID);
    if uid.is_empty() {
        // No identity: derive a stable one so the event keeps it across refreshes.
        let digest = Sha256::digest(format!("{}\n{summary}", start_prop.value).as_bytes());
        uid = format!("generated-{}", &format!("{digest:x}")[..16]);
    }
    Ok(Item {
        uid,
        summary,
        description: text(event, "DESCRIPTION", MAX_DESCRIPTION),
        location: text(event, "LOCATION", MAX_LOCATION),
        start,
        end,
        rules,
        rdates: times(event, "RDATE", zones),
        exdates: times(event, "EXDATE", zones),
        recurrence_id,
        transparent: text(event, "TRANSP", 32).trim().eq_ignore_ascii_case("TRANSPARENT"),
        cancelled: text(event, "STATUS", 32).trim().eq_ignore_ascii_case("CANCELLED"),
    })
}

impl Feed {
    pub fn parse(body: &str) -> Result<Feed, String> {
        let doc = ics::parse(body)?;
        let mut zones = Zones::new(doc.zones);
        let mut feed = Feed::default();
        let mut masters = HashSet::new();
        let mut overrides = HashSet::new();
        for event in &doc.events {
            let item = match item(event, &mut zones, &mut feed.stats) {
                Ok(item) => item,
                Err(Bad::Invalid) => {
                    feed.stats.unreadable += 1;
                    continue;
                }
                Err(Bad::UnknownZone) => {
                    feed.stats.unknown_zones += 1;
                    continue;
                }
            };
            match &item.recurrence_id {
                // Overrides are compared by instant later; their written form is unique enough here.
                Some(rid) => {
                    if !overrides.insert((item.uid.clone(), format!("{rid:?}"))) {
                        feed.stats.duplicates += 1;
                        continue;
                    }
                    feed.overrides.push(item);
                }
                None if item.cancelled => {}
                None => {
                    if !masters.insert(item.uid.clone()) {
                        feed.stats.duplicates += 1;
                        continue;
                    }
                    feed.masters.push(item);
                }
            }
        }
        // Cancelled series and repeated copies are not counted.
        feed.stats.events = feed.masters.len() + feed.overrides.len();
        Ok(feed)
    }

    /// Occurrences overlapping `range_start..range_end`, ordered by start. More than
    /// [`MAX_EVENTS`] is an error rather than a partial answer; so is a read that would
    /// take more than `budget` expansion work.
    pub fn events(
        &self,
        calendar: Tz,
        range_start: DateTime<Utc>,
        range_end: DateTime<Utc>,
        budget: &mut u64,
    ) -> Result<Vec<Event>, String> {
        let too_many = || format!("More than {MAX_EVENTS} events in this range; request a shorter range");
        // Instances replaced or cancelled by an override, by exact identity, and by date for
        // overrides written as a date-time against an all-day series (and the reverse).
        let mut replaced = HashSet::new();
        let mut replaced_days = HashSet::new();
        for o in &self.overrides {
            let rid = o.recurrence_id.as_ref().expect("overrides have one");
            if let Some(key) = rid.key(calendar) {
                replaced.insert((o.uid.as_str(), key));
            }
            if let Time::At(_, zone) = rid
                && let Some(utc) = rid.utc(calendar)
            {
                replaced_days.insert((o.uid.as_str(), zone.to_local(utc, calendar).date()));
            }
        }
        let mut out: Vec<(DateTime<Utc>, Event)> = Vec::new();
        for item in &self.masters {
            let span = item.span(calendar);
            let mut starts = BTreeMap::new();
            if item.rules.is_empty() && item.rdates.is_empty() {
                add(&mut starts, item.start.clone(), calendar);
            } else {
                item.occurrences(calendar, range_start, range_end, span, budget, &mut starts)?;
            }
            let excluded: HashSet<Key> = item.exdates.iter().filter_map(|t| item.align(t, calendar)).collect();
            for (key, time) in starts {
                if excluded.contains(&key) || replaced.contains(&(item.uid.as_str(), key)) {
                    continue;
                }
                let day = match &time {
                    Time::Date(d) => replaced_days.contains(&(item.uid.as_str(), *d)),
                    Time::At(local, _) => replaced.contains(&(item.uid.as_str(), Key::Date(local.date()))),
                };
                if day {
                    continue;
                }
                let Some(recurrence_id) = time.text(calendar) else { continue };
                if let Some(event) = item.event(&time, recurrence_id, span, calendar, range_start, range_end) {
                    out.push(event);
                    if out.len() > MAX_EVENTS {
                        return Err(too_many());
                    }
                }
            }
        }
        for item in self.overrides.iter().filter(|o| !o.cancelled) {
            let rid = item.recurrence_id.as_ref().and_then(|t| t.text(calendar)).unwrap_or_default();
            if let Some(event) = item.event(&item.start, rid, item.span(calendar), calendar, range_start, range_end) {
                out.push(event);
                if out.len() > MAX_EVENTS {
                    return Err(too_many());
                }
            }
        }
        out.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.uid.cmp(&y.uid)));
        Ok(out.into_iter().map(|(_, e)| e).collect())
    }
}

/// How long each occurrence lasts: whole days for all-day events, otherwise exact seconds.
#[derive(Clone, Copy)]
enum Span {
    Days(i64),
    Exact(Duration),
}

fn add(starts: &mut BTreeMap<Key, Time>, time: Time, calendar: Tz) {
    if let Some(key) = time.key(calendar) {
        starts.insert(key, time);
    }
}

impl Item {
    fn span(&self, calendar: Tz) -> Span {
        match (&self.start, &self.end) {
            (Time::Date(start), End::At(Time::Date(end))) => Span::Days((*end - *start).num_days().max(1)),
            (Time::Date(_), End::Duration(d)) => Span::Days(d.num_days().max(1)),
            (Time::Date(_), _) => Span::Days(1),
            (Time::At(..), End::At(end)) => {
                let length = self.start.utc(calendar).zip(end.utc(calendar)).map(|(s, e)| e - s);
                Span::Exact(length.filter(|d| *d > Duration::zero()).unwrap_or_else(Duration::zero))
            }
            (Time::At(..), End::Duration(d)) => Span::Exact((*d).max(Duration::zero())),
            (Time::At(..), End::None) => Span::Exact(Duration::zero()),
        }
    }

    /// The zone this series recurs in: its DTSTART's (all-day series: the calendar's).
    fn zone(&self) -> Zone {
        match &self.start {
            Time::At(_, zone) => zone.clone(),
            Time::Date(_) => Zone::Floating,
        }
    }

    /// An RDATE, EXDATE or occurrence written in this series' terms.
    fn align(&self, time: &Time, calendar: Tz) -> Option<Key> {
        match (&self.start, time) {
            (Time::Date(_), Time::At(local, zone)) => {
                Some(Key::Date(zone.to_local(zone.to_utc(*local, calendar)?, calendar).date()))
            }
            (Time::At(..), Time::Date(d)) => Time::At(d.and_time(self.start_local().time()), self.zone()).key(calendar),
            _ => time.key(calendar),
        }
    }

    fn start_local(&self) -> NaiveDateTime {
        match &self.start {
            Time::At(local, _) => *local,
            Time::Date(d) => d.and_time(chrono::NaiveTime::MIN),
        }
    }

    /// Starts of this series that can overlap the range, with their identity.
    fn occurrences(
        &self,
        calendar: Tz,
        range_start: DateTime<Utc>,
        range_end: DateTime<Utc>,
        span: Span,
        budget: &mut u64,
        starts: &mut BTreeMap<Key, Time>,
    ) -> Result<(), String> {
        let zone = self.zone();
        let length = match span {
            Span::Days(days) => Duration::days(days),
            Span::Exact(d) => d,
        };
        // A day of slack either side covers any UTC offset; exact overlap is checked later.
        let from = zone.to_local(range_start - length - Duration::days(2), calendar);
        let to = zone.to_local(range_end + Duration::days(2), calendar);
        let make = |local: NaiveDateTime| match &self.start {
            Time::Date(_) => Time::Date(local.date()),
            Time::At(..) => Time::At(local, zone.clone()),
        };
        let start = self.start_local();
        let mut count = 0usize;
        if self.rules.is_empty() {
            add(starts, self.start.clone(), calendar);
        }
        for rule in &self.rules {
            let until = rule.until.map(|u| u.local(|utc| zone.to_local(utc, calendar)));
            let mut emit = |local: NaiveDateTime| {
                add(starts, make(local), calendar);
                count += 1;
                count <= MAX_EVENTS * 4
            };
            rule.expand(start, until, from, to, budget, &mut emit).map_err(|rrule::Exhausted| {
                "This calendar feed's recurring events are too complex to expand for this range".to_string()
            })?;
            if count > MAX_EVENTS * 4 {
                return Err(format!("More than {MAX_EVENTS} events in this range; request a shorter range"));
            }
        }
        for rdate in &self.rdates {
            let local = match (rdate, &self.start) {
                (Time::Date(d), Time::Date(_)) => d.and_time(chrono::NaiveTime::MIN),
                (Time::Date(d), Time::At(..)) => d.and_time(start.time()),
                (Time::At(local, z), _) => match z.to_utc(*local, calendar) {
                    Some(utc) => zone.to_local(utc, calendar),
                    None => continue,
                },
            };
            if local >= from && local < to {
                add(starts, make(local), calendar);
            }
        }
        Ok(())
    }

    fn event(
        &self,
        start: &Time,
        recurrence_id: String,
        span: Span,
        calendar: Tz,
        range_start: DateTime<Utc>,
        range_end: DateTime<Utc>,
    ) -> Option<(DateTime<Utc>, Event)> {
        let (start_text, end_text, start_at, end_at) = match (start, span) {
            (Time::Date(d), Span::Days(days)) => {
                let end = d.checked_add_signed(Duration::days(days))?;
                (
                    d.to_string(),
                    end.to_string(),
                    timestamp(&d.to_string(), calendar)?,
                    timestamp(&end.to_string(), calendar)?,
                )
            }
            (Time::At(..), Span::Exact(length)) => {
                let at = start.utc(calendar)?;
                let end = at.checked_add_signed(length)?;
                (at.to_rfc3339(), end.to_rfc3339(), at, end)
            }
            _ => return None,
        };
        if !in_range(start_at, end_at, range_start, range_end) {
            return None;
        }
        Some((
            start_at,
            Event {
                summary: self.summary.clone(),
                start: start_text,
                end: end_text,
                uid: self.uid.clone(),
                recurrence_id,
                description: self.description.clone(),
                location: self.location.clone(),
                time_zone: calendar.name().into(),
                transparency: self.transparent.then(|| "transparent".into()),
            },
        ))
    }
}

#[cfg(test)]
#[path = "calendar_tests.rs"]
mod tests;
