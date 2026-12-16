//! What energy cost, hour by hour (docs/energy.md, "Rate plans and forecasts"), and the rate
//! in force now. Each meter's hourly use (from long-term statistics) is priced with, in order:
//!
//! 1. its price entity, when one is chosen: the entity's mean over the hour, from its long-term
//!    statistics or, where those are missing, its recorded history;
//! 2. otherwise the rate plan for its direction (bought from or sold to the grid), with the
//!    month's energy so far for tiers, taken to the quarter hour;
//! 3. its fixed price, for hours the entity has no figure for or no period covers.
//!
//! Energy sold back earns money, so it counts against the cost.

use super::rates::Plan;
use crate::recorder::{EntityHistory, Recorder};
use crate::statistics::Statistics;
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

const HOUR: i64 = 3600;
/// The most slots one request can ask for (a year in days is 366).
pub const MAX_SLOTS: usize = 800;
/// The longest stretch one request can cover.
pub const MAX_SPAN_DAYS: i64 = 800;

/// What a meter measures, for pricing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Import,
    Export,
    Gas,
    Water,
}

impl Part {
    fn key(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Export => "export",
            Self::Gas => "gas",
            Self::Water => "water",
        }
    }

    /// Money paid (1) or earned (-1).
    fn sign(self) -> f64 {
        if self == Self::Export { -1.0 } else { 1.0 }
    }
}

/// One meter that can be priced.
#[derive(Debug, Clone, PartialEq)]
pub struct Meter {
    pub part: Part,
    pub stat: String,
    pub entity: Option<String>,
    pub fixed: Option<f64>,
}

/// The meters the settings price, in order: grid flows, then gas and water.
pub fn meters(prefs: &Value) -> Vec<Meter> {
    let one = |part, item: &Value, stat: &str| {
        item[stat].as_str().map(|s| Meter {
            part,
            stat: s.to_owned(),
            entity: item["entity_energy_price"].as_str().map(str::to_owned),
            fixed: item["number_energy_price"].as_f64(),
        })
    };
    let mut out = Vec::new();
    for s in prefs["energy_sources"].as_array().into_iter().flatten() {
        match s["type"].as_str() {
            Some("grid") => {
                for f in s["flow_from"].as_array().into_iter().flatten() {
                    out.extend(one(Part::Import, f, "stat_energy_from"));
                }
                for f in s["flow_to"].as_array().into_iter().flatten() {
                    out.extend(one(Part::Export, f, "stat_energy_to"));
                }
            }
            Some("gas") => out.extend(one(Part::Gas, s, "stat_energy_from")),
            Some("water") => out.extend(one(Part::Water, s, "stat_energy_from")),
            _ => {}
        }
    }
    out
}

/// The rate plans: for energy bought from the grid, and for energy sold back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plans {
    pub import: Plan,
    pub export: Plan,
}

