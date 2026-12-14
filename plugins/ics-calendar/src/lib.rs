//! Calendar feeds: subscribe to iCalendar (.ics) addresses, such as the private iCal
//! address a hosted calendar publishes, and show each as a read-only calendar entity.
mod calendar;
mod feed;
mod ics;
mod rrule;
mod windows_zones;
mod zone;

use caldav_common::event::{Event, MAX_RESPONSE};
use calendar::{Feed, READ_BUDGET};
use chrono::{DateTime, Duration as Cd, Utc};
use chrono_tz::Tz;
use feed::{Fetched, Source, Validators};
use runewatt_plugin_sdk::{
    prelude::*,
    serde_json,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const STORE: &str = "feeds-v1";
const TIMER: &str = "ics-calendar";
const MAX_FEEDS: usize = 8;
/// After this long without a successful read, a failing feed's calendar is unavailable.
const STALE_MS: u64 = 24 * 3600 * 1000;
/// Previews are recomputed at least this often, so new events come into view.
const PREVIEW_MS: u64 = 3600 * 1000;
/// The longest a timer refresh waits for one feed.
const TIMER_FETCH_MS: u64 = 15_000;
/// What a connection check may spend across all feeds, inside the host's call deadline.
const CHECK_BUDGET_MS: u64 = 8_000;
const MAX_READ_DAYS: i64 = 366;

fn now_ms() -> u64 {
    timers::now_ms()
}
fn now() -> DateTime<Utc> {
    DateTime::from_timestamp_millis(i64::try_from(now_ms()).unwrap_or(i64::MAX)).unwrap_or_default()
}
fn rfc3339(ms: u64) -> Option<String> {
    DateTime::from_timestamp_millis(i64::try_from(ms).ok()?).map(|t| t.to_rfc3339())
}

struct FeedConfig {
    source: Source,
    name: Option<String>,
    color: Option<String>,
}

struct Settings {
    feeds: Vec<FeedConfig>,
    refresh_ms: u64,
    zone: Tz,
    follow_home_zone: bool,
}

fn strings(config: &Config, key: &str) -> Vec<String> {
    config
        .0
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_owned())
        .collect()
}

/// `-` or nothing keeps a feed's default.
fn optional(list: &[String], index: usize) -> Option<&str> {
    list.get(index).map(String::as_str).filter(|v| !v.is_empty() && *v != "-")
}

