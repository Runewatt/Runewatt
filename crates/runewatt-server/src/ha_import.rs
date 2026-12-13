//! Bring a Home Assistant setup over: from the web app (Settings → Home Assistant, which sends
//! the few files this needs, `Live`), from a running Home Assistant (its address and an
//! administrator's token, or the bridge's: `fetch_running` asks it for the same things over its
//! WebSocket API), or with the server stopped (`runewatt import-ha <ha-config-dir>`).
//!
//! Phase 1 reads HA's areas, devices and entities from its `.storage` folder and adds them to
//! Runewatt's registries, keeping their ids, names, icons, areas and the changes made to them in
//! HA. Each imported entity also gets a placeholder state, from HA's own saved state where it
//! has one: the entity shows as `unavailable` with its name, icon and unit (as after a restart,
//! `restore.rs`) until an integration or plugin that provides it starts. That one then takes the
//! entry over (registration matches on domain, platform and unique id), so the entity keeps the
//! id that dashboards and automations use.
//!
//! Automations, scripts and scenes come from the YAML files HA's editors write
//! (`automations.yaml`, `scripts.yaml`, `scenes.yaml`), checked as if saved here, each with the
//! least it needs to run. Automations come over turned off, so they don't run twice while HA
//! still does; one with problems is kept as a draft to fix. Anything using `!secret` or
//! `!include` is left out, with the reason.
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
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// More than this many entries of one kind in an HA file is not a real setup.
const MAX_ENTRIES: usize = 50_000;
/// An HA file larger than this isn't read. A large home's biggest, `core.restore_state`, is
/// tens of megabytes.
const MAX_FILE_BYTES: u64 = 128 << 20;
/// All the files one import reads, together.
const MAX_TOTAL_BYTES: u64 = 256 << 20;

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
    /// Automations, scripts and scenes from HA's YAML files, each with the id it gets here.
    pub automations: Vec<(String, Value)>,
    pub scripts: Vec<(String, Value)>,
    pub scenes: Vec<(String, Value)>,
    /// How many automations, scripts and scenes the YAML files have, counting ones left out.
    pub found_yaml: [usize; 3],
    /// The energy dashboard's settings (`.storage/energy`), as stored.
    pub energy: Option<Value>,
    /// Entries that couldn't be read.
    pub skipped: Vec<Skipped>,
}

/// What became of one automation, script or scene from HA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    Added,
    /// Kept as a draft, with its problems (automations only).
    Draft(String),
    /// Not brought over, and why.
    Left(String),
}

/// A document's first few errors, for the report.
pub(crate) fn summary(problems: &[runewatt_automation::Problem]) -> String {
    let errors: Vec<String> = problems
        .iter()
        .filter(|p| p.severity == runewatt_automation::Severity::Error)
        .map(|p| if p.path.is_empty() { p.message.clone() } else { format!("{}: {}", p.path, p.message) })
        .collect();
    let mut s = errors.iter().take(3).cloned().collect::<Vec<_>>().join("; ");
    if errors.len() > 3 {
        s.push_str(&format!("; and {} more", errors.len() - 3));
    }
    if s.is_empty() { "has problems".into() } else { s }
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
    /// How many automations, scripts and scenes HA has, and the ids added. Automations with
    /// problems are added as drafts, listed in `automation_drafts` too.
    pub found_automations: usize,
    pub automations: Vec<String>,
    pub automation_drafts: Vec<String>,
    pub found_scripts: usize,
    pub scripts: Vec<String>,
    pub found_scenes: usize,
    pub scenes: Vec<String>,
    /// Whether HA has energy settings (1 or 0), and whether they came over: only when Runewatt
    /// has none of its own yet.
    pub found_energy: usize,
    pub energy: usize,
    pub skipped: Vec<Skipped>,
}