impl Plans {
    /// `{"import": [...], "export": [...]}`; null or a missing part is no plan.
    pub fn parse(v: &Value) -> Result<Self, String> {
        if !(v.is_null() || v.is_object()) {
            return Err("rate_plans must be an object with import and export plans".into());
        }
        Ok(Self {
            import: Plan::parse(&v["import"], "the import plan")?,
            export: Plan::parse(&v["export"], "the export plan")?,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({"import": self.import.to_json(), "export": self.export.to_json()})
    }

    fn of(&self, part: Part) -> Option<&Plan> {
        match part {
            Part::Import => Some(&self.import),
            Part::Export => Some(&self.export),
            _ => None,
        }
        .filter(|p| !p.is_empty())
    }
}

/// Hourly figures for each meter, by the hour's start (seconds).
#[derive(Debug, Default)]
pub struct Hourly {
    /// Energy in kWh (or a volume in the meter's unit), per meter.
    pub amounts: Vec<BTreeMap<i64, f64>>,
    /// The price entity's mean per hour, per meter (empty without one).
    pub prices: Vec<BTreeMap<i64, f64>>,
}

/// The factor from `unit` to kWh, or None for a volume.
fn kwh_factor(unit: Option<&str>) -> Option<f64> {
    Some(match unit? {
        "Wh" => 1e-3,
        "kWh" => 1.0,
        "MWh" => 1e3,
        "GWh" => 1e6,
        "J" => 1.0 / 3.6e6,
        "kJ" => 1.0 / 3600.0,
        "MJ" => 1.0 / 3.6,
        "GJ" => 1e3 / 3.6,
        _ => return None,
    })
}

/// The factor from a price entity's unit to a price per kWh: `EUR/Wh` and `EUR/MWh` are turned
/// into `EUR/kWh`; anything else is taken as it is.
pub fn price_factor(unit: Option<&str>) -> f64 {
    match unit.and_then(|u| u.rsplit_once('/')).map(|(_, per)| per.trim()) {
        Some("Wh") => 1e3,
        Some("MWh") => 1e-3,
        _ => 1.0,
    }
}

/// The start of the local month `t` falls in, in `tz`.
pub fn month_start(t: DateTime<Utc>, tz: &Tz) -> DateTime<Utc> {
    let l = t.with_timezone(tz).date_naive();
    let first = NaiveDate::from_ymd_opt(l.year(), l.month(), 1).unwrap_or(l);
    tz.from_local_datetime(&first.and_hms_opt(0, 0, 0).unwrap_or_default())
        .earliest()
        .map_or(t, |x| x.with_timezone(&Utc))
}

fn at(s: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(s, 0).single().unwrap_or_default()
}

/// A plan's mean price over the hour starting at `h`, sampled each quarter hour; None when no
/// quarter has a price.
fn plan_price(plan: &Plan, h: i64, tz: &Tz, month_kwh: f64, fixed: Option<f64>) -> Option<f64> {
    let prices: Vec<f64> =
        (0..4).filter_map(|q| plan.price(plan.at_instant(at(h + q * 900), tz, month_kwh), fixed)).collect();
    (!prices.is_empty()).then(|| prices.iter().sum::<f64>() / prices.len() as f64)
}

/// For each hour, the energy used this local month before it, per direction.
fn month_so_far(meters: &[Meter], data: &Hourly, part: Part, tz: &Tz) -> BTreeMap<i64, f64> {
    let mut hours: BTreeMap<i64, f64> = BTreeMap::new();
    for (m, amounts) in meters.iter().zip(&data.amounts) {
        if m.part == part {
            for (h, a) in amounts {
                *hours.entry(*h).or_default() += a;
            }
        }
    }
    let mut out = BTreeMap::new();
    let (mut month, mut sum) = ((0, 0), 0.0);
    for (h, a) in hours {
        let l = at(h).with_timezone(tz);
        if (l.year(), l.month()) != month {
            (month, sum) = ((l.year(), l.month()), 0.0);
        }
        out.insert(h, sum);
        sum += a;
    }
    out
}

/// The cost in each slot between `bounds` (seconds, ascending), in all, and per part.
pub fn costs(meters: &[Meter], plans: &Plans, tz: &Tz, bounds: &[i64], data: &Hourly) -> Value {
    let n = bounds.len().saturating_sub(1);
    let mut slots: Vec<Option<f64>> = vec![None; n];
    let mut parts: BTreeMap<&str, f64> = BTreeMap::new();
    let mut unpriced: BTreeSet<i64> = BTreeSet::new();
    if n > 0 {
        let so_far = [Part::Import, Part::Export].map(|p| month_so_far(meters, data, p, tz));
        for (i, m) in meters.iter().enumerate() {
            let plan = plans.of(m.part);
            if m.entity.is_none() && plan.is_none() && m.fixed.is_none() {
                continue; // Not priced at all: nothing to count.
            }
            let Some(amounts) = data.amounts.get(i) else { continue };
            for (&h, &a) in amounts.range(bounds[0]..bounds[n]) {
                let price = match (&m.entity, plan) {
                    (Some(_), _) => data.prices.get(i).and_then(|p| p.get(&h).copied()).or(m.fixed),
                    (None, Some(plan)) => {
                        let kwh = so_far[usize::from(m.part == Part::Export)].get(&h).copied().unwrap_or(0.0);
                        plan_price(plan, h, tz, kwh, m.fixed)
                    }
                    (None, None) => m.fixed,
                };
                let Some(price) = price else {
                    if a != 0.0 {
                        unpriced.insert(h);
                    }
                    continue;
                };
                let c = a * price;
                *parts.entry(m.part.key()).or_default() += c;
                let s = bounds.partition_point(|b| *b <= h) - 1;
                *slots[s].get_or_insert(0.0) += m.part.sign() * c;
            }
        }
    }
    let total = slots.iter().flatten().copied().reduce(|a, b| a + b);
    let parts: Map<String, Value> =
        ["import", "export", "gas", "water"].iter().map(|k| ((*k).to_owned(), json!(parts.get(k)))).collect();
    json!({"slots": slots, "total": total, "parts": parts, "unpriced_hours": unpriced.len()})
}

/// The hourly mean of a numeric history between `from` and `until` (seconds), weighted by how
/// long each value held, times `factor`.
fn hourly_means(h: &EntityHistory, from: i64, until: i64, factor: f64) -> BTreeMap<i64, f64> {
    let num = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite());
    let mut steps: Vec<(i64, Option<f64>)> = Vec::new();
    if let Some(b) = &h.before {
        steps.push((from, num(&b.state)));
    }
    steps.extend(h.points.iter().map(|p| (p.last_updated.timestamp().max(from), num(&p.state))));
    let mut acc: BTreeMap<i64, (f64, f64)> = BTreeMap::new();
    for (k, (t0, v)) in steps.iter().enumerate() {
        let t1 = steps.get(k + 1).map_or(until, |s| s.0).min(until);
        let Some(v) = v else { continue };
        let mut t = *t0;
        while t < t1 {
            let hour = t.div_euclid(HOUR) * HOUR;
            let end = (hour + HOUR).min(t1);
            let e = acc.entry(hour).or_default();
            e.0 += v * (end - t) as f64;
            e.1 += (end - t) as f64;
            t = end;
        }
    }
    acc.into_iter().filter(|(_, (_, w))| *w > 0.0).map(|(h, (s, w))| (h, s / w * factor)).collect()
}

/// Read each meter's hourly use, and each price entity's hourly mean, from `from` to `to`.
pub fn read(
    statistics: &Statistics,
    recorder: Option<&Recorder>,
    price_unit: impl Fn(&str) -> Option<String>,
    meters: &[Meter],
    from: i64,
    to: i64,
    now: i64,
) -> Hourly {
    let (start, end) = (at(from), Some(at(to)));
    let stats: Vec<String> = meters.iter().map(|m| m.stat.clone()).collect();
    let units: BTreeMap<String, Option<String>> = statistics
        .metadata(Some(&stats), None)
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            let unit = m["statistics_unit_of_measurement"].as_str().map(str::to_owned);
            Some((m["statistic_id"].as_str()?.to_owned(), unit))
        })
        .collect();
    let rows = statistics.during(&stats, start, end, "hour", &["change".to_owned()]).unwrap_or_default();
    let by_hour = |rows: Option<&Value>, key: &str, factor: f64| -> BTreeMap<i64, f64> {
        rows.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|r| Some(((r["start"].as_f64()? / 1000.0) as i64, r[key].as_f64()? * factor)))
            .filter(|(_, v)| v.is_finite())
            .collect()
    };
    let amounts = meters
        .iter()
        .map(|m| {
            let unit = units.get(&m.stat).cloned().flatten();
            by_hour(rows.get(&m.stat), "change", kwh_factor(unit.as_deref()).unwrap_or(1.0))
        })
        .collect();
    let entities: Vec<String> = meters.iter().filter_map(|m| m.entity.clone()).collect();
    let means = if entities.is_empty() {
        Map::new()
    } else {
        statistics.during(&entities, start, end, "hour", &["mean".to_owned()]).unwrap_or_default()
    };
    let history = match recorder {
        Some(r) if !entities.is_empty() => r.series(&entities, start, end),
        _ => Default::default(),
    };
    let prices = meters
        .iter()
        .map(|m| {
            let Some(e) = &m.entity else { return BTreeMap::new() };
            let factor = price_factor(price_unit(e).as_deref());
            let mut p = by_hour(means.get(e), "mean", factor);
            if let Some(h) = history.get(e) {
                for (hour, v) in hourly_means(h, from, to.min(now), factor) {
                    p.entry(hour).or_insert(v);
                }
            }
            p
        })
        .collect();
    Hourly { amounts, prices }
}

