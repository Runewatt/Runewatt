//! Helpers: entities that hold a value the owner sets (HA's `input_boolean`, `input_number`,
//! `input_select`, `input_text`, `input_button` and `counter`).
//!
//! Each kind is kept in `.storage/<domain>` in Home Assistant's format (`{"items": [...]}`) and
//! managed with HA's WebSocket commands (`input_boolean/list`, `/create`, `/update`, `/delete`,
//! the same for each kind). A helper's entity is registered with the kind as its platform and
//! the helper's id as its unique id, as in HA, so an entity brought over by `runewatt import-ha`
//! is taken over by the helper of the same id.
//!
//! At start a helper gets its configured `initial` value if it has one, else its last value
//! (from `core.restore_state`), else the kind's default; a counter restores unless `restore` is
//! false. Values change through the kinds' services (`input_boolean.toggle`,
//! `counter.increment`, ...), which check them against the helper's settings.

use crate::entity_services::EntityServiceRouter;
use crate::restore;
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::event::event_types::ENTITY_REGISTRY_UPDATED;
use runewatt_core::registry::EntityRegistration;
use runewatt_core::storage::Store;
use runewatt_core::{Context, EntityId, Runewatt, ServiceCall, ServiceError, SetStateOptions};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

/// The kinds of helper.
pub const DOMAINS: &[&str] =
    &["input_boolean", "input_button", "input_number", "input_select", "input_text", "counter"];

const MAX_NAME: usize = 255;
const MAX_ITEMS: usize = 5_000;
const MAX_OPTIONS: usize = 1_000;
/// HA's longest text state.
const MAX_TEXT: i64 = 255;

type Item = Map<String, Value>;

fn domain_of(d: &str) -> Option<&'static str> {
    DOMAINS.iter().copied().find(|x| *x == d)
}

pub struct Helpers {
    runewatt: Runewatt,
    router: Arc<EntityServiceRouter>,
    config_dir: Option<PathBuf>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// Each kind's items, as stored (including any this version can't use, so a save keeps them).
    items: HashMap<&'static str, Vec<Item>>,
    /// Each helper's entity, and back.
    entities: HashMap<EntityId, (&'static str, String)>,
    /// `input_select.set_options` changes the options until the next restart or edit, like HA.
    options: HashMap<EntityId, Vec<String>>,
}

impl Inner {
    fn item(&self, domain: &str, id: &str) -> Option<&Item> {
        self.items.get(domain)?.iter().find(|i| i.get("id").and_then(Value::as_str) == Some(id))
    }

    fn entity_of(&self, domain: &str, id: &str) -> Option<EntityId> {
        self.entities.iter().find(|(_, (d, i))| *d == domain && i == id).map(|(e, _)| e.clone())
    }
}

/// Load every helper and put its entity up. Call before plugins start, so helpers keep their
/// entity ids.
pub fn setup(runewatt: &Runewatt, router: &Arc<EntityServiceRouter>, config_dir: Option<&Path>) -> Arc<Helpers> {
    let h = Arc::new(Helpers {
        runewatt: runewatt.clone(),
        router: router.clone(),
        config_dir: config_dir.map(Path::to_path_buf),
        inner: Mutex::new(Inner::default()),
    });
    let saved = config_dir.map(restore::saved).unwrap_or_default();
    let mut count = 0;
    for &domain in DOMAINS {
        let items = h.load(domain);
        h.inner.lock().items.insert(domain, items.clone());
        for raw in items {
            match normalize(domain, raw.clone()) {
                Ok(item) => {
                    let id = item_id(&item).to_owned();
                    if let Some(eid) = h.set_up(domain, &item) {
                        let last = saved.get(&eid).map(|s| s.state.as_str());
                        let value = start_value(domain, &item, last);
                        h.publish(&eid, domain, &item, value, None);
                        count += 1;
                    } else {
                        tracing::warn!(%domain, %id, "couldn't create the helper's entity");
                    }
                }
                Err(e) => {
                    let id = raw.get("id").and_then(Value::as_str).unwrap_or("?");
                    tracing::warn!(%domain, %id, "skipping a helper this version can't use: {e}");
                }
            }
        }
    }
    if count > 0 {
        tracing::info!(helpers = count, "helpers loaded");
        runewatt.add_component("input_boolean");
    }
    h
}

/// The stored helpers of one kind, as stored.
pub fn load_items(config_dir: &Path, domain: &str) -> Vec<Item> {
    let Some(store) = Store::new(Some(config_dir), domain, 1, 1) else { return Vec::new() };
    match store.load::<Value>() {
        Ok(Some(v)) => v["items"]
            .as_array()
            .map(|a| a.iter().take(MAX_ITEMS).filter_map(|i| i.as_object().cloned()).collect())
            .unwrap_or_default(),
        Ok(None) => Vec::new(),
        Err(e) => {
            tracing::error!(%domain, "the helpers can't be read: {e}");
            Vec::new()
        }
    }
}

/// Store the helpers of one kind.
pub fn save_items(config_dir: &Path, domain: &str, items: &[Item]) -> Result<(), runewatt_core::storage::StorageError> {
    match Store::new(Some(config_dir), domain, 1, 1) {
        Some(store) => store.save(&json!({"items": items})),
        None => Ok(()),
    }
}

/// A helper's settings checked and filled in (for an import).
pub fn check(domain: &str, item: Item) -> Result<Item, String> {
    normalize(domain, item)
}

impl Helpers {
    fn load(&self, domain: &str) -> Vec<Item> {
        self.config_dir.as_deref().map(|d| load_items(d, domain)).unwrap_or_default()
    }

