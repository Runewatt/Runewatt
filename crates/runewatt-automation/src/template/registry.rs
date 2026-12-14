//! Template functions for areas, floors, labels and devices: `area_name`, `area_entities`,
//! `floor_areas`, `label_entities`, `device_attr` and the rest of HA's set.
//!
//! They show only what the reader may know about, the way the registry commands do for a limited
//! token: entities it can read, and the devices, areas, floors and labels one of those is on, in
//! or has, unless it sees the whole registry. Naming an entity it can't read is an error, like
//! `states()`; anything else it can't see looks like it doesn't exist.

use super::{CanRead, Reader, charged, denied, json_to_mv};
use minijinja::{Environment, Error, State as JState, Value as MV};
use runewatt_core::EntityId;
use runewatt_core::registry::{AreaEntry, DeviceEntry, EntityEntry, FloorEntry, LabelEntry, Registries};
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

/// The function names, for [`super::references`]: which entities they reach is only known when
/// they run.
pub(super) const FUNCTIONS: &[&str] = &[
    "area_id",
    "area_name",
    "area_entities",
    "area_devices",
    "areas",
    "floor_id",
    "floor_name",
    "floor_areas",
    "floor_entities",
    "floors",
    "labels",
    "label_id",
    "label_name",
    "label_areas",
    "label_devices",
    "label_entities",
    "device_entities",
    "device_id",
    "device_attr",
    "is_device_attr",
];

/// The registries a reader looks things up in.
pub(super) struct View {
    registries: Registries,
    /// It may know every device, area, floor and label (`registry:read`, or it reads every
    /// entity), not only those its entities are on, in or have.
    sees_all: bool,
    snap: OnceLock<Snap>,
}

impl View {
    pub(super) fn new(registries: Registries, sees_all: bool) -> Self {
        Self { registries, sees_all, snap: OnceLock::new() }
    }
}

/// What one render may see, gathered the first time it asks.
struct Snap {
    entities: Vec<EntityEntry>,
    devices: Vec<DeviceEntry>,
    areas: Vec<AreaEntry>,
    floors: Vec<FloorEntry>,
    labels: Vec<LabelEntry>,
}

static EMPTY: Snap =
    Snap { entities: Vec::new(), devices: Vec::new(), areas: Vec::new(), floors: Vec::new(), labels: Vec::new() };

