//! CalDAV calendars through a permission-bound HTTP client.
mod events;
use caldav_common as protocol;
use chrono::{DateTime, Duration as Cd, Utc};
use chrono_tz::Tz;
use events::Event;
use protocol::{Calendar, Client};
use runewatt_plugin_sdk::{
    prelude::*,
    serde_json,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

const STORE: &str = "calendars-v1";
const REFRESH_MS: u64 = 15 * 60 * 1000;

fn hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn now() -> Result<DateTime<Utc>> {
    DateTime::from_timestamp_millis(i64::try_from(timers::now_ms()).map_err(|_| protocol::bad())?)
        .ok_or_else(protocol::bad)
}

struct Settings {
    client: Client,
    zone: Tz,
    scope: String,
    follow_home_zone: bool,
}
impl Settings {
    fn read(config: &Config) -> Result<Self> {
        let get = |key| config.0.get(key).and_then(Value::as_str).unwrap_or("");
        let username = get("username");
        let client = Client::new(
            get("server"),
            config.0.get("local").and_then(Value::as_bool).unwrap_or(false),
            username,
            get("password"),
        )?;
        if !client.local && !runewatt_plugin_sdk::host_info::has_feature("http-webdav") {
            return Err(Error::invalid("Update Runewatt to 0.7.29 or later for internet CalDAV access"));
        }
        let configured_zone = config.0.get("time_zone").and_then(Value::as_str).unwrap_or("");
        let follow_home_zone = configured_zone.is_empty();
        let zone = if follow_home_zone { locale::current().time_zone } else { configured_zone.into() }
            .parse()
            .map_err(|_| Error::invalid("Enter an IANA timezone such as America/New_York or Europe/London"))?;
        let scope = hash(&json!([client.base.as_str(), username]).to_string());
        Ok(Self { client, zone, scope, follow_home_zone })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    scope: String,
    calendars: Vec<Calendar>,
    entity_ids: Vec<String>,
}

struct Entry {
    calendar: Calendar,
    entity: Entity,
    next: Option<Event>,
    checked: Option<u64>,
    error: Option<String>,
    next_poll: u64,
    failures: u8,
}

struct CalDav {
    settings: Option<Settings>,
    setup_error: Option<String>,
    status: Entity,
    calendars: BTreeMap<String, Entry>,
    obsolete: Vec<String>,
    discovery_due: u64,
    discovered: bool,
    connection_error: Option<String>,
}

impl CalDav {
    fn register(settings: &Settings, calendar: Calendar) -> Result<Entry> {
        settings.client.resolve(&settings.client.base, &calendar.url)?;
        let unique = hash(&format!("{}:{}", settings.scope, calendar.url));
        let entity = Entity::register(
            EntityDescription::new("calendar", &unique)
                .name(calendar.name.chars().take(128).collect::<String>())
                .icon("mdi:calendar"),
            "unavailable",
            json!({"time_zone":settings.zone.name()}),
        )?;
        Ok(Entry { calendar, entity, next: None, checked: None, error: None, next_poll: 0, failures: 0 })
    }

    fn publish(&mut self) -> Result<()> {
        let zone = self.settings.as_ref().map(|s| s.zone).unwrap_or(chrono_tz::UTC);
        let current = now()?;
        for entry in self.calendars.values_mut() {
            let mut attrs = json!({"time_zone":zone.name(), "last_success":entry.checked.and_then(|ms|DateTime::from_timestamp_millis(ms as i64)).map(|t|t.to_rfc3339())});
            let mut state = if entry.checked.is_some() && entry.error.is_none() { "off" } else { "unavailable" };
            if let Some(error) = &entry.error {
                attrs["refresh_error"] = json!(error);
            }
            if let Some(event) = entry.next.as_ref().filter(|_| entry.error.is_none())
                && let (Some(start), Some(end)) = (event.start_at(zone), event.end_at(zone))
            {
                if state != "unavailable" && start <= current && end > current {
                    state = "on";
                }
                if end <= current {
                    entry.next_poll = entry.next_poll.min(timers::now_ms());
                }
                attrs["message"] = json!(event.summary.chars().take(500).collect::<String>());
                attrs["start_time"] = json!(event.start);
                attrs["end_time"] = json!(event.end);
                attrs["all_day"] = json!(event.start.len() == 10);
                attrs["uid"] = json!(event.uid);
                attrs["recurrence_id"] = json!(event.recurrence_id);
                // Entity previews are compact. The read API returns the full text.
                attrs["description"] = json!(event.description.chars().take(1000).collect::<String>());
                attrs["location"] = json!(event.location.chars().take(500).collect::<String>());
            }
            entry.entity.set(state, attrs)?;
        }
        let failed = self.calendars.values().filter(|c| c.error.is_some()).count();
        let pending = self.calendars.values().filter(|c| c.checked.is_none()).count();
        let (state, detail) = if let Some(error) = &self.setup_error {
            ("needs_setup", error.clone())
        } else if let Some(error) = &self.connection_error {
            ("unavailable", error.clone())
        } else if failed > 0 {
            (
                "unavailable",
                format!(
                    "{failed} calendars could not refresh. Check the calendar details and try the connection again"
                ),
            )
        } else if self.discovered {
            (
                "connected",
                format!("{} calendars found; {pending} awaiting their first event refresh", self.calendars.len()),
            )
        } else {
            ("installed", "Save your CalDAV account, then check the connection".into())
        };
        self.status
            .set(state, json!({"detail":detail,"calendar_count":self.calendars.len(),"pending_calendars":pending}))?;
        Ok(())
    }

    fn discover(&mut self) -> Result<()> {
        let settings = self.settings.as_ref().ok_or_else(|| Error::invalid("Complete the CalDAV account settings"))?;
        let found = settings.client.discover()?;
        // Commit a complete inventory only; a failed response must not delete old calendars.
        let registered: Vec<_> = found.into_iter().map(|c| Self::register(settings, c)).collect::<Result<_>>()?;
        let mut next = BTreeMap::new();
        for mut entry in registered {
            if let Some(old) = self.calendars.remove(&entry.calendar.url) {
                entry.next = old.next;
                entry.checked = old.checked;
                entry.error = old.error;
                entry.failures = old.failures;
            }
            next.insert(entry.calendar.url.clone(), entry);
        }
        self.obsolete.extend(self.calendars.values().map(|c| c.entity.id.clone()));
        self.calendars = next;
        let active: HashSet<_> = self.calendars.values().map(|c| c.entity.id.as_str()).collect();
        for id in self.obsolete.iter().collect::<HashSet<_>>() {
            if !active.contains(id.as_str()) {
                match runewatt_plugin_sdk::entity::remove(id) {
                    Ok(()) | Err(Error::Host(HostError::NotFound(_))) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        self.obsolete.clear();
        let saved = Saved {
            scope: settings.scope.clone(),
            calendars: self.calendars.values().map(|e| e.calendar.clone()).collect(),
            entity_ids: self.calendars.values().map(|e| e.entity.id.clone()).collect(),
        };
        storage::set_json(STORE, &saved)?;
        self.discovered = true;
        self.connection_error = None;
        self.discovery_due = timers::now_ms().saturating_add(3_600_000);
        Ok(())
    }

    fn query(&self, calendar: &Calendar, start: DateTime<Utc>, end: DateTime<Utc>) -> Result<Vec<Event>> {
        let settings = self.settings.as_ref().ok_or_else(|| Error::invalid("Complete the CalDAV account settings"))?;
        let resources = settings.client.events(calendar, start, end)?;
        let events = events::parse(resources, settings.zone, start, end)?;
        if serde_json::to_vec(&events)?.len() > 512 * 1024 {
            return Err(Error::msg("Calendar events exceed 512 KiB; request a shorter range"));
        }
        Ok(events)
    }

    fn refresh(&mut self, url: &str) -> Result<()> {
        let calendar = self.calendars.get(url).ok_or_else(protocol::bad)?.calendar.clone();
        let current = now()?;
        let result = self.query(&calendar, current - Cd::seconds(1), current + Cd::days(7));
        let entry = self.calendars.get_mut(url).ok_or_else(protocol::bad)?;
        match result {
            Ok(events) => {
                entry.next = events.into_iter().next();
                entry.checked = Some(timers::now_ms());
                entry.error = None;
                entry.failures = 0;
                entry.next_poll = timers::now_ms().saturating_add(REFRESH_MS);
                Ok(())
            }
            Err(error) => {
                entry.failures = entry.failures.saturating_add(1).min(5);
                entry.next_poll = timers::now_ms().saturating_add(30_000 * (1 << entry.failures));
                entry.error = Some(error.to_string());
                Err(error)
            }
        }
    }

    fn check_connection(&mut self) -> Result<Option<Value>> {
        let settings = self.settings.as_ref().ok_or_else(|| Error::invalid("Complete the CalDAV account settings"))?;
        settings.client.begin();
        let result = self.discover().and_then(|()| {
            if let Some(url) = self.calendars.keys().next().cloned() { self.refresh(&url) } else { Ok(()) }
        });
        if let Err(error) = &result {
            self.connection_error = Some(error.to_string());
            self.discovery_due = timers::now_ms().saturating_add(60_000);
            for entry in self.calendars.values_mut() {
                entry.error = self.connection_error.clone();
            }
        }
        self.publish()?;
        result?;
        Ok(Some(
            json!({"state":"connected","calendars":self.calendars.len(),"checked_calendars":usize::from(!self.calendars.is_empty())}),
        ))
    }
}

impl Plugin for CalDav {
    fn init(config: Config) -> Result<Self> {
        let (settings, setup_error) = match Settings::read(&config) {
            Ok(s) => (Some(s), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("Calendar connection").diagnostic(),
            "installed",
            json!({}),
        )?;
        ServiceDef::new("caldav", "test_connection")
            .name("Check calendar connection")
            .schema(json!({"type":"object","additionalProperties":false}))
            .response(ResponseSupport::Optional)
            .register()?;
        let saved: Saved = storage::get(STORE)
            .ok()
            .flatten()
            .filter(|b| b.len() <= 256 * 1024)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(|s: &Saved| {
                s.calendars.len() <= protocol::MAX_CALENDARS && s.entity_ids.len() <= protocol::MAX_CALENDARS
            })
            .unwrap_or_default();
        let mut calendars = BTreeMap::new();
        if let Some(settings) = &settings
            && saved.scope == settings.scope
        {
            for calendar in saved.calendars {
                if calendar.name.len() <= 512
                    && let Ok(entry) = Self::register(settings, calendar)
                {
                    calendars.insert(entry.calendar.url.clone(), entry);
                }
            }
        }
        let mut plugin = Self {
            settings,
            setup_error,
            status,
            calendars,
            obsolete: saved.entity_ids,
            discovery_due: 0,
            discovered: false,
            connection_error: None,
        };
        plugin.publish()?;
        timers::every("caldav", Duration::from_secs(5))?;
        Ok(plugin)
    }

    fn on_timer(&mut self, key: &str) -> Result<()> {
        if key != "caldav" || self.settings.is_none() {
            return Ok(());
        }
        if let Some(settings) = self.settings.as_mut().filter(|s| s.follow_home_zone)
            && let Ok(zone) = locale::current().time_zone.parse::<Tz>()
            && settings.zone != zone
        {
            settings.zone = zone;
            for entry in self.calendars.values_mut() {
                entry.next_poll = 0;
            }
        }
        self.settings.as_ref().unwrap().client.begin();
        if timers::now_ms() >= self.discovery_due
            && let Err(error) = self.discover()
        {
            self.connection_error = Some(error.to_string());
            self.discovery_due = timers::now_ms().saturating_add(60_000);
            for entry in self.calendars.values_mut() {
                entry.error = self.connection_error.clone();
            }
            return self.publish();
        }
        let next = self
            .calendars
            .iter()
            .filter(|(_, c)| timers::now_ms() >= c.next_poll)
            .min_by_key(|(_, c)| c.next_poll)
            .map(|(url, _)| url.clone());
        if let Some(url) = next {
            let _ = self.refresh(&url);
        }
        self.publish()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "caldav" && call.service == "test_connection" {
            if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|m| !m.is_empty()) {
                return Err(Error::invalid("Check the configured account without extra fields or targets"));
            }
            return self.check_connection();
        }
        if call.domain != "calendar" || call.service != "get_events" {
            return Err(call.unsupported());
        }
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
        let settings = self.settings.as_ref().ok_or_else(|| Error::invalid("Complete the CalDAV account settings"))?;
        settings.client.begin();
        let calendars: Vec<_> = call
            .entity_ids
            .iter()
            .map(|id| {
                self.calendars
                    .values()
                    .find(|c| &c.entity.id == id)
                    .map(|c| (id.clone(), c.calendar.clone()))
                    .ok_or_else(|| Error::invalid("Calendar is not owned by this account"))
            })
            .collect::<Result<_>>()?;
        let mut response = serde_json::Map::new();
        for (id, calendar) in calendars {
            let events = self.query(&calendar, start, end)?;
            response.insert(id, json!({"events":events}));
            if serde_json::to_vec(&response)?.len() > 512 * 1024 {
                return Err(Error::msg(
                    "Calendar response exceeds 512 KiB; request fewer calendars or a shorter range",
                ));
            }
        }
        Ok(Some(Value::Object(response)))
    }
}

export_plugin!(CalDav);