    fn save(&self, domain: &str, items: &[Item]) -> Result<(), WsError> {
        let Some(dir) = &self.config_dir else { return Ok(()) };
        save_items(dir, domain, items).map_err(|e| WsError::new("unknown_error", format!("saving: {e}")))
    }

    /// Register the helper's entity and route its services here.
    fn set_up(self: &Arc<Self>, domain: &'static str, item: &Item) -> Option<EntityId> {
        let id = item_id(item);
        let reg = EntityRegistration {
            domain: domain.into(),
            platform: domain.into(),
            unique_id: id.into(),
            suggested_object_id: Some(id.into()),
            original_name: str_of(item, "name").map(str::to_owned),
            original_icon: str_of(item, "icon").map(str::to_owned),
            unit_of_measurement: str_of(item, "unit_of_measurement").map(str::to_owned),
            ..Default::default()
        };
        let entry = self.runewatt.register_entity(reg).ok()?;
        let eid = entry.entity_id;
        self.inner.lock().entities.insert(eid.clone(), (domain, id.to_owned()));
        let weak = Arc::downgrade(self);
        self.router.claim(
            eid.clone(),
            domain,
            Arc::new(move |call: ServiceCall| {
                let weak: Weak<Helpers> = weak.clone();
                Box::pin(async move {
                    let h = weak.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                    h.handle(call)
                })
            }),
        );
        Some(eid)
    }

    fn attributes(
        &self,
        eid: &EntityId,
        domain: &str,
        item: &Item,
        options: Option<&Vec<String>>,
    ) -> Map<String, Value> {
        let entry = self.runewatt.registries.entities.get(eid);
        let mut a = Map::new();
        let copy = |a: &mut Map<String, Value>, keys: &[&str]| {
            for k in keys {
                if let Some(v) = item.get(*k).filter(|v| !v.is_null()) {
                    a.insert((*k).into(), v.clone());
                }
            }
        };
        match domain {
            "input_number" => {
                copy(&mut a, &["initial"]);
                a.insert("editable".into(), json!(true));
                copy(&mut a, &["min", "max", "step", "mode", "unit_of_measurement"]);
            }
            "input_select" => {
                let opts = options.cloned().unwrap_or_else(|| strings(item, "options"));
                a.insert("options".into(), json!(opts));
                a.insert("editable".into(), json!(true));
            }
            "input_text" => {
                a.insert("editable".into(), json!(true));
                copy(&mut a, &["min", "max"]);
                a.insert("pattern".into(), item.get("pattern").cloned().unwrap_or(Value::Null));
                copy(&mut a, &["mode"]);
            }
            "counter" => {
                a.insert("editable".into(), json!(true));
                copy(&mut a, &["initial", "step", "minimum", "maximum"]);
            }
            _ => {
                a.insert("editable".into(), json!(true));
            }
        }
        let name = entry.as_ref().and_then(|e| e.name.clone()).or_else(|| str_of(item, "name").map(str::to_owned));
        let icon = entry.as_ref().and_then(|e| e.icon.clone()).or_else(|| str_of(item, "icon").map(str::to_owned));
        if let Some(n) = name {
            a.insert("friendly_name".into(), json!(n));
        }
        if let Some(i) = icon {
            a.insert("icon".into(), json!(i));
        }
        a
    }

    fn publish(&self, eid: &EntityId, domain: &str, item: &Item, value: String, ctx: Option<Context>) {
        let inner = self.inner.lock();
        self.publish_locked(&inner, eid, domain, item, value, ctx);
    }

    /// Set the state with the lock held, so a change made at the same moment can't come between
    /// reading the value and writing the next one.
    fn publish_locked(
        &self,
        inner: &Inner,
        eid: &EntityId,
        domain: &str,
        item: &Item,
        value: String,
        ctx: Option<Context>,
    ) {
        let attrs = self.attributes(eid, domain, item, inner.options.get(eid));
        let _ =
            self.runewatt.states.set(eid.clone(), value, attrs, SetStateOptions { context: ctx, ..Default::default() });
    }

