//! The energy dashboard's settings, as Home Assistant keeps them (docs/energy.md): which meters
//! measure the grid, solar panels, a battery, gas and water, and which devices to show, in
//! `.storage/energy`. Home Assistant's `energy/get_prefs`, `energy/save_prefs`, `energy/info`
//! and `energy/validate`; the figures come from long-term statistics (`statistics.rs`).

use crate::statistics::Statistics;
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::Runewatt;
use runewatt_core::storage::Store;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SOURCE_TYPES: [&str; 5] = ["grid", "solar", "battery", "gas", "water"];
const MAX_SOURCES: usize = 50;
const MAX_FLOWS: usize = 20;
const MAX_DEVICES: usize = 200;
/// The longest a statistic id or name may be.
const MAX_TEXT: usize = 255;

const ENERGY_UNITS: [&str; 8] = ["Wh", "kWh", "MWh", "GWh", "J", "kJ", "MJ", "GJ"];
const VOLUME_UNITS: [&str; 6] = ["m³", "ft³", "L", "mL", "gal", "CCF"];

/// The energy dashboard's settings.
pub struct Energy {
    runewatt: Runewatt,
    statistics: Arc<Statistics>,
    config_dir: Option<PathBuf>,
    /// None until saved once (`energy/get_prefs` then answers `not_found`, as in HA).
    prefs: Mutex<Option<Value>>,
}

fn store(dir: Option<&PathBuf>) -> Option<Store> {
    Store::new(dir.map(PathBuf::as_path), "energy", 1, 1)
}

/// Home Assistant's energy settings (the `data` of its `.storage/energy`) checked, or None when
/// they choose nothing.
pub fn check(v: &Value) -> Result<Option<Value>, String> {
    let n = normalize(v)?;
    let empty = n["energy_sources"].as_array().is_none_or(Vec::is_empty)
        && n["device_consumption"].as_array().is_none_or(Vec::is_empty);
    Ok((!empty).then_some(n))
}

/// The settings kept in `config_dir` (for an import with the server stopped).
pub fn stored(config_dir: &Path) -> Result<Option<Value>, runewatt_core::storage::StorageError> {
    match Store::new(Some(config_dir), "energy", 1, 1) {
        Some(s) => s.load::<Value>(),
        None => Ok(None),
    }
}

/// Keep `prefs` (already checked) in `config_dir`.
pub fn store_prefs(config_dir: &Path, prefs: &Value) -> Result<(), runewatt_core::storage::StorageError> {
    match Store::new(Some(config_dir), "energy", 1, 1) {
        Some(s) => s.save(prefs),
        None => Ok(()),
    }
}

impl Energy {
    pub fn load(runewatt: Runewatt, statistics: Arc<Statistics>, config_dir: Option<PathBuf>) -> Arc<Self> {
        let prefs = match store(config_dir.as_ref()).map(|s| s.load::<Value>()) {
            Some(Ok(Some(v))) => normalize(&v).ok(),
            Some(Err(e)) => {
                tracing::warn!("reading the energy settings: {e}");
                None
            }
            _ => None,
        };
        Arc::new(Self { runewatt, statistics, config_dir, prefs: Mutex::new(prefs) })
    }

    pub fn prefs(&self) -> Option<Value> {
        self.prefs.lock().clone()
    }

    /// The settings a token sees: only the sources and devices whose every meter, price and
    /// cost entity it may read. `validate` checks the same list, so positions still match.
    fn prefs_for(&self, may_read: impl Fn(&str) -> bool) -> Option<Value> {
        let mut prefs = self.prefs()?;
        for k in ["energy_sources", "device_consumption"] {
            if let Some(items) = prefs[k].as_array_mut() {
                items.retain(|item| entities(item).iter().all(|e| may_read(e)));
            }
        }
        Some(prefs)
    }

    /// Replace the parts given (`energy_sources`, `device_consumption`), keeping the others.
    pub fn save(&self, changes: &Value) -> Result<Value, WsError> {
        let mut next = self.prefs().unwrap_or_else(|| json!({"energy_sources": [], "device_consumption": []}));
        for k in ["energy_sources", "device_consumption"] {
            if let Some(v) = changes.get(k) {
                next[k] = v.clone();
            }
        }
        let next = normalize(&next).map_err(WsError::invalid)?;
        if let Some(s) = store(self.config_dir.as_ref()) {
            s.save(&next).map_err(|e| WsError::new("unknown_error", format!("saving the energy settings: {e}")))?;
        }
        *self.prefs.lock() = Some(next.clone());
        Ok(next)
    }

