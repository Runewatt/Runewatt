//! Bring a Home Assistant setup over (`runewatt import-ha <ha-config-dir>`).
//!
//! Phase 1 reads HA's areas, devices and entities from its `.storage` folder and adds them to
//! Runewatt's registries, keeping their ids, names, icons, areas and the changes made to them in
//! HA. Each imported entity also gets a placeholder state, from HA's own saved state where it
//! has one: the entity shows as `unavailable` with its name, icon and unit (as after a restart,
//! `restore.rs`) until an integration or plugin that provides it starts. That one then takes the
//! entry over (registration matches on domain, platform and unique id), so the entity keeps the
//! id that dashboards and automations use.
//!
//! The HA folder is only read. Nothing already in Runewatt changes: an area with the same id or
//! name, a device with the same id or a shared identifier, and an entity with the same entity id
//! or unique id are left out, and what was imported refers to the one already here. Running it
//! again adds nothing new.

use crate::dir_lock::{self, LockError};
use crate::restore;
use anyhow::{Context as _, Result, anyhow, bail};
use runewatt_core::registry::{AreaEntry, DeviceEntry, EntityEntry};
use runewatt_core::storage::Store;
use runewatt_core::{Context, EntityId, Runewatt, State};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// More than this many entries of one kind in an HA file is not a real setup.
const MAX_ENTRIES: usize = 50_000;
/// An HA storage file larger than this isn't read.
const MAX_FILE_BYTES: u64 = 256 << 20;

/// Something from HA that wasn't brought over, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// `area`, `device`, `entity` or `file`.
    pub kind: &'static str,
    /// The entry's id or name, or the file's name.
    pub what: String,
    pub why: String,
}

