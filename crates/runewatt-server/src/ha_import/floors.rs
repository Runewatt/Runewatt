//! Floors and labels from Home Assistant (`core.floor_registry`, `core.label_registry`). One
//! with the same id or name as a floor or label here is that one; what's imported then refers to
//! it. A floor or label id HA doesn't list is dropped from the areas, devices and entities.

use super::{Report, Skipped, entry, str_of};
use runewatt_core::Runewatt;
use runewatt_core::registry::{FloorEntry, LabelEntry};
use serde_json::Value;
use std::collections::HashMap;

/// Read HA's floor and label entries; ones that don't fit are listed as skipped.
pub(super) fn read(
    floors: Vec<Value>,
    labels: Vec<Value>,
    now: &str,
    skipped: &mut Vec<Skipped>,
) -> (Vec<FloorEntry>, Vec<LabelEntry>) {
    let what = |v: &Value, id: &str| str_of(v, "name").or_else(|| str_of(v, id)).unwrap_or_default();
    let floors = floors
        .into_iter()
        .filter_map(|v| {
            let w = what(&v, "floor_id");
            entry::<FloorEntry>(v, now, "floor", w, skipped, |_| {})
        })
        .collect();
    let labels = labels
        .into_iter()
        .filter_map(|v| {
            let w = what(&v, "label_id");
            entry::<LabelEntry>(v, now, "label", w, skipped, |_| {})
        })
        .collect();
    (floors, labels)
}

/// HA's floor and label ids, each mapped to the id it has here.
#[derive(Default)]
pub(super) struct Ids {
    floors: HashMap<String, String>,
    labels: HashMap<String, String>,
}

impl Ids {
    pub(super) fn floor(&self, id: Option<String>) -> Option<String> {
        id.and_then(|id| self.floors.get(&id).cloned())
    }

    pub(super) fn labels(&self, ids: Vec<String>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in ids {
            if let Some(here) = self.labels.get(&id)
                && !out.contains(here)
            {
                out.push(here.clone());
            }
        }
        out
    }
}

/// Add the floors and labels not here yet, and say what HA's ids are here.
pub(super) fn import(
    runewatt: &Runewatt,
    floors: Vec<FloorEntry>,
    labels: Vec<LabelEntry>,
    report: &mut Report,
) -> Ids {
    let reg = &runewatt.registries;
    let mut ids = Ids::default();
    (report.found_floors, report.found_labels) = (floors.len(), labels.len());

    let have = reg.floors.list();
    ids.floors = have.iter().map(|f| (f.floor_id.clone(), f.floor_id.clone())).collect();
    let mut add = Vec::new();
    for f in floors {
        if ids.floors.contains_key(&f.floor_id) {
            report.skipped.push(Skipped { kind: "floor", what: f.name, why: "already here".into() });
        } else if let Some(h) = have.iter().find(|h| h.name.eq_ignore_ascii_case(&f.name)) {
            ids.floors.insert(f.floor_id.clone(), h.floor_id.clone());
            report.skipped.push(Skipped {
                kind: "floor",
                what: f.name,
                why: "a floor with this name is already here".into(),
            });
        } else {
            ids.floors.insert(f.floor_id.clone(), f.floor_id.clone());
            add.push(f);
        }
    }
    report.floors = reg.floors.import(add);

    let have = reg.labels.list();
    ids.labels = have.iter().map(|l| (l.label_id.clone(), l.label_id.clone())).collect();
    let mut add = Vec::new();
    for l in labels {
        if ids.labels.contains_key(&l.label_id) {
            report.skipped.push(Skipped { kind: "label", what: l.name, why: "already here".into() });
        } else if let Some(h) = have.iter().find(|h| h.name.eq_ignore_ascii_case(&l.name)) {
            ids.labels.insert(l.label_id.clone(), h.label_id.clone());
            report.skipped.push(Skipped {
                kind: "label",
                what: l.name,
                why: "a label with this name is already here".into(),
            });
        } else {
            ids.labels.insert(l.label_id.clone(), l.label_id.clone());
            add.push(l);
        }
    }
    report.labels = reg.labels.import(add);
    ids
}

/// Copy the floors and labels of `from` into `to` (a preview's copy of the registries).
pub(super) fn copy(from: &Runewatt, to: &Runewatt) {
    to.registries.floors.import(from.registries.floors.list());
    to.registries.labels.import(from.registries.labels.list());
}
