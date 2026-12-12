//! Resolve an opted-in tracker's own location against zones its plugin may read.
use runewatt_automation::eval::distance_m;
use runewatt_core::{Attributes, EntityId, State};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Location {
    pub plugin: String,
    name: Option<String>,
    gps: Option<(f64, f64, f64)>,
    zones: Option<Vec<String>>,
}

impl Location {
    pub fn parse(plugin: &str, state: &str, attrs: &mut Attributes) -> Result<Self, &'static str> {
        let name = match attrs.remove("location_name") {
            Some(Value::Null) => None,
            Some(Value::String(s)) if s.chars().count() <= 255 => Some(s),
            Some(_) => return Err("location_name must be text or null"),
            None => (state != "unknown").then(|| state.into()),
        };
        let number = |k: &str| attrs.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
        let gps = match (number("latitude"), number("longitude")) {
            (Some(lat), Some(lon)) if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) => {
                Some((lat, lon, number("gps_accuracy").unwrap_or(0.0).max(0.0)))
            }
            _ if attrs.contains_key("latitude") || attrs.contains_key("longitude") => {
                return Err("invalid tracker coordinates");
            }
            _ => None,
        };
        let zones = match attrs.get("in_zones") {
            None | Some(Value::Null) => None,
            Some(Value::Array(a))
                if a.len() <= 64
                    && a.iter().all(|v| {
                        v.as_str().is_some_and(|s| EntityId::new(s).is_ok_and(|id| id.domain() == "zone"))
                    })
                    && json!(a).to_string().len() <= 2048 =>
            {
                Some(a.iter().filter_map(Value::as_str).map(String::from).collect())
            }
            Some(_) => return Err("in_zones must contain at most 64 zone IDs within 2 KiB"),
        };
        Ok(Self { plugin: plugin.into(), name, gps, zones })
    }

    pub fn resolve(&self, zones: &[Arc<State>], attrs: &mut Attributes) -> String {
        attrs.remove("location_error");
        let has_location = self.gps.is_some() || self.zones.is_some();
        if zones.is_empty() && has_location && self.name.is_none() {
            attrs.insert("in_zones".into(), json!([]));
            attrs.insert(
                "location_error".into(),
                json!("No readable zones; grant zone access to resolve this location."),
            );
            return "unknown".into();
        }
        if zones.is_empty()
            && let Some(name) = &self.name
        {
            attrs.remove("in_zones");
            return name.clone();
        }
        let mut inside = Vec::new();
        for z in zones {
            let radius = z.attributes.get("radius").and_then(Value::as_f64).unwrap_or(100.0);
            if !radius.is_finite() || radius < 0.0 || matches!(z.state.as_str(), "unknown" | "unavailable") {
                continue;
            }
            let distance = if let Some(ids) = &self.zones {
                if !ids.iter().any(|s| s == z.entity_id.as_str()) {
                    continue;
                }
                0.0
            } else if let Some((lat, lon, accuracy)) = self.gps {
                let n = |k: &str| z.attributes.get(k).and_then(Value::as_f64);
                let (Some(zlat), Some(zlon)) = (n("latitude"), n("longitude")) else {
                    continue;
                };
                if !(-90.0..=90.0).contains(&zlat) || !(-180.0..=180.0).contains(&zlon) {
                    continue;
                }
                let d = distance_m(lat, lon, zlat, zlon);
                if d - radius >= accuracy {
                    continue;
                }
                d
            } else {
                continue;
            };
            inside.push((distance, radius, z));
            if inside.len() > 64 {
                break;
            }
        }
        inside.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.entity_id.cmp(&b.2.entity_id)));
        let ids: Vec<_> = inside.iter().map(|(_, _, z)| z.entity_id.as_str()).collect();
        if ids.len() > 64 || json!(ids).to_string().len() > 2048 {
            attrs.insert("in_zones".into(), json!([]));
            attrs.insert("location_error".into(), json!("Too many matching zones to report this location."));
            return "unknown".into();
        }
        attrs.insert("in_zones".into(), json!(ids));
        if let Some(name) = &self.name {
            return name.clone();
        }
        if !has_location {
            return "unknown".into();
        }
        match inside.iter().find(|(_, _, z)| z.attributes.get("passive") != Some(&Value::Bool(true))) {
            Some((_, _, z)) if z.entity_id.as_str() == crate::zone::HOME_ZONE => "home".into(),
            Some((_, _, z)) => z
                .attributes
                .get("friendly_name")
                .and_then(Value::as_str)
                .filter(|s| s.chars().count() <= 255)
                .unwrap_or(z.entity_id.object_id())
                .into(),
            None => "not_home".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_core::{EventBus, SetStateOptions, StateMachine};

    #[test]
    fn explicit_zones_override_gps_and_passive_zones_do_not_choose_location() {
        let sm = StateMachine::new(EventBus::new());
        for (id, radius, passive) in [("zone.home", 100, false), ("zone.small", 10, false), ("zone.passive", 5, true)] {
            sm.set(
                EntityId::new(id).unwrap(),
                "0",
                json!({"latitude":52,"longitude":4,"radius":radius,"passive":passive,"friendly_name":id})
                    .as_object()
                    .unwrap()
                    .clone(),
                SetStateOptions::default(),
            )
            .unwrap();
        }
        let zones = sm.all_in_domain("zone");
        let mut attrs = json!({"latitude":52,"longitude":4,"location_name":null}).as_object().unwrap().clone();
        let gps = Location::parse("test", "unknown", &mut attrs).unwrap();
        assert_eq!(gps.resolve(&zones, &mut attrs), "zone.small");
        assert_eq!(attrs["in_zones"], json!(["zone.passive", "zone.small", "zone.home"]));
        attrs.insert("in_zones".into(), json!([]));
        let explicit = Location::parse("test", "unknown", &mut attrs).unwrap();
        assert_eq!(explicit.resolve(&zones, &mut attrs), "not_home");
        attrs.insert("in_zones".into(), json!(["zone.passive"]));
        let passive = Location::parse("test", "unknown", &mut attrs).unwrap();
        assert_eq!(passive.resolve(&zones, &mut attrs), "not_home");
        assert_eq!(attrs["in_zones"], json!(["zone.passive"]));
        attrs.insert("location_name".into(), json!("Traveling"));
        let manual = Location::parse("test", "unknown", &mut attrs).unwrap();
        assert_eq!(manual.resolve(&zones, &mut attrs), "Traveling");
        attrs.insert("latitude".into(), json!(91));
        assert!(Location::parse("test", "unknown", &mut attrs).is_err());
    }
}