/// Names match whatever their case.
fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl Snap {
    fn build(reg: &Registries, sees_all: bool, can_read: &CanRead) -> Snap {
        let entities: Vec<EntityEntry> =
            reg.entities.list().into_iter().filter(|e| can_read(e.entity_id.as_str())).collect();
        let mut devices = reg.devices.list();
        let mut areas = reg.areas.list();
        let mut floors = reg.floors.list();
        let mut labels = reg.labels.list();
        if !sees_all {
            let device_ids: BTreeSet<String> = entities.iter().filter_map(|e| e.device_id.clone()).collect();
            devices
                .retain(|d| device_ids.contains(&d.id) || d.former_ids.iter().any(|f| device_ids.contains(f.as_str())));
            let area_ids: BTreeSet<String> = entities.iter().filter_map(|e| reg.area_of(e, &devices)).collect();
            areas.retain(|a| area_ids.contains(&a.area_id));
            let floor_ids: BTreeSet<&str> = areas.iter().filter_map(|a| a.floor_id.as_deref()).collect();
            floors.retain(|f| floor_ids.contains(f.floor_id.as_str()));
            let label_ids: BTreeSet<&str> = entities
                .iter()
                .flat_map(|e| &e.labels)
                .chain(devices.iter().flat_map(|d| &d.labels))
                .chain(areas.iter().flat_map(|a| &a.labels))
                .map(String::as_str)
                .collect();
            labels.retain(|l| label_ids.contains(l.label_id.as_str()));
        }
        Snap { entities, devices, areas, floors, labels }
    }

    fn entity(&self, id: &str) -> Option<&EntityEntry> {
        self.entities.iter().find(|e| e.entity_id.as_str() == id)
    }

    /// By its id, or the id of a device joined into it.
    fn device(&self, id: &str) -> Option<&DeviceEntry> {
        let id = id.trim();
        self.devices
            .iter()
            .find(|d| d.id == id)
            .or_else(|| self.devices.iter().find(|d| d.former_ids.iter().any(|f| f == id)))
    }

    fn device_by_name(&self, name: &str) -> Option<&DeviceEntry> {
        self.devices.iter().find(|d| d.name_by_user.as_deref().or(d.name.as_deref()).is_some_and(|n| same(n, name)))
    }

    fn area_by_id(&self, id: &str) -> Option<&AreaEntry> {
        self.areas.iter().find(|a| a.area_id == id)
    }

    /// By its id or its name.
    fn area(&self, x: &str) -> Option<&AreaEntry> {
        self.area_by_id(x.trim()).or_else(|| self.areas.iter().find(|a| same(&a.name, x)))
    }

    fn floor_by_id(&self, id: &str) -> Option<&FloorEntry> {
        self.floors.iter().find(|f| f.floor_id == id)
    }

    /// By its id, its name or one of its other names.
    fn floor(&self, x: &str) -> Option<&FloorEntry> {
        self.floor_by_id(x.trim())
            .or_else(|| self.floors.iter().find(|f| same(&f.name, x) || f.aliases.iter().any(|a| same(a, x))))
    }

    fn label_by_id(&self, id: &str) -> Option<&LabelEntry> {
        self.labels.iter().find(|l| l.label_id == id)
    }

    /// By its id or its name.
    fn label(&self, x: &str) -> Option<&LabelEntry> {
        self.label_by_id(x.trim()).or_else(|| self.labels.iter().find(|l| same(&l.name, x)))
    }

    /// An entity's area: its own, else its device's.
    fn area_of(&self, e: &EntityEntry) -> Option<&AreaEntry> {
        match &e.area_id {
            Some(a) => self.area_by_id(a),
            None => e
                .device_id
                .as_deref()
                .and_then(|d| self.device(d))
                .and_then(|d| d.area_id.as_deref())
                .and_then(|a| self.area_by_id(a)),
        }
    }

    fn area_entities(&self, area: &str) -> Vec<String> {
        self.entities
            .iter()
            .filter(|e| self.area_of(e).is_some_and(|a| a.area_id == area))
            .map(|e| e.entity_id.to_string())
            .collect()
    }

    /// The labels on something, as far as the reader may know them.
    fn known_labels(&self, ids: &[String]) -> Vec<String> {
        ids.iter().filter(|l| self.label_by_id(l).is_some()).cloned().collect()
    }
}

impl Reader {
    fn snap(&self) -> &Snap {
        match &self.registry {
            Some(v) => v.snap.get_or_init(|| Snap::build(&v.registries, v.sees_all, &self.can_read)),
            None => &EMPTY,
        }
    }

    /// `x` as an entity the reader may read. An entity id it may not read is an error (as with
    /// `states()`); anything else that isn't a readable, registered entity is `None`.
    fn entity_named<'a>(&'a self, x: &str) -> Result<Option<&'a EntityEntry>, Error> {
        let id = x.trim().to_lowercase();
        if EntityId::new(&id).is_err() {
            return Ok(None);
        }
        if !(self.can_read)(&id) {
            return Err(denied(&id));
        }
        Ok(self.snap().entity(&id))
    }

    /// The area `x` names: an area (id or name), or the area of a device or an entity.
    fn area_for(&self, x: &str) -> Result<Option<&AreaEntry>, Error> {
        let s = self.snap();
        if let Some(a) = s.area(x) {
            return Ok(Some(a));
        }
        if let Some(d) = s.device(x) {
            return Ok(d.area_id.as_deref().and_then(|a| s.area_by_id(a)));
        }
        Ok(self.entity_named(x)?.and_then(|e| s.area_of(e)))
    }

    /// The floor `x` names: a floor (id, name or other name), or the floor of an area, a device
    /// or an entity.
    fn floor_for(&self, x: &str) -> Result<Option<&FloorEntry>, Error> {
        let s = self.snap();
        if let Some(f) = s.floor(x) {
            return Ok(Some(f));
        }
        Ok(self.area_for(x)?.and_then(|a| a.floor_id.as_deref()).and_then(|f| s.floor_by_id(f)))
    }

    /// The device `x` names: a device id, or an entity's device.
    fn device_for(&self, x: &str) -> Result<Option<&DeviceEntry>, Error> {
        let s = self.snap();
        if let Some(d) = s.device(x) {
            return Ok(Some(d));
        }
        Ok(self.entity_named(x)?.and_then(|e| e.device_id.as_deref()).and_then(|d| s.device(d)))
    }

    fn device_attr(&self, x: &str, attr: &str) -> Result<MV, Error> {
        let Some(d) = self.device_for(x)? else { return Ok(MV::from(())) };
        let v = serde_json::to_value(d).unwrap_or_default();
        Ok(v.get(attr).map(json_to_mv).unwrap_or(MV::from(())))
    }
}