    // -------------------------------------------------------------------------- services

    fn handle(&self, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        for eid in call.targets() {
            // Held across the read and the write, so two increments can't both read the same value.
            let mut inner = self.inner.lock();
            let Some((domain, id)) = inner.entities.get(eid).cloned() else { continue };
            let Some(item) = inner.item(domain, &id).cloned().and_then(|i| normalize(domain, i).ok()) else {
                continue;
            };
            let current = self.runewatt.states.get(eid).map(|s| s.state.clone()).unwrap_or_default();
            let options = inner.options.get(eid).cloned().unwrap_or_else(|| strings(&item, "options"));
            let next = next_value(domain, &item, &options, &current, &call.service, &call.data)
                .map_err(|e| ServiceError::Validation(format!("{eid}: {e}")))?;
            let value = match next {
                Next::Value(v) => v,
                Next::Options(new, v) => {
                    inner.options.insert(eid.clone(), new);
                    v
                }
            };
            self.publish_locked(&inner, eid, domain, &item, value, Some(call.context.clone()));
        }
        Ok(None)
    }

    // ------------------------------------------------------------------------- managing

    fn list(&self, domain: &str) -> Value {
        json!(self.inner.lock().items.get(domain).cloned().unwrap_or_default())
    }

    fn create(self: &Arc<Self>, domain: &'static str, mut fields: Item, ctx: Context) -> Result<Value, WsError> {
        fields.remove("id");
        let mut item = normalize(domain, fields).map_err(WsError::invalid)?;
        let mut items = self.inner.lock().items.get(domain).cloned().unwrap_or_default();
        if items.len() >= MAX_ITEMS {
            return Err(WsError::invalid(format!("there are already {MAX_ITEMS} of these")));
        }
        let base = runewatt_core::entity_id::slugify(str_of(&item, "name").unwrap_or_default());
        let taken = |id: &str| {
            items.iter().any(|i| i.get("id").and_then(Value::as_str) == Some(id))
                || self.runewatt.states.get_str(&format!("{domain}.{id}")).is_some()
        };
        let id =
            (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}_{n}") }).find(|id| !taken(id)).unwrap();
        item.insert("id".into(), json!(id));
        items.push(item.clone());
        self.save(domain, &items)?;
        self.inner.lock().items.insert(domain, items);
        let eid =
            self.set_up(domain, &item).ok_or_else(|| WsError::new("unknown_error", "couldn't create the entity"))?;
        self.publish(&eid, domain, &item, start_value(domain, &item, None), Some(ctx));
        Ok(Value::Object(item))
    }

    fn update(&self, domain: &'static str, id: &str, fields: Item, ctx: Context) -> Result<Value, WsError> {
        let mut items = self.inner.lock().items.get(domain).cloned().unwrap_or_default();
        let at = items
            .iter()
            .position(|i| i.get("id").and_then(Value::as_str) == Some(id))
            .ok_or_else(|| WsError::not_found(format!("there's no {domain} {id:?}")))?;
        let mut merged = items[at].clone();
        for (k, v) in fields {
            if k != "id" {
                merged.insert(k, v);
            }
        }
        let item = normalize(domain, merged).map_err(WsError::invalid)?;
        items[at] = item.clone();
        self.save(domain, &items)?;
        let eid = {
            let mut inner = self.inner.lock();
            inner.items.insert(domain, items);
            let eid = inner.entity_of(domain, id);
            if let Some(e) = &eid {
                inner.options.remove(e);
            }
            eid
        };
        if let Some(eid) = eid {
            let _ = self.runewatt.register_entity(EntityRegistration {
                domain: domain.into(),
                platform: domain.into(),
                unique_id: id.into(),
                original_name: str_of(&item, "name").map(str::to_owned),
                original_icon: str_of(&item, "icon").map(str::to_owned),
                unit_of_measurement: str_of(&item, "unit_of_measurement").map(str::to_owned),
                ..Default::default()
            });
            let current = self.runewatt.states.get(&eid).map(|s| s.state.clone());
            let value =
                current.and_then(|v| fit(domain, &item, &v)).unwrap_or_else(|| start_value(domain, &item, None));
            self.publish(&eid, domain, &item, value, Some(ctx));
        }
        Ok(Value::Object(item))
    }

