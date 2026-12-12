//! CalDAV task lists with conditional writes and bounded full-list synchronization.
mod items;
use caldav_common::{Calendar, Client, TaskResource};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use items::Task;
use runewatt_plugin_sdk::{
    prelude::*,
    serde_json,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

const STORE: &str = "lists-v1";
fn hash(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}
fn now() -> Result<DateTime<Utc>> {
    DateTime::from_timestamp_millis(i64::try_from(timers::now_ms()).map_err(|_| caldav_common::bad())?)
        .ok_or_else(caldav_common::bad)
}

struct Settings {
    client: Client,
    zone: Tz,
    follow_home: bool,
    scope: String,
}
impl Settings {
    fn read(config: &Config) -> Result<Self> {
        if !runewatt_plugin_sdk::host_info::has_feature("todo-services") {
            return Err(Error::invalid("Update Runewatt to 0.7.30 or later for to-do lists"));
        }
        let get = |key| config.0.get(key).and_then(Value::as_str).unwrap_or("");
        let client = Client::new(
            get("server"),
            config.0.get("local").and_then(Value::as_bool).unwrap_or(false),
            get("username"),
            get("password"),
        )?;
        let follow_home = get("time_zone").is_empty();
        let zone = if follow_home { locale::current().time_zone } else { get("time_zone").into() }
            .parse()
            .map_err(|_| Error::invalid("Enter an IANA timezone such as America/New_York"))?;
        let scope = hash(json!([client.base.as_str(), get("username")]).to_string().as_bytes());
        Ok(Self { client, zone, follow_home, scope })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    scope: String,
    lists: Vec<Calendar>,
    entity_ids: Vec<String>,
}
struct List {
    calendar: Calendar,
    entity: Entity,
    count: usize,
    revision: String,
    checked: Option<u64>,
    error: Option<String>,
    next_poll: u64,
    failures: u32,
}
struct Todo {
    settings: Option<Settings>,
    setup_error: Option<String>,
    status: Entity,
    lists: BTreeMap<String, List>,
    obsolete: Vec<String>,
    discovery_due: u64,
    discovered: bool,
    connection_error: Option<String>,
}

impl Todo {
    fn register(settings: &Settings, calendar: Calendar) -> Result<List> {
        settings.client.resolve(&settings.client.base, &calendar.url)?;
        let uid = hash(format!("{}:{}", settings.scope, calendar.url).as_bytes());
        let entity = Entity::register(
            EntityDescription::new("todo", uid)
                .name(calendar.name.chars().take(128).collect::<String>())
                .icon("mdi:format-list-checks"),
            "unavailable",
            json!({}),
        )?;
        Ok(List {
            calendar,
            entity,
            count: 0,
            revision: String::new(),
            checked: None,
            error: None,
            next_poll: 0,
            failures: 0,
        })
    }

    fn publish(&mut self) -> Result<()> {
        let zone = self.settings.as_ref().map(|s| s.zone).unwrap_or(chrono_tz::UTC);
        for list in self.lists.values_mut() {
            let state = if list.checked.is_some() && list.error.is_none() {
                list.count.to_string()
            } else {
                "unavailable".into()
            };
            list.entity.set(
                &state,
                json!({"supported_features":119,"supports_revision":true,"time_zone":zone.name(),
                "items_revision":list.revision,"last_success":list.checked,"refresh_error":list.error}),
            )?;
        }
        let failed = self.lists.values().filter(|l| l.error.is_some()).count();
        let pending = self.lists.values().filter(|l| l.checked.is_none()).count();
        let (state, detail) = if let Some(error) = &self.setup_error {
            ("needs_setup", error.clone())
        } else if let Some(error) = &self.connection_error {
            ("unavailable", error.clone())
        } else if failed > 0 {
            ("unavailable", format!("{failed} lists could not refresh. Check the list details and try again"))
        } else if self.discovered {
            (
                "connected",
                format!(
                    "{} lists found; {pending} awaiting their first refresh. Connection checks read tasks; editing permission is checked when you save",
                    self.lists.len()
                ),
            )
        } else {
            ("installed", "Save your CalDAV account, then check the connection".into())
        };
        self.status.set(state, json!({"detail":detail,"list_count":self.lists.len(),"pending_lists":pending}))?;
        Ok(())
    }

    fn discover(&mut self) -> Result<()> {
        let settings = self.settings.as_ref().ok_or_else(|| Error::invalid("Complete the task account settings"))?;
        let found = settings.client.discover_tasks()?;
        let registered = found.into_iter().map(|c| Self::register(settings, c)).collect::<Result<Vec<_>>>()?;
        let mut next = BTreeMap::new();
        for mut list in registered {
            if let Some(old) = self.lists.remove(&list.calendar.url) {
                list.count = old.count;
                list.revision = old.revision;
                list.checked = old.checked;
                list.error = old.error;
                list.failures = old.failures;
            }
            next.insert(list.calendar.url.clone(), list);
        }
        self.obsolete.extend(self.lists.values().map(|l| l.entity.id.clone()));
        self.lists = next;
        let active: HashSet<_> = self.lists.values().map(|l| l.entity.id.as_str()).collect();
        for id in self.obsolete.iter().collect::<HashSet<_>>() {
            if !active.contains(id.as_str()) {
                match runewatt_plugin_sdk::entity::remove(id) {
                    Ok(()) | Err(Error::Host(HostError::NotFound(_))) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        self.obsolete.clear();
        storage::set_json(
            STORE,
            &Saved {
                scope: settings.scope.clone(),
                lists: self.lists.values().map(|l| l.calendar.clone()).collect(),
                entity_ids: self.lists.values().map(|l| l.entity.id.clone()).collect(),
            },
        )?;
        self.discovered = true;
        self.connection_error = None;
        self.discovery_due = timers::now_ms().saturating_add(3_600_000);
        Ok(())
    }

    fn read(&mut self, url: &str) -> Result<Vec<Task>> {
        let list = self.lists.get(url).ok_or_else(caldav_common::bad)?;
        let settings = self.settings.as_ref().ok_or_else(caldav_common::bad)?;
        let result = settings
            .client
            .tasks(&list.calendar)
            .and_then(|resources| items::parse(resources, settings.zone))
            .and_then(|tasks| {
                let bytes = serde_json::to_vec(&tasks.iter().map(|t| &t.item).collect::<Vec<_>>())?;
                if bytes.len() > 512 * 1024 {
                    return Err(Error::msg("The task list exceeds 512 KiB; use smaller lists"));
                }
                Ok((tasks, hash(&bytes)))
            });
        let list = self.lists.get_mut(url).unwrap();
        match result {
            Ok((tasks, revision)) => {
                list.count = tasks.iter().filter(|t| t.item.status == "needs_action").count();
                list.revision = revision;
                list.checked = Some(timers::now_ms());
                list.error = None;
                list.failures = 0;
                list.next_poll = timers::now_ms().saturating_add(60_000);
                Ok(tasks)
            }
            Err(error) => {
                list.error = Some(error.to_string());
                list.failures = list.failures.saturating_add(1).min(5);
                list.next_poll = timers::now_ms().saturating_add(30_000 * (1 << list.failures));
                Err(error)
            }
        }
    }

    fn connection_test(&mut self) -> Result<Option<Value>> {
        self.settings.as_ref().ok_or_else(|| Error::invalid("Complete the task account settings"))?.client.begin();
        let result = self.discover().and_then(|()| {
            if let Some(url) = self.lists.keys().next().cloned() { self.read(&url).map(|_| ()) } else { Ok(()) }
        });
        if let Err(error) = &result {
            self.connection_error = Some(error.to_string());
            self.discovery_due = timers::now_ms().saturating_add(60_000);
            for list in self.lists.values_mut() {
                list.error = self.connection_error.clone();
            }
        }
        self.publish()?;
        result?;
        Ok(Some(
            json!({"state":"connected","lists":self.lists.len(),"checked_lists":usize::from(!self.lists.is_empty())}),
        ))
    }

    fn call(&mut self, call: &ServiceCall) -> Result<Option<Value>> {
        if call.domain != "todo" {
            return Err(call.unsupported());
        }
        let allowed: &[&str] = match call.service.as_str() {
            "get_items" => &["status"],
            "add_item" => &["item", "due_date", "due_datetime", "description"],
            "update_item" => {
                &["item", "rename", "status", "due_date", "due_datetime", "description", "expected_revision"]
            }
            "remove_item" => &["item", "expected_revision"],
            "remove_completed_items" => &[],
            _ => return Err(call.unsupported()),
        };
        let data = call.data.as_object().ok_or_else(|| Error::invalid("Task data must be an object"))?;
        if data.keys().any(|key| !allowed.contains(&key.as_str()) && key != "entity_id") {
            return Err(Error::invalid("Unknown task field"));
        }
        let unique: std::collections::HashSet<_> = call.entity_ids.iter().collect();
        if unique.len() != call.entity_ids.len() || unique.len() > 64 {
            return Err(Error::invalid("Select at most 64 distinct task lists"));
        }
        let settings = self.settings.as_ref().ok_or_else(|| Error::invalid("Complete the task account settings"))?;
        settings.client.begin();
        let zone = settings.zone;
        let urls: Vec<_> = call
            .entity_ids
            .iter()
            .map(|id| {
                self.lists
                    .iter()
                    .find(|(_, l)| &l.entity.id == id)
                    .map(|(url, _)| (id.clone(), url.clone()))
                    .ok_or_else(|| Error::invalid("Task list is not owned by this account"))
            })
            .collect::<Result<_>>()?;
        if urls.is_empty() {
            return Err(Error::invalid("Select at least one task list"));
        }
        if call.service == "get_items" {
            let statuses: Vec<String> = match call.data.get("status") {
                None => vec!["needs_action".into()],
                Some(Value::String(s)) => vec![s.clone()],
                Some(Value::Array(values)) => values
                    .iter()
                    .map(|v| v.as_str().map(str::to_owned).ok_or_else(caldav_common::bad))
                    .collect::<Result<_>>()?,
                _ => return Err(Error::invalid("Select task statuses")),
            };
            if statuses.is_empty()
                || statuses.len() > 2
                || statuses.iter().any(|s| s != "needs_action" && s != "completed")
            {
                return Err(Error::invalid("Unknown task status"));
            }
            let mut result = serde_json::Map::new();
            for (id, url) in urls {
                let tasks = self.read(&url)?;
                result.insert(id,json!({"items":tasks.iter().filter(|t|statuses.contains(&t.item.status)).map(|t|&t.item).collect::<Vec<_>>()}));
                if serde_json::to_vec(&result)?.len() > 512 * 1024 {
                    return Err(Error::msg("Task response exceeds 512 KiB; request fewer lists"));
                }
            }
            return Ok(Some(Value::Object(result)));
        }
        if !matches!(call.service.as_str(), "add_item" | "update_item" | "remove_item" | "remove_completed_items") {
            return Err(call.unsupported());
        }
        let mut writes = Vec::new();
        for (_, url) in &urls {
            let tasks = self.read(url)?;
            let calendar = self.lists[url].calendar.clone();
            if call.service == "add_item" {
                if tasks.len() >= 2000 {
                    return Err(Error::msg("The list already has 2000 items"));
                }
                let (uid, data) = items::create(&call.data, now()?)?;
                let resource = TaskResource {
                    url: format!("{}{uid}.ics", calendar.url),
                    etag: String::new(),
                    data: String::new(),
                };
                writes.push((calendar, resource, Some(data), true));
                continue;
            }
            if call.service == "remove_completed_items" {
                writes.extend(
                    tasks
                        .into_iter()
                        .filter(|t| t.item.status == "completed")
                        .map(|t| (calendar.clone(), t.resource, None, false)),
                );
            } else {
                let wanted = call
                    .data
                    .get("item")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| Error::invalid("Select a task name or UID"))?;
                let candidates: Vec<_> = if let Some(task) = tasks.iter().find(|t| t.item.uid == wanted) {
                    vec![task]
                } else {
                    tasks.iter().filter(|t| t.item.summary == wanted).collect()
                };
                if candidates.len() != 1 {
                    return Err(Error::invalid("Task not found or its name is ambiguous. Refresh and use its UID"));
                }
                let task = candidates[0];
                if let Some(revision) = call.data.get("expected_revision")
                    && revision.as_str() != Some(task.item.revision.as_str())
                {
                    return Err(Error::Host(HostError::Conflict(
                        "This task changed since you opened it. Refresh before editing again".into(),
                    )));
                }
                let body = if call.service == "update_item" {
                    Some(items::update(task, &call.data, now()?, zone)?)
                } else {
                    None
                };
                writes.push((calendar, task.resource.clone(), body, false));
            }
            if writes.len() > 64 {
                return Err(Error::invalid("At most 64 tasks may change in one call; remove smaller groups"));
            }
        }
        if writes.len() > 64 {
            return Err(Error::invalid("At most 64 tasks may change in one call; remove smaller groups"));
        }
        // Prepare all bodies and revisions before the first mutation. The server remains
        // authoritative: If-Match catches a concurrent edit after these reads.
        for (calendar, resource, body, create) in writes {
            if let Err(error) = self.settings.as_ref().unwrap().client.write_task(&calendar, &resource, body, create) {
                for (_, url) in &urls {
                    let list = self.lists.get_mut(url).unwrap();
                    list.error = Some("A task change was not confirmed. Refresh before trying again".into());
                    list.next_poll = timers::now_ms().saturating_add(5000);
                }
                return Err(error);
            }
        }
        for (_, url) in &urls {
            self.read(url)?;
        }
        Ok(None)
    }
}

impl Plugin for Todo {
    fn init(config: Config) -> Result<Self> {
        let (settings, setup_error) = match Settings::read(&config) {
            Ok(s) => (Some(s), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("Task connection").diagnostic(),
            "installed",
            json!({}),
        )?;
        ServiceDef::new("caldav_todo", "test_connection")
            .name("Check task connection")
            .schema(json!({"type":"object","additionalProperties":false}))
            .response(ResponseSupport::Optional)
            .register()?;
        let saved: Saved = storage::get(STORE)
            .ok()
            .flatten()
            .filter(|b| b.len() <= 256 * 1024)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(|s: &Saved| s.lists.len() <= 64 && s.entity_ids.len() <= 64)
            .unwrap_or_default();
        let mut lists = BTreeMap::new();
        if let Some(settings) = &settings
            && saved.scope == settings.scope
        {
            for calendar in saved.lists {
                if calendar.name.len() <= 512
                    && let Ok(list) = Self::register(settings, calendar)
                {
                    lists.insert(list.calendar.url.clone(), list);
                }
            }
        }
        let mut plugin = Self {
            settings,
            setup_error,
            status,
            lists,
            obsolete: saved.entity_ids,
            discovery_due: 0,
            discovered: false,
            connection_error: None,
        };
        plugin.publish()?;
        timers::every("tasks", Duration::from_secs(5))?;
        Ok(plugin)
    }
    fn on_timer(&mut self, key: &str) -> Result<()> {
        if key != "tasks" || self.settings.is_none() {
            return Ok(());
        }
        if let Some(settings) = self.settings.as_mut().filter(|s| s.follow_home)
            && let Ok(zone) = locale::current().time_zone.parse::<Tz>()
            && settings.zone != zone
        {
            settings.zone = zone;
            for list in self.lists.values_mut() {
                list.next_poll = 0;
            }
        }
        self.settings.as_ref().unwrap().client.begin();
        if timers::now_ms() >= self.discovery_due
            && let Err(error) = self.discover()
        {
            self.connection_error = Some(error.to_string());
            self.discovery_due = timers::now_ms().saturating_add(60_000);
            for list in self.lists.values_mut() {
                list.error = self.connection_error.clone();
            }
            return self.publish();
        }
        if let Some(url) = self
            .lists
            .iter()
            .filter(|(_, l)| timers::now_ms() >= l.next_poll)
            .min_by_key(|(_, l)| l.next_poll)
            .map(|(u, _)| u.clone())
        {
            let _ = self.read(&url);
        }
        self.publish()
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "caldav_todo" && call.service == "test_connection" {
            if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|m| !m.is_empty()) {
                return Err(Error::invalid("Check the account without extra fields or targets"));
            }
            return self.connection_test();
        }
        let result = self.call(&call);
        self.publish()?;
        result
    }
}
export_plugin!(Todo);