impl Report {
    /// As the web app shows it.
    pub fn to_json(&self) -> Value {
        json!({
            "found": {"areas": self.found.0, "devices": self.found.1, "entities": self.found.2},
            "areas": self.areas,
            "devices": self.devices,
            "entities": self.entities.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "states": self.states,
            "states_from_ha": self.states_from_ha,
            "platforms": self.platforms,
            "found_helpers": self.found_helpers,
            "helpers": self.helpers,
            "found_automations": self.found_automations,
            "automations": self.automations,
            "automation_drafts": self.automation_drafts,
            "found_scripts": self.found_scripts,
            "scripts": self.scripts,
            "found_scenes": self.found_scenes,
            "scenes": self.scenes,
            "found_energy": self.found_energy,
            "energy": self.energy,
            "skipped": self.skipped.iter().map(|s| json!({"kind": s.kind, "what": s.what, "why": s.why})).collect::<Vec<_>>(),
        })
    }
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
    let total: u64 =
        wanted_files().iter().filter_map(|f| std::fs::metadata(ha_dir.join(f)).ok()).map(|m| m.len()).sum();
    if total > MAX_TOTAL_BYTES {
        bail!(
            "the Home Assistant files an import reads come to {} MiB, more than the {} MiB it takes",
            total >> 20,
            MAX_TOTAL_BYTES >> 20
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
    match read_data(&storage.join("energy")) {
        Ok(v) => src.energy = v,
        Err(e) => src.skipped.push(Skipped { kind: "file", what: "energy".into(), why: format!("{e:#}") }),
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
    read_yaml_items(ha_dir, &mut src);
    Ok(src)
}

/// A YAML file in HA's folder, or `None` if there's no such file.
fn read_yaml(path: &Path) -> Result<Option<Value>> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if meta.len() > crate::ha_yaml::MAX_BYTES {
        bail!("larger than {} MiB", crate::ha_yaml::MAX_BYTES >> 20);
    }
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    crate::ha_yaml::parse(&text).map(Some).map_err(|e| anyhow!("not valid YAML: {e}"))
}

/// The id HA's entity registry gives the entity a YAML item made (`automation.wake_up` for the
/// automation whose `id` is 1700000000000), as its object id.
fn registered_id(entities: &[EntityEntry], domain: &str, platform: &str, unique_id: &str) -> Option<String> {
    entities
        .iter()
        .find(|e| {
            e.platform == platform
                && e.unique_id == unique_id
                && e.entity_id.as_str().starts_with(&format!("{domain}."))
        })
        .and_then(|e| e.entity_id.as_str().split_once('.').map(|(_, o)| o.to_owned()))
        .filter(|o| runewatt_automation::valid_id(o))
}

/// A value's text, for ids HA writes as strings or numbers.
fn text_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The first of `choices` that's a valid id and not taken, else the first with `_2`, `_3`, ...
fn unique_id(choices: &[Option<String>], fallback: &str, taken: &mut HashSet<String>) -> String {
    let valid: Vec<&String> = choices.iter().flatten().filter(|c| runewatt_automation::valid_id(c)).collect();
    let id = valid.iter().find(|c| !taken.contains(c.as_str())).map(|c| (*c).clone()).unwrap_or_else(|| {
        let base = valid.first().map_or(fallback, |c| c.as_str());
        let base = &base[..base.len().min(56)];
        (2..).map(|n| format!("{base}_{n}")).find(|c| !taken.contains(c)).expect("some suffix is free")
    });
    taken.insert(id.clone());
    id
}

/// Automations, scripts and scenes from the YAML files HA's editors write.
fn read_yaml_items(ha_dir: &Path, src: &mut Source) {
    let file = |name: &str, src: &mut Source| match read_yaml(&ha_dir.join(name)) {
        Ok(v) => v.unwrap_or(Value::Null),
        Err(e) => {
            src.skipped.push(Skipped { kind: "file", what: name.to_owned(), why: format!("{e:#}") });
            Value::Null
        }
    };
    // Each item, unless it uses a tag that can't be followed from here.
    let usable = |kind: &'static str, what: &str, v: &Value, skipped: &mut Vec<Skipped>| -> bool {
        if !v.is_object() {
            skipped.push(Skipped { kind, what: what.to_owned(), why: "isn't a mapping".into() });
            return false;
        }
        let tags = crate::ha_yaml::tags(v);
        if !tags.is_empty() {
            let why = format!("uses {}, which isn't brought over", tags.join(" and "));
            skipped.push(Skipped { kind, what: what.to_owned(), why });
            return false;
        }
        true
    };
    let list = |v: Value, name: &str, src: &mut Source| match v {
        Value::Array(a) => a,
        Value::Null => Vec::new(),
        _ => {
            src.skipped.push(Skipped { kind: "file", what: name.to_owned(), why: "isn't a list".into() });
            Vec::new()
        }
    };

    let autos = list(file("automations.yaml", src), "automations.yaml", src);
    src.found_yaml[0] = autos.len();
    let mut taken = HashSet::new();
    for v in autos.into_iter().take(MAX_ENTRIES) {
        let ha_id = text_of(v.get("id"));
        let alias = text_of(v.get("alias"));
        let what = alias.clone().or_else(|| ha_id.clone()).unwrap_or_else(|| "(no name)".into());
        if !usable("automation", &what, &v, &mut src.skipped) {
            continue;
        }
        let registered = ha_id.as_deref().and_then(|u| registered_id(&src.entities, "automation", "automation", u));
        let id = unique_id(
            &[registered, ha_id, alias.as_deref().map(runewatt_core::entity_id::slugify)],
            "automation",
            &mut taken,
        );
        src.automations.push((id, v));
    }

    match file("scripts.yaml", src) {
        Value::Object(m) => {
            src.found_yaml[1] = m.len();
            for (key, v) in m.into_iter().take(MAX_ENTRIES) {
                if usable("script", &key, &v, &mut src.skipped) {
                    src.scripts.push((key, v));
                }
            }
        }
        Value::Null => {}
        _ => src.skipped.push(Skipped {
            kind: "file",
            what: "scripts.yaml".into(),
            why: "isn't a mapping of scripts".into(),
        }),
    }

    let scenes = list(file("scenes.yaml", src), "scenes.yaml", src);
    src.found_yaml[2] = scenes.len();
    let mut taken = HashSet::new();
    for v in scenes.into_iter().take(MAX_ENTRIES) {
        let ha_id = text_of(v.get("id"));
        let name = text_of(v.get("name"));
        let what = name.clone().or_else(|| ha_id.clone()).unwrap_or_else(|| "(no name)".into());
        if !usable("scene", &what, &v, &mut src.skipped) {
            continue;
        }
        // The entity HA made for it keeps its id, so dashboards and automations still find it.
        let registered = ha_id.as_deref().and_then(|u| registered_id(&src.entities, "scene", "homeassistant", u));
        let id = unique_id(
            &[registered, name.as_deref().map(runewatt_core::entity_id::slugify), ha_id],
            "scene",
            &mut taken,
        );
        src.scenes.push((id, v));
    }
}

/// Bring HA's automations, scripts and scenes into `config_dir` (or, with `write` false, work
/// out what would come). `runewatt` has the registries with HA's entities already in.
fn import_yaml(runewatt: &Runewatt, config_dir: &Path, yaml: Yaml, write: bool, report: &mut Report) -> Result<()> {
    record_yaml(yaml, report, |kind, items| match kind {
        Kind::Automation => crate::automations::import_ha(runewatt, config_dir, items, write),
        Kind::Script => crate::scripts::import_ha(runewatt, config_dir, items, write),
        Kind::Scene => crate::scenes::import_ha(runewatt, config_dir, items, write),
    })
}

#[derive(Clone, Copy)]
enum Kind {
    Automation,
    Script,
    Scene,
}

/// Bring each kind in with `bring`, and put what became of each in the report.
fn record_yaml(
    (items, found): Yaml,
    report: &mut Report,
    mut bring: impl FnMut(Kind, Vec<(String, Value)>) -> Result<Vec<(String, Fate)>>,
) -> Result<()> {
    let [autos, scripts, scenes] = items;
    [report.found_automations, report.found_scripts, report.found_scenes] = found;
    let names = |items: &[(String, Value)], key: &str| -> HashMap<String, String> {
        items.iter().map(|(id, v)| (id.clone(), text_of(v.get(key)).unwrap_or_else(|| id.clone()))).collect()
    };
    let (an, sn, cn) = (names(&autos, "alias"), names(&scripts, "alias"), names(&scenes, "name"));
    let record =
        |kind: &'static str, names: &HashMap<String, String>, fates: Vec<(String, Fate)>, report: &mut Report| {
            for (id, fate) in fates {
                let what = names.get(&id).cloned().unwrap_or_else(|| id.clone());
                match fate {
                    Fate::Added => match kind {
                        "automation" => report.automations.push(id),
                        "script" => report.scripts.push(id),
                        _ => report.scenes.push(id),
                    },
                    Fate::Draft(why) => {
                        report.automations.push(id.clone());
                        report.automation_drafts.push(id);
                        report.skipped.push(Skipped { kind: "automation draft", what, why });
                    }
                    Fate::Left(why) => report.skipped.push(Skipped { kind, what, why }),
                }
            }
        };
    if !autos.is_empty() {
        let f = bring(Kind::Automation, autos)?;
        record("automation", &an, f, report);
    }
    if !scripts.is_empty() {
        let f = bring(Kind::Script, scripts)?;
        record("script", &sn, f, report);
    }
    if !scenes.is_empty() {
        let f = bring(Kind::Scene, scenes)?;
        record("scene", &cn, f, report);
    }
    Ok(())
}

