//! Validated `domain.object_id` entity identifiers.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

/// Error returned for malformed entity ids.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
#[error("invalid entity id: {0:?}")]
pub struct InvalidEntityId(pub String);

/// A validated Home Assistant entity id, e.g. `light.living_room`.
///
/// Mirrors HA's `VALID_ENTITY_ID` regex: two non-empty parts of `[0-9a-z_]`, separated by a
/// single dot, where neither part starts or ends with `_` and the domain contains no `__`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId(Arc<str>);

fn valid_part(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'_')
        && !s.starts_with('_')
        && !s.ends_with('_')
}

impl EntityId {
    pub fn new(s: impl AsRef<str>) -> Result<Self, InvalidEntityId> {
        let s = s.as_ref();
        let Some((domain, object_id)) = s.split_once('.') else {
            return Err(InvalidEntityId(s.to_owned()));
        };
        if s.len() > 255 || domain.len() > 64 || !valid_part(domain) || !valid_part(object_id) || domain.contains("__")
        {
            return Err(InvalidEntityId(s.to_owned()));
        }
        Ok(Self(Arc::from(s)))
    }

    /// Build from parts, validating the result.
    pub fn from_parts(domain: &str, object_id: &str) -> Result<Self, InvalidEntityId> {
        Self::new(format!("{domain}.{object_id}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn domain(&self) -> &str {
        self.0.split_once('.').map(|(d, _)| d).unwrap_or_default()
    }

    pub fn object_id(&self) -> &str {
        self.0.split_once('.').map(|(_, o)| o).unwrap_or_default()
    }
}

/// Is `s` a valid domain / service / object-id slug?
pub fn valid_slug(s: &str) -> bool {
    valid_part(s)
}

/// HA-style `slugify`: lowercase ASCII, runs of other characters collapse to `_`.
pub fn slugify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_sep = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            if pending_sep && !out.is_empty() {
                out.push('_');
            }
            pending_sep = false;
            out.push(c.to_ascii_lowercase());
        } else {
            pending_sep = true;
        }
    }
    if out.is_empty() { "unknown".into() } else { out }
}

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EntityId({})", self.0)
    }
}

impl FromStr for EntityId {
    type Err = InvalidEntityId;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl AsRef<str> for EntityId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Serialize for EntityId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for EntityId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        EntityId::new(s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation() {
        for ok in ["light.kitchen", "sensor.temp_1", "a.b", "sun.sun", "light.a__b"] {
            assert!(EntityId::new(ok).is_ok(), "{ok}");
        }
        for bad in [
            "light",
            "light.",
            ".x",
            "Light.x",
            "light.x.y",
            "light._x",
            "light.x_",
            "_l.x",
            "l__x.y",
            "light.ki tchen",
            "light.kü",
        ] {
            assert!(EntityId::new(bad).is_err(), "{bad}");
        }
        let e = EntityId::new("light.kitchen").unwrap();
        assert_eq!(e.domain(), "light");
        assert_eq!(e.object_id(), "kitchen");
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Living Room"), "living_room");
        assert_eq!(slugify("  Hall -- Light #2 "), "hall_light_2");
        assert_eq!(slugify("!!!"), "unknown");
    }
}
