//! People (`person.*`), as in Home Assistant: who lives here, and where they are.
//!
//! A person has a name, maybe an account, and the trackers that say where they are
//! (`device_tracker.*`: a phone with Home Assistant's app, or a router or presence plugin). Its
//! state comes from them the way Home Assistant works it out: a tracker that isn't GPS saying
//! `home` wins (a router sees the phone on the Wi-Fi), else the newest GPS position (`home`, a
//! zone's name or `not_home`), else the newest `not_home`. `zone.home` counts the people in it
//! (zone.rs).
//!
//! Every account gets a person once, named after it; a person deleted on purpose stays deleted.
//! A phone registered with Home Assistant's app adds its tracker to its account's person
//! (mobile_app.rs). People without an account work too, for a child with a tracker tag, say.
//!
//! Kept in `<config>/.storage/person`, in Home Assistant's layout (`data.items`). The last
//! state comes back after a restart (restore.rs) until a tracker says otherwise. WebSocket:
//! Home Assistant's `person/list`, and for admins `person/create`, `person/update` and
//! `person/delete`.

use parking_lot::Mutex;
use runewatt_api::auth::AuthStore;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::entity_id::slugify;
use runewatt_core::event::event_types::STATE_CHANGED;
use runewatt_core::registry::EntityRegistration;
use runewatt_core::storage::Store;
use runewatt_core::{EntityId, Runewatt, SetStateOptions, State};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub const STORE_KEY: &str = "person";
const DOMAIN: &str = "person";
const MAX_PEOPLE: usize = 100;
const MAX_TRACKERS: usize = 20;
const MAX_NAME: usize = 64;
const MAX_PICTURE: usize = 512;
/// How often new accounts are looked for (each gets a person).
const ACCOUNTS_EVERY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub device_trackers: Vec<String>,
    #[serde(default)]
    pub picture: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    items: Vec<Person>,
    /// Accounts that have had a person, so deleting one doesn't make it come back.
    #[serde(default)]
    made_for: Vec<String>,
}

pub struct People {
    runewatt: Runewatt,
    auth: Arc<AuthStore>,
    store: Option<Store>,
    data: Mutex<Data>,
}