/// The `data.<list>` array of an HA storage file (`data` itself when `list` is empty), or `None`
/// if there's no such file.
/// The `data` of an HA storage file, or None when there's no such file.
fn read_data(path: &Path) -> Result<Option<Value>> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if meta.len() > MAX_FILE_BYTES {
        bail!("{} is too large ({} bytes)", path.display(), meta.len());
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut v: Value = serde_json::from_slice(&bytes).with_context(|| format!("{} is not JSON", path.display()))?;
    match v.get_mut("data").map(Value::take) {
        Some(d @ Value::Object(_)) => Ok(Some(d)),
        _ => bail!("{} isn't a Home Assistant storage file", path.display()),
    }
}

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
    let yaml = take_yaml(&mut src);
    let energy = src.energy.take();
    let (mut report, _) = import_into(&mem, src);
    plan_helpers(config_dir, helpers, &mut report)?;
    plan_energy(stored_energy(config_dir)?, energy, &mut report);
    import_yaml(&mem, config_dir, yaml, false, &mut report)?;
    Ok(report)
}

/// Automations, scripts and scenes with their ids, and how many of each HA has.
type Yaml = ([Vec<(String, Value)>; 3], [usize; 3]);

fn take_yaml(src: &mut Source) -> Yaml {
    (
        [std::mem::take(&mut src.automations), std::mem::take(&mut src.scripts), std::mem::take(&mut src.scenes)],
        src.found_yaml,
    )
}

