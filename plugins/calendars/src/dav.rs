//! Calendars read from a CalDAV account. The account's address leads to its calendars, found
//! again every hour; each read asks the server for the events in a range and gets every
//! series whole, which the feed engine expands. Servers that can't expand series themselves
//! therefore read the same as those that can.
use crate::calendar::Feed;
use crate::{hash, now, now_ms, rfc3339, text};
use caldav_common::event::Event;
use caldav_common::{Calendar, Client};
use chrono::{DateTime, Duration as Cd, Utc};
use chrono_tz::Tz;
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeMap;

/// How often an account's calendars are listed again, so new and removed ones show.
pub const DISCOVERY_MS: u64 = 3600 * 1000;

pub struct DavCalendar {
    pub calendar: Calendar,
    pub entity: Entity,
    pub preview: Option<Event>,
    pub checked: Option<u64>,
    pub error: Option<String>,
    pub next_poll: u64,
    pub failures: u8,
    /// From the last preview read: events skipped as unreadable, and series whose repeat
    /// rule isn't supported, so the status can say why something may be missing.
    pub skipped: usize,
    pub unsupported: usize,
}

/// One read's events, and what the engine couldn't use from the server's answer.
pub struct Read {
    pub events: Vec<Event>,
    pub skipped: usize,
    pub unsupported: usize,
}

pub struct Account {
    /// How messages name the account: its name in settings, or its server.
    pub label: String,
    pub client: Client,
    /// Ties saved calendars to this address and username.
    pub scope: String,
    pub name: Option<String>,
    pub color: Option<String>,
    pub calendars: BTreeMap<String, DavCalendar>,
    pub discovered: bool,
    pub discovery_due: u64,
    pub error: Option<String>,
}

impl Account {
    pub fn new(client: Client, username: &str, name: Option<String>, color: Option<String>) -> Self {
        let scope = hash(&json!([client.base.as_str(), username]).to_string());
        let host = client.base.host_str().unwrap_or("the server").trim_matches(['[', ']']).to_owned();
        let label = match &name {
            Some(name) => format!("CalDAV account {name}"),
            None => format!("CalDAV account at {host}"),
        };
        Self {
            label,
            client,
            scope,
            name,
            color,
            calendars: BTreeMap::new(),
            discovered: false,
            discovery_due: 0,
            error: None,
        }
    }

    /// A calendar's entity. A name in settings names the account's only calendar.
    pub fn register(&self, calendar: Calendar, zone: Tz, only: bool) -> Result<DavCalendar> {
        self.client.resolve(&self.client.base, &calendar.url)?;
        let unique = hash(&format!("{}:{}", self.scope, calendar.url));
        let name = match &self.name {
            Some(name) if only => name.clone(),
            _ => calendar.name.chars().take(128).collect(),
        };
        let entity = Entity::register(
            EntityDescription::new("calendar", &unique).name(name).icon("mdi:calendar"),
            "unavailable",
            json!({"time_zone": zone.name()}),
        )?;
        Ok(DavCalendar {
            calendar,
            entity,
            preview: None,
            checked: None,
            error: None,
            next_poll: 0,
            failures: 0,
            skipped: 0,
            unsupported: 0,
        })
    }

    /// List the account's calendars again. Only a complete list replaces the old one, so a
    /// failed answer never removes calendars. Returns the entities of calendars now gone.
    pub fn discover(&mut self, zone: Tz) -> Result<Vec<String>> {
        let found = self.client.discover()?;
        let only = found.len() == 1;
        let registered: Vec<_> = found.into_iter().map(|c| self.register(c, zone, only)).collect::<Result<_>>()?;
        let mut next = BTreeMap::new();
        for mut entry in registered {
            if let Some(old) = self.calendars.remove(&entry.calendar.url) {
                entry.preview = old.preview;
                entry.checked = old.checked;
                entry.error = old.error;
                entry.failures = old.failures;
                entry.next_poll = old.next_poll;
                entry.skipped = old.skipped;
                entry.unsupported = old.unsupported;
            }
            next.insert(entry.calendar.url.clone(), entry);
        }
        let gone = std::mem::replace(&mut self.calendars, next).into_values().map(|c| c.entity.id).collect();
        self.discovered = true;
        self.error = None;
        self.discovery_due = now_ms().saturating_add(DISCOVERY_MS);
        Ok(gone)
    }