impl People {
    /// Load the people, give new accounts theirs, and publish their states (the saved ones until
    /// their trackers report).
    pub fn load(runewatt: Runewatt, auth: Arc<AuthStore>, config_dir: Option<&Path>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 2, 1);
        let data = match store.as_ref().map(Store::load_or_default::<Data>) {
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                tracing::error!("couldn't read the people ({e}); starting with none");
                Data::default()
            }
            None => Data::default(),
        };
        let me = Arc::new(Self { runewatt, auth, store, data: Mutex::new(data) });
        me.follow_accounts();
        let saved = config_dir.map(crate::restore::saved).unwrap_or_default();
        for p in me.items() {
            me.publish(&p, Some(&saved));
        }
        me
    }

    pub fn items(&self) -> Vec<Person> {
        self.data.lock().items.clone()
    }

    fn save(&self, d: &Data) {
        if let Some(s) = &self.store
            && let Err(e) = s.save(d)
        {
            tracing::error!("couldn't save the people: {e}");
        }
    }

    /// Keep the people up to date as trackers move and accounts come and go.
    pub fn watch(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        let mut sub = self.runewatt.bus.subscribe(Some(STATE_CHANGED));
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(ACCOUNTS_EVERY);
            tick.tick().await;
            loop {
                tokio::select! {
                    ev = sub.recv() => {
                        let Some(ev) = ev else { break };
                        let Some(e) = ev.data.get("entity_id").and_then(Value::as_str) else { continue };
                        if !e.starts_with("device_tracker.") {
                            continue;
                        }
                        for p in me.items().into_iter().filter(|p| p.device_trackers.iter().any(|t| t == e)) {
                            runewatt_core::guard::guard("updating a person", || me.publish(&p, None));
                        }
                    }
                    _ = tick.tick() => me.follow_accounts(),
                }
            }
        })
    }

    /// Give each account without one a person (once), and unlink people whose account is gone.
    pub fn follow_accounts(&self) {
        let users = self.auth.users();
        let mut d = self.data.lock();
        let mut changed = Vec::new();
        for u in users.iter().filter(|u| u.is_active && !u.system_generated) {
            if d.made_for.contains(&u.id) {
                continue;
            }
            d.made_for.push(u.id.clone());
            if d.items.iter().any(|p| p.user_id.as_deref() == Some(&u.id)) || d.items.len() >= MAX_PEOPLE {
                continue;
            }
            let p = Person {
                id: new_id(),
                name: u.name.clone(),
                user_id: Some(u.id.clone()),
                device_trackers: vec![],
                picture: None,
            };
            tracing::info!(person = %p.name, "added a person for an account");
            d.items.push(p.clone());
            changed.push(p);
        }
        for p in &mut d.items {
            if p.user_id.as_ref().is_some_and(|uid| !users.iter().any(|u| &u.id == uid)) {
                p.user_id = None;
                changed.push(p.clone());
            }
        }
        if changed.is_empty() {
            return;
        }
        self.save(&d);
        drop(d);
        for p in changed {
            self.publish(&p, None);
        }
    }

    fn entity(&self, p: &Person) -> Option<EntityId> {
        let reg = EntityRegistration {
            domain: DOMAIN.into(),
            platform: DOMAIN.into(),
            unique_id: p.id.clone(),
            suggested_object_id: Some(slugify(&p.name)),
            original_name: Some(p.name.clone()),
            original_icon: Some("mdi:account".into()),
            ..Default::default()
        };
        self.runewatt.register_entity(reg).map(|e| e.entity_id).map_err(|e| tracing::warn!("person: {e}")).ok()
    }

    /// The person's entity id, if it has one yet.
    pub fn entity_id(&self, p: &Person) -> Option<EntityId> {
        self.runewatt.registries.entities.get_entity_id(DOMAIN, DOMAIN, &p.id)
    }

    /// Work out where the person is and publish it. `saved` holds states from before a restart,
    /// used while no tracker knows.
    fn publish(&self, p: &Person, saved: Option<&HashMap<EntityId, State>>) {
        let Some(id) = self.entity(p) else { return };
        let (mut state, mut a) = whereabouts(p, |t| EntityId::new(t).ok().and_then(|e| self.runewatt.states.get(&e)));
        if state == "unknown"
            && let Some(last) =
                saved.and_then(|s| s.get(&id)).filter(|s| !matches!(s.state.as_str(), "unknown" | "unavailable"))
        {
            state = last.state.clone();
            for k in ["latitude", "longitude", "gps_accuracy", "in_zones", "source"] {
                if let Some(v) = last.attributes.get(k) {
                    a.insert(k.into(), v.clone());
                }
            }
        }
        a.insert("editable".into(), json!(true));
        a.insert("id".into(), json!(p.id));
        a.insert("device_trackers".into(), json!(p.device_trackers));
        a.insert("user_id".into(), json!(p.user_id));
        if let Some(pic) = &p.picture {
            a.insert("entity_picture".into(), json!(pic));
        }
        a.insert("friendly_name".into(), json!(p.name));
        if self.runewatt.states.get(&id).is_some_and(|s| s.state == state && s.attributes == a) {
            return;
        }
        if let Err(e) = self.runewatt.states.set(id.clone(), state, a, SetStateOptions::default()) {
            tracing::debug!(entity = %id, "couldn't set a person's state: {e}");
        }
    }

    /// A new phone's tracker joins its account's person.
    pub fn add_tracker(&self, user_id: &str, tracker: &EntityId) {
        let t = tracker.to_string();
        let mut d = self.data.lock();
        let Some(p) = d.items.iter_mut().find(|p| p.user_id.as_deref() == Some(user_id)) else { return };
        if p.device_trackers.contains(&t) || p.device_trackers.len() >= MAX_TRACKERS {
            return;
        }
        p.device_trackers.push(t);
        let p = p.clone();
        self.save(&d);
        drop(d);
        self.publish(&p, None);
    }

    /// A tracker that's gone (its phone removed) leaves everyone's list.
    pub fn drop_tracker(&self, tracker: &EntityId) {
        let t = tracker.to_string();
        let mut d = self.data.lock();
        let mut changed = Vec::new();
        for p in &mut d.items {
            if let Some(i) = p.device_trackers.iter().position(|x| x == &t) {
                p.device_trackers.remove(i);
                changed.push(p.clone());
            }
        }
        if changed.is_empty() {
            return;
        }
        self.save(&d);
        drop(d);
        for p in changed {
            self.publish(&p, None);
        }
    }

    /// `person/create` and `person/update`: check the fields and save. `id` None makes a new one.
    fn upsert(&self, id: Option<&str>, m: &Map<String, Value>) -> Result<Person, WsError> {
        let users = self.auth.users();
        let mut d = self.data.lock();
        let mut p = match id {
            Some(id) => {
                d.items.iter().find(|p| p.id == id).cloned().ok_or_else(|| WsError::not_found("No such person"))?
            }
            None => {
                if d.items.len() >= MAX_PEOPLE {
                    return Err(WsError::invalid(format!("A home can have at most {MAX_PEOPLE} people")));
                }
                Person { id: new_id(), name: String::new(), user_id: None, device_trackers: vec![], picture: None }
            }
        };
        if let Some(v) = m.get("name").or(id.is_none().then_some(&Value::Null)) {
            let name = v.as_str().map(str::trim).unwrap_or("");
            if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
                return Err(WsError::invalid(format!("A name is 1 to {MAX_NAME} characters")));
            }
            p.name = name.to_owned();
        }
        if let Some(v) = m.get("user_id") {
            p.user_id = match v {
                Value::Null => None,
                Value::String(u) if users.iter().any(|x| &x.id == u && !x.system_generated) => {
                    if d.items.iter().any(|o| o.id != p.id && o.user_id.as_deref() == Some(u)) {
                        return Err(WsError::invalid("That account already belongs to another person"));
                    }
                    Some(u.clone())
                }
                _ => return Err(WsError::invalid("No such account")),
            };
        }
        if let Some(v) = m.get("device_trackers") {
            let list = v.as_array().ok_or_else(|| WsError::invalid("device_trackers must be a list"))?;
            if list.len() > MAX_TRACKERS {
                return Err(WsError::invalid(format!("A person can have at most {MAX_TRACKERS} trackers")));
            }
            let mut out: Vec<String> = Vec::new();
            for t in list {
                let t = t.as_str().unwrap_or("");
                if EntityId::new(t).map_or(true, |e| e.domain() != "device_tracker") {
                    return Err(WsError::invalid(format!("{t:?} isn't a tracker (device_tracker.<name>)")));
                }
                if !out.iter().any(|x| x == t) {
                    out.push(t.to_owned());
                }
            }
            p.device_trackers = out;
        }
        if let Some(v) = m.get("picture") {
            p.picture = match v {
                Value::Null => None,
                Value::String(s) if s.is_empty() => None,
                Value::String(s)
                    if s.len() <= MAX_PICTURE
                        && (s.starts_with('/') && !s.starts_with("//") || s.starts_with("https://")) =>
                {
                    Some(s.clone())
                }
                _ => return Err(WsError::invalid("picture is a path on this server (/...) or an https address")),
            };
        }
        match d.items.iter_mut().find(|o| o.id == p.id) {
            Some(o) => *o = p.clone(),
            None => d.items.push(p.clone()),
        }
        if let Some(u) = &p.user_id
            && !d.made_for.contains(u)
        {
            d.made_for.push(u.clone());
        }
        self.save(&d);
        drop(d);
        self.publish(&p, None);
        Ok(p)
    }

    fn delete(&self, id: &str) -> Result<(), WsError> {
        let mut d = self.data.lock();
        let i = d.items.iter().position(|p| p.id == id).ok_or_else(|| WsError::not_found("No such person"))?;
        let p = d.items.remove(i);
        self.save(&d);
        drop(d);
        if let Some(e) = self.entity_id(&p) {
            let _ = self.runewatt.registries.entities.remove(&e);
            self.runewatt.states.remove(&e, None);
        }
        Ok(())
    }
}