/// What was read from an HA config folder.
#[derive(Debug, Default)]
pub struct Source {
    pub areas: Vec<AreaEntry>,
    pub devices: Vec<DeviceEntry>,
    pub entities: Vec<EntityEntry>,
    /// HA's saved states (`core.restore_state`), by entity id.
    pub states: HashMap<String, State>,
    /// Helpers made in HA's UI (`.storage/input_boolean`, ...), by kind.
    pub helpers: Vec<(&'static str, Vec<Map<String, Value>>)>,
    /// Entries that couldn't be read.
    pub skipped: Vec<Skipped>,
}

/// What an import added (or, for a preview, would add).
#[derive(Debug, Default)]
pub struct Report {
    /// How many of each HA had.
    pub found: (usize, usize, usize),
    pub areas: Vec<String>,
    pub devices: Vec<String>,
    pub entities: Vec<EntityId>,
    /// Placeholder states added, and how many of them are HA's own saved state.
    pub states: usize,
    pub states_from_ha: usize,
    /// Imported entities by the integration that provides them in HA.
    pub platforms: BTreeMap<String, usize>,
    /// How many helpers HA has, and the ones added (`input_boolean.guest_mode`).
    pub found_helpers: usize,
    pub helpers: Vec<String>,
    pub skipped: Vec<Skipped>,
}

// ------------------------------------------------------------------------------------ read

/// Read HA's registries and saved states from `ha_dir` (the folder holding
/// `configuration.yaml` and `.storage`). Entries this version can't read are listed in
/// `skipped`; a missing file is an empty list. Fails only if there's no HA registry at all.
pub fn read(ha_dir: &Path) -> Result<Source> {
    let storage = ha_dir.join(".storage");
    if !storage.is_dir() {
        bail!(
            "{} has no .storage folder: give the folder that holds Home Assistant's configuration.yaml",
            ha_dir.display()
        );
    }
    let mut src = Source::default();
    let mut found_any = false;
    let mut file = |key: &str, list: &str, src: &mut Source| -> Vec<Value> {
        match read_list(&storage.join(key), list) {
            Ok(Some(v)) => {
                found_any = true;
                v
            }
            Ok(None) => Vec::new(),
            Err(e) => {
                src.skipped.push(Skipped { kind: "file", what: key.to_owned(), why: format!("{e:#}") });
                Vec::new()
            }
        }
    };
    let areas = file("core.area_registry", "areas", &mut src);
    let devices = file("core.device_registry", "devices", &mut src);
    let entities = file("core.entity_registry", "entities", &mut src);
    let states = file("core.restore_state", "", &mut src);
    for &domain in crate::helpers::DOMAINS {
        let items = file(domain, "items", &mut src);
        if !items.is_empty() {
            src.helpers.push((domain, items.into_iter().filter_map(|v| v.as_object().cloned()).collect()));
        }
    }
    if !found_any {
        bail!("{} has no Home Assistant registries in .storage", ha_dir.display());
    }
    let now = runewatt_core::time::isoformat(&chrono::Utc::now());
    for v in areas {
        let what = str_of(&v, "name").or_else(|| str_of(&v, "area_id")).unwrap_or_default();
        if let Some(a) = entry::<AreaEntry>(v, &now, "area", what, &mut src.skipped, |_| {}) {
            src.areas.push(a);
        }
    }
    for v in devices {
        let what = str_of(&v, "name_by_user").or_else(|| str_of(&v, "name")).or_else(|| str_of(&v, "id"));
        if let Some(d) = entry::<DeviceEntry>(v, &now, "device", what.unwrap_or_default(), &mut src.skipped, |m| {
            // Before HA 2026.8 a device lists its config entries and names its parent `via_device_id`.
            if m.get("parent_device_id").is_none_or(Value::is_null)
                && let Some(p) = m.get("via_device_id").cloned()
            {
                m.insert("parent_device_id".into(), p);
            }
        }) {
            src.devices.push(d);
        }
    }
    for v in entities {
        let what = str_of(&v, "entity_id").unwrap_or_default();
        if let Some(e) = entry::<EntityEntry>(v, &now, "entity", what, &mut src.skipped, |m| {
            // Older HA leaves these out.
            for k in ["platform", "unique_id"] {
                if let Some(Value::Number(n)) = m.get(k) {
                    let s = n.to_string();
                    m.insert(k.into(), Value::String(s));
                }
            }
        }) {
            src.entities.push(e);
        }
    }
    for v in states {
        let Some(mut s) = v.get("state").and_then(Value::as_object).cloned() else { continue };
        // Older HA has no `last_reported`.
        if s.get("last_reported").is_none_or(Value::is_null)
            && let Some(t) = s.get("last_updated").cloned()
        {
            s.insert("last_reported".into(), t);
        }
        if s.get("context").is_none_or(Value::is_null) {
            s.insert("context".into(), json!(Context::new()));
        }
        if let Ok(st) = serde_json::from_value::<State>(Value::Object(s)) {
            src.states.insert(st.entity_id.to_string(), st);
        }
    }
    Ok(src)
}

/// The `data.<list>` array of an HA storage file (`data` itself when `list` is empty), or `None`
/// if there's no such file.
fn read_list(path: &Path, list: &str) -> Result<Option<Vec<Value>>> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if meta.len() > MAX_FILE_BYTES {
        bail!("{} is too large ({} bytes)", path.display(), meta.len());
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let v: Value = serde_json::from_slice(&bytes).with_context(|| format!("{} is not JSON", path.display()))?;
    let data = &v["data"];
    let items = if list.is_empty() { data } else { &data[list] };
    match items {
        Value::Array(a) if a.len() > MAX_ENTRIES => bail!("{} has too many entries ({})", path.display(), a.len()),
        Value::Array(a) => Ok(Some(a.clone())),
        _ => bail!("{} isn't a Home Assistant storage file", path.display()),
    }
}

fn str_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// One registry entry, with the times older HA leaves out filled in. An entry that still
/// doesn't fit is listed as skipped.
fn entry<T: DeserializeOwned>(
    v: Value,
    now: &str,
    kind: &'static str,
    what: String,
    skipped: &mut Vec<Skipped>,
    fix: impl FnOnce(&mut Map<String, Value>),
) -> Option<T> {
    let Value::Object(mut m) = v else {
        skipped.push(Skipped { kind, what, why: "not an object".into() });
        return None;
    };
    for k in ["created_at", "modified_at"] {
        if m.get(k).is_none_or(|t| !t.is_string()) {
            m.insert(k.into(), Value::String(now.to_owned()));
        }
    }
    fix(&mut m);
    match serde_json::from_value(Value::Object(m)) {
        Ok(t) => Some(t),
        Err(e) => {
            skipped.push(Skipped { kind, what, why: format!("can't be read: {e}") });
            None
        }
    }
}

// ---------------------------------------------------------------------------------- import

/// Add what `src` holds to `runewatt`'s registries. Returns the report and the placeholder
/// states to save (as `core.restore_state` entries).
pub fn import_into(runewatt: &Runewatt, src: Source) -> (Report, Vec<Value>) {
    let reg = &runewatt.registries;
    let mut report = Report { found: (src.areas.len(), src.devices.len(), src.entities.len()), ..Default::default() };
    report.skipped = src.skipped;

    // Areas: one with the same name as an area here is that area.
    let have_areas = reg.areas.list();
    let mut area_ids: HashMap<String, String> =
        have_areas.iter().map(|a| (a.area_id.clone(), a.area_id.clone())).collect();
    let mut areas = Vec::new();
    for a in src.areas {
        if area_ids.contains_key(&a.area_id) {
            report.skipped.push(Skipped { kind: "area", what: a.name, why: "already here".into() });
        } else if let Some(h) = have_areas.iter().find(|h| h.name.eq_ignore_ascii_case(&a.name)) {
            area_ids.insert(a.area_id.clone(), h.area_id.clone());
            report.skipped.push(Skipped {
                kind: "area",
                what: a.name,
                why: "an area with this name is already here".into(),
            });
        } else {
            area_ids.insert(a.area_id.clone(), a.area_id.clone());
            areas.push(a);
        }
    }
    let area = |id: Option<String>| id.and_then(|id| area_ids.get(&id).cloned());

    // Devices: one sharing an identifier or connection with a device here is that device.
    let have_devices = reg.devices.list();
    let mut device_ids: HashMap<String, String> = have_devices.iter().map(|d| (d.id.clone(), d.id.clone())).collect();
    let mut devices = Vec::new();
    for d in src.devices {
        let name = d.name_by_user.clone().or_else(|| d.name.clone()).unwrap_or_else(|| d.id.clone());
        let same = have_devices.iter().chain(devices.iter()).find(|h: &&DeviceEntry| {
            h.identifiers.iter().any(|i| d.identifiers.contains(i))
                || h.connections.iter().any(|c| d.connections.contains(c))
        });
        if device_ids.contains_key(&d.id) {
            report.skipped.push(Skipped { kind: "device", what: name, why: "already here".into() });
        } else if let Some(h) = same {
            device_ids.insert(d.id.clone(), h.id.clone());
            report.skipped.push(Skipped {
                kind: "device",
                what: name,
                why: "a device with the same identifiers is already here".into(),
            });
        } else {
            device_ids.insert(d.id.clone(), d.id.clone());
            devices.push(d);
        }
    }
    let device = |id: Option<String>| id.and_then(|id| device_ids.get(&id).cloned());
    let device_names: HashMap<String, String> = have_devices
        .iter()
        .chain(devices.iter())
        .filter_map(|d| Some((d.id.clone(), d.name_by_user.clone().or_else(|| d.name.clone())?)))
        .collect();
    for d in &mut devices {
        d.area_id = area(d.area_id.take());
        d.parent_device_id = device(d.parent_device_id.take());
        d.via_device_id = d.parent_device_id.clone();
        // HA's config entries mean nothing here; the integration that provides it sets its own.
        (d.config_entry_id, d.config_subentry_id, d.primary_config_entry) = (None, None, None);
        d.config_entries.clear();
    }

    // Entities.
    let mut entities = Vec::new();
    for mut e in src.entities {
        e.area_id = area(e.area_id.take());
        e.device_id = device(e.device_id.take());
        e.config_entry_id = None;
        entities.push(e);
    }

    report.areas = reg.areas.import(areas);
    report.devices = reg.devices.import(devices);
    let wanted: Vec<(EntityId, String)> = entities.iter().map(|e| (e.entity_id.clone(), e.platform.clone())).collect();
    let by_id: HashMap<EntityId, EntityEntry> = entities.iter().map(|e| (e.entity_id.clone(), e.clone())).collect();
    report.entities = reg.entities.import(entities);
    let added: HashSet<&EntityId> = report.entities.iter().collect();
    for (id, platform) in &wanted {
        if added.contains(id) {
            *report.platforms.entry(platform.clone()).or_default() += 1;
        } else {
            report.skipped.push(Skipped { kind: "entity", what: id.to_string(), why: "already here".into() });
        }
    }

    // A placeholder state for each imported entity that's enabled.
    let now = chrono::Utc::now();
    let last_seen = runewatt_core::time::isoformat(&now);
    let mut states = Vec::new();
    let mut ha_states = src.states;
    for id in &report.entities {
        let Some(e) = by_id.get(id) else { continue };
        if e.disabled_by.is_some() {
            continue;
        }
        let state = match ha_states.remove(id.as_str()) {
            Some(s) => {
                report.states_from_ha += 1;
                s
            }
            None => {
                let mut attrs = Map::new();
                if let Some(n) = friendly_name(e, &device_names) {
                    attrs.insert("friendly_name".into(), json!(n));
                }
                if let Some(i) = e.icon.as_ref().or(e.original_icon.as_ref()) {
                    attrs.insert("icon".into(), json!(i));
                }
                if let Some(u) = &e.unit_of_measurement {
                    attrs.insert("unit_of_measurement".into(), json!(u));
                }
                if let Some(c) = &e.original_device_class {
                    attrs.insert("device_class".into(), json!(c));
                }
                State {
                    entity_id: id.clone(),
                    state: "unavailable".into(),
                    attributes: attrs,
                    last_changed: now,
                    last_reported: now,
                    last_updated: now,
                    context: Context::new(),
                }
            }
        };
        states.push(json!({"state": state, "last_seen": last_seen}));
    }
    report.states = states.len();
    (report, states)
}

/// The name HA shows for an entity: the user's name, else the integration's, after the device's
/// name when the entity is named relative to its device.
fn friendly_name(e: &EntityEntry, devices: &HashMap<String, String>) -> Option<String> {
    if let Some(n) = &e.name {
        return Some(n.clone());
    }
    let device = e.device_id.as_ref().and_then(|d| devices.get(d));
    match (&e.original_name, device) {
        (Some(n), Some(d)) if e.has_entity_name => Some(format!("{d} {n}")),
        (None, Some(d)) if e.has_entity_name => Some(d.clone()),
        (n, _) => n.clone(),
    }
}

// ----------------------------------------------------------------------------- run it

/// What `apply` would add to `config_dir`, without changing anything.
pub fn preview(ha_dir: &Path, config_dir: &Path) -> Result<Report> {
    let src = read(ha_dir)?;
    let mem = Runewatt::new_in_memory();
    if config_dir.join(".storage").is_dir() {
        let here = Runewatt::load(config_dir).context("reading Runewatt's registries")?;
        mem.registries.areas.import(here.registries.areas.list());
        mem.registries.devices.import(here.registries.devices.list());
        mem.registries.entities.import(here.registries.entities.list());
        here.registries.close();
    }
    let mut src = src;
    let helpers = std::mem::take(&mut src.helpers);
    let (mut report, _) = import_into(&mem, src);
    plan_helpers(config_dir, helpers, &mut report)?;
    Ok(report)
}

/// Helpers by kind, as stored.
type HelperKinds = Vec<(&'static str, Vec<Map<String, Value>>)>;

/// Each kind's helpers with HA's added, for the kinds that gain any. A helper whose id is
/// already here, or whose settings don't check out, is left out.
fn plan_helpers(
    config_dir: &Path,
    ha: Vec<(&'static str, Vec<Map<String, Value>>)>,
    report: &mut Report,
) -> Result<HelperKinds> {
    let mut out = Vec::new();
    for (domain, items) in ha {
        report.found_helpers += items.len();
        // Unreadable: stop rather than save HA's helpers over the ones already here.
        let mut have = crate::helpers::load_items(config_dir, domain)
            .with_context(|| format!("reading the {domain} helpers already here"))?;
        let before = have.len();
        for item in items {
            let id = item.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
            let name = item.get("name").and_then(Value::as_str).unwrap_or(&id).to_owned();
            let what = format!("{domain} {name}");
            if id.is_empty() {
                report.skipped.push(Skipped { kind: "helper", what, why: "has no id".into() });
            } else if have.iter().any(|h| h.get("id").and_then(Value::as_str) == Some(&id)) {
                report.skipped.push(Skipped { kind: "helper", what, why: "already here".into() });
            } else {
                match crate::helpers::check(domain, item) {
                    Ok(item) => {
                        report.helpers.push(format!("{domain}.{id}"));
                        have.push(item);
                    }
                    Err(e) => report.skipped.push(Skipped { kind: "helper", what, why: e }),
                }
            }
        }
        if have.len() > before {
            out.push((domain, have));
        }
    }
    Ok(out)
}

/// Import into `config_dir`. The server must be stopped.
pub fn apply(ha_dir: &Path, config_dir: &Path) -> Result<Report> {
    let src = read(ha_dir)?;
    std::fs::create_dir_all(config_dir).with_context(|| format!("creating {}", config_dir.display()))?;
    let _lock = dir_lock::acquire(config_dir).map_err(|e| match e {
        LockError::Busy(_) => anyhow!("a Runewatt server is running on {}: stop it first", config_dir.display()),
        e => anyhow!(e),
    })?;
    let runewatt = Runewatt::load(config_dir).context("reading Runewatt's registries")?;
    let mut src = src;
    let helpers = std::mem::take(&mut src.helpers);
    let (mut report, states) = import_into(&runewatt, src);
    runewatt.registries.close();
    for (domain, items) in plan_helpers(config_dir, helpers, &mut report)? {
        crate::helpers::save_items(config_dir, domain, &items)
            .with_context(|| format!("saving the {domain} helpers"))?;
    }
    if !states.is_empty() {
        save_states(config_dir, states)?;
    }
    Ok(report)
}

/// Add placeholder states to Runewatt's saved states, leaving any already there alone.
fn save_states(config_dir: &Path, new: Vec<Value>) -> Result<()> {
    let store = Store::new(Some(config_dir), restore::STORAGE_KEY, 1, 1).ok_or_else(|| anyhow!("no storage"))?;
    // Unreadable saved states are copied aside and started over, so the import still finishes.
    let mut saved: Vec<Value> = store.load_or_default().context("reading the saved states")?;
    let have: HashSet<String> =
        saved.iter().filter_map(|v| v["state"]["entity_id"].as_str().map(str::to_owned)).collect();
    saved.extend(new.into_iter().filter(|v| v["state"]["entity_id"].as_str().is_some_and(|id| !have.contains(id))));
    store.save(&saved).context("saving the placeholder states")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, key: &str, data: Value) {
        let s = dir.join(".storage");
        std::fs::create_dir_all(&s).unwrap();
        let body = json!({"version": 1, "minor_version": 1, "key": key, "data": data});
        std::fs::write(s.join(key), serde_json::to_vec_pretty(&body).unwrap()).unwrap();
    }

    /// A small HA setup in the shapes older and newer HA versions write.
    fn ha(dir: &Path) {
        write(
            dir,
            "core.area_registry",
            json!({"areas": [
                {"id": "kitchen", "area_id": "kitchen", "name": "Kitchen", "aliases": [], "icon": "mdi:stove"},
                {"area_id": "living_room", "name": "Living Room", "created_at": "2025-01-01T00:00:00+00:00",
                 "modified_at": "2025-01-01T00:00:00+00:00", "floor_id": "ground"},
                {"area_id": 7, "name": "Broken"}
            ]}),
        );
        write(
            dir,
            "core.device_registry",
            json!({"devices": [
                {"id": "dev1", "area_id": "kitchen", "config_entries": ["ce1"], "identifiers": [["hue", "abc"]],
                 "connections": [], "manufacturer": "Signify", "model": "Bulb", "name": "Kitchen Light",
                 "name_by_user": null, "via_device_id": "bridge", "disabled_by": null, "entry_type": null},
                {"id": "bridge", "config_entries": ["ce1"], "identifiers": [["hue", "bridge"]], "name": "Hue Bridge"}
            ], "deleted_devices": []}),
        );
        write(
            dir,
            "core.entity_registry",
            json!({"entities": [
                {"id": "e1", "entity_id": "light.kitchen", "platform": "hue", "unique_id": "abc-light",
                 "device_id": "dev1", "has_entity_name": true, "original_name": null, "config_entry_id": "ce1"},
                {"id": "e2", "entity_id": "sensor.kitchen_temperature", "platform": "hue", "unique_id": "abc-temp",
                 "device_id": "dev1", "has_entity_name": true, "original_name": "Temperature",
                 "unit_of_measurement": "°C", "original_device_class": "temperature", "area_id": "living_room"},
                {"id": "e3", "entity_id": "input_boolean.guest_mode", "platform": "input_boolean",
                 "unique_id": "guest_mode", "name": "Guest mode", "icon": "mdi:account"},
                {"id": "e4", "entity_id": "switch.old", "platform": "zwave", "unique_id": "9",
                 "disabled_by": "user"},
                {"id": "e5", "entity_id": "not an entity id", "platform": "x", "unique_id": "1"}
            ], "deleted_entities": []}),
        );
        write(
            dir,
            "core.restore_state",
            json!([{"state": {"entity_id": "input_boolean.guest_mode", "state": "on",
                     "attributes": {"friendly_name": "Guest mode", "icon": "mdi:account"},
                     "last_changed": "2026-11-01T10:00:00+00:00", "last_updated": "2026-11-01T10:00:00+00:00",
                     "context": {"id": "01J", "parent_id": null, "user_id": null}},
                    "extra_data": null, "last_seen": "2026-11-27T10:00:00+00:00"}]),
        );
    }

    #[test]
    fn reads_older_and_newer_shapes_and_lists_what_it_cant() {
        let tmp = tempfile::tempdir().unwrap();
        ha(tmp.path());
        let src = read(tmp.path()).unwrap();
        assert_eq!(src.areas.len(), 2);
        assert_eq!(src.devices.len(), 2);
        assert_eq!(src.devices[0].parent_device_id.as_deref(), Some("bridge"));
        assert_eq!(src.entities.len(), 4);
        assert!(src.states.contains_key("input_boolean.guest_mode"));
        let skipped: Vec<_> = src.skipped.iter().map(|s| (s.kind, s.what.as_str())).collect();
        assert_eq!(skipped, [("area", "Broken"), ("entity", "not an entity id")]);
    }

    #[test]
    fn no_storage_folder_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(read(tmp.path()).is_err());
        std::fs::create_dir(tmp.path().join(".storage")).unwrap();
        assert!(read(tmp.path()).is_err(), "no registries at all");
    }

    #[test]
    fn imports_with_placeholders_and_a_second_run_adds_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        ha(tmp.path());
        let rw = Runewatt::new_in_memory();
        rw.registries.areas.get_or_create("living room").unwrap();
        let (r, states) = import_into(&rw, read(tmp.path()).unwrap());
        assert_eq!(r.found, (2, 2, 4));
        assert_eq!(r.areas, ["kitchen"], "Living Room is already here");
        assert_eq!(r.devices.len(), 2);
        assert_eq!(r.entities.len(), 4);
        assert_eq!(r.platforms.get("hue"), Some(&2));
        // The sensor's area is the Living Room already here.
        let here = rw.registries.areas.list().into_iter().find(|a| a.name == "living room").unwrap();
        let temp = rw.registries.entities.get(&"sensor.kitchen_temperature".parse().unwrap()).unwrap();
        assert_eq!(temp.area_id.as_deref(), Some(here.area_id.as_str()));
        assert_eq!(temp.config_entry_id, None);
        // Placeholders: not for the disabled switch; HA's own state for guest mode.
        assert_eq!((r.states, r.states_from_ha), (3, 1));
        let by_id: HashMap<&str, &Value> =
            states.iter().map(|v| (v["state"]["entity_id"].as_str().unwrap(), &v["state"])).collect();
        assert_eq!(by_id["input_boolean.guest_mode"]["state"], "on");
        assert_eq!(by_id["light.kitchen"]["attributes"]["friendly_name"], "Kitchen Light");
        let t = &by_id["sensor.kitchen_temperature"]["attributes"];
        assert_eq!(t["friendly_name"], "Kitchen Light Temperature");
        assert_eq!(t["unit_of_measurement"], "°C");
        assert_eq!(t["device_class"], "temperature");

        let (again, states) = import_into(&rw, read(tmp.path()).unwrap());
        assert!(again.areas.is_empty() && again.devices.is_empty() && again.entities.is_empty());
        assert!(states.is_empty());
    }