    pub fn discovery_failed(&mut self, error: Error) -> String {
        let message = text(error);
        self.error = Some(message.clone());
        self.discovery_due = now_ms().saturating_add(60_000);
        message
    }

    /// The events in `start..end`, expanded here from the series the server returns.
    pub fn read(
        &self,
        calendar: &Calendar,
        zone: Tz,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        budget: &mut u64,
    ) -> Result<Read> {
        let resources = self.client.events(calendar, start, end)?;
        if resources.is_empty() {
            return Ok(Read { events: Vec::new(), skipped: 0, unsupported: 0 });
        }
        let feed = Feed::parse(&resources.join("\r\n")).map_err(|e| Error::msg(calendar_message(&e)))?;
        let events = feed.events(zone, start, end, budget).map_err(Error::msg)?;
        Ok(Read {
            events,
            skipped: feed.stats.unreadable + feed.stats.unknown_zones,
            unsupported: feed.stats.unsupported_rules,
        })
    }

    /// Read a calendar's next week for its preview.
    pub fn refresh(&mut self, url: &str, zone: Tz, refresh_ms: u64) -> Result<(), String> {
        let calendar = self.calendars.get(url).ok_or("The calendar is no longer in the account")?.calendar.clone();
        let current = now();
        let mut budget = crate::calendar::READ_BUDGET;
        let result = self.read(&calendar, zone, current - Cd::seconds(1), current + Cd::days(7), &mut budget);
        let entry = self.calendars.get_mut(url).ok_or("The calendar is no longer in the account")?;
        match result {
            Ok(read) => {
                entry.preview = read.events.into_iter().next();
                entry.skipped = read.skipped;
                entry.unsupported = read.unsupported;
                entry.checked = Some(now_ms());
                entry.error = None;
                entry.failures = 0;
                entry.next_poll = now_ms().saturating_add(refresh_ms);
                Ok(())
            }
            Err(error) => {
                let message = text(error);
                entry.failures = entry.failures.saturating_add(1).min(5);
                entry.next_poll = now_ms().saturating_add(30_000 * (1 << entry.failures));
                entry.error = Some(message.clone());
                Err(message)
            }
        }
    }

    pub fn publish(&mut self, zone: Tz) -> Result<()> {
        let current = now();
        for entry in self.calendars.values_mut() {
            let mut attrs = json!({"time_zone": zone.name(), "last_success": entry.checked.and_then(rfc3339)});
            if let Some(color) = &self.color {
                attrs["color"] = json!(color);
            }
            let error = entry.error.as_ref().or(self.error.as_ref());
            if let Some(error) = error {
                attrs["refresh_error"] = json!(error);
            }
            let mut state = if entry.checked.is_some() && error.is_none() { "off" } else { "unavailable" };
            if state == "off"
                && let Some(event) = &entry.preview
                && let (Some(start), Some(end)) = (event.start_at(zone), event.end_at(zone))
            {
                if start <= current && end > current {
                    state = "on";
                }
                // Look again once the event shown is over.
                if end <= current {
                    entry.next_poll = entry.next_poll.min(now_ms());
                }
                event.preview(&mut attrs);
            }
            entry.entity.set(state, attrs)?;
        }
        Ok(())
    }
}

/// The feed engine words its errors for feeds; a CalDAV calendar's are about its events.
fn calendar_message(error: &str) -> String {
    error.replace("calendar feed", "calendar")
}