/// The rate in force now for one direction, and when it next changes.
pub fn rate_now(
    meter: Option<&Meter>,
    plan: &Plan,
    tz: &Tz,
    now: DateTime<Utc>,
    month_kwh: f64,
    entity_price: impl Fn(&str) -> Option<f64>,
) -> Value {
    let fixed = meter.and_then(|m| m.fixed);
    if let Some(e) = meter.and_then(|m| m.entity.as_deref()) {
        return json!({"source": "entity", "entity_id": e, "price": entity_price(e).or(fixed), "period": null, "next": null});
    }
    if !plan.is_empty() {
        let slot = plan.at_instant(now, tz, month_kwh);
        let name = |s: Option<usize>| s.map(|i| plan.0[i].name.as_str()).filter(|n| !n.is_empty());
        let next = plan
            .next_change(now, tz, month_kwh, fixed)
            .map(|(t, s)| json!({"at": t.to_rfc3339(), "price": plan.price(s, fixed), "period": name(s)}));
        return json!({"source": "plan", "entity_id": null, "price": plan.price(slot, fixed), "period": name(slot), "next": next});
    }
    match fixed {
        Some(p) => json!({"source": "fixed", "entity_id": null, "price": p, "period": null, "next": null}),
        None => json!({"source": null, "entity_id": null, "price": null, "period": null, "next": null}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::HistPoint;
    use std::sync::Arc;

    fn t(s: &str) -> i64 {
        DateTime::parse_from_rfc3339(s).unwrap().timestamp()
    }

    fn meter(part: Part, stat: &str, entity: Option<&str>, fixed: Option<f64>) -> Meter {
        Meter { part, stat: stat.into(), entity: entity.map(Into::into), fixed }
    }

    /// One kWh in every hour from `from` for `hours`.
    fn flat(from: i64, hours: i64, kwh: f64) -> BTreeMap<i64, f64> {
        (0..hours).map(|h| (from + h * HOUR, kwh)).collect()
    }

    #[test]
    fn meters_come_from_grid_flows_gas_and_water() {
        let prefs = json!({"energy_sources": [
            {"type": "grid", "flow_from": [{"stat_energy_from": "sensor.in", "number_energy_price": 0.3, "entity_energy_price": null}],
             "flow_to": [{"stat_energy_to": "sensor.out", "entity_energy_price": "sensor.feed_in"}]},
            {"type": "solar", "stat_energy_from": "sensor.sun"},
            {"type": "gas", "stat_energy_from": "sensor.gas", "number_energy_price": 1.1},
        ]});
        assert_eq!(
            meters(&prefs),
            [
                meter(Part::Import, "sensor.in", None, Some(0.3)),
                meter(Part::Export, "sensor.out", Some("sensor.feed_in"), None),
                meter(Part::Gas, "sensor.gas", None, Some(1.1)),
            ]
        );
    }

    #[test]
    fn each_hour_is_priced_with_the_rate_in_force() {
        let tz: Tz = "Europe/Amsterdam".parse().unwrap();
        // Peak 07:00-23:00 at 0.40, otherwise the fixed 0.20; feed-in 0.08 all day.
        let plans = Plans::parse(&json!({
            "import": [{"name": "Peak", "days": ["mon","tue","wed","thu","fri","sat","sun"], "start": "07:00", "end": "23:00", "price": 0.4}],
            "export": [{"name": "Feed-in", "days": ["mon","tue","wed","thu","fri","sat","sun"], "start": "00:00", "end": "24:00", "price": 0.08}],
        }))
        .unwrap();
        let ms = [meter(Part::Import, "in", None, Some(0.2)), meter(Part::Export, "out", None, None)];
        // A local day in winter (UTC+1): 1 kWh in each hour in, 0.5 out from 10:00 to 14:00.
        let day = t("2026-12-15T00:00:00+01:00");
        let data = Hourly {
            amounts: vec![flat(day, 24, 1.0), flat(day + 10 * HOUR, 4, 0.5)],
            prices: vec![BTreeMap::new(), BTreeMap::new()],
        };
        let bounds = [day, day + 12 * HOUR, day + 24 * HOUR];
        let v = costs(&ms, &plans, &tz, &bounds, &data);
        // Morning: 7 h at 0.20, 5 h at 0.40, minus 2 h × 0.5 kWh × 0.08.
        let morning = 7.0 * 0.2 + 5.0 * 0.4 - 0.08;
        let afternoon = 11.0 * 0.4 + 0.2 - 0.08;
        assert!((v["slots"][0].as_f64().unwrap() - morning).abs() < 1e-9, "{v}");
        assert!((v["slots"][1].as_f64().unwrap() - afternoon).abs() < 1e-9, "{v}");
        assert!((v["total"].as_f64().unwrap() - (morning + afternoon)).abs() < 1e-9);
        assert!((v["parts"]["export"].as_f64().unwrap() - 0.16).abs() < 1e-9);
        assert_eq!(v["parts"]["gas"], Value::Null);
        assert_eq!(v["unpriced_hours"], 0);
    }

    #[test]
    fn a_period_starting_at_half_past_prices_the_hour_by_its_quarters() {
        let tz: Tz = "UTC".parse().unwrap();
        let plans = Plans::parse(&json!({"import": [
            {"days": ["mon","tue","wed","thu","fri","sat","sun"], "start": "00:30", "end": "04:30", "price": 0.1},
        ]}))
        .unwrap();
        let ms = [meter(Part::Import, "in", None, Some(0.3))];
        let day = t("2026-12-15T00:00:00Z");
        let data = Hourly { amounts: vec![flat(day, 1, 1.0)], prices: vec![BTreeMap::new()] };
        let v = costs(&ms, &plans, &tz, &[day, day + HOUR], &data);
        assert!((v["total"].as_f64().unwrap() - 0.2).abs() < 1e-9, "{v}");
    }

    #[test]
    fn tiers_start_once_the_month_passes_them() {
        let tz: Tz = "UTC".parse().unwrap();
        let all = json!(["mon", "tue", "wed", "thu", "fri", "sat", "sun"]);
        let plans = Plans::parse(&json!({"import": [
            {"name": "First 10", "days": all, "start": "00:00", "end": "24:00", "price": 0.2},
            {"name": "Beyond", "days": all, "start": "00:00", "end": "24:00", "price": 0.5, "from_kwh": 10},
        ]}))
        .unwrap();
        let ms = [meter(Part::Import, "in", None, None)];
        // 4 kWh an hour from the 30th of November into December: the tier resets on the 1st.
        let start = t("2026-11-30T20:00:00Z");
        let data = Hourly { amounts: vec![flat(start, 8, 4.0)], prices: vec![BTreeMap::new()] };
        let v = costs(&ms, &plans, &tz, &[start, start + 4 * HOUR, start + 8 * HOUR], &data);
        // November: 0, 4, 8 kWh before → first tier; 12 before → second.
        assert!((v["slots"][0].as_f64().unwrap() - (3.0 * 4.0 * 0.2 + 4.0 * 0.5)).abs() < 1e-9, "{v}");
        // December starts over.
        assert!((v["slots"][1].as_f64().unwrap() - (3.0 * 4.0 * 0.2 + 4.0 * 0.5)).abs() < 1e-9, "{v}");
    }

    #[test]
    fn a_price_entity_wins_and_its_gaps_fall_back_to_the_fixed_price() {
        let tz: Tz = "UTC".parse().unwrap();
        let ms = [meter(Part::Import, "in", Some("sensor.price"), Some(0.3)), meter(Part::Water, "w", None, None)];
        let day = t("2026-12-15T00:00:00Z");
        let prices: BTreeMap<i64, f64> = [(day, 0.1), (day + HOUR, 0.2)].into();
        let data =
            Hourly { amounts: vec![flat(day, 3, 1.0), flat(day, 3, 0.1)], prices: vec![prices, BTreeMap::new()] };
        let v = costs(&ms, &Plans::default(), &tz, &[day, day + 3 * HOUR], &data);
        assert!((v["total"].as_f64().unwrap() - 0.6).abs() < 1e-9, "{v}");
        // Water has no price at all: neither counted nor reported as unpriced.
        assert_eq!(v["parts"]["water"], Value::Null);
        assert_eq!(v["unpriced_hours"], 0);
    }

    #[test]
    fn hours_without_any_price_are_counted() {
        let tz: Tz = "UTC".parse().unwrap();
        let plans = Plans::parse(&json!({"import": [
            {"days": ["mon","tue","wed","thu","fri","sat","sun"], "start": "00:00", "end": "01:00", "price": 0.1},
        ]}))
        .unwrap();
        let ms = [meter(Part::Import, "in", None, None)];
        let day = t("2026-12-15T00:00:00Z");
        let data = Hourly { amounts: vec![flat(day, 3, 1.0)], prices: vec![BTreeMap::new()] };
        let v = costs(&ms, &plans, &tz, &[day, day + HOUR, day + 3 * HOUR], &data);
        assert!((v["slots"][0].as_f64().unwrap() - 0.1).abs() < 1e-9);
        assert_eq!(v["slots"][1], Value::Null);
        assert_eq!(v["unpriced_hours"], 2);
    }

    #[test]
    fn history_gives_time_weighted_hourly_means() {
        let p = |s: &str, at: &str| HistPoint {
            state: s.into(),
            attributes: Arc::from("{}"),
            last_updated: DateTime::parse_from_rfc3339(at).unwrap().with_timezone(&Utc),
        };
        let h = EntityHistory {
            before: Some(p("0.10", "2026-12-14T23:00:00Z")),
            points: vec![
                p("0.30", "2026-12-15T00:15:00Z"),
                p("unavailable", "2026-12-15T01:00:00Z"),
                p("0.20", "2026-12-15T01:30:00Z"),
            ],
        };
        let from = t("2026-12-15T00:00:00Z");
        let m = hourly_means(&h, from, from + 2 * HOUR, 1000.0);
        assert!((m[&from] - (0.25 * 0.1 + 0.75 * 0.3) * 1000.0).abs() < 1e-6, "{m:?}");
        // The unavailable half hour doesn't count.
        assert!((m[&(from + HOUR)] - 200.0).abs() < 1e-6);
    }

    #[test]
    fn price_units_turn_into_prices_per_kwh() {
        assert_eq!(price_factor(Some("EUR/MWh")), 1e-3);
        assert_eq!(price_factor(Some("€/Wh")), 1e3);
        assert_eq!(price_factor(Some("EUR/kWh")), 1.0);
        assert_eq!(price_factor(None), 1.0);
        assert_eq!(kwh_factor(Some("Wh")), Some(1e-3));
        assert_eq!(kwh_factor(Some("m³")), None);
    }

    #[test]
    fn the_rate_now_names_its_source_and_next_change() {
        let tz: Tz = "UTC".parse().unwrap();
        let plan = Plan::parse(
            &json!([{"name": "Peak", "days": ["mon","tue","wed","thu","fri","sat","sun"], "start": "07:00", "end": "23:00", "price": 0.4}]),
            "plan",
        )
        .unwrap();
        let now = at(t("2026-12-15T12:00:00Z"));
        let m = meter(Part::Import, "in", None, Some(0.2));
        let v = rate_now(Some(&m), &plan, &tz, now, 0.0, |_| None);
        assert_eq!(v["source"], "plan");
        assert_eq!(v["price"], 0.4);
        assert_eq!(v["period"], "Peak");
        assert_eq!(v["next"]["at"], "2026-12-15T23:00:00+00:00");
        assert_eq!(v["next"]["price"], 0.2);
        assert_eq!(v["next"]["period"], Value::Null);

        let e = meter(Part::Import, "in", Some("sensor.price"), Some(0.2));
        let v = rate_now(Some(&e), &plan, &tz, now, 0.0, |_| Some(0.33));
        assert_eq!((v["source"].as_str(), v["price"].as_f64()), (Some("entity"), Some(0.33)));
        let v = rate_now(Some(&m), &Plan::default(), &tz, now, 0.0, |_| None);
        assert_eq!((v["source"].as_str(), v["price"].as_f64()), (Some("fixed"), Some(0.2)));
        assert_eq!(rate_now(None, &Plan::default(), &tz, now, 0.0, |_| None)["source"], Value::Null);
    }

    #[test]
    fn months_start_at_local_midnight() {
        let tz: Tz = "Europe/Amsterdam".parse().unwrap();
        assert_eq!(month_start(at(t("2026-12-15T12:00:00Z")), &tz), at(t("2026-11-30T23:00:00Z")));
        // Just after local midnight on the 1st, it's already the new month.
        assert_eq!(month_start(at(t("2026-11-30T23:30:00Z")), &tz), at(t("2026-11-30T23:00:00Z")));
    }
}