    #[test]
    fn what_is_already_here_wins() {
        let tmp = tempfile::tempdir().unwrap();
        ha(tmp.path());
        let rw = Runewatt::new_in_memory();
        // A Hue light this server already has, under another id.
        let dev = rw
            .registries
            .devices
            .get_or_create(runewatt_core::registry::DeviceInfo {
                identifiers: vec![("hue".into(), "abc".into())],
                name: Some("Mine".into()),
                ..Default::default()
            })
            .unwrap();
        let (r, _) = import_into(&rw, read(tmp.path()).unwrap());
        assert_eq!(r.devices, ["bridge"]);
        let light = rw.registries.entities.get(&"light.kitchen".parse().unwrap()).unwrap();
        assert_eq!(light.device_id.as_deref(), Some(dev.id.as_str()), "points at the device already here");
    }

    /// Every value in every HA file, swapped one at a time for a value of the wrong type, and
    /// every file cut short: the import reads what it can and never panics.
    #[test]
    fn damaged_files_never_stop_the_import() {
        let tmp = tempfile::tempdir().unwrap();
        ha(tmp.path());
        let storage = tmp.path().join(".storage");
        let swaps = [
            Value::Null,
            json!(0),
            json!(-1),
            json!(1e300),
            json!(""),
            json!("x".repeat(10_000)),
            json!([]),
            json!({}),
            json!(true),
            json!([["a"]]),
        ];
        let run = || {
            if let Ok(src) = read(tmp.path()) {
                import_into(&Runewatt::new_in_memory(), src);
            }
        };
        let mut runs = 0;
        for key in ["core.area_registry", "core.device_registry", "core.entity_registry", "core.restore_state"] {
            let path = storage.join(key);
            let original = std::fs::read(&path).unwrap();
            let doc: Value = serde_json::from_slice(&original).unwrap();
            let mut pointers = Vec::new();
            let mut stack = vec![(String::new(), &doc)];
            while let Some((at, v)) = stack.pop() {
                match v {
                    Value::Object(m) => stack.extend(m.iter().map(|(k, v)| (format!("{at}/{k}"), v))),
                    Value::Array(a) => stack.extend(a.iter().enumerate().map(|(i, v)| (format!("{at}/{i}"), v))),
                    _ => {}
                }
                pointers.push(at);
            }
            for at in &pointers {
                for swap in &swaps {
                    let mut d = doc.clone();
                    *d.pointer_mut(at).unwrap() = swap.clone();
                    std::fs::write(&path, serde_json::to_vec(&d).unwrap()).unwrap();
                    run();
                    runs += 1;
                }
            }
            for cut in [0, 1, original.len() / 3, original.len() / 2, original.len() - 1] {
                std::fs::write(&path, &original[..cut]).unwrap();
                run();
                runs += 1;
            }
            std::fs::write(&path, b"\xff\xfe not json").unwrap();
            run();
            std::fs::remove_file(&path).unwrap();
            run();
            std::fs::write(&path, &original).unwrap();
        }
        assert!(runs > 500, "{runs}");
    }

    #[test]
    fn unreadable_saved_states_dont_stop_the_import() {
        let tmp = tempfile::tempdir().unwrap();
        let (ha_dir, config) = (tmp.path().join("ha"), tmp.path().join("config"));
        ha(&ha_dir);
        let storage = config.join(".storage");
        std::fs::create_dir_all(&storage).unwrap();
        std::fs::write(storage.join(restore::STORAGE_KEY), b"{ truncated").unwrap();
        let r = apply(&ha_dir, &config).unwrap();
        assert_eq!(r.states, 3);
        let saved: Value = serde_json::from_slice(&std::fs::read(storage.join(restore::STORAGE_KEY)).unwrap()).unwrap();
        assert_eq!(saved["data"].as_array().unwrap().len(), 3);
    }
}
