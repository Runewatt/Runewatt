//! What the lock plugins (Nuki, August and Yale Access, Schlage) share.
//!
//! - The optional **unlock code**: when it is set, `lock.unlock` and `lock.open` need it, the
//!   lock shows `code_format` so the app asks for it, wrong codes are never echoed, and five
//!   wrong codes in a row pause unlocking for five minutes. Locking never needs it.
//! - **Activity**: who locked or unlocked, and how, as one line of text, plus the bookkeeping
//!   that tells new entries from ones already seen so each is announced once.
//! - UTC time as text, both ways.
use runewatt_plugin_sdk::prelude::*;

/// What a code must look like: the same rule the setting's own `pattern` has.
pub const CODE_FORMAT: &str = "^\\d{4,12}$";
/// Wrong codes in a row before unlocking pauses.
pub const WRONG_LIMIT: u32 = 5;
/// How long unlocking pauses after too many wrong codes.
pub const PAUSE_MS: u64 = 5 * 60 * 1000;

/// The unlock code from the settings, and how many wrong codes came in a row.
#[derive(Default)]
pub struct UnlockCode {
    code: Option<String>,
    wrong: u32,
    paused_until: u64,
}

impl UnlockCode {
    pub fn new(code: Option<&str>) -> Self {
        let mut me = Self::default();
        me.set(code);
        me
    }

    /// A new code from the settings; a changed code starts the count again.
    pub fn set(&mut self, code: Option<&str>) {
        let code = code.map(str::trim).filter(|c| !c.is_empty()).map(str::to_owned);
        if code != self.code {
            self.code = code;
            self.wrong = 0;
            self.paused_until = 0;
        }
    }

    pub fn required(&self) -> bool {
        self.code.is_some()
    }

    /// The lock's `code_format` attribute: the pattern when a code is set, else null.
    pub fn code_format(&self) -> Value {
        if self.required() { json!(CODE_FORMAT) } else { Value::Null }
    }

    /// Whether `service` (`lock`, `unlock` or `open`) may go ahead with the call's `data`.
    /// Errors never contain the code that was given or the one that is set.
    pub fn check(&mut self, service: &str, data: &Value, now_ms: u64) -> Result<()> {
        if !matches!(service, "unlock" | "open") {
            return Ok(());
        }
        let Some(code) = &self.code else { return Ok(()) };
        if now_ms < self.paused_until {
            let minutes = (self.paused_until - now_ms).div_ceil(60_000);
            return Err(Error::invalid(format!(
                "Too many wrong codes. Unlocking from Runewatt is paused for {minutes} more minute{}.",
                if minutes == 1 { "" } else { "s" }
            )));
        }
        let given = match data.get("code") {
            None | Some(Value::Null) => {
                return Err(Error::invalid("This lock needs its unlock code to unlock or open it."));
            }
            Some(Value::String(s)) if s.len() <= 64 => s.trim(),
            Some(_) => return Err(Error::invalid("The code must be text of up to 64 characters.")),
        };
        if same(given.as_bytes(), code.as_bytes()) {
            self.wrong = 0;
            return Ok(());
        }
        self.wrong += 1;
        if self.wrong >= WRONG_LIMIT {
            self.wrong = 0;
            self.paused_until = now_ms + PAUSE_MS;
            return Err(Error::invalid(
                "Wrong code. That was too many wrong codes, so unlocking from Runewatt is paused for 5 minutes.",
            ));
        }
        Err(Error::invalid("Wrong code."))
    }
}

/// Equal bytes, compared in a time that doesn't depend on where they differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = u8::from(a.len() != b.len());
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

// ---- activity ----------------------------------------------------------------------------

/// One entry of a lock's activity: who did what, how, and when.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    /// The service's own id for the entry, if it has one (else made from the time and action).
    pub id: String,
    pub time_ms: u64,
    /// A stable key: `locked`, `unlocked`, `unlatched`, `jammed`, `door_opened`, ...
    pub action: String,
    /// The same in words: "Unlocked".
    pub label: String,
    /// The person's name, when the service knows it.
    pub person: Option<String>,
    /// How: "keypad", "app", "manual", "auto-lock", ...
    pub method: Option<String>,
}

