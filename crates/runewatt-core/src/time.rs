//! Timestamp helpers matching Python's `datetime.isoformat()` output used by Home Assistant.

use chrono::{DateTime, Timelike, Utc};
use serde::{Deserialize, Deserializer, Serializer};

/// Current UTC time truncated to microseconds (Python datetime precision).
pub fn now() -> DateTime<Utc> {
    let t = Utc::now();
    let micros = t.nanosecond() / 1_000 * 1_000;
    t.with_nanosecond(micros).unwrap_or(t)
}

/// Format like Python's `datetime.isoformat()` for an aware UTC datetime:
/// `2024-05-01T12:00:00.123456+00:00`, omitting the fraction when it is zero.
pub fn isoformat(t: &DateTime<Utc>) -> String {
    let micros = t.nanosecond() / 1_000;
    if micros == 0 {
        t.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
    } else {
        format!("{}.{:06}+00:00", t.format("%Y-%m-%dT%H:%M:%S"), micros)
    }
}

/// Seconds since the epoch as a float (HA's `*_timestamp` properties, used in compressed states).
pub fn timestamp(t: &DateTime<Utc>) -> f64 {
    t.timestamp() as f64 + f64::from(t.nanosecond() / 1_000) / 1_000_000.0
}

pub mod serde_iso {
    //! `#[serde(with = "...")]` adapter for HA-style ISO timestamps.
    use super::*;

    pub fn serialize<S: Serializer>(t: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&isoformat(t))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let s = String::deserialize(d)?;
        DateTime::parse_from_rfc3339(&s).map(|t| t.with_timezone(&Utc)).map_err(serde::de::Error::custom)
    }
}

pub mod serde_iso_opt {
    //! Optional variant of [`serde_iso`](super::serde_iso).
    use super::*;

    pub fn serialize<S: Serializer>(t: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
        match t {
            Some(t) => s.serialize_str(&isoformat(t)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
        let s = Option::<String>::deserialize(d)?;
        s.map(|s| DateTime::parse_from_rfc3339(&s).map(|t| t.with_timezone(&Utc)).map_err(serde::de::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn isoformat_matches_python() {
        let t = Utc.with_ymd_and_hms(2024, 5, 1, 12, 0, 0).unwrap();
        assert_eq!(isoformat(&t), "2024-05-01T12:00:00+00:00");
        let t = t.with_nanosecond(123_456_000).unwrap();
        assert_eq!(isoformat(&t), "2024-05-01T12:00:00.123456+00:00");
        assert!((timestamp(&t) - 1714564800.123456).abs() < 1e-6);
    }
}
