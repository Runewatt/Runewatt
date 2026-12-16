//! Rate plans (docs/energy.md, "Rate plans"): what a kWh costs, or earns when sent back, at
//! each moment. A plan is a list of periods, each with days of the week, a start and end time
//! of day, a price, and optionally months (seasons) and a monthly threshold (a tier: the price
//! applies once this month's energy has passed it). Times are wall-clock times in the home's
//! time zone, so a period that starts at 16:00 starts at 16:00 on both sides of a daylight
//! saving change.
//!
//! A period that ends at or before its start runs past midnight (22:00 to 06:00), and belongs
//! to the day and month it starts in. When periods overlap the narrower one wins: fewer hours
//! in the year, then the higher threshold, then the one higher in the list.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike, Utc};
use serde_json::{Value, json};

/// Day names, Monday first, as kept in the settings.
pub const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
/// The most periods a plan can hold.
pub const MAX_PERIODS: usize = 48;
const MAX_NAME: usize = 64;
const DAY_MIN: u16 = 1440;
/// How far ahead the next change is looked for: a season can start months away.
const LOOK_AHEAD_DAYS: i64 = 400;

/// One period of a plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Period {
    pub name: String,
    /// Bit 0 is Monday.
    days: u8,
    /// Minutes after midnight.
    start: u16,
    /// Minutes the period lasts, 1 to 1440.
    len: u16,
    pub price: f64,
    /// Bit 0 is January; every bit set means all year.
    months: u16,
    /// kWh this month after which the period applies (0 for always).
    pub from_kwh: f64,
}

const ALL_MONTHS: u16 = 0x0fff;

impl Period {
    /// Whether the period applies on `date` (it starts on that day).
    fn on(&self, date: NaiveDate) -> bool {
        self.days & (1 << date.weekday().num_days_from_monday()) != 0 && self.months & (1 << date.month0()) != 0
    }

    /// Whether the wall-clock time `t` falls in the period (thresholds aside).
    pub fn covers(&self, t: NaiveDateTime) -> bool {
        let m = (t.hour() * 60 + t.minute()) as u16;
        let (start, len) = (self.start, self.len);
        if m >= start && m - start < len && self.on(t.date()) {
            return true;
        }
        // Begun the day before and still running.
        start + len > DAY_MIN && m + DAY_MIN - start < len && t.date().pred_opt().is_some_and(|d| self.on(d))
    }

    /// Minutes of a year the period covers, roughly: smaller is narrower.
    fn breadth(&self) -> u64 {
        u64::from(self.len) * u64::from(self.days.count_ones()) * u64::from(self.months.count_ones())
    }

    fn to_json(&self) -> Value {
        let hm = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
        let end = (self.start + self.len) % DAY_MIN;
        let end = if end == 0 && self.start == 0 { DAY_MIN } else { end };
        json!({
            "name": self.name,
            "days": DAYS.iter().enumerate().filter(|(i, _)| self.days & (1 << i) != 0).map(|(_, d)| *d).collect::<Vec<_>>(),
            "start": hm(self.start),
            "end": hm(end),
            "price": self.price,
            "months": if self.months == ALL_MONTHS {
                vec![]
            } else {
                (1..=12).filter(|m| self.months & (1 << (m - 1)) != 0).collect::<Vec<u16>>()
            },
            "from_kwh": (self.from_kwh > 0.0).then_some(self.from_kwh),
        })
    }
}

/// "HH:MM" as minutes after midnight; "24:00" only where `end` allows it.
fn minutes(v: &Value, what: &str, end: bool) -> Result<u16, String> {
    let bad = || format!("{what} must be a time of day such as 07:30");
    let s = v.as_str().ok_or_else(bad)?;
    let (h, m) = s.split_once(':').ok_or_else(bad)?;
    if h.len() != 2 || m.len() != 2 {
        return Err(bad());
    }
    let (h, m): (u16, u16) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    match (h, m) {
        (24, 0) if end => Ok(DAY_MIN),
        (0..=23, 0..=59) => Ok(h * 60 + m),
        _ => Err(bad()),
    }
}

/// A plan: its periods, in the order given.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan(pub Vec<Period>);