    /// Take settings from an import (checked): only when there are none yet.
    pub fn import(&self, prefs: Value) -> Result<bool, WsError> {
        if self.prefs().is_some() {
            return Ok(false);
        }
        self.save(&prefs)?;
        Ok(true)
    }

    /// What's wrong with each meter chosen, as HA's `energy/validate` gives it: a list of
    /// problems for each source and each device, in order.
    pub fn validate(&self, may_read: impl Fn(&str) -> bool) -> Value {
        let prefs = self.prefs_for(may_read).unwrap_or_else(|| json!({"energy_sources": [], "device_consumption": []}));
        let known: Vec<String> = self
            .statistics
            .metadata(None, Some("sum"))
            .unwrap_or_default()
            .iter()
            .filter_map(|m| m["statistic_id"].as_str().map(str::to_owned))
            .collect();
        let check = |ids: Vec<&str>, kind: &str| -> Value {
            let mut issues: BTreeMap<&'static str, Vec<Value>> = BTreeMap::new();
            for id in ids {
                for (ty, value) in self.problems(id, kind, &known) {
                    issues.entry(ty).or_default().push(json!([id, value]));
                }
            }
            Value::Array(
                issues
                    .into_iter()
                    .map(|(ty, affected)| json!({"type": ty, "affected_entities": affected, "translation_placeholders": null}))
                    .collect(),
            )
        };
        let sources: Vec<Value> = prefs["energy_sources"]
            .as_array()
            .map(|a| a.iter().map(|s| check(stat_ids(s), s["type"].as_str().unwrap_or_default())).collect())
            .unwrap_or_default();
        let devices: Vec<Value> = prefs["device_consumption"]
            .as_array()
            .map(|a| a.iter().map(|d| check(d["stat_consumption"].as_str().into_iter().collect(), "device")).collect())
            .unwrap_or_default();
        json!({"energy_sources": sources, "device_consumption": devices})
    }

    /// One meter's problems: HA's issue type, and the value it saw.
    fn problems(&self, id: &str, kind: &str, known: &[String]) -> Vec<(&'static str, Value)> {
        let mut out = Vec::new();
        let Some(s) = self.runewatt.states.get_str(id) else {
            return vec![("entity_not_defined", Value::Null)];
        };
        if matches!(s.state.as_str(), "unavailable" | "unknown") {
            out.push(("entity_unavailable", json!(s.state)));
        } else if s.state.parse::<f64>().is_err() {
            out.push(("entity_state_non_numeric", json!(s.state)));
        }
        let unit = s.attributes.get("unit_of_measurement").and_then(Value::as_str);
        let (ok, issue) = match kind {
            "gas" => (
                unit.is_some_and(|u| ENERGY_UNITS.contains(&u) || VOLUME_UNITS.contains(&u)),
                "entity_unexpected_unit_gas",
            ),
            "water" => (unit.is_some_and(|u| VOLUME_UNITS.contains(&u)), "entity_unexpected_unit_water"),
            _ => (unit.is_some_and(|u| ENERGY_UNITS.contains(&u)), "entity_unexpected_unit_energy"),
        };
        if !ok {
            out.push((issue, json!(unit)));
        }
        let class = s.attributes.get("state_class").and_then(Value::as_str);
        if !matches!(class, Some("total" | "total_increasing")) {
            out.push(("entity_unexpected_state_class", json!(class)));
        }
        if out.is_empty() && !known.iter().any(|k| k == id) {
            // Fine, but nothing kept yet: statistics are written every five minutes.
            out.push(("statistics_not_defined", Value::Null));
        }
        out
    }
}