impl Activity {
    /// "Unlocked by Anna Smith (keypad)", "Locked (manual)" or "Jammed".
    pub fn text(&self) -> String {
        let mut t = self.label.clone();
        if let Some(p) = &self.person {
            t.push_str(" by ");
            t.push_str(p);
        }
        if let Some(m) = &self.method {
            t.push_str(" (");
            t.push_str(m);
            t.push(')');
        }
        clip(&t, 255)
    }

    /// The sensor's attributes and the event's data.
    pub fn data(&self) -> Value {
        json!({
            "action": self.action,
            "person": self.person,
            "method": self.method,
            "time": iso_utc(self.time_ms),
        })
    }
}

/// What was already announced for one lock: the newest time, and the ids at that time.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Seen {
    pub time_ms: u64,
    pub ids: Vec<String>,
}

/// The entries in `list` that are newer than `seen`, oldest first, at most `max` (the newest
/// ones); `seen` moves on to them. The first time (`seen` is `None`) nothing is new: history
/// from before Runewatt watched is not announced.
pub fn new_since(seen: &mut Option<Seen>, list: &[Activity], max: usize) -> Vec<Activity> {
    let newest = list.iter().map(|a| a.time_ms).max();
    let Some(newest) = newest else { return vec![] };
    let at_newest = |l: &[Activity]| l.iter().filter(|a| a.time_ms == newest).map(|a| a.id.clone()).collect();
    let Some(s) = seen.as_mut() else {
        *seen = Some(Seen { time_ms: newest, ids: at_newest(list) });
        return vec![];
    };
    let mut fresh: Vec<Activity> = list
        .iter()
        .filter(|a| a.time_ms > s.time_ms || (a.time_ms == s.time_ms && !s.ids.contains(&a.id)))
        .cloned()
        .collect();
    fresh.sort_by_key(|a| a.time_ms);
    if fresh.len() > max {
        fresh.drain(..fresh.len() - max);
    }
    if newest > s.time_ms {
        *s = Seen { time_ms: newest, ids: at_newest(list) };
    } else if newest == s.time_ms {
        for a in fresh.iter().filter(|a| a.time_ms == newest) {
            s.ids.push(a.id.clone());
        }
        let keep = s.ids.len().saturating_sub(64);
        s.ids.drain(..keep);
    }
    fresh
}

/// The newest entry.
pub fn latest(list: &[Activity]) -> Option<&Activity> {
    list.iter().max_by_key(|a| a.time_ms)
}

/// At most `max` bytes of `s`, cut at a character boundary.
pub fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

// ---- time ----------------------------------------------------------------------------------

