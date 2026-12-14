//! RFC 5545 recurrence rules, expanded in wall time. Daily, weekly, monthly and yearly
//! rules with INTERVAL, COUNT, UNTIL, BYMONTH, BYMONTHDAY, BYYEARDAY, BYDAY (with ordinals
//! such as 2MO and -1FR), BYHOUR/BYMINUTE/BYSECOND, BYSETPOS and WKST. Every period and
//! candidate examined costs one unit of a caller's budget, so no rule, however hostile,
//! runs unbounded.
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc, Weekday};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Until {
    Date(NaiveDate),
    /// A wall time (floating, or in the event's zone).
    Local(NaiveDateTime),
    Utc(NaiveDateTime),
}

impl Until {
    /// The last wall time an occurrence may have. A date includes its whole day.
    pub fn local(&self, from_utc: impl Fn(DateTime<Utc>) -> NaiveDateTime) -> NaiveDateTime {
        match *self {
            Until::Date(d) => d.and_hms_opt(23, 59, 59).expect("valid time"),
            Until::Local(t) => t,
            Until::Utc(t) => from_utc(t.and_utc()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<Until>,
    by_month: Vec<u32>,
    by_month_day: Vec<i32>,
    by_year_day: Vec<i32>,
    by_day: Vec<(i32, Weekday)>,
    by_hour: Vec<u32>,
    by_minute: Vec<u32>,
    by_second: Vec<u32>,
    by_set_pos: Vec<i32>,
    wkst: Weekday,
}

/// The caller's budget ran out before the expansion finished.
#[derive(Debug, PartialEq)]
pub struct Exhausted;

const MAX_LIST: usize = 400;
const MAX_TIMES: usize = 1440;

fn list<T>(value: &str, parse: impl Fn(&str) -> Option<T>) -> Result<Vec<T>, String> {
    let items: Vec<T> = value.split(',').map(|v| parse(v.trim())).collect::<Option<_>>().ok_or("bad list")?;
    if items.is_empty() || items.len() > MAX_LIST {
        return Err("bad list".into());
    }
    Ok(items)
}

fn number(value: &str, low: i32, high: i32, signed: bool) -> Option<i32> {
    let (negative, digits) = match value.as_bytes().first()? {
        b'-' if signed => (true, &value[1..]),
        b'+' if signed => (false, &value[1..]),
        _ => (false, value),
    };
    if digits.is_empty() || digits.len() > 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i32 = digits.parse().ok()?;
    (low..=high).contains(&n).then_some(if negative { -n } else { n })
}

fn weekday(value: &str) -> Option<Weekday> {
    Some(match value {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    })
}

fn until(value: &str) -> Option<Until> {
    if value.len() == 8 {
        return NaiveDate::parse_from_str(value, "%Y%m%d").ok().map(Until::Date);
    }
    match value.strip_suffix('Z') {
        Some(t) => NaiveDateTime::parse_from_str(t, "%Y%m%dT%H%M%S").ok().map(Until::Utc),
        None => NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S").ok().map(Until::Local),
    }
}

impl Rule {
    /// Parse an RRULE value. Unsupported rules (sub-daily frequencies, BYWEEKNO) and
    /// invalid ones are errors; the caller shows such an event once and says so.
    pub fn parse(value: &str) -> Result<Rule, String> {
        let mut rule = Rule {
            freq: Freq::Daily,
            interval: 1,
            count: None,
            until: None,
            by_month: vec![],
            by_month_day: vec![],
            by_year_day: vec![],
            by_day: vec![],
            by_hour: vec![],
            by_minute: vec![],
            by_second: vec![],
            by_set_pos: vec![],
            wkst: Weekday::Mon,
        };
        let mut freq = None;
        for part in value.trim().split(';').filter(|p| !p.is_empty()) {
            let (key, value) = part.split_once('=').ok_or("bad part")?;
            let value = value.trim().to_ascii_uppercase();
            let bad = || format!("bad {key}");
            match key.trim().to_ascii_uppercase().as_str() {
                "FREQ" => {
                    freq = Some(match value.as_str() {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        "SECONDLY" | "MINUTELY" | "HOURLY" => return Err("unsupported frequency".into()),
                        _ => return Err(bad()),
                    })
                }
                "INTERVAL" => rule.interval = number(&value, 1, 100_000, false).ok_or_else(bad)? as u32,
                "COUNT" => rule.count = Some(number(&value, 1, 999_999, false).ok_or_else(bad)? as u32),
                "UNTIL" => rule.until = Some(until(&value).ok_or_else(bad)?),
                "BYMONTH" => rule.by_month = list(&value, |v| number(v, 1, 12, false).map(|n| n as u32))?,
                "BYMONTHDAY" => {
                    rule.by_month_day = list(&value, |v| number(v, 1, 31, true))?;
                }
                "BYYEARDAY" => rule.by_year_day = list(&value, |v| number(v, 1, 366, true))?,
                "BYDAY" => {
                    rule.by_day = list(&value, |v| {
                        let split = v.len().checked_sub(2)?;
                        let day = weekday(v.get(split..)?)?;
                        let ordinal = v.get(..split)?;
                        Some((if ordinal.is_empty() { 0 } else { number(ordinal, 1, 53, true)? }, day))
                    })?
                }
                "BYHOUR" => rule.by_hour = list(&value, |v| number(v, 0, 23, false).map(|n| n as u32))?,
                "BYMINUTE" => rule.by_minute = list(&value, |v| number(v, 0, 59, false).map(|n| n as u32))?,
                "BYSECOND" => rule.by_second = list(&value, |v| number(v, 0, 59, false).map(|n| n as u32))?,
                "BYSETPOS" => rule.by_set_pos = list(&value, |v| number(v, 1, 366, true))?,
                "WKST" => rule.wkst = weekday(&value).ok_or_else(bad)?,
                "BYWEEKNO" => return Err("unsupported BYWEEKNO".into()),
                // Extensions (X-...) and parts this reader doesn't use, such as RSCALE.
                "RSCALE" if value != "GREGORIAN" => return Err("unsupported calendar scale".into()),
                _ => {}
            }
        }
        rule.freq = freq.ok_or("no FREQ")?;
        Ok(rule)
    }

    /// Call `emit` with each occurrence at or after `from` and before `to`, in order,
    /// until it returns false. DTSTART (`start`) is the first occurrence and counts
    /// toward COUNT whether or not the rule matches it (RFC 5545 section 3.8.5.3).
    pub fn expand(
        &self,
        start: NaiveDateTime,
        until: Option<NaiveDateTime>,
        from: NaiveDateTime,
        to: NaiveDateTime,
        budget: &mut u64,
        emit: &mut dyn FnMut(NaiveDateTime) -> bool,
    ) -> Result<(), Exhausted> {
        if until.is_some_and(|u| u < start) {
            return Ok(());
        }
        if start >= from && start < to && !emit(start) {
            return Ok(());
        }
        let mut seen = 1u32;
        if self.count.is_some_and(|c| seen >= c) {
            return Ok(());
        }
        let mut rule = self.clone();
        if rule.by_year_day.is_empty() && rule.by_month_day.is_empty() && rule.by_day.is_empty() {
            match rule.freq {
                Freq::Yearly => {
                    if rule.by_month.is_empty() {
                        rule.by_month = vec![start.month()];
                    }
                    rule.by_month_day = vec![start.day() as i32];
                }
                Freq::Monthly => rule.by_month_day = vec![start.day() as i32],
                Freq::Weekly => rule.by_day = vec![(0, start.weekday())],
                Freq::Daily => {}
            }
        }
        let pick = |v: &Vec<u32>, d: u32| if v.is_empty() { vec![d] } else { v.clone() };
        let mut times = Vec::new();
        for h in pick(&rule.by_hour, start.hour()) {
            for m in pick(&rule.by_minute, start.minute()) {
                for s in pick(&rule.by_second, start.second()) {
                    times.push(NaiveTime::from_hms_opt(h, m, s).expect("bounded"));
                }
            }
        }
        if times.len() > MAX_TIMES {
            return Ok(());
        }
        times.sort_unstable();
        times.dedup();
        let interval = i64::from(rule.interval);
        let first = start.date();
        let week_start = first - Duration::days(i64::from(first.weekday().days_since(rule.wkst)));
        let months0 = i64::from(first.year()) * 12 + i64::from(first.month0());
        // With no COUNT, nothing before `from` matters: start at the period just before it.
        let mut k = 0i64;
        if rule.count.is_none() && from.date() > first {
            let target = from.date();
            let periods = match rule.freq {
                Freq::Daily => (target - first).num_days(),
                Freq::Weekly => (target - week_start).num_days() / 7,
                Freq::Monthly => i64::from(target.year()) * 12 + i64::from(target.month0()) - months0,
                Freq::Yearly => i64::from(target.year() - first.year()),
            };
            k = (periods / interval - 1).max(0);
        }
        let mut days = Vec::with_capacity(366);
        let mut candidates = Vec::new();
        loop {
            *budget = budget.checked_sub(1).ok_or(Exhausted)?;
            let step = k.checked_mul(interval).ok_or(Exhausted)?;
            k += 1;
            days.clear();
            let period_start = match rule.freq {
                Freq::Daily => {
                    let Some(d) = first.checked_add_signed(Duration::try_days(step).ok_or(Exhausted)?) else {
                        return Ok(());
                    };
                    days.push(d);
                    d
                }
                Freq::Weekly => {
                    let Some(d) = Duration::try_days(step * 7).and_then(|s| week_start.checked_add_signed(s)) else {
                        return Ok(());
                    };
                    days.extend((0..7).filter_map(|i| d.checked_add_signed(Duration::days(i))));
                    d
                }
                Freq::Monthly => {
                    let m = months0 + step;
                    let Some(d) = i32::try_from(m.div_euclid(12))
                        .ok()
                        .and_then(|y| NaiveDate::from_ymd_opt(y, (m.rem_euclid(12) + 1) as u32, 1))
                    else {
                        return Ok(());
                    };
                    days.extend(d.iter_days().take_while(|x| x.month() == d.month()));
                    d
                }
                Freq::Yearly => {
                    let Some(d) = i32::try_from(i64::from(first.year()) + step)
                        .ok()
                        .and_then(|y| NaiveDate::from_ymd_opt(y, 1, 1))
                    else {
                        return Ok(());
                    };
                    if rule.by_month.is_empty() {
                        days.extend(d.iter_days().take_while(|x| x.year() == d.year()));
                    } else {
                        let mut months = rule.by_month.clone();
                        months.sort_unstable();
                        months.dedup();
                        for month in months {
                            let m = NaiveDate::from_ymd_opt(d.year(), month, 1).expect("valid month");
                            days.extend(m.iter_days().take_while(|x| x.month() == month));
                        }
                    }
                    d
                }
            };
            if period_start.and_time(NaiveTime::MIN) >= to
                || until.is_some_and(|u| period_start.and_time(NaiveTime::MIN) > u)
                || period_start.year() > 9999
            {
                return Ok(());
            }
            *budget = budget.checked_sub(days.len() as u64).ok_or(Exhausted)?;
            candidates.clear();
            for day in &days {
                if rule.matches(*day) {
                    *budget = budget.checked_sub(times.len() as u64).ok_or(Exhausted)?;
                    candidates.extend(times.iter().map(|t| day.and_time(*t)));
                }
            }
            if !rule.by_set_pos.is_empty() {
                let len = candidates.len() as i64;
                let mut chosen: Vec<_> = rule
                    .by_set_pos
                    .iter()
                    .filter_map(|&p| {
                        let i = if p > 0 { i64::from(p) - 1 } else { len + i64::from(p) };
                        (0..len).contains(&i).then(|| candidates[i as usize])
                    })
                    .collect();
                chosen.sort_unstable();
                chosen.dedup();
                candidates = chosen;
            }
            for &at in &candidates {
                if at <= start {
                    continue;
                }
                if at >= to || until.is_some_and(|u| at > u) {
                    return Ok(());
                }
                seen += 1;
                if at >= from && !emit(at) {
                    return Ok(());
                }
                if self.count.is_some_and(|c| seen >= c) {
                    return Ok(());
                }
            }
        }
    }

    fn matches(&self, day: NaiveDate) -> bool {
        let dim = days_in_month(day);
        let diy = if day.leap_year() { 366 } else { 365 };
        if !self.by_month.is_empty() && !self.by_month.contains(&day.month()) {
            return false;
        }
        let d = day.day() as i32;
        if !self.by_month_day.is_empty() && !self.by_month_day.iter().any(|&v| v == d || v == d - dim - 1) {
            return false;
        }
        let o = day.ordinal() as i32;
        if !self.by_year_day.is_empty() && !self.by_year_day.iter().any(|&v| v == o || v == o - diy - 1) {
            return false;
        }
        if self.by_day.is_empty() {
            return true;
        }
        // Ordinals count within the month for monthly rules and yearly rules limited to
        // months, and within the year for other yearly rules; elsewhere they don't apply.
        let (position, length) = match self.freq {
            Freq::Monthly => (d, dim),
            Freq::Yearly if !self.by_month.is_empty() => (d, dim),
            Freq::Yearly => (o, diy),
            _ => (0, 0),
        };
        self.by_day.iter().any(|&(n, wd)| {
            wd == day.weekday()
                && (n == 0 || length == 0 || n == (position - 1) / 7 + 1 || n == -((length - position) / 7 + 1))
        })
    }
}

fn days_in_month(day: NaiveDate) -> i32 {
    let (y, m) = if day.month() == 12 { (day.year() + 1, 1) } else { (day.year(), day.month() + 1) };
    NaiveDate::from_ymd_opt(y, m, 1).map_or(31, |next| next.pred_opt().map_or(31, |d| d.day() as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }
    fn run(rule: &str, start: &str, from: &str, to: &str) -> Vec<String> {
        let rule = Rule::parse(rule).unwrap();
        let until = rule.until.map(|u| u.local(|at| at.naive_utc()));
        let mut out = Vec::new();
        let mut budget = 1_000_000;
        rule.expand(t(start), until, t(from), t(to), &mut budget, &mut |at| {
            out.push(at.format("%Y-%m-%dT%H:%M").to_string());
            true
        })
        .unwrap();
        out
    }

    #[test]
    fn daily_weekly_with_interval_count_and_until() {
        assert_eq!(
            run("FREQ=DAILY;COUNT=3", "2026-01-30T09:00", "2026-01-01T00:00", "2027-01-01T00:00"),
            ["2026-01-30T09:00", "2026-01-31T09:00", "2026-02-01T09:00"]
        );
        assert_eq!(
            run(
                "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;UNTIL=20260120T235959Z",
                "2026-01-06T18:00",
                "2026-01-01T00:00",
                "2027-01-01T00:00"
            ),
            ["2026-01-06T18:00", "2026-01-08T18:00", "2026-01-20T18:00"]
        );
        assert_eq!(
            run("FREQ=WEEKLY;UNTIL=20260120", "2026-01-06T18:00", "2026-01-01T00:00", "2027-01-01T00:00"),
            ["2026-01-06T18:00", "2026-01-13T18:00", "2026-01-20T18:00"]
        );
        // Window in the middle of a long rule: skipped ahead, results identical.
        assert_eq!(
            run("FREQ=DAILY;INTERVAL=3", "2000-01-01T08:00", "2026-03-01T00:00", "2026-03-08T00:00"),
            ["2026-03-03T08:00", "2026-03-06T08:00"]
        );
        assert_eq!(
            run("FREQ=DAILY;INTERVAL=3;COUNT=100000", "2000-01-01T08:00", "2026-03-01T00:00", "2026-03-08T00:00"),
            ["2026-03-03T08:00", "2026-03-06T08:00"]
        );
    }

    #[test]
    fn monthly_ordinals_month_days_and_setpos() {
        assert_eq!(
            run("FREQ=MONTHLY;BYDAY=2MO;COUNT=3", "2026-01-12T19:00", "2026-01-01T00:00", "2027-01-01T00:00"),
            ["2026-01-12T19:00", "2026-02-09T19:00", "2026-03-09T19:00"]
        );
        assert_eq!(
            run("FREQ=MONTHLY;BYDAY=-1FR", "2026-01-30T17:00", "2026-01-01T00:00", "2026-05-01T00:00"),
            ["2026-01-30T17:00", "2026-02-27T17:00", "2026-03-27T17:00", "2026-04-24T17:00"]
        );
        assert_eq!(
            run("FREQ=MONTHLY;BYMONTHDAY=-1", "2026-01-31T12:00", "2026-01-01T00:00", "2026-04-01T00:00"),
            ["2026-01-31T12:00", "2026-02-28T12:00", "2026-03-31T12:00"]
        );
        // The 31st skips short months rather than moving.
        assert_eq!(
            run("FREQ=MONTHLY", "2026-01-31T12:00", "2026-01-01T00:00", "2026-06-01T00:00"),
            ["2026-01-31T12:00", "2026-03-31T12:00", "2026-05-31T12:00"]
        );
        // Last weekday of the month.
        assert_eq!(
            run(
                "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
                "2026-01-30T09:00",
                "2026-01-01T00:00",
                "2026-06-01T00:00"
            ),
            ["2026-01-30T09:00", "2026-02-27T09:00", "2026-03-31T09:00", "2026-04-30T09:00", "2026-05-29T09:00"]
        );
        // Friday the 13th.
        assert_eq!(
            run("FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13", "2026-02-13T00:00", "2026-01-01T00:00", "2027-01-01T00:00"),
            ["2026-02-13T00:00", "2026-03-13T00:00", "2026-11-13T00:00"]
        );
    }

    #[test]
    fn yearly_rules() {
        assert_eq!(
            run("FREQ=YEARLY;BYMONTH=11;BYDAY=4TH", "2026-11-26T00:00", "2026-01-01T00:00", "2029-01-01T00:00"),
            ["2026-11-26T00:00", "2027-11-25T00:00", "2028-11-23T00:00"]
        );
        // Birthdays on February 29 happen only in leap years.
        assert_eq!(
            run("FREQ=YEARLY", "2024-02-29T00:00", "2024-01-01T00:00", "2033-01-01T00:00"),
            ["2024-02-29T00:00", "2028-02-29T00:00", "2032-02-29T00:00"]
        );
        assert_eq!(
            run("FREQ=YEARLY;BYYEARDAY=1,-1", "2026-01-01T00:00", "2026-01-01T00:00", "2027-06-01T00:00"),
            ["2026-01-01T00:00", "2026-12-31T00:00", "2027-01-01T00:00"]
        );
        assert_eq!(
            run("FREQ=YEARLY;BYDAY=20MO", "2026-05-18T00:00", "2026-01-01T00:00", "2028-01-01T00:00"),
            ["2026-05-18T00:00", "2027-05-17T00:00"]
        );
        assert_eq!(
            run(
                "FREQ=DAILY;BYHOUR=9,17;BYMINUTE=0,30;COUNT=5",
                "2026-01-01T09:00",
                "2026-01-01T00:00",
                "2027-01-01T00:00"
            ),
            ["2026-01-01T09:00", "2026-01-01T09:30", "2026-01-01T17:00", "2026-01-01T17:30", "2026-01-02T09:00"]
        );
    }

    #[test]
    fn dtstart_counts_even_when_out_of_pattern() {
        assert_eq!(
            run("FREQ=WEEKLY;BYDAY=MO;COUNT=2", "2026-01-07T10:00", "2026-01-01T00:00", "2027-01-01T00:00"),
            ["2026-01-07T10:00", "2026-01-12T10:00"]
        );
        // WKST changes which weeks an interval-2 rule hits.
        assert_eq!(
            run(
                "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO",
                "1997-08-05T09:00",
                "1997-01-01T00:00",
                "1998-01-01T00:00"
            ),
            ["1997-08-05T09:00", "1997-08-10T09:00", "1997-08-19T09:00", "1997-08-24T09:00"]
        );
        assert_eq!(
            run(
                "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU",
                "1997-08-05T09:00",
                "1997-01-01T00:00",
                "1998-01-01T00:00"
            ),
            ["1997-08-05T09:00", "1997-08-17T09:00", "1997-08-19T09:00", "1997-08-31T09:00"]
        );
    }

    #[test]
    fn unsupported_invalid_and_hostile_rules_are_bounded() {
        for bad in [
            "FREQ=HOURLY",
            "FREQ=MINUTELY",
            "FREQ=YEARLY;BYWEEKNO=20",
            "INTERVAL=2",
            "FREQ=DAILY;INTERVAL=0",
            "FREQ=DAILY;COUNT=0",
            "FREQ=MONTHLY;BYMONTHDAY=32",
            "FREQ=MONTHLY;BYDAY=6XX",
            "FREQ=DAILY;BYHOUR=24",
            "FREQ=FORTNIGHTLY",
        ] {
            assert!(Rule::parse(bad).is_err(), "{bad}");
        }
        assert!(Rule::parse("FREQ=DAILY;X-NAME=1").is_ok());
        // Never matches: runs until the window ends, then stops.
        assert_eq!(
            run("FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30", "2026-01-01T00:00", "2026-01-01T00:00", "2400-01-01T00:00"),
            ["2026-01-01T00:00"]
        );
        // A rule that would run for millions of periods exhausts the budget instead.
        let rule = Rule::parse("FREQ=DAILY;COUNT=999999;BYMONTH=2;BYMONTHDAY=30").unwrap();
        let mut budget = 10_000;
        let r = rule.expand(
            t("0001-01-01T00:00"),
            None,
            t("2026-01-01T00:00"),
            t("2027-01-01T00:00"),
            &mut budget,
            &mut |_| true,
        );
        assert_eq!(r, Err(Exhausted));
        // UNTIL before DTSTART yields nothing.
        assert!(
            run("FREQ=DAILY;UNTIL=20250101", "2026-01-01T00:00", "2026-01-01T00:00", "2027-01-01T00:00").is_empty()
        );
    }
}
