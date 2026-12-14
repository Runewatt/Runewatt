//! An alarm's code, handled like a password.
//!
//! * It's kept only as a salted Argon2 hash (`code_hash`, the same scheme as account passwords)
//!   and never comes back from any command: `alarm/list`, `/create` and `/update` leave the hash
//!   out, and the entity's attributes only say whether there is one (`code_format`).
//! * Checking a code is Argon2's verification, which compares in constant time.
//! * Wrong codes count against the alarm, whoever gives them: after [`FREE_TRIES`] in a row it
//!   takes no code for [`FIRST_LOCK`] seconds, doubling with each wrong code after that, up to
//!   [`LONGEST_LOCK`]. A right code clears the count (`alarm_run`).

use super::Item;
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

/// The shortest and longest code, in characters.
pub(super) const MIN_CODE: usize = 4;
pub(super) const MAX_CODE: usize = 64;
/// Wrong codes in a row before it locks.
pub(super) const FREE_TRIES: u32 = 5;
/// Seconds of the first lock, and of the longest.
pub(super) const FIRST_LOCK: i64 = 30;
pub(super) const LONGEST_LOCK: i64 = 15 * 60;
/// Longer than this is never checked (Argon2 would hash all of it).
const MAX_GIVEN: usize = 1024;

/// Whether a new code will do, and its format: `number` for digits only (a keypad), else `text`.
pub(super) fn code_format(code: &str) -> Result<&'static str, String> {
    let n = code.chars().count();
    if !(MIN_CODE..=MAX_CODE).contains(&n) {
        return Err(format!("a code is {MIN_CODE} to {MAX_CODE} characters"));
    }
    if code.chars().any(char::is_control) || code.trim() != code {
        return Err("a code can't have control characters, or start or end with a space".into());
    }
    Ok(if code.bytes().all(|b| b.is_ascii_digit()) { "number" } else { "text" })
}

/// A salted Argon2 hash of a code.
pub(super) fn hash(code: &str) -> Result<String, String> {
    let salt = SaltString::encode_b64(&rand::random::<[u8; 16]>()).map_err(|e| format!("couldn't make a salt: {e}"))?;
    Argon2::default()
        .hash_password(code.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("couldn't keep the code: {e}"))
}

/// Whether `given` is the code hashed in `hash` (compared in constant time).
pub(super) fn matches(hash: &str, given: &str) -> bool {
    given.len() <= MAX_GIVEN
        && PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(given.as_bytes(), &h).is_ok())
}

/// The code a service call gave: text, or a number written without quotes in YAML.
pub(super) fn given(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) if n.is_u64() => Some(n.to_string()),
        _ => None,
    }
}

/// Turn `<alarm>/create` or `/update`'s `code` into what's kept: its hash and format. `code`
/// sets a new one; `remove_code: true` takes it away; without either it stays as it was. A hash
/// or format given directly is ignored.
pub(super) async fn take_code(fields: &mut Item) -> Result<(), String> {
    fields.remove("code_hash");
    fields.remove("code_format");
    let remove = fields.remove("remove_code").is_some_and(|v| v == json!(true));
    match fields.remove("code") {
        Some(Value::String(code)) if !code.is_empty() => {
            let format = code_format(&code)?;
            let hashed = tokio::task::spawn_blocking(move || hash(&code))
                .await
                .map_err(|e| format!("couldn't keep the code: {e}"))??;
            fields.insert("code_hash".into(), json!(hashed));
            fields.insert("code_format".into(), json!(format));
        }
        None | Some(Value::Null | Value::String(_)) => {
            if remove {
                fields.insert("code_hash".into(), Value::Null);
                fields.insert("code_format".into(), Value::Null);
            }
        }
        Some(Value::Number(_)) => return Err("give the code as text, so a leading 0 isn't lost".into()),
        Some(_) => return Err("code must be text".into()),
    }
    Ok(())
}

/// Wrong codes in a row for one alarm.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Attempts {
    pub(super) failures: u32,
    locked_until: Option<DateTime<Utc>>,
}

impl Attempts {
    /// Until when no code is taken, if that's still to come.
    pub(super) fn locked(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.locked_until.filter(|t| *t > now)
    }

