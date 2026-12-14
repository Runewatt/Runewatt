//! Zones (`zone.*`): places people can be, for zone triggers and conditions.
//!
//! `zone.home` is where the house is. Its latitude, longitude and radius come from Settings
//! (General: Latitude, Longitude, Home radius) and follow changes there. Other zones (work, a
//! school, a gym) are made in Settings › Zones and kept in `<config>/.storage/zone`, in the
//! compatible layout (`data.items`). WebSocket: the compatible `zone/list`, and for admins
//! `zone/create`, `zone/update` and `zone/delete` (docs/people.md, Zones).
//!
//! Each zone's state is how many people (`person.*`) are in it, and
//! `persons` lists them. A phone or tracker inside a zone that isn't passive reports the zone's
//! name as its state (mobile_app.rs, plugins/tracker_location.rs), and so does its person
//! (person.rs). Zones can also come from plugins: any `zone.*` entity with `latitude`,
//! `longitude` and `radius` works in automations.

use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_automation::eval::in_zone;
use runewatt_core::entity_id::slugify;
use runewatt_core::event::event_types::{CORE_CONFIG_UPDATED, STATE_CHANGED};
use runewatt_core::registry::EntityRegistration;
use runewatt_core::storage::Store;
use runewatt_core::{EntityId, Runewatt, SetStateOptions, State};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::Arc;

pub const HOME_ZONE: &str = "zone.home";
pub const STORE_KEY: &str = "zone";
/// The platform zones made in Settings › Zones are registered under.
const PLATFORM: &str = "zone";
const MAX_ZONES: usize = 100;
const MAX_NAME: usize = 64;
const MAX_ICON: usize = 64;
/// Radius bounds, in meters.
const MIN_RADIUS: f64 = 1.0;
const MAX_RADIUS: f64 = 100_000.0;
const DEFAULT_RADIUS: f64 = 100.0;

/// A zone made in Settings › Zones (or with `zone/create`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default = "default_radius")]
    pub radius: f64,
    /// Used in automations only: trackers inside never take its name.
    #[serde(default)]
    pub passive: bool,
}

fn default_radius() -> f64 {
    DEFAULT_RADIUS
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    items: Vec<Zone>,
}

pub struct Zones {
    runewatt: Runewatt,
    store: Option<Store>,
    data: Mutex<Data>,
}

fn people_in(h: &Runewatt, zone_id: &str, zone: &State) -> Vec<String> {
    let mut v: Vec<String> = h
        .states
        .all_in_domain("person")
        .into_iter()
        .filter(|s| in_zone(s, zone_id, Some(zone)))
        .map(|s| s.entity_id.to_string())
        .collect();
    v.sort();
    v
}

/// Set `id`'s state: its attributes `a`, and the people in it counted against them (the
/// coordinates may just have changed).
fn set_zone(h: &Runewatt, id: &EntityId, mut a: Map<String, Value>) {
    let now = runewatt_core::time::now();
    let zone = State {
        entity_id: id.clone(),
        state: "0".into(),
        attributes: a.clone(),
        last_changed: now,
        last_reported: now,
        last_updated: now,
        context: Default::default(),
    };
    let people = people_in(h, id.as_str(), &zone);
    let count = people.len().to_string();
    a.insert("persons".into(), json!(people));
    if h.states.get(id).is_some_and(|s| s.state == count && s.attributes == a) {
        return;
    }
    let _ = h.states.set(id.clone(), &count, a, SetStateOptions::default());
}

fn publish_home(h: &Runewatt) {
    let Ok(id) = EntityId::new(HOME_ZONE) else { return };
    if h.registries.entities.get_entity_id("zone", "runewatt", "home").as_ref() != Some(&id) {
        return;
    }
    let (lat, lon, radius, name) = {
        let c = h.config.read();
        (c.latitude, c.longitude, c.radius.max(0), c.location_name.clone())
    };
    let mut a = Map::new();
    a.insert("latitude".into(), json!(lat));
    a.insert("longitude".into(), json!(lon));
    a.insert("radius".into(), json!(radius));
    a.insert("passive".into(), json!(false));
    a.insert("editable".into(), json!(false));
    a.insert("icon".into(), json!("mdi:home"));
    a.insert("friendly_name".into(), json!(if name.trim().is_empty() { "Home".to_owned() } else { name }));
    set_zone(h, &id, a);
}

