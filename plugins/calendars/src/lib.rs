//! Calendars: read-only calendar entities from a list of calendars, each with its own address
//! and login. An iCal feed address (`.ics`, `webcal://`) is downloaded whole; any other address,
//! given a username, is a CalDAV account whose calendars are found and read from the server. Both expand recurring
//! events with the same engine and answer `calendar.get_events` with the same event model.
mod calendar;
mod dav;
mod feed;
mod feeds;
mod google;
mod ics;
mod rrule;
mod windows_zones;
mod zone;

use caldav_common::event::MAX_RESPONSE;
use caldav_common::{Calendar, Client, MAX_CALENDARS};
use calendar::READ_BUDGET;
use chrono::{DateTime, Duration as Cd, Utc};
use chrono_tz::Tz;
use dav::Account;
use feed::{Source, Validators};
use feeds::FeedEntry;
use runewatt_plugin_sdk::{
    prelude::*,
    serde_json,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const STORE: &str = "calendars-v1";
const TIMER: &str = "calendars";
const MAX_ADDRESSES: usize = 8;
/// After this long without a successful read, a failing feed's calendar is unavailable.
const STALE_MS: u64 = 24 * 3600 * 1000;
/// Previews are recomputed at least this often, so new events come into view.
const PREVIEW_MS: u64 = 3600 * 1000;
/// The longest a timer refresh waits for one feed.
const TIMER_FETCH_MS: u64 = 15_000;
/// What a connection check may spend across all addresses, inside the host's call deadline.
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
fn hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
/// An error's message as a person reads it, without the contract's case name.
fn text(error: Error) -> String {
    match error {
        Error::Msg(m)
        | Error::Host(
            HostError::Invalid(m)
            | HostError::Unavailable(m)
            | HostError::Conflict(m)
            | HostError::Timeout(m)
            | HostError::Denied(m),
        ) => m,
        other => other.to_string(),
    }
}

enum Address {
    Feed { source: Source, account_hint: bool },
    Account { client: Client, username: String },
}

struct Line {
    address: Address,
    name: Option<String>,
    color: Option<String>,
}

struct Settings {
    lines: Vec<Line>,
    refresh_ms: u64,
    zone: Tz,
    follow_home_zone: bool,
}

/// A text field of one calendar entry, trimmed; empty when unset.
fn field<'a>(entry: &'a Value, key: &str) -> &'a str {
    entry.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn color(value: &str) -> Option<String> {
    let hex = value.strip_prefix('#')?;
    ((hex.len() == 3 || hex.len() == 6) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

/// A `webcal://` address, one whose path ends in `.ics`, or a Google Calendar share link is a
/// feed whatever else is set.
fn looks_like_feed(raw: &str) -> bool {
    if google::is_share_link(raw) {
        return true;
    }
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("webcal://") || lower.starts_with("webcals://") {
        return true;
    }
    let path = lower.split(['?', '#']).next().unwrap_or("");
    path.ends_with(".ics")
}

fn account(raw: &str, local: bool, username: &str, password: &str) -> Result<Client, String> {
    let url = url::Url::parse(raw.trim()).map_err(|_| "The address isn't a web address".to_string())?;
    // With local access selected, only a server at home is reached over the local network.
    let lan = local && (url.scheme() == "http" || feed::private_host(&url));
    let client = Client::new(raw.trim(), lan, username, password).map_err(text)?;
    if !client.local && !runewatt_plugin_sdk::host_info::has_feature("http-webdav") {
        return Err("Update Runewatt to 0.7.29 or later to read CalDAV accounts on the internet".into());
    }
    Ok(client)
}

impl Settings {
    fn read(config: &Config) -> Result<Self, String> {
        let local = config.0.get("local").and_then(Value::as_bool).unwrap_or(false);
        let entries: &[Value] = config.0.get("calendars").and_then(Value::as_array).map_or(&[], Vec::as_slice);
        let entries: Vec<&Value> = entries.iter().filter(|e| !field(e, "address").is_empty()).collect();
        if entries.is_empty() {
            return Err("Add a calendar: a calendar's private iCal address, or your CalDAV account's address".into());
        }
        if entries.len() > MAX_ADDRESSES {
            return Err(format!("Add at most {MAX_ADDRESSES} calendars"));
        }
        let mut lines = Vec::new();
        let (mut seen, mut names) = (HashSet::new(), HashSet::new());
        for (i, entry) in entries.into_iter().enumerate() {
            let raw = field(entry, "address");
            let name: Option<String> =
                Some(field(entry, "name")).filter(|n| !n.is_empty()).map(|n| n.chars().take(128).collect());
            let what = match &name {
                Some(name) => format!("Calendar {name}"),
                None => format!("Calendar {}", i + 1),
            };
            if let Some(name) = &name
                && !names.insert(name.to_lowercase())
            {
                return Err(format!("{what}: another calendar has the same name; give each its own"));
            }
            let username = field(entry, "username").to_owned();
            let password = entry.get("password").and_then(Value::as_str).unwrap_or("");
            let address = if looks_like_feed(raw) || username.is_empty() {
                let source = feed::normalize(raw, local).map_err(|e| format!("{what}: {e}"))?;
                Address::Feed { source, account_hint: !looks_like_feed(raw) }
            } else {
                let client = account(raw, local, &username, password).map_err(|e| format!("{what}: {e}"))?;
                Address::Account { client, username }
            };
            let (url, user) = match &address {
                Address::Feed { source, .. } => (source.url.to_string(), ""),
                Address::Account { client, username } => (client.base.to_string(), username.as_str()),
            };
            // The same account may be added twice with different logins, never with the same one.
            if !seen.insert((url, user.to_owned())) {
                return Err(format!("{what} repeats an earlier calendar's address"));
            }
            let color = match field(entry, "color") {
                "" => None,
                value => Some(color(value).ok_or_else(|| format!("{what}: use a hex color such as #3366cc"))?),
            };
            lines.push(Line { address, name, color });
        }
        let minutes = config.0.get("refresh_minutes").and_then(Value::as_u64).unwrap_or(15).clamp(5, 1440);
        let configured_zone = config.0.get("time_zone").and_then(Value::as_str).unwrap_or("").trim();
        let follow_home_zone = configured_zone.is_empty();
        let zone = if follow_home_zone { locale::current().time_zone } else { configured_zone.into() }
            .parse()
            .map_err(|_| "Enter an IANA timezone such as America/New_York or Europe/London".to_string())?;
        Ok(Self { lines, refresh_ms: minutes * 60_000, zone, follow_home_zone })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct SavedAccount {
    scope: String,
    calendars: Vec<Calendar>,
}

/// What survives a restart: every calendar entity made, so ones no longer configured can be
/// removed, and each account's calendars, so they show before the account answers again.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    entity_ids: Vec<String>,
    #[serde(default)]
    accounts: Vec<SavedAccount>,
}

/// The next piece of network work, one per timer tick so each tick stays short.
enum Job {
    Feed(usize),
    Discover(usize),
    Read(usize, String),
}

struct Calendars {
    setup_error: Option<String>,
    refresh_ms: u64,
    zone: Tz,
    follow_home_zone: bool,
    status: Entity,
    feeds: Vec<FeedEntry>,
    accounts: Vec<Account>,
}

impl Calendars {
    fn entity_ids(&self) -> Vec<String> {
        let feeds = self.feeds.iter().map(|f| f.entity.id.clone());
        feeds.chain(self.accounts.iter().flat_map(|a| a.calendars.values().map(|c| c.entity.id.clone()))).collect()
    }

    fn save(&self) -> Result<()> {
        let accounts = self
            .accounts
            .iter()
            .map(|a| SavedAccount {
                scope: a.scope.clone(),
                calendars: a.calendars.values().map(|c| c.calendar.clone()).collect(),
            })
            .collect();
        storage::set_json(STORE, &Saved { entity_ids: self.entity_ids(), accounts })
    }

    fn remove_entities(ids: impl IntoIterator<Item = String>) -> Result<()> {
        for id in ids {
            match runewatt_plugin_sdk::entity::remove(&id) {
                Ok(()) | Err(Error::Host(HostError::NotFound(_))) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn discover(&mut self, index: usize) -> Result<(), String> {
        let account = &mut self.accounts[index];
        match account.discover(self.zone) {
            Ok(gone) => {
                Self::remove_entities(gone).map_err(text)?;
                self.save().map_err(text)
            }
            Err(error) => Err(account.discovery_failed(error)),
        }
    }

    fn next_job(&self) -> Option<Job> {
        let current = now_ms();
        let feeds = self.feeds.iter().enumerate().map(|(i, f)| (f.next_poll, Job::Feed(i)));
        let accounts = self.accounts.iter().enumerate().flat_map(|(i, a)| {
            let reads = a.calendars.iter().map(move |(url, c)| (c.next_poll, Job::Read(i, url.clone())));
            // Listing comes first when both are due, so a first tick finds the calendars.
            std::iter::once((a.discovery_due, Job::Discover(i))).chain(reads)
        });
        feeds.chain(accounts).filter(|(due, _)| *due <= current).min_by_key(|(due, _)| *due).map(|(_, job)| job)
    }

    fn publish(&mut self) -> Result<()> {
        for entry in &mut self.feeds {
            entry.publish(self.zone)?;
        }
        for account in &mut self.accounts {
            account.publish(self.zone)?;
        }
        let mut failures: Vec<String> = Vec::new();
        failures.extend(self.feeds.iter().filter_map(|e| Some(format!("{}: {}", e.label, e.error.as_ref()?))));
        for account in &self.accounts {
            match &account.error {
                Some(error) => failures.push(format!("{}: {error}", account.label)),
                None => failures.extend(
                    account
                        .calendars
                        .values()
                        .filter_map(|c| Some(format!("{}: {}", c.calendar.name, c.error.as_ref()?))),
                ),
            }
        }
        let account_calendars: usize = self.accounts.iter().map(|a| a.calendars.len()).sum();
        let total = self.feeds.len() + account_calendars;
        let read = self.feeds.iter().filter(|e| e.last_success.is_some()).count()
            + self.accounts.iter().flat_map(|a| a.calendars.values()).filter(|c| c.checked.is_some()).count();
        let waiting = self.feeds.iter().any(|e| e.error.is_none() && e.last_success.is_none())
            || self.accounts.iter().any(|a| a.error.is_none() && !a.discovered);
        let (state, detail) = if let Some(error) = &self.setup_error {
            ("needs_setup", error.clone())
        } else if let Some(first) = failures.first() {
            let more = match failures.len() {
                1 => String::new(),
                n => format!(" ({} more calendars also failed)", n - 1),
            };
            ("unavailable", format!("{first}{more}"))
        } else if read == 0 && waiting {
            ("installed", "Reading your calendars for the first time".to_string())
        } else {
            let mut detail = format!("{read} of {total} calendars read");
            let feeds = self.feeds.iter().filter_map(|e| e.feed.as_ref());
            let (skipped, unsupported) = feeds.fold((0, 0), |(s, u), f| {
                (s + f.stats.unreadable + f.stats.unknown_zones, u + f.stats.unsupported_rules)
            });
            let dav = self.accounts.iter().flat_map(|a| a.calendars.values());
            let (skipped, unsupported) =
                dav.fold((skipped, unsupported), |(s, u), c| (s + c.skipped, u + c.unsupported));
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
            json!({
                "detail": detail,
                "calendar_count": total,
                "feed_count": self.feeds.len(),
                "account_count": self.accounts.len(),
                "pending_calendars": total.saturating_sub(read),
                "failed_calendars": failures.len(),
            }),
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
        for entry in &mut self.feeds {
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
        for i in 0..self.accounts.len() {
            let remaining = deadline.saturating_sub(now_ms());
            if remaining < 1000 {
                break;
            }
            checked += 1;
            self.accounts[i].client.begin_within(remaining);
            if let Err(message) = self.discover(i) {
                errors.push(format!("{}: {message}", self.accounts[i].label));
                continue;
            }
            // Reading one calendar shows the account's events can be read, not just listed.
            let account = &mut self.accounts[i];
            if let Some(url) = account.calendars.keys().next().cloned()
                && let Err(message) = account.refresh(&url, self.zone, self.refresh_ms)
            {
                errors.push(format!("{}: {message}", account.label));
            }
        }
        self.publish()?;
        if !errors.is_empty() {
            return Err(Error::msg(errors.join(". ")));
        }
        let events: usize = self.feeds.iter().filter_map(|e| e.feed.as_ref()).map(|f| f.stats.events).sum();
        let calendars = self.feeds.len() + self.accounts.iter().map(|a| a.calendars.len()).sum::<usize>();
        Ok(Some(json!({
            "state": "connected",
            "calendars": calendars,
            "feeds": self.feeds.len(),
            "accounts": self.accounts.len(),
            "checked": checked,
            "events": events,
        })))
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
        enum Target<'a> {
            Feed(&'a FeedEntry),
            Dav(&'a Account, &'a Calendar),
        }
        let targets: Vec<_> = call
            .entity_ids
            .iter()
            .map(|id| {
                if let Some(entry) = self.feeds.iter().find(|e| &e.entity.id == id) {
                    return Ok((id, Target::Feed(entry)));
                }
                self.accounts
                    .iter()
                    .find_map(|a| {
                        a.calendars.values().find(|c| &c.entity.id == id).map(|c| (id, Target::Dav(a, &c.calendar)))
                    })
                    .ok_or_else(|| Error::invalid("Calendar is not one of this plugin's calendars"))
            })
            .collect::<Result<_>>()?;
        for account in &self.accounts {
            account.client.begin();
        }
        let mut budget = READ_BUDGET;
        let mut response = serde_json::Map::new();
        for (id, target) in targets {
            let events = match target {
                Target::Feed(entry) => {
                    let feed = match &entry.feed {
                        Some(feed) if entry.usable(now_ms()) => feed,
                        _ => {
                            return Err(Error::unavailable(match &entry.error {
                                Some(error) => format!("{}: {error}", entry.label),
                                None => format!("{} hasn't been read yet; try again shortly", entry.label),
                            }));
                        }
                    };
                    feed.events(self.zone, start, end, &mut budget).map_err(Error::msg)?
                }
                Target::Dav(account, calendar) => account.read(calendar, self.zone, start, end, &mut budget)?.events,
            };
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

impl Plugin for Calendars {
    fn init(config: Config) -> Result<Self> {
        let status = Entity::register(
            EntityDescription::new("sensor", "connection")
                .name("Calendar connection")
                .translation_key("connection")
                .diagnostic(),
            "installed",
            json!({}),
        )?;
        ServiceDef::new("calendars", "test_connection")
            .name("Check calendars")
            .schema(json!({"type":"object","additionalProperties":false}))
            .response(ResponseSupport::Optional)
            .register()?;
        let (settings, setup_error) = match Settings::read(&config) {
            Ok(settings) => (Some(settings), None),
            Err(error) => (None, Some(error)),
        };
        let zone = settings.as_ref().map_or(chrono_tz::UTC, |s| s.zone);
        let saved: Saved = storage::get(STORE)
            .ok()
            .flatten()
            .filter(|b| b.len() <= 256 * 1024)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut feeds = Vec::new();
        let mut accounts = Vec::new();
        let (refresh_ms, follow_home_zone) =
            settings.as_ref().map_or((15 * 60_000, false), |s| (s.refresh_ms, s.follow_home_zone));
        for line in settings.into_iter().flat_map(|s| s.lines) {
            match line.address {
                Address::Feed { source, account_hint } => {
                    let k = feeds.len() + 1;
                    let label = match &line.name {
                        Some(name) => format!("Calendar feed {k} ({name})"),
                        None => format!("Calendar feed {k}"),
                    };
                    let entity = Entity::register(
                        EntityDescription::new("calendar", format!("feed_{k}"))
                            .name(line.name.clone().unwrap_or_else(|| format!("Calendar feed {k}")))
                            .icon("mdi:calendar"),
                        "unavailable",
                        json!({"time_zone": zone.name()}),
                    )?;
                    feeds.push(FeedEntry {
                        label,
                        source,
                        color: line.color,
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
                        account_hint,
                    });
                }
                Address::Account { client, username } => {
                    let mut account = Account::new(client, &username, line.name, line.color);
                    // Calendars found before show at once; the account is asked again shortly.
                    let known = saved
                        .accounts
                        .iter()
                        .find(|s| s.scope == account.scope && s.calendars.len() <= MAX_CALENDARS)
                        .map(|s| s.calendars.clone())
                        .unwrap_or_default();
                    let only = known.len() == 1;
                    for calendar in known {
                        if calendar.name.len() <= 512
                            && let Ok(entry) = account.register(calendar, zone, only)
                        {
                            account.calendars.insert(entry.calendar.url.clone(), entry);
                        }
                    }
                    accounts.push(account);
                }
            }
        }
        let mut plugin = Self { setup_error, refresh_ms, zone, follow_home_zone, status, feeds, accounts };
        // Calendars for addresses removed from settings go away. Settings that can't be read
        // remove nothing: a typo must not take every calendar and its customizations with it.
        if plugin.setup_error.is_none() {
            let active: HashSet<_> = plugin.entity_ids().into_iter().collect();
            Self::remove_entities(saved.entity_ids.into_iter().filter(|id| !active.contains(id)).take(128))?;
            plugin.save()?;
        }
        plugin.publish()?;
        timers::every(TIMER, std::time::Duration::from_secs(5))?;
        Ok(plugin)
    }

    fn on_timer(&mut self, key: &str) -> Result<()> {
        if key != TIMER || (self.feeds.is_empty() && self.accounts.is_empty()) {
            return Ok(());
        }
        if self.follow_home_zone
            && let Ok(zone) = locale::current().time_zone.parse::<Tz>()
            && zone != self.zone
        {
            self.zone = zone;
            for entry in &mut self.feeds {
                entry.preview_due = 0;
            }
            for calendar in self.accounts.iter_mut().flat_map(|a| a.calendars.values_mut()) {
                calendar.next_poll = 0;
            }
        }
        match self.next_job() {
            Some(Job::Feed(i)) => {
                let _ = self.feeds[i].refresh(self.refresh_ms, TIMER_FETCH_MS);
            }
            Some(Job::Discover(i)) => {
                self.accounts[i].client.begin();
                let _ = self.discover(i);
            }
            Some(Job::Read(i, url)) => {
                self.accounts[i].client.begin();
                let _ = self.accounts[i].refresh(&url, self.zone, self.refresh_ms);
            }
            None => {}
        }
        for entry in &mut self.feeds {
            if now_ms() >= entry.preview_due {
                entry.update_preview(self.zone);
            }
        }
        self.publish()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "calendars" && call.service == "test_connection" {
            if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|m| !m.is_empty()) {
                return Err(Error::invalid("Check the configured calendars without extra fields or targets"));
            }
            return self.check_connection();
        }
        if call.domain == "calendar" && call.service == "get_events" {
            return self.get_events(&call);
        }
        Err(call.unsupported())
    }
}

export_plugin!(Calendars);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_addresses_are_told_apart_from_account_addresses() {
        for feed in [
            "webcal://calendar.example.com/private/basic.ics",
            "WEBCALS://calendar.example.com/a",
            "https://calendar.example.com/private-abc/basic.ics",
            "https://calendar.example.com/feed/family.ICS?token=secret",
            "https://calendar.google.com/calendar/u/0?cid=c29tZW9uZUBleGFtcGxlLmNvbQ",
            "https://calendar.google.com/calendar/embed?src=someone%40example.com",
        ] {
            assert!(looks_like_feed(feed), "{feed}");
        }
        for account in [
            "https://cloud.example.com/remote.php/dav/",
            "https://caldav.example.com/",
            "http://192.168.1.20:5232/alice/",
            "https://calendar.example.com/ics/",
        ] {
            assert!(!looks_like_feed(account), "{account}");
        }
    }

    #[test]
    fn error_text_drops_the_contract_case() {
        assert_eq!(text(Error::invalid("Enter a URL")), "Enter a URL");
        assert_eq!(text(Error::msg("Could not reach")), "Could not reach");
    }
}