/// What a plan says about a moment: the period in force (an index), if any.
pub type Slot = Option<usize>;

impl Plan {
    /// The periods of a plan as kept in the settings (a list; null is no plan).
    pub fn parse(v: &Value, what: &str) -> Result<Self, String> {
        let items = match v {
            Value::Null => return Ok(Self::default()),
            Value::Array(a) if a.len() <= MAX_PERIODS => a,
            Value::Array(_) => return Err(format!("{what} can hold at most {MAX_PERIODS} periods")),
            _ => return Err(format!("{what} must be a list of periods")),
        };
        let mut out = Vec::with_capacity(items.len());
        for (i, p) in items.iter().enumerate() {
            let at = format!("{what} period {}", i + 1);
            if !p.is_object() {
                return Err(format!("{at} must be an object"));
            }
            let name = match &p["name"] {
                Value::Null => String::new(),
                Value::String(s) if s.chars().count() <= MAX_NAME => s.trim().to_owned(),
                _ => return Err(format!("{at}: the name must be text of up to {MAX_NAME} characters")),
            };
            let mut days = 0u8;
            for d in
                p["days"].as_array().ok_or_else(|| format!("{at}: days must be a list such as [\"mon\", \"tue\"]"))?
            {
                let i = d
                    .as_str()
                    .and_then(|d| DAYS.iter().position(|x| *x == d))
                    .ok_or_else(|| format!("{at}: days are mon, tue, wed, thu, fri, sat and sun"))?;
                days |= 1 << i;
            }
            if days == 0 {
                return Err(format!("{at} needs at least one day"));
            }
            let start = minutes(&p["start"], &format!("{at}: the start"), false)?;
            let end = minutes(&p["end"], &format!("{at}: the end"), true)?;
            // An end at or before the start runs into the next day; the same time is a whole day.
            let len = match (end + DAY_MIN - start) % DAY_MIN {
                0 => DAY_MIN,
                n => n,
            };
            let price = p["price"]
                .as_f64()
                .filter(|x| x.is_finite() && x.abs() < 1e6)
                .ok_or_else(|| format!("{at} needs a price per kWh"))?;
            let mut months = 0u16;
            match &p["months"] {
                Value::Null => {}
                Value::Array(a) => {
                    for m in a {
                        let m = m
                            .as_u64()
                            .filter(|m| (1..=12).contains(m))
                            .ok_or_else(|| format!("{at}: months are numbers from 1 to 12"))?;
                        months |= 1 << (m - 1);
                    }
                }
                _ => return Err(format!("{at}: months must be a list")),
            }
            if months == 0 {
                months = ALL_MONTHS;
            }
            let from_kwh = match &p["from_kwh"] {
                Value::Null => 0.0,
                v => v
                    .as_f64()
                    .filter(|x| x.is_finite() && (0.0..1e9).contains(x))
                    .ok_or_else(|| format!("{at}: the threshold must be a number of kWh, 0 or more"))?,
            };
            out.push(Period { name, days, start, len, price, months, from_kwh });
        }
        Ok(Self(out))
    }

