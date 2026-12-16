//! The energy dashboard's settings, as Home Assistant keeps them (docs/energy.md): which meters
//! measure the grid, solar panels, a battery, gas and water, and which devices to show, in
//! `.storage/energy`. Home Assistant's `energy/get_prefs`, `energy/save_prefs`, `energy/info`
//! and `energy/validate`; the figures come from long-term statistics (`statistics.rs`).
//!
//! Runewatt adds two settings of its own, kept beside Home Assistant's: `rate_plans` (prices
//! by time of day, season and tier; `energy/rates.rs`) and `solar_forecast_entities`. The cost
//! per hour and the rate in force come from `runewatt/energy/cost` and `runewatt/energy/rates`
//! (`energy/cost.rs`).

mod cost;
mod rates;

use crate::recorder::Recorder;
use crate::statistics::Statistics;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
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
/// The most solar forecast entities shown beside actual production.
const MAX_FORECASTS: usize = 10;
/// Settings of Runewatt's own, beside Home Assistant's.
const OWN_KEYS: [&str; 2] = ["rate_plans", "solar_forecast_entities"];
/// The longest a statistic id or name may be.
const MAX_TEXT: usize = 255;

const ENERGY_UNITS: [&str; 8] = ["Wh", "kWh", "MWh", "GWh", "J", "kJ", "MJ", "GJ"];
const VOLUME_UNITS: [&str; 6] = ["m³", "ft³", "L", "mL", "gal", "CCF"];

/// The energy dashboard's settings.
pub struct Energy {
    runewatt: Runewatt,
    statistics: Arc<Statistics>,
    /// Price entities' history, for hours their statistics don't cover yet.
    recorder: Option<Arc<Recorder>>,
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
    pub fn load(
        runewatt: Runewatt,
        statistics: Arc<Statistics>,
        recorder: Option<Arc<Recorder>>,
        config_dir: Option<PathBuf>,
    ) -> Arc<Self> {
        let prefs = match store(config_dir.as_ref()).map(|s| s.load::<Value>()) {
            Some(Ok(Some(v))) => normalize(&v).ok(),
            Some(Err(e)) => {
                tracing::warn!("reading the energy settings: {e}");
                None
            }
            _ => None,
        };
        Arc::new(Self { runewatt, statistics, recorder, config_dir, prefs: Mutex::new(prefs) })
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
        if let Some(ids) = prefs["solar_forecast_entities"].as_array_mut() {
            ids.retain(|id| id.as_str().is_some_and(&may_read));
        }
        Some(prefs)
    }