    fn delete(&self, domain: &'static str, id: &str, ctx: Context) -> Result<(), WsError> {
        let mut items = self.inner.lock().items.get(domain).cloned().unwrap_or_default();
        let before = items.len();
        items.retain(|i| i.get("id").and_then(Value::as_str) != Some(id));
        if items.len() == before {
            return Err(WsError::not_found(format!("there's no {domain} {id:?}")));
        }
        self.save(domain, &items)?;
        let eid = {
            let mut inner = self.inner.lock();
            inner.items.insert(domain, items);
            let eid = inner.entity_of(domain, id);
            if let Some(e) = &eid {
                inner.entities.remove(e);
                inner.options.remove(e);
            }
            eid
        };
        if let Some(eid) = eid {
            self.router.release(&eid);
            let _ = self.runewatt.registries.entities.remove(&eid);
            self.runewatt.states.remove(&eid, Some(ctx));
        }
        Ok(())
    }

    /// Follow the entity registry: a renamed helper entity moves, and a new name or icon shows.
    pub fn watch(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let weak = Arc::downgrade(self);
        let mut sub = self.runewatt.bus.subscribe(Some(ENTITY_REGISTRY_UPDATED));
        tokio::spawn(async move {
            while let Some(ev) = sub.recv().await {
                let Some(h) = weak.upgrade() else { return };
                if ev.data["action"] != "update" {
                    continue;
                }
                let Some(eid) = ev.data["entity_id"].as_str().and_then(|s| s.parse::<EntityId>().ok()) else {
                    continue;
                };
                let old = ev.data["old_entity_id"].as_str().and_then(|s| s.parse::<EntityId>().ok());
                h.follow_rename(old, eid);
            }
        })
    }

    /// Move a helper to its entity's new id (`old`), or show its new name or icon.
    pub(crate) fn follow_rename(self: &Arc<Self>, old: Option<EntityId>, eid: EntityId) {
        let from = old.clone().unwrap_or_else(|| eid.clone());
        let found = {
            let mut inner = self.inner.lock();
            let Some(key) = inner.entities.remove(&from) else { return };
            inner.entities.insert(eid.clone(), key.clone());
            if let Some(o) = inner.options.remove(&from) {
                inner.options.insert(eid.clone(), o);
            }
            inner.item(key.0, &key.1).cloned().map(|i| (key.0, i))
        };
        let Some((domain, item)) = found else { return };
        let Ok(item) = normalize(domain, item) else { return };
        let value = self.runewatt.states.get(&from).map(|s| s.state.clone());
        if old.is_some() {
            self.router.release(&from);
            self.runewatt.states.remove(&from, None);
            let weak = Arc::downgrade(self);
            self.router.claim(
                eid.clone(),
                domain,
                Arc::new(move |call: ServiceCall| {
                    let weak: Weak<Helpers> = weak.clone();
                    Box::pin(async move {
                        let h = weak.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                        h.handle(call)
                    })
                }),
            );
        }
        let value = value.and_then(|v| fit(domain, &item, &v)).unwrap_or_else(|| start_value(domain, &item, None));
        self.publish(&eid, domain, &item, value, None);
    }
}

// ------------------------------------------------------------------------------ values

enum Next {
    Value(String),
    /// New options (`input_select.set_options`) and the value under them.
    Options(Vec<String>, String),
}

fn next_value(
    domain: &str,
    item: &Item,
    options: &[String],
    current: &str,
    service: &str,
    data: &Map<String, Value>,
) -> Result<Next, String> {
    let v = |s: String| Ok(Next::Value(s));
    match (domain, service) {
        ("input_boolean", "turn_on") => v("on".into()),
        ("input_boolean", "turn_off") => v("off".into()),
        ("input_boolean", "toggle") => v(if current == "on" { "off" } else { "on" }.into()),
        ("input_button", "press") => v(runewatt_core::time::isoformat(&chrono::Utc::now())),
        ("input_number", "set_value" | "increment" | "decrement") => {
            let (min, max, step) =
                (num(item, "min").unwrap_or(0.0), num(item, "max").unwrap_or(100.0), num(item, "step").unwrap_or(1.0));
            let new = match service {
                "set_value" => num_value(data.get("value")).ok_or("value must be a number")?,
                s => {
                    let now = current.parse::<f64>().unwrap_or(min);
                    if s == "increment" { now + step } else { now - step }
                }
            };
            if !(min..=max).contains(&new) {
                return Err(format!("{} is outside {} to {}", number(new), number(min), number(max)));
            }
            v(number(new))
        }
        ("input_select", "select_option") => {
            let o = data.get("option").and_then(Value::as_str).ok_or("option is required")?;
            if !options.iter().any(|x| x == o) {
                return Err(format!("{o:?} isn't one of the options ({})", options.join(", ")));
            }
            v(o.into())
        }
        ("input_select", "select_next" | "select_previous") => {
            let cycle = data.get("cycle").and_then(Value::as_bool).unwrap_or(true);
            let n = options.len();
            let at = options.iter().position(|x| x == current);
            let i = match (at, service == "select_next") {
                (None, _) => 0,
                (Some(i), true) if i + 1 < n => i + 1,
                (Some(i), true) => {
                    if cycle {
                        0
                    } else {
                        i
                    }
                }
                (Some(0), false) => {
                    if cycle {
                        n - 1
                    } else {
                        0
                    }
                }
                (Some(i), false) => i - 1,
            };
            v(options[i].clone())
        }
        ("input_select", "select_first") => v(options[0].clone()),
        ("input_select", "select_last") => v(options[options.len() - 1].clone()),
        ("input_select", "set_options") => {
            let new = match data.get("options") {
                Some(Value::String(s)) => vec![s.clone()],
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|x| x.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("options must be text")?,
                _ => return Err("options is required".into()),
            };
            check_options(&new)?;
            let value = if new.iter().any(|x| x == current) { current.to_owned() } else { new[0].clone() };
            Ok(Next::Options(new, value))
        }
        ("input_text", "set_value") => {
            let s = match data.get("value") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => return Err("value must be text".into()),
            };
            check_text(item, &s)?;
            v(s)
        }
        ("counter", "increment" | "decrement" | "reset" | "set_value") => {
            let step = int(item, "step").unwrap_or(1);
            let (lo, hi) = (int(item, "minimum"), int(item, "maximum"));
            let now = current.parse::<i64>().unwrap_or_else(|_| int(item, "initial").unwrap_or(0));
            let clamp = |x: i64| x.max(lo.unwrap_or(i64::MIN)).min(hi.unwrap_or(i64::MAX));
            let new = match service {
                "increment" => clamp(now.saturating_add(step)),
                "decrement" => clamp(now.saturating_sub(step)),
                "reset" => int(item, "initial").unwrap_or(0),
                _ => {
                    let x = data.get("value").and_then(Value::as_i64).ok_or("value must be a whole number")?;
                    if lo.is_some_and(|l| x < l) || hi.is_some_and(|h| x > h) {
                        return Err(format!("{x} is outside the counter's minimum and maximum"));
                    }
                    x
                }
            };
            v(new.to_string())
        }
        _ => Err(format!("{domain} has no service {service}")),
    }
}