fn new_id() -> String {
    hex::encode(rand::random::<[u8; 13]>())
}

/// Where a person is, from their trackers, as Home Assistant works it out: the state and the
/// location attributes (`latitude`, `longitude`, `gps_accuracy`, `source`).
fn whereabouts(p: &Person, get: impl Fn(&str) -> Option<Arc<State>>) -> (String, Map<String, Value>) {
    let mut gps: Option<Arc<State>> = None;
    let mut home: Option<Arc<State>> = None;
    let mut away: Option<Arc<State>> = None;
    for t in &p.device_trackers {
        let Some(s) = get(t) else { continue };
        let slot = if s.attributes.get("source_type").and_then(Value::as_str) == Some("gps") {
            &mut gps
        } else if s.state == "home" {
            &mut home
        } else if s.state == "not_home" {
            &mut away
        } else {
            continue;
        };
        if matches!(s.state.as_str(), "unknown" | "unavailable") {
            continue;
        }
        if slot.as_ref().is_none_or(|o| s.last_updated > o.last_updated) {
            *slot = Some(s);
        }
    }
    let mut a = Map::new();
    let Some(latest) = home.or(gps).or(away) else { return ("unknown".into(), a) };
    for k in ["latitude", "longitude", "gps_accuracy", "in_zones"] {
        if let Some(v) = latest.attributes.get(k) {
            a.insert(k.into(), v.clone());
        }
    }
    a.insert("source".into(), json!(latest.entity_id.to_string()));
    (latest.state.clone(), a)
}

pub struct PeopleExt(pub Arc<People>);