fn stored_energy(config_dir: &Path) -> Result<bool> {
    Ok(crate::energy::stored(config_dir).context("reading the energy settings already here")?.is_some())
}

/// HA's energy settings, checked, if they come over: only when there are none here (`have`).
fn plan_energy(have: bool, ha: Option<Value>, report: &mut Report) -> Option<Value> {
    let prefs = match crate::energy::check(&ha?) {
        Ok(Some(p)) => p,
        Ok(None) => return None,
        Err(e) => {
            report.found_energy = 1;
            report.skipped.push(Skipped { kind: "file", what: "energy".into(), why: e });
            return None;
        }
    };
    report.found_energy = 1;
    if have {
        report.skipped.push(Skipped {
            kind: "file",
            what: "energy".into(),
            why: "Runewatt has energy settings already, which are kept".into(),
        });
        return None;
    }
    report.energy = 1;
    Some(prefs)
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
        if !check_helpers(domain, items, &mut have, report).is_empty() {
            out.push((domain, have));
        }
    }
    Ok(out)
}

/// Check HA's helpers of one kind against `have`, adding the ones that pass to it. Returns them.
fn check_helpers(
    domain: &'static str,
    items: Vec<Map<String, Value>>,
    have: &mut Vec<Map<String, Value>>,
    report: &mut Report,
) -> Vec<Map<String, Value>> {
    let mut new = Vec::new();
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
                    have.push(item.clone());
                    new.push(item);
                }
                Err(e) => report.skipped.push(Skipped { kind: "helper", what, why: e }),
            }
        }
    }
    new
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
    let yaml = take_yaml(&mut src);
    let energy = src.energy.take();
    let (mut report, states) = import_into(&runewatt, src);
    for (domain, items) in plan_helpers(config_dir, helpers, &mut report)? {
        crate::helpers::save_items(config_dir, domain, &items)
            .with_context(|| format!("saving the {domain} helpers"))?;
    }
    if let Some(prefs) = plan_energy(stored_energy(config_dir)?, energy, &mut report) {
        crate::energy::store_prefs(config_dir, &prefs).context("saving the energy settings")?;
    }
    // Checked against the registries with HA's entities in.
    let done = import_yaml(&runewatt, config_dir, yaml, true, &mut report);
    runewatt.registries.close();
    done?;
    if !states.is_empty() {
        save_states(config_dir, states)?;
    }
    Ok(report)
}

// ----------------------------------------------------------------- from the web app

/// The files of HA's config folder an import reads (paths from the folder), and nothing else:
/// the web app sends only these, never HA's database or secrets.
pub fn wanted_files() -> Vec<String> {
    let mut v: Vec<String> =
        ["core.area_registry", "core.device_registry", "core.entity_registry", "core.restore_state"]
            .iter()
            .chain(crate::helpers::DOMAINS)
            .chain(&["energy"])
            .map(|f| format!(".storage/{f}"))
            .collect();
    v.extend(["automations.yaml", "scripts.yaml", "scenes.yaml"].map(str::to_owned));
    v
}

/// Put the files sent from the web app (`{path: text}`) in a new folder laid out as HA's, to read
/// from. Anything but `wanted_files` is ignored; each file and all of them together are held to
/// the sizes a read from a folder is.
pub fn unpack(files: &Map<String, Value>, under: &Path) -> Result<tempfile::TempDir> {
    let wanted = wanted_files();
    let mut keep = Vec::new();
    let mut total = 0u64;
    for (path, text) in files {
        let path = path.trim_start_matches("./");
        let Some(text) = text.as_str() else { bail!("{path}: expected the file's text") };
        if wanted.iter().any(|w| w == path) {
            check_size(path, text.len(), &mut total)?;
            keep.push((path, text));
        }
    }
    let dir =
        tempfile::Builder::new().prefix(".import-ha-").tempdir_in(under).context("making a folder to read from")?;
    std::fs::create_dir(dir.path().join(".storage")).context("making a folder to read from")?;
    for (path, text) in keep {
        std::fs::write(dir.path().join(path), text).with_context(|| format!("keeping {path}"))?;
    }
    Ok(dir)
}