fn some(s: Option<&str>) -> MV {
    s.map_or(MV::from(()), MV::from)
}

type Lookup = fn(&Reader, &str) -> Result<MV, Error>;

/// One string argument (a name or an id); anything else finds nothing.
const ONE: &[(&str, Lookup)] = &[
    ("area_id", |r, x| Ok(some(r.area_for(x)?.map(|a| a.area_id.as_str())))),
    ("area_name", |r, x| Ok(some(r.area_for(x)?.map(|a| a.name.as_str())))),
    ("area_entities", |r, x| {
        let s = r.snap();
        Ok(MV::from(s.area(x).map(|a| s.area_entities(&a.area_id)).unwrap_or_default()))
    }),
    ("area_devices", |r, x| {
        let s = r.snap();
        let Some(a) = s.area(x) else { return Ok(MV::from(Vec::<String>::new())) };
        Ok(MV::from(
            s.devices
                .iter()
                .filter(|d| d.area_id.as_ref() == Some(&a.area_id))
                .map(|d| d.id.clone())
                .collect::<Vec<_>>(),
        ))
    }),
    ("floor_id", |r, x| Ok(some(r.floor_for(x)?.map(|f| f.floor_id.as_str())))),
    ("floor_name", |r, x| Ok(some(r.floor_for(x)?.map(|f| f.name.as_str())))),
    ("floor_areas", |r, x| {
        let s = r.snap();
        let Some(f) = s.floor(x) else { return Ok(MV::from(Vec::<String>::new())) };
        Ok(MV::from(
            s.areas
                .iter()
                .filter(|a| a.floor_id.as_ref() == Some(&f.floor_id))
                .map(|a| a.area_id.clone())
                .collect::<Vec<_>>(),
        ))
    }),
    ("floor_entities", |r, x| {
        let s = r.snap();
        let Some(f) = s.floor(x) else { return Ok(MV::from(Vec::<String>::new())) };
        Ok(MV::from(
            s.entities
                .iter()
                .filter(|e| s.area_of(e).is_some_and(|a| a.floor_id.as_ref() == Some(&f.floor_id)))
                .map(|e| e.entity_id.to_string())
                .collect::<Vec<_>>(),
        ))
    }),
    ("label_id", |r, x| Ok(some(r.snap().label(x).map(|l| l.label_id.as_str())))),
    ("label_name", |r, x| Ok(some(r.snap().label(x).map(|l| l.name.as_str())))),
    ("label_areas", |r, x| {
        let s = r.snap();
        let Some(l) = s.label(x) else { return Ok(MV::from(Vec::<String>::new())) };
        Ok(MV::from(
            s.areas.iter().filter(|a| a.labels.contains(&l.label_id)).map(|a| a.area_id.clone()).collect::<Vec<_>>(),
        ))
    }),
    ("label_devices", |r, x| {
        let s = r.snap();
        let Some(l) = s.label(x) else { return Ok(MV::from(Vec::<String>::new())) };
        Ok(MV::from(
            s.devices.iter().filter(|d| d.labels.contains(&l.label_id)).map(|d| d.id.clone()).collect::<Vec<_>>(),
        ))
    }),
    ("label_entities", |r, x| {
        let s = r.snap();
        let Some(l) = s.label(x) else { return Ok(MV::from(Vec::<String>::new())) };
        Ok(MV::from(
            s.entities
                .iter()
                .filter(|e| e.labels.contains(&l.label_id))
                .map(|e| e.entity_id.to_string())
                .collect::<Vec<_>>(),
        ))
    }),
    ("device_entities", |r, x| {
        let s = r.snap();
        let Some(d) = s.device(x) else { return Ok(MV::from(Vec::<String>::new())) };
        Ok(MV::from(
            s.entities
                .iter()
                .filter(|e| e.device_id.as_ref() == Some(&d.id))
                .map(|e| e.entity_id.to_string())
                .collect::<Vec<_>>(),
        ))
    }),
    ("device_id", |r, x| {
        let s = r.snap();
        if let Some(e) = r.entity_named(x)? {
            return Ok(some(e.device_id.as_deref().and_then(|d| s.device(d)).map(|d| d.id.as_str())));
        }
        Ok(some(s.device(x).or_else(|| s.device_by_name(x)).map(|d| d.id.as_str())))
    }),
];