/// The value at start: the configured `initial` wins, else the last value, else the default.
/// A counter restores its last value unless `restore` is false.
fn start_value(domain: &str, item: &Item, last: Option<&str>) -> String {
    let last = last.filter(|v| valid_value(domain, item, v));
    match domain {
        "counter" => {
            let restore = item.get("restore").and_then(Value::as_bool).unwrap_or(true);
            match last {
                Some(v) if restore => v.to_owned(),
                _ => int(item, "initial").unwrap_or(0).to_string(),
            }
        }
        "input_button" => last.unwrap_or("unknown").to_owned(),
        _ => {
            let initial = match (domain, item.get("initial")) {
                ("input_boolean", Some(Value::Bool(b))) => Some(if *b { "on" } else { "off" }.to_owned()),
                ("input_number", Some(v)) => num_value(Some(v)).map(number),
                ("input_select" | "input_text", Some(Value::String(s))) => Some(s.clone()),
                _ => None,
            };
            initial.filter(|v| valid_value(domain, item, v)).or(last.map(str::to_owned)).unwrap_or_else(|| match domain
            {
                "input_boolean" => "off".into(),
                "input_number" => number(num(item, "min").unwrap_or(0.0)),
                "input_select" => strings(item, "options").into_iter().next().unwrap_or_default(),
                _ => "unknown".into(),
            })
        }
    }
}

/// The value kept after a helper's settings change: the current one if it still fits (a counter
/// is brought within its new limits, as in HA), else nothing.
fn fit(domain: &str, item: &Item, v: &str) -> Option<String> {
    if domain == "counter"
        && let Ok(x) = v.parse::<i64>()
    {
        let x = x.max(int(item, "minimum").unwrap_or(i64::MIN)).min(int(item, "maximum").unwrap_or(i64::MAX));
        return Some(x.to_string());
    }
    valid_value(domain, item, v).then(|| v.to_owned())
}

fn valid_value(domain: &str, item: &Item, v: &str) -> bool {
    match domain {
        "input_boolean" => v == "on" || v == "off",
        "input_number" => v.parse::<f64>().is_ok_and(|x| {
            x.is_finite() && (num(item, "min").unwrap_or(0.0)..=num(item, "max").unwrap_or(100.0)).contains(&x)
        }),
        "input_select" => strings(item, "options").iter().any(|o| o == v),
        "input_text" => v == "unknown" || check_text(item, v).is_ok(),
        "counter" => v
            .parse::<i64>()
            .is_ok_and(|x| int(item, "minimum").is_none_or(|l| x >= l) && int(item, "maximum").is_none_or(|h| x <= h)),
        "input_button" => chrono::DateTime::parse_from_rfc3339(v).is_ok(),
        _ => false,
    }
}