/// Count a file of `len` bytes towards an import's `total`: refused past [`MAX_FILE_BYTES`] for
/// one file or [`MAX_TOTAL_BYTES`] for all.
fn check_size(path: &str, len: usize, total: &mut u64) -> Result<()> {
    let len = len as u64;
    if len > MAX_FILE_BYTES {
        bail!("{path} is {} MiB, more than the {} MiB a file may be", len >> 20, MAX_FILE_BYTES >> 20);
    }
    *total += len;
    if *total > MAX_TOTAL_BYTES {
        bail!("the Home Assistant files come to more than the {} MiB an import takes", MAX_TOTAL_BYTES >> 20);
    }
    Ok(())
}

/// Remove folders `unpack` left behind (the server stopped mid-import), as they hold copies of
/// HA's files.
pub fn sweep(config_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(config_dir) else { return };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with(".import-ha-") && e.path().is_dir() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// The running server's parts an import from the web app adds to.
pub struct Live {
    pub runewatt: Runewatt,
    pub config_dir: PathBuf,
    pub helpers: Arc<crate::helpers::Helpers>,
    pub automations: Arc<crate::automations::AutomationSystem>,
    pub scripts: Arc<crate::scripts::ScriptSystem>,
    pub scenes: Arc<crate::scenes::SceneSystem>,
    /// The bridge, whose address and token an import from a running Home Assistant can use.
    pub bridge: Option<Arc<crate::ha_bridge::HaBridge>>,
    /// The energy dashboard's settings, which an import fills in if they're empty.
    pub energy: Option<Arc<crate::energy::Energy>>,
    /// One import at a time.
    pub busy: parking_lot::Mutex<()>,
}

impl Live {
    /// Import from `ha_dir` into the running server, as `apply` does with it stopped; with
    /// `write` false, only work out what would come (on a copy of the registries).
    pub fn import(&self, ha_dir: &Path, write: bool) -> Result<Report> {
        let _one = self.busy.lock();
        let mut src = read(ha_dir)?;
        let helpers = std::mem::take(&mut src.helpers);
        let yaml = take_yaml(&mut src);
        let energy = src.energy.take();
        let target = if write {
            self.runewatt.clone()
        } else {
            let mem = Runewatt::new_in_memory();
            mem.registries.areas.import(self.runewatt.registries.areas.list());
            mem.registries.devices.import(self.runewatt.registries.devices.list());
            mem.registries.entities.import(self.runewatt.registries.entities.list());
            mem
        };
        let (mut report, states) = import_into(&target, src);
        for (domain, items) in helpers {
            report.found_helpers += items.len();
            let mut have = self.helpers.items(domain);
            let new = check_helpers(domain, items, &mut have, &mut report);
            if write && !new.is_empty() {
                self.helpers
                    .add_imported(domain, new)
                    .map_err(|e| anyhow!("adding the {domain} helpers: {}", e.message))?;
            }
        }
        let have = self.energy.as_ref().is_none_or(|e| e.prefs().is_some());
        if let Some(prefs) = plan_energy(have, energy, &mut report)
            && write
            && let Some(e) = &self.energy
        {
            e.import(prefs).map_err(|e| anyhow!("saving the energy settings: {}", e.message))?;
        }
        // Checked against the registries with HA's entities in.
        record_yaml(yaml, &mut report, |kind, items| match kind {
            Kind::Automation => self.automations.import_ha_live(&target, items, write),
            Kind::Script => self.scripts.import_ha_live(&target, items, write),
            Kind::Scene => self.scenes.import_ha_live(&target, items, write),
        })?;
        if write {
            // Kept for the next start as well (the saver leaves placeholders out).
            let _saving = restore::SAVING.lock();
            save_states(&self.config_dir, states.clone())?;
            restore::put_up(&self.runewatt, states);
        }
        Ok(report)
    }

    /// Import the files sent from the web app (see `unpack`).
    pub fn import_files(&self, files: &Map<String, Value>, write: bool) -> Result<Report> {
        let dir = unpack(files, &self.config_dir)?;
        self.import(dir.path(), write)
    }
}

// ----------------------------------------------------------------- from a running Home Assistant

/// Most automations, scripts or scenes asked for one at a time.
const MAX_CONFIGS: usize = 5_000;

/// Ask a running Home Assistant for what an import reads, laid out as the files of its config
/// folder (`unpack` takes them): the registries, the helpers and the current states over its
/// WebSocket API, each automation's and script's config the same way, and each scene's over REST
/// (there's no WebSocket command for it). Needs an administrator's token. Automations, scripts and
/// scenes from YAML packages come too, as Home Assistant has loaded them.
pub async fn fetch_running(address: &str, token: &str) -> Result<Map<String, Value>> {
    use crate::ha_bridge::link;
    let ws = crate::ha_bridge::rules::websocket_url(address).map_err(|e| anyhow!(e))?;
    if token.trim().is_empty() {
        bail!("Give an access token: in Home Assistant, your profile › Security › Long-lived access tokens");
    }
    let (link, _events, _hello) = link::connect(&ws, token.trim()).await.map_err(|e| anyhow!("{e}"))?;
    let call = |msg: Value| {
        let link = link.clone();
        async move { link.call(msg).await }
    };
    let list = |ty: &'static str| async move {
        match call(json!({"type": ty})).await {
            Ok(Value::Array(a)) => Ok(a),
            Ok(_) => Err(anyhow!("Home Assistant answered {ty} with something else")),
            Err(e) => Err(anyhow!("Home Assistant didn't give {ty} ({e}): use an administrator's token")),
        }
    };
    let (areas, devices, entities, states) = tokio::join!(
        list("config/area_registry/list"),
        list("config/device_registry/list"),
        list("config/entity_registry/list"),
        list("get_states")
    );
    let (areas, devices, entities, states) = (areas?, devices?, entities?, states?);
    let storage =
        |key: &str, data: Value| json!({"version": 1, "minor_version": 1, "key": key, "data": data}).to_string();
    let mut files = Map::new();
    let mut total = 0u64;
    let mut put = |path: String, text: String| -> Result<()> {
        check_size(&path, text.len(), &mut total)?;
        files.insert(path, Value::String(text));
        Ok(())
    };
    put(".storage/core.area_registry".into(), storage("core.area_registry", json!({"areas": areas})))?;
    put(".storage/core.device_registry".into(), storage("core.device_registry", json!({"devices": devices})))?;
    put(".storage/core.entity_registry".into(), storage("core.entity_registry", json!({"entities": entities})))?;
    let saved: Vec<Value> = states.iter().map(|s| json!({"state": s, "last_seen": s["last_updated"]})).collect();
    put(".storage/core.restore_state".into(), storage("core.restore_state", Value::Array(saved)))?;
    // Not set up there: not_found.
    if let Ok(prefs @ Value::Object(_)) = call(json!({"type": "energy/get_prefs"})).await {
        put(".storage/energy".into(), storage("energy", prefs))?;
    }
    for &domain in crate::helpers::DOMAINS {
        // A helper kind Home Assistant hasn't loaded answers unknown_command: there are none.
        if let Ok(Value::Array(items)) = call(json!({"type": format!("{domain}/list")})).await {
            put(format!(".storage/{domain}"), storage(domain, json!({"items": items})))?;
        }
    }
    // Automations, scripts and scenes count towards the same total as they arrive.
    let mut yaml_total = 0u64;
    let mut count = |what: &str, c: &Value| check_size(what, c.to_string().len(), &mut yaml_total);
    let ids = |domain: &str| -> Vec<(String, Option<String>)> {
        states
            .iter()
            .filter_map(|s| {
                let e = s["entity_id"].as_str()?;
                e.strip_prefix(domain)?.strip_prefix('.')?;
                Some((e.to_owned(), s["attributes"]["id"].as_str().map(str::to_owned)))
            })
            .take(MAX_CONFIGS)
            .collect()
    };
    let config = |ty: &'static str, entity: String| async move {
        call(json!({"type": ty, "entity_id": entity})).await.ok().map(|r| r["config"].clone()).filter(Value::is_object)
    };
    let mut automations = Vec::new();
    for (e, _) in ids("automation") {
        if let Some(c) = config("automation/config", e).await {
            count("automations.yaml", &c)?;
            automations.push(c);
        }
    }
    let mut scripts = Map::new();
    for (e, _) in ids("script") {
        let key = e.trim_start_matches("script.").to_owned();
        if let Some(c) = config("script/config", e).await {
            count("scripts.yaml", &c)?;
            scripts.insert(key, c);
        }
    }
    // Scenes made in Home Assistant's editor have an id; their config is only over REST.
    let base = ws.strip_suffix("/api/websocket").unwrap_or(&ws).replacen("ws", "http", 1);
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .context("making an HTTP client")?;
    let mut scenes = Vec::new();
    for (_, id) in ids("scene") {
        let Some(id) = id else { continue };
        let url = format!("{base}/api/config/scene/config/{}", urlencoding(&id));
        let Ok(r) = client.get(&url).bearer_auth(token.trim()).send().await else { continue };
        if !r.status().is_success() {
            continue;
        }
        if let Some(b) = body_up_to(r, MAX_SCENE_BYTES).await
            && let Ok(c @ Value::Object(_)) = serde_json::from_slice::<Value>(&b)
        {
            count("scenes.yaml", &c)?;
            scenes.push(c);
        }
    }
    // JSON is YAML, so these read as the files Home Assistant's editors write.
    put("automations.yaml".into(), Value::Array(automations).to_string())?;
    put("scripts.yaml".into(), Value::Object(scripts).to_string())?;
    put("scenes.yaml".into(), Value::Array(scenes).to_string())?;
    Ok(files)
}