    /// Replace the parts given (`energy_sources`, `device_consumption`, `rate_plans`,
    /// `solar_forecast_entities`), keeping the others.
    pub fn save(&self, changes: &Value) -> Result<Value, WsError> {
        let mut next = self.prefs().unwrap_or_else(|| json!({"energy_sources": [], "device_consumption": []}));
        for k in ["energy_sources", "device_consumption"].into_iter().chain(OWN_KEYS) {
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

    fn tz(&self) -> Tz {
        self.runewatt.config.read().time_zone.parse().unwrap_or(Tz::UTC)
    }

    fn currency(&self) -> String {
        self.runewatt.config.read().currency.clone()
    }

    fn unit_of(&self, id: &str) -> Option<String> {
        let s = self.runewatt.states.get_str(id)?;
        s.attributes.get("unit_of_measurement").and_then(Value::as_str).map(str::to_owned)
    }

    /// A price entity's state now, per kWh.
    fn price_now(&self, id: &str) -> Option<f64> {
        let v = self.runewatt.states.get_str(id)?.state.parse::<f64>().ok().filter(|v| v.is_finite())?;
        Some(v * cost::price_factor(self.unit_of(id).as_deref()))
    }

    /// The settings a token sees, as meters and plans.
    fn priced(&self, may_read: impl Fn(&str) -> bool) -> (Vec<cost::Meter>, cost::Plans) {
        let prefs = self.prefs_for(may_read).unwrap_or(Value::Null);
        (cost::meters(&prefs), cost::Plans::parse(&prefs["rate_plans"]).unwrap_or_default())
    }

    /// What energy cost in each slot between `bounds` (milliseconds, ascending), counting the
    /// meters the token may read (`runewatt/energy/cost`).
    pub fn cost(&self, bounds: &[f64], may_read: impl Fn(&str) -> bool) -> Result<Value, WsError> {
        if bounds.len() < 2 || bounds.len() > cost::MAX_SLOTS + 1 {
            return Err(WsError::invalid(format!("bounds must hold 2 to {} times", cost::MAX_SLOTS + 1)));
        }
        let b: Vec<i64> = bounds.iter().map(|ms| (ms / 1000.0).floor() as i64).collect();
        if b.windows(2).any(|w| w[0] >= w[1]) || bounds.iter().any(|x| !x.is_finite()) {
            return Err(WsError::invalid("bounds must be times in ascending order"));
        }
        let last = b[b.len() - 1];
        if last - b[0] > cost::MAX_SPAN_DAYS * 86_400 {
            return Err(WsError::invalid(format!("bounds can span at most {} days", cost::MAX_SPAN_DAYS)));
        }
        let (meters, plans) = self.priced(may_read);
        let tz = self.tz();
        // Tiers count the month's energy from its start.
        let tiered = plans.import.tiered() || plans.export.tiered();
        let from = if tiered { b[0].min(cost::month_start(at(b[0]), &tz).timestamp()) } else { b[0] };
        let data = cost::read(
            &self.statistics,
            self.recorder.as_deref(),
            |e| self.unit_of(e),
            &meters,
            from,
            last,
            Utc::now().timestamp(),
        );
        let mut v = cost::costs(&meters, &plans, &tz, &b, &data);
        v["currency"] = json!(self.currency());
        Ok(v)
    }

    /// The rate in force now for energy bought and sold, and when each next changes
    /// (`runewatt/energy/rates`).
    pub fn rates(&self, now: DateTime<Utc>, may_read: impl Fn(&str) -> bool) -> Value {
        let (meters, plans) = self.priced(may_read);
        let tz = self.tz();
        let one = |part: cost::Part, plan: &rates::Plan| {
            let mine: Vec<cost::Meter> = meters.iter().filter(|m| m.part == part).cloned().collect();
            let month_kwh = if plan.tiered() {
                let from = cost::month_start(now, &tz).timestamp();
                let data = cost::read(&self.statistics, None, |_| None, &mine, from, now.timestamp(), now.timestamp());
                data.amounts.iter().flat_map(|a| a.values()).sum()
            } else {
                0.0
            };
            let mut v = cost::rate_now(mine.first(), plan, &tz, now, month_kwh, |e| self.price_now(e));
            v["month_kwh"] = json!(plan.tiered().then_some(month_kwh));
            v
        };
        json!({
            "import": one(cost::Part::Import, &plans.import),
            "export": one(cost::Part::Export, &plans.export),
            "currency": self.currency(),
        })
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

fn at(s: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(s, 0).unwrap_or_default()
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
    let plans = cost::Plans::parse(v.get("rate_plans").unwrap_or(&Value::Null))?;
    let forecasts: Vec<Value> =
        list(v.get("solar_forecast_entities").unwrap_or(&json!([])), "solar_forecast_entities", MAX_FORECASTS)?
            .iter()
            .map(|e| match e.as_str() {
                Some(x) if x.contains('.') => id(e, "a solar forecast entity"),
                _ => Err("solar_forecast_entities must be entity ids".to_owned()),
            })
            .collect::<Result<_, _>>()?;
    Ok(json!({
        "energy_sources": sources,
        "device_consumption": devices,
        "rate_plans": plans.to_json(),
        "solar_forecast_entities": forecasts,
    }))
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
            WsCommandSpec::new(
                "runewatt/energy/cost",
                Need::HistoryRead,
                "What energy cost between each pair of times in bounds, hour by hour at the rate in force (rate plans, price entities, fixed prices)",
            )
            .params(json!({"type": "object", "required": ["bounds"], "properties": {
                "bounds": {"type": "array", "items": {"type": "number"}, "description": "Times in ms, ascending: slot edges"},
            }})),
            WsCommandSpec::new(
                "runewatt/energy/rates",
                Need::HistoryRead,
                "The price per kWh now for energy bought and sold, where it comes from, and when it next changes",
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
            "runewatt/energy/cost" => async move {
                let bounds: Vec<f64> = req.msg["bounds"]
                    .as_array()
                    .ok_or_else(|| WsError::invalid("bounds must be a list of times"))?
                    .iter()
                    .map(|x| x.as_f64().ok_or_else(|| WsError::invalid("bounds must be a list of times")))
                    .collect::<Result<_, _>>()?;
                tokio::task::spawn_blocking(move || e.cost(&bounds, |id| req.scopes.can_read_entity(id)))
                    .await
                    .map_err(|x| WsError::new("unknown_error", x.to_string()))?
            }
            .boxed(),
            "runewatt/energy/rates" => async move {
                tokio::task::spawn_blocking(move || e.rates(Utc::now(), |id| req.scopes.can_read_entity(id)))
                    .await
                    .map_err(|x| WsError::new("unknown_error", x.to_string()))
            }
            .boxed(),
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

    /// Settings as Home Assistant keeps them, and as Runewatt kept them before rate plans.
    fn old_prefs() -> Value {
        json!({"energy_sources": [
            {"type": "grid", "flow_from": [{"stat_energy_from": "sensor.in", "stat_cost": null,
              "entity_energy_price": null, "number_energy_price": 0.3}],
             "flow_to": [{"stat_energy_to": "sensor.out", "stat_compensation": null,
              "entity_energy_price": null, "number_energy_price": 0.08}], "cost_adjustment_day": 0},
            {"type": "solar", "stat_energy_from": "sensor.sun", "config_entry_solar_forecast": ["abc123"]},
        ], "device_consumption": [{"stat_consumption": "sensor.dishwasher", "name": null, "included_in_stat": null}]})
    }

    fn energy_in(dir: &Path) -> Arc<Energy> {
        let stats = Statistics::open(Runewatt::new_in_memory(), dir).unwrap();
        Energy::load(Runewatt::new_in_memory(), stats, None, Some(dir.to_owned()))
    }

    #[test]
    fn old_settings_still_load_and_keep_their_shape() {
        let n = normalize(&old_prefs()).unwrap();
        for k in ["energy_sources", "device_consumption"] {
            assert_eq!(n[k], old_prefs()[k], "{k} is kept as it was");
        }
        assert_eq!(n["rate_plans"], json!({"import": [], "export": []}));
        assert_eq!(n["solar_forecast_entities"], json!([]));
        assert_eq!(normalize(&n).unwrap(), n, "normalizing twice changes nothing");
        assert_eq!(check(&old_prefs()).unwrap(), Some(n.clone()));

        // A file written before rate plans loads as it was.
        let dir = tempfile::tempdir().unwrap();
        store_prefs(dir.path(), &old_prefs()).unwrap();
        let e = energy_in(dir.path());
        assert_eq!(e.prefs().unwrap(), n);
    }

    #[test]
    fn rate_plans_and_forecasts_are_kept_beside_the_meters() {
        let dir = tempfile::tempdir().unwrap();
        let e = energy_in(dir.path());
        e.save(&old_prefs()).unwrap();
        let plan =
            json!([{"name": "Off-peak", "days": ["sat", "sun"], "start": "00:00", "end": "24:00", "price": 0.21}]);
        let saved = e
            .save(&json!({"rate_plans": {"import": plan}, "solar_forecast_entities": ["sensor.forecast_today"]}))
            .unwrap();
        assert_eq!(saved["energy_sources"], old_prefs()["energy_sources"], "the meters are kept");
        assert_eq!(saved["rate_plans"]["import"][0]["months"], json!([]));
        assert_eq!(saved["rate_plans"]["import"][0]["from_kwh"], Value::Null);
        // Saving only Home Assistant's parts, as its own pages do, keeps Runewatt's.
        let saved = e.save(&json!({"energy_sources": old_prefs()["energy_sources"]})).unwrap();
        assert_eq!(saved["rate_plans"]["import"][0]["name"], "Off-peak");
        assert_eq!(saved["solar_forecast_entities"], json!(["sensor.forecast_today"]));
        // Kept across a restart.
        assert_eq!(energy_in(dir.path()).prefs().unwrap(), saved);
        // Checked.
        for bad in [
            json!({"rate_plans": {"import": [{"days": ["mon"], "start": "25:00", "end": "07:00", "price": 1}]}}),
            json!({"rate_plans": {"import": [{"days": [], "start": "00:00", "end": "07:00", "price": 1}]}}),
            json!({"rate_plans": ["peak"]}),
            json!({"solar_forecast_entities": ["forecast"]}),
        ] {
            assert!(e.save(&bad).is_err(), "{bad}");
        }
        // A token that can't read the forecast doesn't see it.
        assert_eq!(e.prefs_for(|id| id != "sensor.forecast_today").unwrap()["solar_forecast_entities"], json!([]));
    }

    #[test]
    fn rates_and_costs_answer_from_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let e = energy_in(dir.path());
        e.save(&old_prefs()).unwrap();
        let all = json!(["mon", "tue", "wed", "thu", "fri", "sat", "sun"]);
        e.save(&json!({"rate_plans": {"import": [{"name": "Peak", "days": all, "start": "07:00", "end": "23:00", "price": 0.4}]}}))
            .unwrap();
        let now = at(DateTime::parse_from_rfc3339("2026-12-15T12:00:00Z").unwrap().timestamp());
        let r = e.rates(now, |_| true);
        assert_eq!(r["import"]["source"], "plan");
        assert_eq!(r["import"]["price"], 0.4);
        assert_eq!(r["import"]["next"]["price"], 0.3, "{r}");
        assert_eq!(r["export"]["source"], "fixed");
        assert_eq!(r["export"]["price"], 0.08);
        // No statistics yet: nothing to price.
        let ms = now.timestamp() as f64 * 1000.0;
        let c = e.cost(&[ms, ms + 3_600_000.0], |_| true).unwrap();
        assert_eq!(c["slots"], json!([null]));
        assert_eq!(c["total"], Value::Null);
        assert!(e.cost(&[ms], |_| true).is_err());
        assert!(e.cost(&[ms, ms], |_| true).is_err());
        assert!(e.cost(&[ms, ms + 1e12], |_| true).is_err());
    }
}