/// Register `zone.home`. False if it couldn't have that id.
fn register_home(h: &Runewatt) -> bool {
    let reg = EntityRegistration {
        domain: "zone".into(),
        platform: "runewatt".into(),
        unique_id: "home".into(),
        suggested_object_id: Some("home".into()),
        original_name: Some("Home".into()),
        original_icon: Some("mdi:home".into()),
        exclusive_id: true,
        ..Default::default()
    };
    match h.register_entity(reg) {
        Ok(e) if e.entity_id.as_str() == HOME_ZONE => true,
        Ok(e) => {
            tracing::warn!(entity = %e.entity_id, "the home zone didn't get {HOME_ZONE}; zone triggers on it won't work");
            false
        }
        Err(e) => {
            tracing::warn!("couldn't create {HOME_ZONE}: {e}");
            false
        }
    }
}

impl Zones {
    /// Load the zones, create `zone.home` and each zone's entity, and publish their states.
    pub fn load(runewatt: Runewatt, config_dir: Option<&Path>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let data = match store.as_ref().map(Store::load_or_default::<Data>) {
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                tracing::error!("couldn't read the zones ({e}); starting with none");
                Data::default()
            }
            None => Data::default(),
        };
        register_home(&runewatt);
        let me = Arc::new(Self { runewatt, store, data: Mutex::new(data) });
        me.publish_all();
        me
    }

    pub fn items(&self) -> Vec<Zone> {
        self.data.lock().items.clone()
    }

    fn save(&self, d: &Data) {
        if let Some(s) = &self.store
            && let Err(e) = s.save(d)
        {
            tracing::error!("couldn't save the zones: {e}");
        }
    }

    fn entity(&self, z: &Zone) -> Option<EntityId> {
        let reg = EntityRegistration {
            domain: "zone".into(),
            platform: PLATFORM.into(),
            unique_id: z.id.clone(),
            suggested_object_id: Some(slugify(&z.name)),
            original_name: Some(z.name.clone()),
            original_icon: Some(z.icon.clone().unwrap_or_else(|| "mdi:map-marker".into())),
            ..Default::default()
        };
        self.runewatt.register_entity(reg).map(|e| e.entity_id).map_err(|e| tracing::warn!("zone: {e}")).ok()
    }

    /// The zone's entity id, if it has one yet.
    pub fn entity_id(&self, z: &Zone) -> Option<EntityId> {
        self.runewatt.registries.entities.get_entity_id("zone", PLATFORM, &z.id)
    }

    fn publish(&self, z: &Zone) {
        let Some(id) = self.entity(z) else { return };
        let mut a = Map::new();
        a.insert("latitude".into(), json!(z.latitude));
        a.insert("longitude".into(), json!(z.longitude));
        a.insert("radius".into(), json!(z.radius));
        a.insert("passive".into(), json!(z.passive));
        a.insert("editable".into(), json!(true));
        a.insert("id".into(), json!(z.id));
        if let Some(icon) = &z.icon {
            a.insert("icon".into(), json!(icon));
        }
        a.insert("friendly_name".into(), json!(z.name));
        set_zone(&self.runewatt, &id, a);
    }

    /// Every zone's state again (people moved, or the house did).
    pub fn publish_all(&self) {
        publish_home(&self.runewatt);
        for z in self.items() {
            self.publish(&z);
        }
    }

    /// Recount as people move and the house's settings change. Needs a Tokio runtime.
    pub fn watch(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        let mut sub = self.runewatt.bus.subscribe(None);
        tokio::spawn(async move {
            while let Some(ev) = sub.recv().await {
                let person = ev.event_type == STATE_CHANGED
                    && ev.data.get("entity_id").and_then(Value::as_str).is_some_and(|e| e.starts_with("person."));
                if person || ev.event_type == CORE_CONFIG_UPDATED {
                    runewatt_core::guard::guard("updating the zones", || me.publish_all());
                }
            }
        })
    }

    /// `zone/create` and `zone/update`: check the fields and save. `id` None makes a new one.
    fn upsert(&self, id: Option<&str>, m: &Map<String, Value>) -> Result<Zone, WsError> {
        let mut d = self.data.lock();
        let mut z = match id {
            Some(id) => {
                d.items.iter().find(|z| z.id == id).cloned().ok_or_else(|| WsError::not_found("No such zone"))?
            }
            None => {
                if d.items.len() >= MAX_ZONES {
                    return Err(WsError::invalid(format!("A home can have at most {MAX_ZONES} zones")));
                }
                for k in ["latitude", "longitude"] {
                    if !m.contains_key(k) {
                        return Err(WsError::invalid(format!("{k} is required")));
                    }
                }
                Zone {
                    id: new_id(),
                    name: String::new(),
                    icon: None,
                    latitude: 0.0,
                    longitude: 0.0,
                    radius: DEFAULT_RADIUS,
                    passive: false,
                }
            }
        };
        if let Some(v) = m.get("name").or(id.is_none().then_some(&Value::Null)) {
            let name = v.as_str().map(str::trim).unwrap_or("");
            if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
                return Err(WsError::invalid(format!("A name is 1 to {MAX_NAME} characters")));
            }
            // A tracker in the zone takes its name as its state, which these already mean.
            if ["home", "not_home", "unknown", "unavailable"].iter().any(|r| name.eq_ignore_ascii_case(r)) {
                return Err(WsError::invalid(format!("{name:?} is taken: the home zone is set in Settings › General")));
            }
            if d.items.iter().any(|o| o.id != z.id && o.name.eq_ignore_ascii_case(name)) {
                return Err(WsError::invalid("Another zone has that name"));
            }
            z.name = name.to_owned();
        }
        let number = |k: &str, lo: f64, hi: f64| -> Result<Option<f64>, WsError> {
            match m.get(k) {
                None => Ok(None),
                Some(v) => v
                    .as_f64()
                    .filter(|n| n.is_finite() && (lo..=hi).contains(n))
                    .map(Some)
                    .ok_or_else(|| WsError::invalid(format!("{k} is a number from {lo} to {hi}"))),
            }
        };
        if let Some(n) = number("latitude", -90.0, 90.0)? {
            z.latitude = n;
        }
        if let Some(n) = number("longitude", -180.0, 180.0)? {
            z.longitude = n;
        }
        if let Some(n) = number("radius", MIN_RADIUS, MAX_RADIUS)? {
            z.radius = n;
        }
        if let Some(v) = m.get("passive") {
            z.passive = v.as_bool().ok_or_else(|| WsError::invalid("passive is true or false"))?;
        }
        if let Some(v) = m.get("icon") {
            z.icon = match v {
                Value::Null => None,
                Value::String(s) if s.is_empty() => None,
                Value::String(s) if valid_icon(s) => Some(s.clone()),
                _ => return Err(WsError::invalid("icon is like mdi:briefcase")),
            };
        }
        match d.items.iter_mut().find(|o| o.id == z.id) {
            Some(o) => *o = z.clone(),
            None => d.items.push(z.clone()),
        }
        self.save(&d);
        drop(d);
        self.publish(&z);
        Ok(z)
    }

    fn delete(&self, id: &str) -> Result<(), WsError> {
        let mut d = self.data.lock();
        let i = d.items.iter().position(|z| z.id == id).ok_or_else(|| WsError::not_found("No such zone"))?;
        let z = d.items.remove(i);
        self.save(&d);
        drop(d);
        if let Some(e) = self.entity_id(&z) {
            let _ = self.runewatt.registries.entities.remove(&e);
            self.runewatt.states.remove(&e, None);
        }
        Ok(())
    }
}