/// The most one scene's config read over REST may be: a scene of hundreds of entities is tens of
/// kilobytes.
const MAX_SCENE_BYTES: usize = 4 << 20;

/// A response's body, or `None` if it fails or runs past `max` bytes (read no further).
async fn body_up_to(mut r: reqwest::Response, max: usize) -> Option<Vec<u8>> {
    if r.content_length().is_some_and(|n| n > max as u64) {
        return None;
    }
    let mut out = Vec::new();
    while let Some(chunk) = r.chunk().await.ok()? {
        if out.len() + chunk.len() > max {
            return None;
        }
        out.extend_from_slice(&chunk);
    }
    Some(out)
}

/// `id` as one path segment.
fn urlencoding(id: &str) -> String {
    id.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Most entries the web app's `files` may hold: an import reads a few dozen.
const MAX_UPLOAD_FILES: usize = 256;

/// What `POST /api/runewatt/import_ha` takes. Read as it's parsed, so too many files is refused
/// before they're all kept, and files the import doesn't read aren't kept at all.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct ImportRequest {
    files: UploadedFiles,
    from: Option<FromHa>,
    apply: bool,
}

/// The `files` sent: path → text, only those in [`wanted_files`].
#[derive(Default)]
struct UploadedFiles(Map<String, Value>);