/// Days since 1970-01-01 as (year, month, day).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// (year, month, day) as days since 1970-01-01.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `2019-03-05T01:06:53Z` for a Unix time in milliseconds.
pub fn iso_utc(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// A Unix time in milliseconds from `2023-03-01T17:26:47.366Z`, `2023-03-01T17:26:47Z` or
/// with an offset like `+00:00` (any offset is applied).
pub fn parse_iso(text: &str) -> Option<u64> {
    let t = text.trim();
    let b = t.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, s) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let mut rest = &t[19..];
    let mut ms = 0i64;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        let f = &frac[..digits];
        ms = format!("{:0<3}", &f[..f.len().min(3)]).parse().ok()?;
        rest = &frac[digits..];
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        o if o.len() == 6 && (o.starts_with('+') || o.starts_with('-')) && &o[3..4] == ":" => {
            let sign = if o.starts_with('-') { -1 } else { 1 };
            sign * (o[1..3].parse::<i64>().ok()? * 3600 + o[4..6].parse::<i64>().ok()? * 60)
        }
        _ => return None,
    };
    let secs = days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + s - offset;
    u64::try_from(secs * 1000 + ms).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(id: &str, t: u64) -> Activity {
        Activity {
            id: id.into(),
            time_ms: t,
            action: "unlocked".into(),
            label: "Unlocked".into(),
            person: None,
            method: None,
        }
    }

    #[test]
    fn a_set_code_guards_unlock_and_open_only() {
        let mut c = UnlockCode::new(Some("1234"));
        assert_eq!(c.code_format(), json!(CODE_FORMAT));
        assert!(c.check("lock", &json!({}), 0).is_ok());
        assert!(c.check("unlock", &json!({}), 0).is_err());
        assert!(c.check("open", &json!({"code": "1234"}), 0).is_ok());
        assert!(c.check("unlock", &json!({"code": " 1234 "}), 0).is_ok());
        let e = c.check("unlock", &json!({"code": "9999"}), 0).unwrap_err().to_string();
        assert!(!e.contains("1234") && !e.contains("9999"), "{e}");
        assert!(c.check("unlock", &json!({"code": 1234}), 0).is_err());
    }

    #[test]
    fn no_code_means_no_check() {
        let mut c = UnlockCode::new(Some("  "));
        assert!(!c.required());
        assert_eq!(c.code_format(), Value::Null);
        assert!(c.check("unlock", &json!({}), 0).is_ok());
    }

    #[test]
    fn five_wrong_codes_pause_unlocking() {
        let mut c = UnlockCode::new(Some("123456"));
        for _ in 0..4 {
            assert!(c.check("unlock", &json!({"code": "000000"}), 1000).is_err());
        }
        let e = c.check("unlock", &json!({"code": "000000"}), 1000).unwrap_err().to_string();
        assert!(e.contains("paused"), "{e}");
        let e = c.check("unlock", &json!({"code": "123456"}), 1000 + 60_000).unwrap_err().to_string();
        assert!(e.contains("4 more minutes"), "the right code waits too: {e}");
        assert!(c.check("unlock", &json!({"code": "123456"}), 1000 + PAUSE_MS).is_ok());
        // A new code from the settings starts over.
        for _ in 0..5 {
            let _ = c.check("unlock", &json!({"code": "1"}), 0);
        }
        c.set(Some("7777"));
        assert!(c.check("unlock", &json!({"code": "7777"}), 0).is_ok());
    }

    #[test]
    fn bytes_compare_whole() {
        assert!(same(b"1234", b"1234"));
        assert!(!same(b"1234", b"12345"));
        assert!(!same(b"", b"0"));
        assert!(!same(b"1235", b"1234"));
        assert!(same(b"", b""));
    }

    #[test]
    fn activity_reads_as_a_sentence() {
        let mut a = act("1", 0);
        assert_eq!(a.text(), "Unlocked");
        a.person = Some("Anna Smith".into());
        a.method = Some("keypad".into());
        assert_eq!(a.text(), "Unlocked by Anna Smith (keypad)");
        assert_eq!(a.data()["time"], "1970-01-01T00:00:00Z");
    }

    #[test]
    fn only_new_entries_are_announced() {
        let mut seen = None;
        assert!(new_since(&mut seen, &[act("a", 10), act("b", 20)], 10).is_empty(), "old history stays quiet");
        assert_eq!(seen, Some(Seen { time_ms: 20, ids: vec!["b".into()] }));
        let fresh = new_since(&mut seen, &[act("c", 30), act("b", 20), act("d", 20), act("a", 10)], 10);
        let ids: Vec<_> = fresh.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["d", "c"], "oldest first, same-time entries told apart by id");
        assert!(new_since(&mut seen, &[act("c", 30), act("b", 20)], 10).is_empty());
        let many: Vec<_> = (0..30).map(|i| act(&i.to_string(), 100 + i)).collect();
        let fresh = new_since(&mut seen, &many, 5);
        assert_eq!(fresh.len(), 5);
        assert_eq!(fresh[4].id, "29");
        assert!(new_since(&mut seen, &[], 5).is_empty());
    }

    #[test]
    fn utc_text_both_ways() {
        assert_eq!(iso_utc(1_551_748_013_000), "2019-03-05T01:06:53Z");
        assert_eq!(iso_utc(951_782_400_000), "2000-02-29T00:00:00Z");
        assert_eq!(parse_iso("2019-03-05T01:06:53Z"), Some(1_551_748_013_000));
        assert_eq!(parse_iso("2023-03-01T17:26:47.366Z"), Some(1_677_691_607_366));
        assert_eq!(parse_iso("2023-03-01T18:26:47.5+01:00"), Some(1_677_691_607_500));
        assert_eq!(parse_iso("2023-03-01"), None);
        assert_eq!(parse_iso("2023-13-01T00:00:00Z"), None);
        for ms in [0u64, 86_399_000, 1_700_000_000_000, 4_102_444_800_000] {
            assert_eq!(parse_iso(&iso_utc(ms)), Some(ms));
        }
    }
}