/// Add the functions to a template environment reading through `r`.
pub(super) fn add(env: &mut Environment<'static>, r: &Arc<Reader>) {
    for (name, f) in ONE {
        let (rr, f) = (r.clone(), *f);
        env.add_function(*name, move |st: &JState<'_, '_>, x: MV| -> Result<MV, Error> {
            charged(st, || f(&rr, x.as_str().unwrap_or_default()))?
        });
    }
    let rr = r.clone();
    env.add_function("areas", move |st: &JState<'_, '_>| -> Result<MV, Error> {
        charged(st, || MV::from(rr.snap().areas.iter().map(|a| a.area_id.clone()).collect::<Vec<_>>()))
    });
    let rr = r.clone();
    env.add_function("floors", move |st: &JState<'_, '_>| -> Result<MV, Error> {
        charged(st, || MV::from(rr.snap().floors.iter().map(|f| f.floor_id.clone()).collect::<Vec<_>>()))
    });
    let rr = r.clone();
    env.add_function("labels", move |st: &JState<'_, '_>, x: Option<MV>| -> Result<MV, Error> {
        charged(st, || {
            let s = rr.snap();
            let Some(x) = x else {
                return Ok(MV::from(s.labels.iter().map(|l| l.label_id.clone()).collect::<Vec<_>>()));
            };
            let x = x.as_str().unwrap_or_default();
            let ids = if let Some(e) = rr.entity_named(x)? {
                s.known_labels(&e.labels)
            } else if let Some(d) = s.device(x) {
                s.known_labels(&d.labels)
            } else if let Some(a) = s.area(x) {
                s.known_labels(&a.labels)
            } else {
                Vec::new()
            };
            Ok(MV::from(ids))
        })?
    });
    let rr = r.clone();
    env.add_function("device_attr", move |st: &JState<'_, '_>, x: MV, attr: String| -> Result<MV, Error> {
        charged(st, || rr.device_attr(x.as_str().unwrap_or_default(), &attr))?
    });
    let rr = r.clone();
    env.add_function("is_device_attr", move |st: &JState<'_, '_>, x: MV, attr: String, v: MV| -> Result<bool, Error> {
        charged(st, || rr.device_attr(x.as_str().unwrap_or_default(), &attr).map(|a| a == v))?
    });
}

#[cfg(test)]
mod tests {
    use super::super::{Renderer, allow_all};
    use super::*;
    use chrono::{TimeZone, Utc};
    use chrono_tz::Tz;
    use runewatt_core::Runewatt;
    use runewatt_core::registry::{
        AreaUpdate, DeviceInfo, DeviceUpdate, EntityRegistration, EntityUpdate, FloorUpdate, LabelUpdate,
    };
    use serde_json::{Map, Value, json};
    use std::collections::HashMap;