fn check_text(item: &Item, s: &str) -> Result<(), String> {
    let (min, max) = (int(item, "min").unwrap_or(0), int(item, "max").unwrap_or(100));
    let n = s.chars().count() as i64;
    if n < min || n > max {
        return Err(format!("the text must be {min} to {max} characters long"));
    }
    if let Some(p) = str_of(item, "pattern")
        && !pattern(p).is_ok_and(|re| re.is_match(s))
    {
        return Err(format!("the text doesn't match the pattern {p}"));
    }
    Ok(())
}

fn pattern(p: &str) -> Result<regex::Regex, String> {
    regex::RegexBuilder::new(&format!("^(?:{p})"))
        .size_limit(1 << 20)
        .build()
        .map_err(|e| format!("pattern isn't a valid regular expression: {e}"))
}

fn check_options(o: &[String]) -> Result<(), String> {
    if o.is_empty() {
        return Err("there must be at least one option".into());
    }
    if o.len() > MAX_OPTIONS {
        return Err(format!("there can be at most {MAX_OPTIONS} options"));
    }
    if o.iter().any(|x| x.trim().is_empty() || x.len() > MAX_NAME) {
        return Err(format!("each option must be 1 to {MAX_NAME} characters"));
    }
    let mut seen = std::collections::HashSet::new();
    if let Some(d) = o.iter().find(|x| !seen.insert(x.as_str())) {
        return Err(format!("{d:?} is listed twice"));
    }
    Ok(())
}

/// A helper's settings checked and filled in with HA's defaults. Fields this version doesn't
/// know are kept.
fn normalize(domain: &str, mut m: Item) -> Result<Item, String> {
    let name = m.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(format!("name must be 1 to {MAX_NAME} characters"));
    }
    match m.get("icon") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s.len() <= MAX_NAME => {}
        _ => return Err("icon must be text".into()),
    }
    let set = |m: &mut Item, k: &str, v: Value| {
        if m.get(k).is_none_or(Value::is_null) {
            m.insert(k.into(), v);
        }
    };
    match domain {
        "input_boolean" => {
            if !matches!(m.get("initial"), None | Some(Value::Null | Value::Bool(_))) {
                return Err("initial must be true or false".into());
            }
        }
        "input_button" => {}
        "input_number" => {
            let (min, max) = (num(&m, "min").ok_or("min is required")?, num(&m, "max").ok_or("max is required")?);
            set(&mut m, "step", json!(1));
            set(&mut m, "mode", json!("slider"));
            let step = num(&m, "step").ok_or("step must be a number")?;
            if !(min.is_finite() && max.is_finite() && min < max) {
                return Err("min must be less than max".into());
            }
            if !(step > 0.0 && step.is_finite()) {
                return Err("step must be more than 0".into());
            }
            if !matches!(m.get("mode").and_then(Value::as_str), Some("slider" | "box")) {
                return Err("mode must be slider or box".into());
            }
            if let Some(i) = m.get("initial").filter(|v| !v.is_null()) {
                let i = num_value(Some(i)).ok_or("initial must be a number")?;
                if !(min..=max).contains(&i) {
                    return Err("initial must be between min and max".into());
                }
            }
        }
        "input_select" => {
            let opts = match m.get("options") {
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|x| x.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("options must be text")?,
                _ => return Err("options is required".into()),
            };
            check_options(&opts)?;
            if let Some(i) = m.get("initial").filter(|v| !v.is_null())
                && !i.as_str().is_some_and(|i| opts.iter().any(|o| o == i))
            {
                return Err("initial must be one of the options".into());
            }
        }
        "input_text" => {
            set(&mut m, "min", json!(0));
            set(&mut m, "max", json!(100));
            set(&mut m, "mode", json!("text"));
            let (min, max) = (
                int(&m, "min").ok_or("min must be a whole number")?,
                int(&m, "max").ok_or("max must be a whole number")?,
            );
            if !(0 <= min && min <= max && max <= MAX_TEXT) {
                return Err(format!("min and max must be between 0 and {MAX_TEXT}, min no more than max"));
            }
            if !matches!(m.get("mode").and_then(Value::as_str), Some("text" | "password")) {
                return Err("mode must be text or password".into());
            }
            match m.get("pattern") {
                None | Some(Value::Null) => {}
                Some(Value::String(p)) if p.is_empty() => {
                    m.insert("pattern".into(), Value::Null);
                }
                Some(Value::String(p)) if p.len() <= MAX_NAME => {
                    pattern(p)?;
                }
                _ => return Err(format!("pattern must be text of at most {MAX_NAME} characters")),
            }
            if let Some(i) = m.get("initial").filter(|v| !v.is_null()) {
                let i = i.as_str().ok_or("initial must be text")?;
                check_text(&m, i)?;
            }
        }
        "counter" => {
            set(&mut m, "initial", json!(0));
            set(&mut m, "step", json!(1));
            set(&mut m, "restore", json!(true));
            let initial = int(&m, "initial").ok_or("initial must be a whole number")?;
            if !int(&m, "step").is_some_and(|s| s >= 1) {
                return Err("step must be a whole number of at least 1".into());
            }
            let (lo, hi) = (m.get("minimum").filter(|v| !v.is_null()), m.get("maximum").filter(|v| !v.is_null()));
            let lo = lo.map(|v| v.as_i64().ok_or("minimum must be a whole number")).transpose()?;
            let hi = hi.map(|v| v.as_i64().ok_or("maximum must be a whole number")).transpose()?;
            if lo.zip(hi).is_some_and(|(l, h)| l > h) {
                return Err("minimum must be no more than maximum".into());
            }
            if lo.is_some_and(|l| initial < l) || hi.is_some_and(|h| initial > h) {
                return Err("initial must be between minimum and maximum".into());
            }
            if !m.get("restore").is_some_and(Value::is_boolean) {
                return Err("restore must be true or false".into());
            }
        }
        _ => return Err(format!("{domain} isn't a kind of helper")),
    }
    let id_ok = match m.get("id") {
        None => true,
        Some(Value::String(id)) => runewatt_core::entity_id::slugify(id) == *id,
        _ => false,
    };
    if !id_ok {
        return Err("id must be lowercase letters, digits and _".into());
    }
    Ok(m)
}