/// `mdi:` and a name of lowercase letters, digits and dashes.
fn valid_icon(s: &str) -> bool {
    s.len() <= MAX_ICON
        && s.split_once(':').is_some_and(|(set, name)| {
            !set.is_empty()
                && set.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                && !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

fn new_id() -> String {
    hex::encode(rand::random::<[u8; 13]>())
}

pub struct ZonesExt(pub Arc<Zones>);

impl WsExtension for ZonesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let fields = json!({
            "name": {"type": "string", "maxLength": MAX_NAME},
            "icon": {"type": ["string", "null"], "maxLength": MAX_ICON},
            "latitude": {"type": "number", "minimum": -90, "maximum": 90},
            "longitude": {"type": "number", "minimum": -180, "maximum": 180},
            "radius": {"type": "number", "minimum": MIN_RADIUS, "maximum": MAX_RADIUS, "description": "Meters (default 100)"},
            "passive": {"type": "boolean", "description": "Only for automations: trackers inside don't take its name"},
        });
        let mut update = fields.clone();
        update["zone_id"] = json!({"type": "string"});
        vec![
            WsCommandSpec::new("zone/list", Need::StatesRead, "The zones made in Settings › Zones (not zone.home)"),
            WsCommandSpec::new("zone/create", Need::Admin, "Add a zone")
                .params(json!({"type": "object", "required": ["name", "latitude", "longitude"], "properties": fields})),
            WsCommandSpec::new("zone/update", Need::Admin, "Change a zone")
                .params(json!({"type": "object", "required": ["zone_id"], "properties": update})),
            WsCommandSpec::new("zone/delete", Need::Admin, "Remove a zone").params(
                json!({"type": "object", "required": ["zone_id"], "properties": {"zone_id": {"type": "string"}}}),
            ),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let zones = self.0.clone();
        let fields = |req: &WsRequest| req.msg.as_object().cloned().unwrap_or_default();
        match ty {
            "zone/list" => Some(Box::pin(async move {
                if req.scopes.is_share() {
                    return Ok(json!([]));
                }
                // Only zones the token may read: a lights-only token learns no places.
                let mut items = zones.items();
                if !req.scopes.reads_all_entities() {
                    items.retain(|z| zones.entity_id(z).is_some_and(|e| req.scopes.can_read_entity(e.as_str())));
                }
                Ok(json!(items))
            })),
            "zone/create" => Some(Box::pin(async move {
                let m = fields(&req);
                Ok(json!(zones.upsert(None, &m)?))
            })),
            "zone/update" => Some(Box::pin(async move {
                let m = fields(&req);
                let id = req.str("zone_id").ok_or_else(|| WsError::invalid("zone_id is required"))?;
                Ok(json!(zones.upsert(Some(id), &m)?))
            })),
            "zone/delete" => Some(Box::pin(async move {
                let id = req.str("zone_id").ok_or_else(|| WsError::invalid("zone_id is required"))?;
                zones.delete(id)?;
                Ok(Value::Null)
            })),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(h: &Runewatt, e: &str, s: &str, a: Value) {
        h.states
            .set(EntityId::new(e).unwrap(), s, a.as_object().cloned().unwrap(), SetStateOptions::default())
            .unwrap();
    }

    async fn until(h: &Runewatt, id: &str, state: &str) {
        for _ in 0..100 {
            if h.states.get_str(id).is_some_and(|z| z.state == state) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[tokio::test]
    async fn the_home_zone_follows_settings_and_counts_people() {
        let h = Runewatt::new_in_memory();
        {
            let mut c = h.config.write();
            c.latitude = 52.37;
            c.longitude = 4.90;
            c.radius = 150;
        }
        let zones = Zones::load(h.clone(), None);
        let task = zones.watch();
        let z = h.states.get_str(HOME_ZONE).unwrap();
        assert_eq!((z.state.as_str(), z.attributes["radius"].as_i64()), ("0", Some(150)));
        set(&h, "person.ann", "home", json!({}));
        set(&h, "person.bob", "not_home", json!({"latitude": 52.3705, "longitude": 4.9, "gps_accuracy": 5}));
        until(&h, HOME_ZONE, "2").await;
        let z = h.states.get_str(HOME_ZONE).unwrap();
        assert_eq!(z.state, "2");
        assert_eq!(z.attributes["persons"], json!(["person.ann", "person.bob"]));
        // Moving the house: Bob's coordinates are now far away.
        h.config.write().latitude = 51.0;
        h.bus.fire(CORE_CONFIG_UPDATED, json!({}), Default::default());
        until(&h, HOME_ZONE, "1").await;
        assert_eq!(h.states.get_str(HOME_ZONE).unwrap().attributes["latitude"], json!(51.0));
        assert_eq!(h.states.get_str(HOME_ZONE).unwrap().state, "1");
        task.abort();
    }

    #[tokio::test]
    async fn zones_are_made_counted_changed_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let h = Runewatt::new_in_memory();
        let zones = Zones::load(h.clone(), Some(dir.path()));
        let task = zones.watch();
        let work = zones
            .upsert(
                None,
                &obj(
                    json!({"name": "Work", "latitude": 52.0, "longitude": 4.0, "radius": 200, "icon": "mdi:briefcase"}),
                ),
            )
            .unwrap();
        let id = zones.entity_id(&work).unwrap();
        assert_eq!(id.as_str(), "zone.work");
        let s = h.states.get(&id).unwrap();
        assert_eq!(s.state, "0");
        assert_eq!(s.attributes["friendly_name"], "Work");
        assert_eq!(s.attributes["radius"], json!(200.0));
        assert_eq!(s.attributes["icon"], "mdi:briefcase");
        assert_eq!(s.attributes["editable"], true);

        // One by GPS, one by the zone's name as their state (from a tracker), one elsewhere.
        set(&h, "person.ann", "not_home", json!({"latitude": 52.0005, "longitude": 4.0, "gps_accuracy": 10}));
        set(&h, "person.bob", "Work", json!({}));
        set(&h, "person.cy", "home", json!({}));
        until(&h, "zone.work", "2").await;
        assert_eq!(h.states.get(&id).unwrap().attributes["persons"], json!(["person.ann", "person.bob"]));

        // Moved away from Ann: she's no longer counted. The entity keeps its id when renamed, so
        // Bob's "Work" still names it.
        zones.upsert(Some(&work.id), &obj(json!({"latitude": 53.0, "name": "Office"}))).unwrap();
        let s = h.states.get(&id).unwrap();
        assert_eq!((s.state.as_str(), s.attributes["friendly_name"].as_str()), ("1", Some("Office")));
        assert_eq!(s.attributes["persons"], json!(["person.bob"]));
        assert_eq!(s.attributes["latitude"], json!(53.0));

        // Kept across a restart.
        let again = Zones::load(Runewatt::new_in_memory(), Some(dir.path()));
        assert_eq!(again.items().len(), 1);
        assert_eq!(again.items()[0].name, "Office");

        zones.delete(&work.id).unwrap();
        assert!(h.states.get(&id).is_none());
        assert!(zones.items().is_empty());
        task.abort();
    }

    #[test]
    fn zone_fields_are_checked() {
        let h = Runewatt::new_in_memory();
        let zones = Zones::load(h, None);
        let bad = [
            json!({"latitude": 1.0, "longitude": 1.0}),
            json!({"name": "", "latitude": 1.0, "longitude": 1.0}),
            json!({"name": "x".repeat(MAX_NAME + 1), "latitude": 1.0, "longitude": 1.0}),
            json!({"name": "Home", "latitude": 1.0, "longitude": 1.0}),
            json!({"name": "Gym", "longitude": 1.0}),
            json!({"name": "Gym", "latitude": 91.0, "longitude": 1.0}),
            json!({"name": "Gym", "latitude": 1.0, "longitude": -181.0}),
            json!({"name": "Gym", "latitude": 1.0, "longitude": 1.0, "radius": 0}),
            json!({"name": "Gym", "latitude": 1.0, "longitude": 1.0, "radius": 100_001}),
            json!({"name": "Gym", "latitude": 1.0, "longitude": 1.0, "radius": "big"}),
            json!({"name": "Gym", "latitude": 1.0, "longitude": 1.0, "passive": "yes"}),
            json!({"name": "Gym", "latitude": 1.0, "longitude": 1.0, "icon": "<script>"}),
        ];
        for m in bad {
            assert!(zones.upsert(None, &obj(m.clone())).is_err(), "{m}");
        }
        let gym = zones.upsert(None, &obj(json!({"name": " Gym ", "latitude": 1.0, "longitude": 1.0}))).unwrap();
        assert_eq!((gym.name.as_str(), gym.radius, gym.passive), ("Gym", DEFAULT_RADIUS, false));
        assert!(zones.upsert(None, &obj(json!({"name": "gym", "latitude": 2.0, "longitude": 2.0}))).is_err(), "taken");
        assert!(zones.upsert(Some("nope"), &obj(json!({"name": "X"}))).is_err());
        assert!(zones.delete("nope").is_err());
    }
}