    /// A kitchen on the ground floor with a lamp (on a "Cozy" device) and a fridge sensor; a
    /// bedroom upstairs with a lock; an attic with nothing; a "Secret" label only on the lock.
    fn house() -> Runewatt {
        let h = Runewatt::new_in_memory();
        let r = &h.registries;
        let ground = r
            .floors
            .create("Ground floor", FloorUpdate { aliases: Some(vec!["Downstairs".into()]), ..Default::default() })
            .unwrap();
        let up = r.floors.create("Upstairs", FloorUpdate::default()).unwrap();
        let cozy = r.labels.create("Cozy", LabelUpdate::default()).unwrap();
        let secret = r.labels.create("Secret", LabelUpdate::default()).unwrap();
        let kitchen = r.areas.create("Kitchen").unwrap();
        let bedroom = r.areas.create("Bedroom").unwrap();
        r.areas.create("Attic").unwrap();
        let on = |f: &FloorEntry| AreaUpdate { floor_id: Some(Some(f.floor_id.clone())), ..Default::default() };
        r.areas.update(&kitchen.area_id, on(&ground)).unwrap();
        r.areas.update(&bedroom.area_id, on(&up)).unwrap();
        let lamp_dev = r
            .devices
            .get_or_create(DeviceInfo {
                identifiers: vec![("demo".into(), "lamp".into())],
                name: Some("Lamp".into()),
                manufacturer: Some("Acme".into()),
                ..Default::default()
            })
            .unwrap();
        r.devices
            .update(
                &lamp_dev.id,
                DeviceUpdate {
                    area_id: Some(Some(kitchen.area_id.clone())),
                    labels: Some(vec![cozy.label_id.clone()]),
                    ..Default::default()
                },
            )
            .unwrap();
        let lock_dev = r
            .devices
            .get_or_create(DeviceInfo {
                identifiers: vec![("demo".into(), "lock".into())],
                name: Some("Lock".into()),
                ..Default::default()
            })
            .unwrap();
        r.devices.set_area(&lock_dev.id, Some(bedroom.area_id.clone())).unwrap();
        let entity = |domain: &str, id: &str, device: Option<&str>| {
            r.entities
                .get_or_create(EntityRegistration {
                    domain: domain.into(),
                    platform: "demo".into(),
                    unique_id: id.into(),
                    suggested_object_id: Some(id.into()),
                    device_id: device.map(str::to_owned),
                    ..Default::default()
                })
                .unwrap()
                .entity_id
        };
        entity("light", "lamp", Some(&lamp_dev.id));
        let fridge = entity("sensor", "fridge", None);
        let lock = entity("lock", "front", Some(&lock_dev.id));
        r.entities
            .update(
                &fridge,
                EntityUpdate {
                    area_id: Some(Some(kitchen.area_id.clone())),
                    labels: Some(vec![cozy.label_id.clone()]),
                    ..Default::default()
                },
            )
            .unwrap();
        r.entities
            .update(&lock, EntityUpdate { labels: Some(vec![secret.label_id.clone()]), ..Default::default() })
            .unwrap();
        h
    }