    pub(super) fn failed(&mut self, now: DateTime<Utc>) {
        self.failures = self.failures.saturating_add(1);
        if let Some(over) = self.failures.checked_sub(FREE_TRIES) {
            let wait = FIRST_LOCK.checked_shl(over.min(20)).unwrap_or(LONGEST_LOCK).min(LONGEST_LOCK);
            self.locked_until = Some(now + TimeDelta::seconds(wait));
        }
    }
}

/// How long until `until`, to tell someone: "40 seconds", "3 minutes".
pub(super) fn wait_text(until: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let s = (until - now).num_seconds().max(1);
    if s < 90 { format!("{s} seconds") } else { format!("{} minutes", (s + 59) / 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_hashed_salted_and_checked() {
        let h = hash("0123").unwrap();
        assert!(h.starts_with("$argon2"));
        assert!(!h.contains("0123"));
        assert_ne!(h, hash("0123").unwrap(), "salted");
        assert!(matches(&h, "0123"));
        assert!(!matches(&h, "123"));
        assert!(!matches(&h, "01234"));
        assert!(!matches(&h, ""));
        assert!(!matches("not a hash", "0123"));
        assert!(!matches(&h, &"1".repeat(MAX_GIVEN + 1)));
    }

    #[test]
    fn new_codes_are_checked_and_get_a_format() {
        assert_eq!(code_format("0042"), Ok("number"));
        assert_eq!(code_format("open sesame"), Ok("text"));
        assert!(code_format("123").is_err());
        assert!(code_format(&"1".repeat(MAX_CODE + 1)).is_err());
        assert!(code_format(" 1234").is_err());
        assert!(code_format("12\n34").is_err());
        assert_eq!(given(Some(&json!(1234))).as_deref(), Some("1234"));
        assert_eq!(given(Some(&json!("0042"))).as_deref(), Some("0042"));
        assert_eq!(given(Some(&json!(""))), None);
        assert_eq!(given(Some(&json!(-1))), None);
        assert_eq!(given(None), None);
    }

    #[tokio::test]
    async fn a_given_code_becomes_its_hash_and_a_hash_given_directly_is_ignored() {
        let mut f = json!({"name": "A", "code": "2468", "code_hash": "$argon2id$mine"}).as_object().unwrap().clone();
        take_code(&mut f).await.unwrap();
        assert!(!f.contains_key("code"));
        assert!(matches(f["code_hash"].as_str().unwrap(), "2468"));
        assert_eq!(f["code_format"], "number");

        let mut f = json!({"code_hash": "$argon2id$mine", "code_format": "text"}).as_object().unwrap().clone();
        take_code(&mut f).await.unwrap();
        assert!(f.is_empty(), "kept as it was");

        let mut f = json!({"remove_code": true}).as_object().unwrap().clone();
        take_code(&mut f).await.unwrap();
        assert_eq!(f["code_hash"], Value::Null);

        assert!(take_code(&mut json!({"code": 1234}).as_object().unwrap().clone()).await.is_err());
        assert!(take_code(&mut json!({"code": "12"}).as_object().unwrap().clone()).await.is_err());
    }

    #[test]
    fn wrong_codes_lock_it_for_longer_each_time() {
        let now = DateTime::parse_from_rfc3339("2026-12-14T20:00:00Z").unwrap().with_timezone(&Utc);
        let mut a = Attempts::default();
        for _ in 0..FREE_TRIES - 1 {
            a.failed(now);
            assert_eq!(a.locked(now), None);
        }
        a.failed(now);
        assert_eq!(a.locked(now), Some(now + TimeDelta::seconds(FIRST_LOCK)));
        assert_eq!(a.locked(now + TimeDelta::seconds(FIRST_LOCK)), None, "over once the time is up");
        a.failed(now);
        assert_eq!(a.locked(now), Some(now + TimeDelta::seconds(2 * FIRST_LOCK)));
        for _ in 0..40 {
            a.failed(now);
        }
        assert_eq!(a.locked(now), Some(now + TimeDelta::seconds(LONGEST_LOCK)));
        assert_eq!(wait_text(now + TimeDelta::seconds(40), now), "40 seconds");
        assert_eq!(wait_text(now + TimeDelta::seconds(900), now), "15 minutes");
    }
}