impl<'de> serde::Deserialize<'de> for UploadedFiles {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = UploadedFiles;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("files by path, as text")
            }
            fn visit_unit<E>(self) -> std::result::Result<UploadedFiles, E> {
                Ok(UploadedFiles::default())
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> std::result::Result<UploadedFiles, A::Error> {
                use serde::de::Error as _;
                let wanted = wanted_files();
                let (mut out, mut n) = (Map::new(), 0);
                while let Some(path) = a.next_key::<String>()? {
                    n += 1;
                    if n > MAX_UPLOAD_FILES {
                        return Err(A::Error::custom(format!(
                            "more than {MAX_UPLOAD_FILES} files: send only the ones an import reads"
                        )));
                    }
                    if wanted.iter().any(|w| w == path.trim_start_matches("./")) {
                        let text: String = a.next_value()?;
                        out.insert(path, Value::String(text));
                    } else {
                        a.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(UploadedFiles(out))
            }
        }
        d.deserialize_any(V)
    }
}

/// `from`: `"bridge"`, or a running Home Assistant's `{url, token}`.
enum FromHa {
    Bridge,
    Running { url: String, token: String },
}

impl<'de> serde::Deserialize<'de> for FromHa {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = FromHa;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("from is \"bridge\" or {url, token}")
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> std::result::Result<FromHa, E> {
                if s == "bridge" { Ok(FromHa::Bridge) } else { Err(E::custom("from is \"bridge\" or {url, token}")) }
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> std::result::Result<FromHa, A::Error> {
                let (mut url, mut token) = (String::new(), String::new());
                while let Some(k) = a.next_key::<String>()? {
                    match k.as_str() {
                        "url" => url = a.next_value()?,
                        "token" => token = a.next_value()?,
                        _ => {
                            a.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(FromHa::Running { url, token })
            }
        }
        d.deserialize_any(V)
    }
}

/// Where to import from: the files the web app sent, or a running Home Assistant.
async fn files_for(live: &Live, req: ImportRequest) -> Result<Map<String, Value>> {
    match req.from {
        None => Ok(req.files.0),
        Some(FromHa::Bridge) => {
            let o = live.bridge.as_ref().map(|b| b.options()).unwrap_or_default();
            if o.url.trim().is_empty() || o.token.is_empty() {
                bail!("The bridge has no Home Assistant address and token yet: give them here instead");
            }
            fetch_running(&o.url, &o.token).await
        }
        Some(FromHa::Running { url, token }) => fetch_running(&url, &token).await,
    }
}

/// `POST /api/runewatt/import_ha`: preview or apply an import from the web app.
pub fn routes(live: Arc<Live>) -> Vec<runewatt_api::routes::RouteSpec> {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use runewatt_api::Authed;
    use runewatt_api::routes::RouteSpec;
    use runewatt_api::scope::Need;
    vec![
        RouteSpec::post(
            "/api/runewatt/import_ha",
            "import_ha",
            "import",
            Need::Admin,
            "Bring a Home Assistant setup over: its areas, devices, entities, helpers, automations, scripts and scenes",
            move || {
                let live = live.clone();
                axum::routing::post(move |Authed(_): Authed, body: bytes::Bytes| {
                    let live = live.clone();
                    async move {
                        let req: ImportRequest = match serde_json::from_slice(&body) {
                            Ok(r) => r,
                            Err(e) => {
                                let message = format!("expected {{files, apply}}: {e}");
                                return (StatusCode::BAD_REQUEST, axum::Json(json!({"message": message})))
                                    .into_response();
                            }
                        };
                        let apply = req.apply;
                        let files = match files_for(&live, req).await {
                            Ok(f) => f,
                            Err(e) => {
                                return (StatusCode::BAD_REQUEST, axum::Json(json!({"message": format!("{e:#}")})))
                                    .into_response();
                            }
                        };
                        let done = tokio::task::spawn_blocking(move || live.import_files(&files, apply)).await;
                        match done {
                            Ok(Ok(r)) => axum::Json(json!({"applied": apply, "report": r.to_json()})).into_response(),
                            Ok(Err(e)) => (StatusCode::BAD_REQUEST, axum::Json(json!({"message": format!("{e:#}")})))
                                .into_response(),
                            Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"message": e.to_string()})))
                                .into_response(),
                        }
                    }
                })
                // HA's registries can be tens of megabytes.
                .layer(axum::extract::DefaultBodyLimit::max(MAX_UPLOAD_BYTES))
            },
        )
        .body(json!({"type": "object", "properties": {
            "files": {"type": "object", "description": "Files of HA's config folder by path (.storage/core.entity_registry, automations.yaml, ...), as text"},
            "from": {"description": "Instead of files, a running Home Assistant: {url, token} (an administrator's long-lived token), or \"bridge\" for the bridge's address and token"},
            "apply": {"type": "boolean", "description": "Import (true) or only say what would come (false)"},
        }}))
        .not_for_agents(),
    ]
}