/// Every entity or statistic a source or device names: meters, costs and prices.
fn entities(item: &Value) -> Vec<&str> {
    const KEYS: [&str; 7] = [
        "stat_energy_from",
        "stat_energy_to",
        "stat_cost",
        "stat_compensation",
        "entity_energy_price",
        "stat_consumption",
        "included_in_stat",
    ];
    let mut out: Vec<&str> = KEYS.iter().filter_map(|k| item[*k].as_str()).collect();
    for flows in ["flow_from", "flow_to"] {
        if let Some(a) = item[flows].as_array() {
            out.extend(a.iter().flat_map(entities));
        }
    }
    out
}

/// Every statistic a source reads.
fn stat_ids(source: &Value) -> Vec<&str> {
    let mut out: Vec<&str> =
        ["stat_energy_from", "stat_energy_to"].iter().filter_map(|k| source[*k].as_str()).collect();
    for (flows, k) in [("flow_from", "stat_energy_from"), ("flow_to", "stat_energy_to")] {
        if let Some(a) = source[flows].as_array() {
            out.extend(a.iter().filter_map(|f| f[k].as_str()));
        }
    }
    out
}

fn text(v: &Value, what: &str, required: bool) -> Result<Value, String> {
    match v {
        Value::Null if !required => Ok(Value::Null),
        Value::String(s) if !s.is_empty() && s.len() <= MAX_TEXT => Ok(v.clone()),
        _ => Err(format!(
            "{what} must be {}text of up to {MAX_TEXT} characters",
            if required { "" } else { "empty or " }
        )),
    }
}

fn number(v: &Value, what: &str) -> Result<Value, String> {
    match v {
        Value::Null => Ok(Value::Null),
        Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => Ok(v.clone()),
        _ => Err(format!("{what} must be a number")),
    }
}

/// Checks one setting, giving it back as kept.
type Check = fn(&Value, &str) -> Result<Value, String>;

/// Copy `keys` of `from` (each checked by `f`), and nothing else.
fn pick(from: &Value, keys: &[(&str, Check)]) -> Result<Map<String, Value>, String> {
    let mut m = Map::new();
    for (k, f) in keys {
        m.insert((*k).to_owned(), f(from.get(*k).unwrap_or(&Value::Null), k)?);
    }
    Ok(m)
}

fn id(v: &Value, what: &str) -> Result<Value, String> {
    text(v, what, true)
}
fn opt(v: &Value, what: &str) -> Result<Value, String> {
    text(v, what, false)
}

fn list<'a>(v: &'a Value, what: &str, max: usize) -> Result<&'a [Value], String> {
    match v {
        Value::Array(a) if a.len() <= max => Ok(a),
        Value::Array(_) => Err(format!("{what} can hold at most {max}")),
        _ => Err(format!("{what} must be a list")),
    }
}

/// The settings checked, in Home Assistant's shape.
fn normalize(v: &Value) -> Result<Value, String> {
    let mut sources = Vec::new();
    for s in list(v.get("energy_sources").unwrap_or(&json!([])), "energy_sources", MAX_SOURCES)? {
        let ty = s["type"]
            .as_str()
            .filter(|t| SOURCE_TYPES.contains(t))
            .ok_or("each source's type must be grid, solar, battery, gas or water")?;
        let cost: &[(&str, Check)] =
            &[("stat_cost", opt), ("entity_energy_price", opt), ("number_energy_price", number)];
        let mut m = match ty {
            "grid" => {
                let flows = |name: &str, stat: &'static str, paid: &'static str| -> Result<Vec<Value>, String> {
                    list(&s[name], name, MAX_FLOWS)?
                        .iter()
                        .map(|f| {
                            let keys: Vec<(&str, Check)> = vec![
                                (stat, id),
                                (paid, opt),
                                ("entity_energy_price", opt),
                                ("number_energy_price", number),
                            ];
                            pick(f, &keys).map(Value::Object)
                        })
                        .collect()
                };
                let from = flows("flow_from", "stat_energy_from", "stat_cost")?;
                let to = flows("flow_to", "stat_energy_to", "stat_compensation")?;
                let mut m = Map::new();
                m.insert("flow_from".into(), Value::Array(from));
                m.insert("flow_to".into(), Value::Array(to));
                m.insert(
                    "cost_adjustment_day".into(),
                    number(s.get("cost_adjustment_day").unwrap_or(&json!(0)), "cost_adjustment_day")?,
                );
                m
            }
            "solar" => pick(s, &[("stat_energy_from", id), ("config_entry_solar_forecast", |v, _| Ok(v.clone()))])?,
            "battery" => pick(s, &[("stat_energy_from", id), ("stat_energy_to", id)])?,
            _ => {
                let mut m = pick(s, &[("stat_energy_from", id)])?;
                m.extend(pick(s, cost)?);
                m
            }
        };
        m.insert("type".into(), json!(ty));
        sources.push(Value::Object(m));
    }
    let devices: Vec<Value> =
        list(v.get("device_consumption").unwrap_or(&json!([])), "device_consumption", MAX_DEVICES)?
            .iter()
            .map(|d| pick(d, &[("stat_consumption", id), ("name", opt), ("included_in_stat", opt)]).map(Value::Object))
            .collect::<Result<_, _>>()?;
    Ok(json!({"energy_sources": sources, "device_consumption": devices}))
}