impl WsExtension for PeopleExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let fields = json!({
            "name": {"type": "string"}, "user_id": {"type": ["string", "null"]},
            "device_trackers": {"type": "array", "items": {"type": "string"}}, "picture": {"type": ["string", "null"]},
        });
        let mut update = fields.clone();
        update["person_id"] = json!({"type": "string"});
        vec![
            WsCommandSpec::new("person/list", Need::StatesRead, "The people in the home and their trackers"),
            WsCommandSpec::new("person/create", Need::Admin, "Add a person")
                .params(json!({"type": "object", "required": ["name"], "properties": fields})),
            WsCommandSpec::new("person/update", Need::Admin, "Change a person's name, account, trackers or picture")
                .params(json!({"type": "object", "required": ["person_id"], "properties": update})),
            WsCommandSpec::new("person/delete", Need::Admin, "Remove a person").params(
                json!({"type": "object", "required": ["person_id"], "properties": {"person_id": {"type": "string"}}}),
            ),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let people = self.0.clone();
        let fields = |req: &WsRequest| req.msg.as_object().cloned().unwrap_or_default();
        match ty {
            "person/list" => Some(Box::pin(async move {
                if req.scopes.is_share() {
                    return Ok(json!({"storage": [], "config": []}));
                }
                people.follow_accounts();
                // Each person, with their account and trackers, only for a token that may
                // read the person: a wall display's lights-only token learns nobody.
                let mut items = people.items();
                if !req.scopes.reads_all_entities() {
                    items.retain(|p| people.entity_id(p).is_some_and(|e| req.scopes.can_read_entity(e.as_str())));
                }
                Ok(json!({"storage": items, "config": []}))
            })),
            "person/create" => Some(Box::pin(async move {
                let m = fields(&req);
                Ok(json!(people.upsert(None, &m)?))
            })),
            "person/update" => Some(Box::pin(async move {
                let m = fields(&req);
                let id = req.str("person_id").ok_or_else(|| WsError::invalid("person_id is required"))?;
                Ok(json!(people.upsert(Some(id), &m)?))
            })),
            "person/delete" => Some(Box::pin(async move {
                let id = req.str("person_id").ok_or_else(|| WsError::invalid("person_id is required"))?;
                people.delete(id)?;
                Ok(Value::Null)
            })),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration as Ago, Utc};

    fn tracker(id: &str, state: &str, gps: bool, mins_ago: i64) -> Arc<State> {
        let t = Utc::now() - Ago::minutes(mins_ago);
        let mut a = Map::new();
        if gps {
            a.insert("source_type".into(), json!("gps"));
            a.insert("latitude".into(), json!(52.0));
            a.insert("longitude".into(), json!(4.0));
            a.insert("gps_accuracy".into(), json!(12));
        } else {
            a.insert("source_type".into(), json!("router"));
        }
        Arc::new(State {
            entity_id: EntityId::new(id).unwrap(),
            state: state.into(),
            attributes: a,
            last_changed: t,
            last_reported: t,
            last_updated: t,
            context: Default::default(),
        })
    }

    fn person(trackers: &[&str]) -> Person {
        Person {
            id: "p".into(),
            name: "Ann".into(),
            user_id: None,
            device_trackers: trackers.iter().map(|&s| s.to_owned()).collect(),
            picture: None,
        }
    }

    #[test]
    fn a_person_is_where_their_trackers_say_as_home_assistant_works_it_out() {
        let states: HashMap<&str, Arc<State>> = [
            ("device_tracker.phone", tracker("device_tracker.phone", "not_home", true, 1)),
            ("device_tracker.router", tracker("device_tracker.router", "home", false, 30)),
            ("device_tracker.watch", tracker("device_tracker.watch", "work", true, 5)),
            ("device_tracker.old_router", tracker("device_tracker.old_router", "not_home", false, 0)),
            ("device_tracker.broken", tracker("device_tracker.broken", "unavailable", true, 0)),
        ]
        .into_iter()
        .collect();
        let get = |t: &str| states.get(t).cloned();
        let at = |ts: &[&str]| whereabouts(&person(ts), get);

        assert_eq!(at(&[]).0, "unknown");
        assert_eq!(at(&["device_tracker.missing", "device_tracker.broken"]).0, "unknown");
        // The router seeing the phone on the Wi-Fi wins over a newer GPS fix.
        assert_eq!(at(&["device_tracker.phone", "device_tracker.router"]).0, "home");
        // The newest GPS position, with its coordinates and where it came from.
        let (s, a) = at(&["device_tracker.watch", "device_tracker.phone", "device_tracker.broken"]);
        assert_eq!(s, "not_home");
        assert_eq!((a["source"].as_str(), a["gps_accuracy"].as_i64()), (Some("device_tracker.phone"), Some(12)));
        // GPS over a router saying not_home.
        assert_eq!(at(&["device_tracker.old_router", "device_tracker.watch"]).0, "work");
        assert_eq!(at(&["device_tracker.old_router"]).0, "not_home");
    }
}