/// The most the web app may send at once.
const MAX_UPLOAD_BYTES: usize = 128 << 20;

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

    /// What the web app sends is held to a number of files and to sizes, with a clear refusal,
    /// and files the import doesn't read aren't kept.
    #[test]
    fn uploads_are_held_to_a_count_and_sizes() {
        let parse = |v: Value| serde_json::from_value::<ImportRequest>(v);
        let many: Map<String, Value> = (0..=MAX_UPLOAD_FILES).map(|i| (format!("f{i}"), json!(""))).collect();
        let e = parse(json!({"files": many})).err().unwrap();
        assert!(e.to_string().contains("more than 256 files"), "{e}");
        let r =
            parse(json!({"files": {"automations.yaml": "[]", "secrets.yaml": "x: y", "junk": [[1]]}, "apply": true}))
                .unwrap();
        assert!(r.apply && r.from.is_none());
        assert_eq!(r.files.0.keys().collect::<Vec<_>>(), ["automations.yaml"]);
        assert!(parse(json!({"files": {"scenes.yaml": 1}})).is_err(), "a file is text");
        assert!(matches!(parse(json!({"from": "bridge"})).unwrap().from, Some(FromHa::Bridge)));
        let r = parse(json!({"from": {"url": "http://ha:8123", "token": "t", "other": {"deep": [1]}}})).unwrap();
        assert!(matches!(r.from, Some(FromHa::Running { url, token }) if url == "http://ha:8123" && token == "t"));
        assert!(parse(json!({"from": "elsewhere"})).is_err());
        assert!(parse(json!({"files": null, "from": null})).unwrap().files.0.is_empty());

        let mut total = 0;
        let e = check_size("a", (MAX_FILE_BYTES + 1) as usize, &mut total).unwrap_err();
        assert!(e.to_string().contains("more than the 128 MiB a file may be"), "{e}");
        check_size("a", (MAX_FILE_BYTES - 1) as usize, &mut total).unwrap();
        check_size("b", (MAX_FILE_BYTES - 1) as usize, &mut total).unwrap();
        let e = check_size("c", 4, &mut total).unwrap_err();
        assert!(e.to_string().contains("more than the 256 MiB an import takes"), "{e}");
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