    fn renderer(h: &Runewatt, can: CanRead, sees_all: bool) -> Renderer {
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 12, 0, 0).unwrap();
        let reader = Reader::new(Some(h.states.clone()), HashMap::new(), can, now, Tz::UTC)
            .with_registries(h.registries.clone(), sees_all);
        Renderer::new(reader, &Map::new())
    }

    #[test]
    fn areas_floors_labels_and_devices() {
        let h = house();
        let r = renderer(&h, allow_all(), true);
        let ev = |s: &str| r.eval(s).unwrap();
        assert_eq!(ev("{{ areas() }}"), json!(["kitchen", "bedroom", "attic"]));
        assert_eq!(ev("{{ area_id('Kitchen') }}"), json!("kitchen"));
        assert_eq!(ev("{{ area_id('light.lamp') }}"), json!("kitchen"), "through its device");
        assert_eq!(ev("{{ area_name('sensor.fridge') }}"), json!("Kitchen"), "its own area");
        assert_eq!(ev("{{ area_name('nowhere') }}"), Value::Null);
        assert_eq!(ev("{{ area_entities('kitchen') }}"), json!(["light.lamp", "sensor.fridge"]));
        assert_eq!(ev("{{ area_entities('Bedroom') }}"), json!(["lock.front"]));
        let lamp = r.eval("{{ device_id('light.lamp') }}").unwrap();
        let lamp = lamp.as_str().unwrap().to_owned();
        assert_eq!(ev("{{ area_devices('kitchen') }}"), json!([lamp]));
        assert_eq!(ev("{{ device_id('Lamp') }}"), json!(lamp), "by name");
        assert_eq!(ev(&format!("{{{{ device_entities('{lamp}') }}}}")), json!(["light.lamp"]));
        assert_eq!(ev("{{ device_attr('light.lamp', 'manufacturer') }}"), json!("Acme"));
        assert_eq!(ev(&format!("{{{{ device_attr('{lamp}', 'name') }}}}")), json!("Lamp"));
        assert_eq!(ev("{{ device_attr('light.lamp', 'nothing') }}"), Value::Null);
        assert_eq!(ev("{{ is_device_attr('light.lamp', 'manufacturer', 'Acme') }}"), json!(true));
        assert_eq!(ev("{{ floors() }}"), json!(["ground_floor", "upstairs"]));
        assert_eq!(ev("{{ floor_id('Downstairs') }}"), json!("ground_floor"), "another name");
        assert_eq!(ev("{{ floor_id('light.lamp') }}"), json!("ground_floor"));
        assert_eq!(ev("{{ floor_name('bedroom') }}"), json!("Upstairs"));
        assert_eq!(ev("{{ floor_areas('ground_floor') }}"), json!(["kitchen"]));
        assert_eq!(ev("{{ floor_entities('Upstairs') }}"), json!(["lock.front"]));
        assert_eq!(ev("{{ labels() }}"), json!(["cozy", "secret"]));
        assert_eq!(ev("{{ labels('sensor.fridge') }}"), json!(["cozy"]));
        assert_eq!(ev("{{ labels('light.lamp') }}"), json!([]), "the label is on its device");
        assert_eq!(ev(&format!("{{{{ labels('{lamp}') }}}}")), json!(["cozy"]));
        assert_eq!(ev("{{ label_id('cozy') }}"), json!("cozy"));
        assert_eq!(ev("{{ label_name('cozy') }}"), json!("Cozy"));
        assert_eq!(ev("{{ label_entities('Cozy') }}"), json!(["sensor.fridge"]));
        assert_eq!(ev("{{ label_devices('cozy') }}"), json!([lamp]));
        assert_eq!(ev("{{ label_areas('cozy') }}"), json!([]));
        assert_eq!(
            ev("{% for e in area_entities('kitchen') %}{{ states(e) }} {% endfor %}"),
            json!("unknown unknown "),
            "results feed the state functions"
        );
    }

    /// A limited reader learns nothing about what it can't read: not the bedroom (only the lock
    /// is in it), not the empty attic, not the upstairs floor, not the "Secret" label.
    #[test]
    fn a_limited_reader_sees_only_what_its_entities_are_in() {
        let h = house();
        let r = renderer(&h, Arc::new(|e: &str| e != "lock.front"), false);
        let ev = |s: &str| r.eval(s).unwrap();
        assert_eq!(ev("{{ areas() }}"), json!(["kitchen"]));
        assert_eq!(ev("{{ floors() }}"), json!(["ground_floor"]));
        assert_eq!(ev("{{ labels() }}"), json!(["cozy"]));
        assert_eq!(ev("{{ area_name('bedroom') }}"), Value::Null);
        assert_eq!(ev("{{ area_entities('bedroom') }}"), json!([]));
        assert_eq!(ev("{{ floor_name('Upstairs') }}"), Value::Null);
        assert_eq!(ev("{{ floor_areas('upstairs') }}"), json!([]));
        assert_eq!(ev("{{ label_name('secret') }}"), Value::Null);
        assert_eq!(ev("{{ label_entities('secret') }}"), json!([]));
        assert_eq!(ev("{{ device_id('Lock') }}"), Value::Null, "its device has nothing it can read");
        assert_eq!(ev("{{ area_entities('kitchen') }}"), json!(["light.lamp", "sensor.fridge"]));
        for f in ["area_name", "floor_id", "labels", "device_id", "device_attr"] {
            let src = if f == "device_attr" {
                format!("{{{{ {f}('lock.front', 'name') }}}}")
            } else {
                format!("{{{{ {f}('lock.front') }}}}")
            };
            assert!(r.eval(&src).unwrap_err().contains("permissions"), "{f}");
        }
        // Without seeing the whole registry, even reading everything hides the empty attic.
        let all = renderer(&h, allow_all(), false);
        assert_eq!(all.eval("{{ areas() }}").unwrap(), json!(["kitchen", "bedroom"]));
    }

    /// Without registries (checking a template when saving) they find nothing.
    #[test]
    fn without_registries_nothing_is_found() {
        let r = Renderer::new(Reader::empty(), &Map::new());
        assert_eq!(r.eval("{{ areas() }}").unwrap(), json!([]));
        assert_eq!(r.eval("{{ area_name('kitchen') }}").unwrap(), Value::Null);
        assert!(super::super::check("{{ label_entities('cozy') | list }}").is_ok());
        let refs = super::super::references("{{ area_entities('kitchen') }}");
        assert!(refs.dynamic, "which entities it reaches is only known when it runs");
    }
}