fn item_id(item: &Item) -> &str {
    item.get("id").and_then(Value::as_str).unwrap_or_default()
}

fn str_of<'a>(m: &'a Item, k: &str) -> Option<&'a str> {
    m.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn strings(m: &Item, k: &str) -> Vec<String> {
    m.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn num_value(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

fn num(m: &Item, k: &str) -> Option<f64> {
    num_value(m.get(k))
}

fn int(m: &Item, k: &str) -> Option<i64> {
    m.get(k).and_then(|v| {
        v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15).map(|f| f as i64))
    })
}

/// A number as HA shows an `input_number`'s state (`20.0`, `21.5`).
fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{v:.1}") } else { format!("{v}") }
}

// ---------------------------------------------------------------------------------- API

pub struct HelpersExt(pub Arc<Helpers>);

impl WsExtension for HelpersExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let mut out = Vec::new();
        for d in DOMAINS {
            let id_param = format!("{d}_id");
            let with_id =
                json!({"type": "object", "required": [id_param], "properties": {id_param.clone(): {"type": "string"}}});
            out.push(WsCommandSpec::new(
                format!("{d}/list"),
                Need::Admin,
                format!("Every {d} helper and its settings"),
            ));
            out.push(
                WsCommandSpec::new(
                    format!("{d}/create"),
                    Need::Admin,
                    format!("Create a {d} helper (name and its settings)"),
                )
                .params(json!({"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}})),
            );
            out.push(
                WsCommandSpec::new(format!("{d}/update"), Need::Admin, format!("Change a {d} helper's settings"))
                    .params(with_id.clone()),
            );
            out.push(
                WsCommandSpec::new(format!("{d}/delete"), Need::Admin, format!("Delete a {d} helper")).params(with_id),
            );
        }
        out
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let (d, action) = ty.split_once('/')?;
        let domain = domain_of(d)?;
        let h = self.0.clone();
        let ctx = req.context();
        let mut fields: Item = req.msg.as_object().cloned().unwrap_or_default();
        for k in ["id", "type"] {
            fields.remove(k);
        }
        let id_key = format!("{domain}_id");
        let id = fields.remove(&id_key).and_then(|v| v.as_str().map(str::to_owned));
        let need_id = move || id.clone().ok_or_else(|| WsError::invalid(format!("{id_key} is required")));
        Some(match action {
            "list" => async move { Ok(h.list(domain)) }.boxed(),
            "create" => async move { h.create(domain, fields, ctx) }.boxed(),
            "update" => async move { h.update(domain, &need_id()?, fields, ctx) }.boxed(),
            "delete" => async move { h.delete(domain, &need_id()?, ctx).map(|()| Value::Null) }.boxed(),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(v: Value) -> Item {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn settings_are_checked_and_filled_in() {
        let n = normalize("input_number", item(json!({"name": "Target", "min": 10, "max": 30}))).unwrap();
        assert_eq!((n["step"].clone(), n["mode"].clone()), (json!(1), json!("slider")));
        assert!(normalize("input_number", item(json!({"name": "T", "min": 30, "max": 10}))).is_err());
        assert!(normalize("input_number", item(json!({"name": "T", "min": 0, "max": 10, "initial": 11}))).is_err());
        assert!(normalize("input_select", item(json!({"name": "S", "options": []}))).is_err());
        assert!(normalize("input_select", item(json!({"name": "S", "options": ["a", "a"]}))).is_err());
        assert!(normalize("input_select", item(json!({"name": "S", "options": ["a"], "initial": "b"}))).is_err());
        assert!(normalize("input_text", item(json!({"name": "T", "pattern": "("}))).is_err());
        assert!(normalize("input_text", item(json!({"name": "T", "max": 300}))).is_err());
        assert!(normalize("counter", item(json!({"name": "C", "minimum": 5, "maximum": 1}))).is_err());
        assert!(normalize("counter", item(json!({"name": "C", "step": 0}))).is_err());
        assert!(normalize("input_boolean", item(json!({"name": ""}))).is_err());
        assert!(normalize("input_boolean", item(json!({"name": "B", "id": "Not Slug"}))).is_err());
        let kept = normalize("input_boolean", item(json!({"name": "B", "future_field": 1}))).unwrap();
        assert_eq!(kept["future_field"], 1, "unknown fields are kept");
    }

    #[test]
    fn values_follow_the_services_and_stay_in_range() {
        let num = normalize("input_number", item(json!({"name": "T", "min": 0, "max": 1, "step": 0.5}))).unwrap();
        let go = |d: &str, i: &Item, opts: &[String], cur: &str, s: &str, data: Value| match next_value(
            d,
            i,
            opts,
            cur,
            s,
            data.as_object().unwrap(),
        ) {
            Ok(Next::Value(v) | Next::Options(_, v)) => Ok(v),
            Err(e) => Err(e),
        };
        assert_eq!(go("input_number", &num, &[], "0.5", "increment", json!({})).unwrap(), "1.0");
        assert!(go("input_number", &num, &[], "1.0", "increment", json!({})).is_err());
        assert!(go("input_number", &num, &[], "0", "set_value", json!({"value": 2})).is_err());
        assert_eq!(go("input_number", &num, &[], "0", "set_value", json!({"value": "0.5"})).unwrap(), "0.5");

        let opts: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let sel = normalize("input_select", item(json!({"name": "S", "options": opts}))).unwrap();
        assert_eq!(go("input_select", &sel, &opts, "c", "select_next", json!({})).unwrap(), "a");
        assert_eq!(go("input_select", &sel, &opts, "c", "select_next", json!({"cycle": false})).unwrap(), "c");
        assert_eq!(go("input_select", &sel, &opts, "a", "select_previous", json!({})).unwrap(), "c");
        assert!(go("input_select", &sel, &opts, "a", "select_option", json!({"option": "z"})).is_err());

        let ctr = normalize("counter", item(json!({"name": "C", "maximum": 2, "step": 2}))).unwrap();
        assert_eq!(go("counter", &ctr, &[], "1", "increment", json!({})).unwrap(), "2", "clamped to the maximum");
        assert_eq!(go("counter", &ctr, &[], "2", "reset", json!({})).unwrap(), "0");
        assert!(go("counter", &ctr, &[], "0", "set_value", json!({"value": 3})).is_err());

        let txt = normalize("input_text", item(json!({"name": "T", "max": 5, "pattern": "[a-z]+"}))).unwrap();
        assert_eq!(go("input_text", &txt, &[], "", "set_value", json!({"value": "abc"})).unwrap(), "abc");
        assert!(go("input_text", &txt, &[], "", "set_value", json!({"value": "toolong"})).is_err());
        assert!(go("input_text", &txt, &[], "", "set_value", json!({"value": "ABC"})).is_err());
    }

    #[test]
    fn the_start_value_is_initial_then_last_then_default() {
        let b = normalize("input_boolean", item(json!({"name": "B"}))).unwrap();
        assert_eq!(start_value("input_boolean", &b, Some("on")), "on");
        assert_eq!(start_value("input_boolean", &b, Some("unavailable")), "off");
        let b = normalize("input_boolean", item(json!({"name": "B", "initial": false}))).unwrap();
        assert_eq!(start_value("input_boolean", &b, Some("on")), "off", "initial wins");
        let c = normalize("counter", item(json!({"name": "C", "initial": 3}))).unwrap();
        assert_eq!(start_value("counter", &c, Some("7")), "7");
        let c = normalize("counter", item(json!({"name": "C", "initial": 3, "restore": false}))).unwrap();
        assert_eq!(start_value("counter", &c, Some("7")), "3");
        let n = normalize("input_number", item(json!({"name": "N", "min": 5, "max": 10}))).unwrap();
        assert_eq!(start_value("input_number", &n, Some("99")), "5.0", "a last value out of range isn't used");
    }
}