/// Home Assistant's `energy/*` commands.
pub struct EnergyExt(pub Arc<Energy>);

impl WsExtension for EnergyExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let prefs = json!({"type": "object", "properties": {
            "energy_sources": {"type": "array", "items": {"type": "object"}},
            "device_consumption": {"type": "array", "items": {"type": "object"}},
        }});
        vec![
            WsCommandSpec::new(
                "energy/get_prefs",
                Need::HistoryRead,
                "The energy dashboard's meters: grid, solar, battery, gas and water sources, and devices (not_found until saved)",
            ),
            WsCommandSpec::new(
                "energy/save_prefs",
                Need::Admin,
                "Choose the energy dashboard's meters (the parts given are replaced)",
            )
            .params(prefs),
            WsCommandSpec::new(
                "energy/info",
                Need::HistoryRead,
                "Cost sensors and solar forecast providers (none yet)",
            ),
            WsCommandSpec::new(
                "energy/validate",
                Need::HistoryRead,
                "What's wrong with each meter chosen, per source and device",
            ),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let e = self.0.clone();
        Some(match ty {
            // Only what the token may read: a lights-only token learns no meter.
            "energy/get_prefs" => async move {
                e.prefs_for(|id| req.scopes.can_read_entity(id)).ok_or_else(|| WsError::not_found("No prefs"))
            }
            .boxed(),
            "energy/save_prefs" => async move { e.save(&req.msg) }.boxed(),
            "energy/info" => async move { Ok(json!({"cost_sensors": {}, "solar_forecast_domains": []})) }.boxed(),
            "energy/validate" => async move {
                tokio::task::spawn_blocking(move || e.validate(|id| req.scopes.can_read_entity(id)))
                    .await
                    .map_err(|x| WsError::new("unknown_error", x.to_string()))
            }
            .boxed(),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_keep_home_assistants_shape_and_nothing_else() {
        let v = json!({"energy_sources": [
            {"type": "grid", "flow_from": [{"stat_energy_from": "sensor.in", "number_energy_price": 0.3, "junk": 1}],
             "flow_to": [{"stat_energy_to": "sensor.out"}], "cost_adjustment_day": 0},
            {"type": "solar", "stat_energy_from": "sensor.sun", "config_entry_solar_forecast": null},
            {"type": "gas", "stat_energy_from": "sensor.gas"},
        ], "device_consumption": [{"stat_consumption": "sensor.dishwasher"}]});
        let n = normalize(&v).unwrap();
        let from = &n["energy_sources"][0]["flow_from"][0];
        assert_eq!(from["number_energy_price"], 0.3);
        assert!(from.get("junk").is_none());
        assert_eq!(n["energy_sources"][0]["flow_to"][0]["stat_compensation"], Value::Null);
        assert_eq!(n["energy_sources"][2]["stat_cost"], Value::Null);
        assert_eq!(n["device_consumption"][0]["name"], Value::Null);
        assert_eq!(stat_ids(&n["energy_sources"][0]), ["sensor.in", "sensor.out"]);
        assert!(normalize(&json!({"energy_sources": [{"type": "wind"}]})).is_err());
        assert!(normalize(&json!({"energy_sources": [{"type": "solar"}]})).is_err(), "a solar source needs its meter");
        assert!(normalize(&json!({"device_consumption": [{"stat_consumption": ""}]})).is_err());
    }
}
