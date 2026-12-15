//! Calendars read from an iCal feed address: downloaded whole, conditionally, and kept in
//! memory between downloads so reads and previews need no network.
use crate::calendar::{Feed, READ_BUDGET};
use crate::feed::{self, Fetched, Source, Validators};
use crate::{PREVIEW_MS, STALE_MS, now, now_ms, rfc3339};
use caldav_common::event::Event;
use chrono::{DateTime, Duration as Cd};
use chrono_tz::Tz;
use runewatt_plugin_sdk::prelude::*;

/// Added to a feed's errors when its address could also be a CalDAV account's.
const ACCOUNT_HINT: &str = ". If this is a CalDAV account address, enter its username and app password too";

pub struct FeedEntry {
    pub label: String,
    pub source: Source,
    pub color: Option<String>,
    pub entity: Entity,
    pub feed: Option<Feed>,
    pub validators: Validators,
    pub last_success: Option<u64>,
    pub error: Option<String>,
    pub failures: u32,
    pub next_poll: u64,
    pub preview: Option<Event>,
    pub preview_error: Option<String>,
    pub preview_due: u64,
    /// The address doesn't look like a feed's, so a failure may mean it is an account's.
    pub account_hint: bool,
}

impl FeedEntry {
    /// Serving old data is fine for a while; after a day of failures it isn't.
    pub fn usable(&self, now: u64) -> bool {
        self.feed.is_some()
            && (self.error.is_none() || self.last_success.is_some_and(|t| now.saturating_sub(t) < STALE_MS))
    }

    pub fn refresh(&mut self, refresh_ms: u64, timeout_ms: u64) -> Result<(), String> {
        let validators = if self.feed.is_some() { self.validators.clone() } else { Validators::default() };
        let result = match feed::fetch(&self.source, &validators, timeout_ms, now_ms()) {
            Ok(Fetched::NotModified) => Ok(None),
            Ok(Fetched::Body(body, validators)) => match Feed::parse(&body) {
                Ok(feed) => Ok(Some((feed, validators))),
                Err(message) => Err((message, None, true)),
            },
            Err(failure) => {
                // A sign-in prompt is what an account's address answers a plain download with.
                let refused = ["(HTTP 401)", "(HTTP 403)", "(HTTP 405)"].iter().any(|s| failure.message.contains(s));
                Err((failure.message, failure.retry_after_ms, refused))
            }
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
            Err((mut message, retry_after, not_a_feed)) => {
                if self.account_hint && not_a_feed {
                    message.push_str(ACCOUNT_HINT);
                }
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

    pub fn update_preview(&mut self, zone: Tz) {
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

    pub fn publish(&mut self, zone: Tz) -> Result<()> {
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