    pub fn to_json(&self) -> Value {
        Value::Array(self.0.iter().map(Period::to_json).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether any period has a monthly threshold (so the month's energy so far matters).
    pub fn tiered(&self) -> bool {
        self.0.iter().any(|p| p.from_kwh > 0.0)
    }

    /// The period in force at wall-clock time `t`, with `month_kwh` used so far this month.
    pub fn at(&self, t: NaiveDateTime, month_kwh: f64) -> Slot {
        self.0
            .iter()
            .enumerate()
            .filter(|(_, p)| p.covers(t) && month_kwh + 1e-9 >= p.from_kwh)
            .min_by(|(i, a), (j, b)| {
                a.breadth().cmp(&b.breadth()).then(b.from_kwh.total_cmp(&a.from_kwh)).then(i.cmp(j))
            })
            .map(|(i, _)| i)
    }

    /// The period in force at the instant `t` in `tz`.
    pub fn at_instant<Z: TimeZone>(&self, t: DateTime<Utc>, tz: &Z, month_kwh: f64) -> Slot {
        self.at(t.with_timezone(tz).naive_local(), month_kwh)
    }

    /// The price at `t`: the period's, or `fallback` outside every period.
    pub fn price(&self, slot: Slot, fallback: Option<f64>) -> Option<f64> {
        slot.map(|i| self.0[i].price).or(fallback)
    }

    /// When the price or period next changes after `now`, and to which period. The month's
    /// energy is taken as it is now, and as nothing from the next month on (a threshold is
    /// only crossed by using energy, which can't be foreseen).
    pub fn next_change<Z: TimeZone>(
        &self,
        now: DateTime<Utc>,
        tz: &Z,
        month_kwh: f64,
        fallback: Option<f64>,
    ) -> Option<(DateTime<Utc>, Slot)> {
        if self.is_empty() {
            return None;
        }
        let local_now = now.with_timezone(tz).naive_local();
        let month_of = |t: NaiveDateTime| (t.year(), t.month());
        let kwh_at = |t: NaiveDateTime| if month_of(t) == month_of(local_now) { month_kwh } else { 0.0 };
        let current = self.at(local_now, month_kwh);
        // A change of price, or of the period's name at the same price.
        let key = |s: Slot| (s.map(|i| self.0[i].name.as_str()), self.price(s, fallback).map(f64::to_bits));
        let today = local_now.date();
        for d in -1..=LOOK_AHEAD_DAYS {
            let Some(date) = today.checked_add_signed(Duration::days(d)) else { break };
            // Every moment a period starts or ends on this day, and midnight (a new month).
            let mut marks: Vec<u16> = vec![0];
            for p in &self.0 {
                marks.push(p.start);
                marks.push((p.start + p.len) % DAY_MIN);
            }
            let mut instants: Vec<DateTime<Utc>> = Vec::new();
            for m in marks {
                let t = date.and_time(NaiveTime::from_hms_opt(u32::from(m / 60), u32::from(m % 60), 0)?);
                instants.extend(instants_of(tz, t));
            }
            instants.sort();
            instants.dedup();
            for at in instants.into_iter().filter(|t| *t > now) {
                let local = at.with_timezone(tz).naive_local();
                let slot = self.at(local, kwh_at(local));
                if key(slot) != key(current) {
                    return Some((at, slot));
                }
            }
        }
        None
    }
}

/// The instants a wall-clock time names in `tz`: one, two in the repeated hour after clocks go
/// back, or (for a time skipped when clocks go forward) the moment the clocks jump.
fn instants_of<Z: TimeZone>(tz: &Z, t: NaiveDateTime) -> Vec<DateTime<Utc>> {
    use chrono::LocalResult;
    match tz.from_local_datetime(&t) {
        LocalResult::Single(x) => vec![x.with_timezone(&Utc)],
        LocalResult::Ambiguous(a, b) => vec![a.with_timezone(&Utc), b.with_timezone(&Utc)],
        LocalResult::None => (1..=180)
            .find_map(|m| tz.from_local_datetime(&(t + Duration::minutes(m))).earliest())
            .map(|x| {
                // Back to the whole minute the gap ends on.
                let x = x.with_timezone(&Utc);
                vec![x - Duration::seconds(i64::from(x.second()))]
            })
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Tz;

    fn plan(v: Value) -> Plan {
        Plan::parse(&v, "plan").unwrap()
    }

    fn local(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn name(p: &Plan, slot: Slot) -> &str {
        slot.map_or("-", |i| p.0[i].name.as_str())
    }

    fn at<'a>(p: &'a Plan, s: &str) -> &'a str {
        name(p, p.at(local(s), 0.0))
    }

    const WEEKDAYS: [&str; 5] = ["mon", "tue", "wed", "thu", "fri"];

    #[test]
    fn periods_start_inclusive_and_end_exclusive_on_their_days() {
        let p = plan(json!([
            {"name": "Peak", "days": WEEKDAYS, "start": "16:00", "end": "21:00", "price": 0.42},
            {"name": "Base", "days": DAYS, "start": "00:00", "end": "24:00", "price": 0.2},
        ]));
        // 2026-12-14 is a Monday.
        assert_eq!(at(&p, "2026-12-14 15:59"), "Base");
        assert_eq!(at(&p, "2026-12-14 16:00"), "Peak");
        assert_eq!(at(&p, "2026-12-14 20:59"), "Peak");
        assert_eq!(at(&p, "2026-12-14 21:00"), "Base");
        assert_eq!(at(&p, "2026-12-18 17:00"), "Peak", "Friday");
        assert_eq!(at(&p, "2026-12-19 17:00"), "Base", "Saturday");
        assert_eq!(at(&p, "2026-12-14 00:00"), "Base");
        assert_eq!(at(&p, "2026-12-14 23:59"), "Base");
        assert_eq!(p.price(p.at(local("2026-12-14 16:30"), 0.0), None), Some(0.42));
    }

    #[test]
    fn a_period_past_midnight_belongs_to_the_day_it_starts() {
        let p = plan(json!([{"name": "Night", "days": WEEKDAYS, "start": "22:00", "end": "06:00", "price": 0.1}]));
        assert_eq!(at(&p, "2026-12-18 23:00"), "Night", "Friday night");
        assert_eq!(at(&p, "2026-12-19 05:59"), "Night", "Friday night, Saturday morning");
        assert_eq!(at(&p, "2026-12-19 06:00"), "-");
        assert_eq!(at(&p, "2026-12-19 23:00"), "-", "Saturday night");
        assert_eq!(at(&p, "2026-12-14 03:00"), "-", "Monday morning began on Sunday");
        assert_eq!(at(&p, "2026-12-15 03:00"), "Night");
        // Outside every period, the fallback price.
        assert_eq!(p.price(p.at(local("2026-12-19 12:00"), 0.0), Some(0.3)), Some(0.3));
        assert_eq!(p.price(None, None), None);
    }

    #[test]
    fn seasons_follow_the_month_the_period_starts_in() {
        let p = plan(json!([
            {"name": "Summer peak", "days": DAYS, "start": "14:00", "end": "19:00", "price": 0.5, "months": [6, 7, 8, 9]},
            {"name": "Winter night", "days": DAYS, "start": "23:00", "end": "07:00", "price": 0.08, "months": [10, 11, 12, 1, 2, 3]},
            {"name": "Base", "days": DAYS, "start": "00:00", "end": "00:00", "price": 0.25},
        ]));
        assert_eq!(at(&p, "2026-05-31 15:00"), "Base");
        assert_eq!(at(&p, "2026-06-01 15:00"), "Summer peak");
        assert_eq!(at(&p, "2026-09-30 18:59"), "Summer peak");
        assert_eq!(at(&p, "2026-10-01 15:00"), "Base");
        // The night of March 31 runs into April 1, and keeps March's season.
        assert_eq!(at(&p, "2026-04-01 06:00"), "Winter night");
        assert_eq!(at(&p, "2026-04-01 23:30"), "Base");
        assert_eq!(at(&p, "2026-12-31 23:30"), "Winter night");
        assert_eq!(at(&p, "2027-01-01 03:00"), "Winter night");
    }

    #[test]
    fn overlapping_periods_go_to_the_narrower_then_the_first() {
        // The broad period first: the narrow one still wins inside it.
        let p = plan(json!([
            {"name": "Base", "days": DAYS, "start": "00:00", "end": "24:00", "price": 0.2},
            {"name": "Weekday peak", "days": WEEKDAYS, "start": "16:00", "end": "21:00", "price": 0.4},
            {"name": "Summer evening", "days": DAYS, "start": "17:00", "end": "20:00", "price": 0.6, "months": [7]},
            {"name": "Also peak", "days": WEEKDAYS, "start": "16:00", "end": "21:00", "price": 0.9},
        ]));
        assert_eq!(at(&p, "2026-12-14 16:30"), "Weekday peak", "a tie goes to the one higher in the list");
        assert_eq!(at(&p, "2026-07-13 18:00"), "Summer evening", "one month is narrower than every month");
        assert_eq!(at(&p, "2026-07-13 16:30"), "Weekday peak");
        assert_eq!(at(&p, "2026-12-19 16:30"), "Base");
    }

    #[test]
    fn tiers_apply_once_the_months_energy_passes_them() {
        let p = plan(json!([
            {"name": "Tier 1", "days": DAYS, "start": "00:00", "end": "24:00", "price": 0.2},
            {"name": "Tier 2", "days": DAYS, "start": "00:00", "end": "24:00", "price": 0.3, "from_kwh": 500},
            {"name": "Tier 3", "days": DAYS, "start": "00:00", "end": "24:00", "price": 0.4, "from_kwh": 1000},
            {"name": "Peak", "days": WEEKDAYS, "start": "16:00", "end": "21:00", "price": 0.5},
        ]));
        assert!(p.tiered());
        let t = local("2026-12-19 12:00");
        assert_eq!(name(&p, p.at(t, 0.0)), "Tier 1");
        assert_eq!(name(&p, p.at(t, 499.9)), "Tier 1");
        assert_eq!(name(&p, p.at(t, 500.0)), "Tier 2");
        assert_eq!(name(&p, p.at(t, 2000.0)), "Tier 3");
        // A narrower time-of-use period still wins over a tier.
        assert_eq!(name(&p, p.at(local("2026-12-14 17:00"), 2000.0)), "Peak");
    }

    #[test]
    fn instants_follow_wall_clock_time_across_daylight_saving_changes() {
        let ny: Tz = "America/New_York".parse().unwrap();
        let p = plan(json!([
            {"name": "Night", "days": DAYS, "start": "01:00", "end": "03:00", "price": 0.1},
            {"name": "Day", "days": DAYS, "start": "03:00", "end": "01:00", "price": 0.3},
        ]));
        let utc = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let named = |s: &str| name(&p, p.at_instant(utc(s), &ny, 0.0)).to_owned();
        // Clocks go forward on 2026-03-08 at 02:00 EST (07:00 UTC) to 03:00 EDT.
        assert_eq!(named("2026-03-08T06:30:00Z"), "Night"); // 01:30 EST
        assert_eq!(named("2026-03-08T07:00:00Z"), "Day"); // 03:00 EDT: only one hour of Night
        // Clocks go back on 2026-11-01 at 02:00 EDT (06:00 UTC) to 01:00 EST.
        assert_eq!(named("2026-11-01T05:30:00Z"), "Night"); // 01:30 EDT
        assert_eq!(named("2026-11-01T06:30:00Z"), "Night"); // 01:30 EST again
        assert_eq!(named("2026-11-01T07:30:00Z"), "Night"); // 02:30 EST: three hours of Night
        assert_eq!(named("2026-11-01T08:00:00Z"), "Day"); // 03:00 EST

        // The next change after 00:30 EST on the short day is the jump to 03:00 EDT.
        let (when, slot) = p.next_change(utc("2026-03-08T05:30:00Z"), &ny, 0.0, None).unwrap();
        assert_eq!(when, utc("2026-03-08T06:00:00Z")); // 01:00 EST
        assert_eq!(name(&p, slot), "Night");
        let (when, slot) = p.next_change(utc("2026-03-08T06:30:00Z"), &ny, 0.0, None).unwrap();
        assert_eq!(when, utc("2026-03-08T07:00:00Z"));
        assert_eq!(name(&p, slot), "Day");
        // On the long day, Night starts at the first 01:00 and ends at 03:00 EST.
        let (when, _) = p.next_change(utc("2026-11-01T05:30:00Z"), &ny, 0.0, None).unwrap();
        assert_eq!(when, utc("2026-11-01T08:00:00Z"));
    }

    #[test]
    fn a_period_starting_inside_the_skipped_hour_starts_when_clocks_jump() {
        let ny: Tz = "America/New_York".parse().unwrap();
        let p = plan(json!([{"name": "Cheap", "days": DAYS, "start": "02:30", "end": "05:00", "price": 0.05}]));
        let utc = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let (when, slot) = p.next_change(utc("2026-03-08T05:00:00Z"), &ny, 0.0, Some(0.2)).unwrap();
        assert_eq!(when, utc("2026-03-08T07:00:00Z")); // 03:00 EDT
        assert_eq!(name(&p, slot), "Cheap");
    }

    #[test]
    fn the_next_change_skips_boundaries_that_keep_the_price() {
        let ny: Tz = "America/New_York".parse().unwrap();
        let utc = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        // Back-to-back periods with the same name and price aren't a change; a new name is.
        let p = plan(json!([
            {"name": "A", "days": DAYS, "start": "08:00", "end": "12:00", "price": 0.3},
            {"name": "A", "days": DAYS, "start": "12:00", "end": "18:00", "price": 0.3},
            {"name": "B", "days": DAYS, "start": "18:00", "end": "20:00", "price": 0.3},
        ]));
        // 2026-12-16 10:00 EST.
        let (when, slot) = p.next_change(utc("2026-12-16T15:00:00Z"), &ny, 0.0, Some(0.2)).unwrap();
        assert_eq!((when, slot), (utc("2026-12-16T23:00:00Z"), Some(2)));
        // 19:00 EST: next is the fallback at 20:00.
        let (when, slot) = p.next_change(utc("2026-12-17T00:00:00Z"), &ny, 0.0, Some(0.2)).unwrap();
        assert_eq!((when, slot), (utc("2026-12-17T01:00:00Z"), None));
        // A season months away is still found.
        let s = plan(
            json!([{"name": "Summer", "days": DAYS, "start": "00:00", "end": "24:00", "price": 0.5, "months": [7]}]),
        );
        let (when, _) = s.next_change(utc("2026-12-16T15:00:00Z"), &ny, 0.0, Some(0.2)).unwrap();
        assert_eq!(when, utc("2027-07-01T04:00:00Z"));
        // A tier ends with the month.
        let t = plan(
            json!([{"name": "Tier 2", "days": DAYS, "start": "00:00", "end": "24:00", "price": 0.4, "from_kwh": 100}]),
        );
        let (when, slot) = t.next_change(utc("2026-12-16T15:00:00Z"), &ny, 150.0, Some(0.2)).unwrap();
        assert_eq!((when, slot), (utc("2027-01-01T05:00:00Z"), None));
        assert!(Plan::default().next_change(utc("2026-12-16T15:00:00Z"), &ny, 0.0, Some(0.2)).is_none());
    }

    #[test]
    fn plans_are_checked_and_kept_in_one_shape() {
        let p =
            plan(json!([{"name": " Peak ", "days": ["fri", "mon"], "start": "00:00", "end": "24:00", "price": -0.05,
            "months": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], "from_kwh": 0}]));
        assert_eq!(
            p.to_json(),
            json!([{"name": "Peak", "days": ["mon", "fri"], "start": "00:00", "end": "24:00", "price": -0.05,
                "months": [], "from_kwh": null}])
        );
        let wrap = plan(json!([{"days": ["sun"], "start": "22:00", "end": "06:30", "price": 0.1, "months": [12, 1]}]));
        assert_eq!(wrap.to_json()[0]["end"], "06:30");
        assert_eq!(wrap.to_json()[0]["months"], json!([1, 12]));
        assert_eq!(Plan::parse(&wrap.to_json(), "plan").unwrap(), wrap, "the kept shape reads back the same");
        assert!(Plan::parse(&Value::Null, "plan").unwrap().is_empty());
        for bad in [
            json!({"days": ["mon"]}),
            json!([{"days": [], "start": "00:00", "end": "01:00", "price": 1}]),
            json!([{"days": ["monday"], "start": "00:00", "end": "01:00", "price": 1}]),
            json!([{"days": ["mon"], "start": "24:00", "end": "01:00", "price": 1}]),
            json!([{"days": ["mon"], "start": "7:00", "end": "01:00", "price": 1}]),
            json!([{"days": ["mon"], "start": "00:00", "end": "01:60", "price": 1}]),
            json!([{"days": ["mon"], "start": "00:00", "end": "01:00"}]),
            json!([{"days": ["mon"], "start": "00:00", "end": "01:00", "price": 1, "months": [13]}]),
            json!([{"days": ["mon"], "start": "00:00", "end": "01:00", "price": 1, "from_kwh": -1}]),
        ] {
            assert!(Plan::parse(&bad, "plan").is_err(), "{bad}");
        }
        let many: Vec<Value> =
            (0..=MAX_PERIODS).map(|_| json!({"days": ["mon"], "start": "00:00", "end": "01:00", "price": 1})).collect();
        assert!(Plan::parse(&Value::Array(many), "plan").is_err());
    }
}