fn color(value: &str) -> Option<String> {
    let hex = value.strip_prefix('#')?;
    ((hex.len() == 3 || hex.len() == 6) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

impl Settings {
    fn read(config: &Config) -> Result<Self, String> {
        let local = config.0.get("local").and_then(Value::as_bool).unwrap_or(false);
        let addresses: Vec<String> = strings(config, "feeds").into_iter().filter(|s| !s.is_empty()).collect();
        if addresses.is_empty() {
            return Err("Add the private iCal address of at least one calendar".into());
        }
        if addresses.len() > MAX_FEEDS {
            return Err(format!("Add at most {MAX_FEEDS} calendar feeds"));
        }
        let (names, colors) = (strings(config, "names"), strings(config, "colors"));
        let mut feeds: Vec<FeedConfig> = Vec::new();
        for (i, address) in addresses.iter().enumerate() {
            let n = i + 1;
            let source = feed::normalize(address, local).map_err(|e| format!("Calendar feed {n}: {e}"))?;
            if feeds.iter().any(|f| f.source.url == source.url) {
                return Err(format!("Calendar feed {n} repeats an earlier address"));
            }
            let name = optional(&names, i).map(|v| v.chars().take(128).collect());
            let color = match optional(&colors, i) {
                Some(value) => Some(
                    color(value)
                        .ok_or_else(|| format!("Color {n}: use a hex color such as #3366cc, or - for no color"))?,
                ),
                None => None,
            };
            feeds.push(FeedConfig { source, name, color });
        }
        let minutes = config.0.get("refresh_minutes").and_then(Value::as_u64).unwrap_or(15).clamp(5, 1440);
        let configured_zone = config.0.get("time_zone").and_then(Value::as_str).unwrap_or("").trim();
        let follow_home_zone = configured_zone.is_empty();
        let zone = if follow_home_zone { locale::current().time_zone } else { configured_zone.into() }
            .parse()
            .map_err(|_| "Enter an IANA timezone such as America/New_York or Europe/London".to_string())?;
        Ok(Self { feeds, refresh_ms: minutes * 60_000, zone, follow_home_zone })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    entity_ids: Vec<String>,
}

struct Entry {
    label: String,
    source: Source,
    color: Option<String>,
    entity: Entity,
    feed: Option<Feed>,
    validators: Validators,
    last_success: Option<u64>,
    error: Option<String>,
    failures: u32,
    next_poll: u64,
    preview: Option<Event>,
    preview_error: Option<String>,
    preview_due: u64,
}

impl Entry {
    /// Serving old data is fine for a while; after a day of failures it isn't.
    fn usable(&self, now: u64) -> bool {
        self.feed.is_some()
            && (self.error.is_none() || self.last_success.is_some_and(|t| now.saturating_sub(t) < STALE_MS))
    }

    fn refresh(&mut self, refresh_ms: u64, timeout_ms: u64) -> Result<(), String> {
        let validators = if self.feed.is_some() { self.validators.clone() } else { Validators::default() };
        let result = match feed::fetch(&self.source, &validators, timeout_ms, now_ms()) {
            Ok(Fetched::NotModified) => Ok(None),
            Ok(Fetched::Body(body, validators)) => match Feed::parse(&body) {
                Ok(feed) => Ok(Some((feed, validators))),
                Err(message) => Err((message, None)),
            },
            Err(failure) => Err((failure.message, failure.retry_after_ms)),
        };
        match result {
            Ok(update) => {
                if let Some((feed, validators)) = update {
                    self.feed = Some(feed);
                    self.validators = validators;
                }
                self.last_success = Some(now_ms());
                self.error = None;
                self.failures = 0;
                self.next_poll = now_ms().saturating_add(refresh_ms);
                self.preview_due = 0;
                Ok(())
            }
            Err((message, retry_after)) => {
                // An unreadable body must be downloaded again, not confirmed as unchanged.
                self.validators = Validators::default();
                self.failures = self.failures.saturating_add(1).min(16);
                let backoff = (60_000u64 << (self.failures - 1).min(10)).min(refresh_ms.max(3_600_000));
                self.next_poll = now_ms().saturating_add(backoff.max(retry_after.unwrap_or(0)));
                self.error = Some(message.clone());
                Err(message)
            }
        }
    }

    fn update_preview(&mut self, zone: Tz) {
        let current = now();
        self.preview_due = now_ms().saturating_add(PREVIEW_MS);
        let Some(feed) = &self.feed else {
            self.preview = None;
            return;
        };
        let mut budget = READ_BUDGET;
        match feed.events(zone, current - Cd::seconds(1), current + Cd::days(7), &mut budget) {
            Ok(events) => {
                self.preview = events.into_iter().next();
                self.preview_error = None;
                // Look again when the event shown ends.
                if let Some(end) = self.preview.as_ref().and_then(|e| e.end_at(zone)) {
                    let end = u64::try_from(end.timestamp_millis()).unwrap_or(0);
                    self.preview_due = self.preview_due.min(end.max(now_ms() + 1000));
                }
            }
            Err(message) => {
                self.preview = None;
                self.preview_error = Some(message);
            }
        }
    }

    fn publish(&mut self, zone: Tz) -> Result<()> {
        let now = now_ms();
        let mut attrs = json!({"time_zone": zone.name(), "last_success": self.last_success.and_then(rfc3339)});
        if let Some(color) = &self.color {
            attrs["color"] = json!(color);
        }
        if let Some(feed) = &self.feed {
            let stats = &feed.stats;
            attrs["event_count"] = json!(stats.events);
            if stats.unreadable + stats.unknown_zones > 0 {
                attrs["skipped_events"] = json!(stats.unreadable + stats.unknown_zones);
            }
            if stats.unsupported_rules > 0 {
                attrs["unsupported_rules"] = json!(stats.unsupported_rules);
            }
        }
        if let Some(error) = self.error.as_ref().or(self.preview_error.as_ref()) {
            attrs["refresh_error"] = json!(error);
        }
        let mut state = if self.usable(now) && self.preview_error.is_none() { "off" } else { "unavailable" };
        if state == "off"
            && let Some(event) = &self.preview
            && let (Some(start), Some(end)) = (event.start_at(zone), event.end_at(zone))
        {
            let current = DateTime::from_timestamp_millis(now as i64).unwrap_or_default();
            if start <= current && end > current {
                state = "on";
            }
            event.preview(&mut attrs);
        }
        self.entity.set(state, attrs)?;
        Ok(())
    }
}

struct IcsCalendar {
    setup_error: Option<String>,
    refresh_ms: u64,
    zone: Tz,
    follow_home_zone: bool,
    status: Entity,
    entries: Vec<Entry>,
}

impl IcsCalendar {
    fn publish(&mut self) -> Result<()> {
        for entry in &mut self.entries {
            entry.publish(self.zone)?;
        }
        let total = self.entries.len();
        let failed: Vec<_> = self.entries.iter().filter(|e| e.error.is_some()).collect();
        let pending = self.entries.iter().filter(|e| e.error.is_none() && e.last_success.is_none()).count();
        let (state, detail) = if let Some(error) = &self.setup_error {
            ("needs_setup", error.clone())
        } else if let Some(first) = failed.first() {
            let more = match failed.len() {
                1 => String::new(),
                n => format!(" ({} more feeds also failed)", n - 1),
            };
            ("unavailable", format!("{}: {}{more}", first.label, first.error.as_deref().unwrap_or("")))
        } else if pending == total {
            ("installed", "Reading the calendar feeds for the first time".to_string())
        } else {
            let mut detail = format!("{} of {total} calendar feeds read", total - pending);
            let feeds = self.entries.iter().filter_map(|e| e.feed.as_ref());
            let (skipped, unsupported) = feeds.fold((0, 0), |(s, u), f| {
                (s + f.stats.unreadable + f.stats.unknown_zones, u + f.stats.unsupported_rules)
            });
            if unsupported > 0 {
                detail.push_str(&format!(
                    ". {unsupported} recurring events use repeat rules this plugin doesn't support; only their first occurrence shows"
                ));
            }
            if skipped > 0 {
                detail
                    .push_str(&format!(". {skipped} events have an unreadable start time or timezone and are skipped"));
            }
            ("connected", detail)
        };
        self.status.set(
            state,
            json!({"detail": detail, "feed_count": total, "pending_feeds": pending, "failed_feeds": failed.len()}),
        )?;
        Ok(())
    }

    fn check_connection(&mut self) -> Result<Option<Value>> {
        if let Some(error) = &self.setup_error {
            return Err(Error::invalid(error.clone()));
        }
        let deadline = now_ms().saturating_add(CHECK_BUDGET_MS);
        let mut checked = 0;
        let mut errors = Vec::new();
        for entry in &mut self.entries {
            let remaining = deadline.saturating_sub(now_ms());
            if remaining < 1000 {
                break;
            }
            checked += 1;
            if let Err(message) = entry.refresh(self.refresh_ms, remaining.min(6000)) {
                errors.push(format!("{}: {message}", entry.label));
            }
            entry.update_preview(self.zone);
        }
        self.publish()?;
        if !errors.is_empty() {
            return Err(Error::msg(errors.join(". ")));
        }
        let events: usize = self.entries.iter().filter_map(|e| e.feed.as_ref()).map(|f| f.stats.events).sum();
        Ok(Some(json!({"state": "connected", "feeds": self.entries.len(), "checked_feeds": checked, "events": events})))
    }

    fn get_events(&self, call: &ServiceCall) -> Result<Option<Value>> {
        if call.entity_ids.is_empty() {
            return Err(Error::invalid("Select at least one calendar"));
        }
        let parse = |key| {
            call.data
                .get(key)
                .and_then(Value::as_str)
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.with_timezone(&Utc))
                .ok_or_else(|| Error::invalid("Calendar reads need normalized start/end timestamps"))
        };
        let (start, end) = (parse("start_date_time")?, parse("end_date_time")?);
        if end <= start || end - start > Cd::days(MAX_READ_DAYS) {
            return Err(Error::invalid(format!(
                "Read a range of at most {MAX_READ_DAYS} days that ends after it starts"
            )));
        }
        let entries: Vec<_> = call
            .entity_ids
            .iter()
            .map(|id| {
                self.entries
                    .iter()
                    .find(|e| &e.entity.id == id)
                    .map(|e| (id, e))
                    .ok_or_else(|| Error::invalid("Calendar is not one of this plugin's feeds"))
            })
            .collect::<Result<_>>()?;
        let mut budget = READ_BUDGET;
        let mut response = serde_json::Map::new();
        for (id, entry) in entries {
            let feed = match &entry.feed {
                Some(feed) if entry.usable(now_ms()) => feed,
                _ => {
                    return Err(Error::unavailable(match &entry.error {
                        Some(error) => format!("{}: {error}", entry.label),
                        None => format!("{} hasn't been read yet; try again shortly", entry.label),
                    }));
                }
            };
            let events = feed.events(self.zone, start, end, &mut budget).map_err(Error::msg)?;
            response.insert(id.clone(), json!({"events": events}));
            if serde_json::to_vec(&response)?.len() > MAX_RESPONSE {
                return Err(Error::msg(
                    "Calendar response exceeds 512 KiB; request fewer calendars or a shorter range",
                ));
            }
        }
        Ok(Some(Value::Object(response)))
    }
}

impl Plugin for IcsCalendar {
    fn init(config: Config) -> Result<Self> {
        let status = Entity::register(
            EntityDescription::new("sensor", "connection")
                .name("Calendar feed connection")
                .translation_key("connection")
                .diagnostic(),
            "installed",
            json!({}),
        )?;
        ServiceDef::new("ics_calendar", "test_connection")
            .name("Check calendar feeds")
            .schema(json!({"type":"object","additionalProperties":false}))
            .response(ResponseSupport::Optional)
            .register()?;
        let (settings, setup_error) = match Settings::read(&config) {
            Ok(settings) => (Some(settings), None),
            Err(error) => (None, Some(error)),
        };
        let zone = settings.as_ref().map_or(chrono_tz::UTC, |s| s.zone);
        let mut entries = Vec::new();
        for (i, feed) in settings.iter().flat_map(|s| &s.feeds).enumerate() {
            let label = match &feed.name {
                Some(name) => format!("Calendar feed {} ({name})", i + 1),
                None => format!("Calendar feed {}", i + 1),
            };
            let entity = Entity::register(
                EntityDescription::new("calendar", format!("feed_{}", i + 1))
                    .name(feed.name.clone().unwrap_or_else(|| format!("Calendar feed {}", i + 1)))
                    .icon("mdi:calendar"),
                "unavailable",
                json!({"time_zone": zone.name()}),
            )?;
            entries.push(Entry {
                label,
                source: feed.source.clone(),
                color: feed.color.clone(),
                entity,
                feed: None,
                validators: Validators::default(),
                last_success: None,
                error: None,
                failures: 0,
                next_poll: 0,
                preview: None,
                preview_error: None,
                preview_due: 0,
            });
        }
        // Calendars for feeds removed from settings go away.
        let saved: Saved = storage::get(STORE)
            .ok()
            .flatten()
            .filter(|b| b.len() <= 16 * 1024)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let active: HashSet<_> = entries.iter().map(|e| e.entity.id.clone()).collect();
        for id in saved.entity_ids.iter().filter(|id| !active.contains(*id)).take(64) {
            match runewatt_plugin_sdk::entity::remove(id) {
                Ok(()) | Err(Error::Host(HostError::NotFound(_))) => {}
                Err(error) => return Err(error),
            }
        }
        storage::set_json(STORE, &Saved { entity_ids: entries.iter().map(|e| e.entity.id.clone()).collect() })?;
        let mut plugin = Self {
            setup_error,
            refresh_ms: settings.as_ref().map_or(15 * 60_000, |s| s.refresh_ms),
            zone,
            follow_home_zone: settings.as_ref().is_some_and(|s| s.follow_home_zone),
            status,
            entries,
        };
        plugin.publish()?;
        timers::every(TIMER, std::time::Duration::from_secs(5))?;
        Ok(plugin)
    }

    fn on_timer(&mut self, key: &str) -> Result<()> {
        if key != TIMER || self.entries.is_empty() {
            return Ok(());
        }
        if self.follow_home_zone
            && let Ok(zone) = locale::current().time_zone.parse::<Tz>()
            && zone != self.zone
        {
            self.zone = zone;
            for entry in &mut self.entries {
                entry.preview_due = 0;
            }
        }
        // One download per tick keeps each timer call short.
        let due = self.entries.iter_mut().filter(|e| now_ms() >= e.next_poll).min_by_key(|e| e.next_poll);
        if let Some(entry) = due {
            let _ = entry.refresh(self.refresh_ms, TIMER_FETCH_MS);
        }
        for entry in &mut self.entries {
            if now_ms() >= entry.preview_due {
                entry.update_preview(self.zone);
            }
        }
        self.publish()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "ics_calendar" && call.service == "test_connection" {
            if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|m| !m.is_empty()) {
                return Err(Error::invalid("Check the configured feeds without extra fields or targets"));
            }
            return self.check_connection();
        }
        if call.domain == "calendar" && call.service == "get_events" {
            return self.get_events(&call);
        }
        Err(call.unsupported())
    }
}

export_plugin!(IcsCalendar);
