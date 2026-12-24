//! A plugin's opt-in dashboard proposal (`dashboard_suggestion` in its manifest).
//!
//! The proposal is a recipe, not a dashboard: each section picks some of the plugin's own
//! entities (by domain, device class or name) and says which card shows them. The web builds
//! the dashboard from the entities that exist when the owner looks (`web/src/dashboards/
//! suggestions.ts`), so a recipe works for one camera or twenty.
//!
//! Every field added after the first format is optional, so older manifests read as before:
//! sections of tiles, two columns wide.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Card types a section may ask for. `tile` and `image` get one card per entity; the others
/// get one card holding the section's entities (more cards past [`crate::dashboard::MAX_CARD_ENTITIES`]).
pub const SUGGESTED_CARD_TYPES: &[&str] = &["tile", "image", "glance", "list", "logbook"];
/// Card types with one card per entity (the only ones that can feature an entity).
pub const PER_ENTITY_CARD_TYPES: &[&str] = &["tile", "image"];
pub const MAX_SUGGESTION_SECTIONS: usize = 12;
pub const MAX_DEVICE_CLASSES: usize = 16;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct DashboardSuggestion {
    pub title: String,
    pub icon: String,
    /// Sections side by side on wide screens (1–4). Unset: one column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub columns: Option<u8>,
    /// Entities shown as live chips at the top of the dashboard (at most 8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub badges: Option<SuggestionMatch>,
    pub sections: Vec<DashboardSuggestionSection>,
}

/// Which of the plugin's entities a part of the proposal picks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct SuggestionMatch {
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub device_classes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct DashboardSuggestionSection {
    pub title: String,
    pub icon: String,
    /// Entity domains the section takes (all of the plugin's when empty).
    #[serde(default)]
    pub domains: Vec<String>,
    /// Words in an entity's id or name. Without `device_classes`, an entity must also be in
    /// one of `domains`; with them, either a keyword or a device class picks it.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Device classes (`door`, `motion`, `temperature`, ...) the section takes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub device_classes: Vec<String>,
    /// The section's grid columns (2–12, default 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub columns: Option<u8>,
    /// How many of the dashboard's columns the section spans (1–4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub span: Option<u8>,
    /// How the section shows what it picked. Unset: a 2×1 tile per entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub card: Option<SuggestedCard>,
    /// A section for each room the picked entities are in, named for the room, in the home's
    /// room order; ones in no room come last under `title`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_area: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct SuggestedCard {
    /// One of [`SUGGESTED_CARD_TYPES`].
    #[serde(rename = "type")]
    #[cfg_attr(feature = "ts", ts(type = "'tile' | 'image' | 'glance' | 'list' | 'logbook'"))]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub w: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub h: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub title: Option<String>,
    /// The card type's options, as in a dashboard.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    #[cfg_attr(feature = "ts", ts(type = "CardOptions"))]
    pub options: Map<String, Value>,
    /// One entity shown bigger, first in the section (`tile` and `image` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub feature: Option<FeaturedCard>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct FeaturedCard {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub w: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub h: Option<u8>,
    /// Options over the section's, for this card only.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    #[cfg_attr(feature = "ts", ts(type = "CardOptions"))]
    pub options: Map<String, Value>,
    /// Feature an entity whose device also has an entity of this device class (a doorbell's
    /// camera); otherwise the section's first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub prefer_device_class: Option<String>,
}

fn text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 60 && !s.chars().any(char::is_control)
}

fn device_class(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn check_match(m: &SuggestionMatch, owned: &[String], at: &str) -> Result<(), String> {
    if m.domains.len() > 32 || m.domains.iter().any(|d| !owned.contains(d)) {
        return Err(format!("{at}: domains must be among the plugin's entity_domains"));
    }
    if m.keywords.len() > 16 || m.keywords.iter().any(|k| !text(k)) {
        return Err(format!("{at}: at most 16 keywords of 1–60 characters"));
    }
    if m.device_classes.len() > MAX_DEVICE_CLASSES || m.device_classes.iter().any(|c| !device_class(c)) {
        return Err(format!("{at}: at most {MAX_DEVICE_CLASSES} device classes like door or motion"));
    }
    Ok(())
}

/// Check a proposal against the plugin's entity domains. The cards it can make are checked
/// with the dashboard rules ([`crate::dashboard::validate_dashboard`]) on stand-in entities,
/// so a proposal never builds a dashboard the server would refuse.
pub fn validate(s: &DashboardSuggestion, owned: &[String]) -> Result<(), String> {
    let bad = |m: &str| Err(format!("invalid dashboard_suggestion: {m}"));
    if !text(&s.title) || !crate::dashboard::valid_icon(&s.icon) {
        return bad("bounded titles, icons and owned entity domains required");
    }
    if s.sections.is_empty() || s.sections.len() > MAX_SUGGESTION_SECTIONS {
        return bad(&format!("1–{MAX_SUGGESTION_SECTIONS} sections required"));
    }
    if let Some(b) = &s.badges {
        check_match(b, owned, "badges").or_else(|e| bad(&e))?;
    }
    let mut sections = Vec::new();
    for (i, g) in s.sections.iter().enumerate() {
        let at = format!("sections[{i}]");
        if !text(&g.title) || !crate::dashboard::valid_icon(&g.icon) {
            return bad("bounded titles, icons and owned entity domains required");
        }
        let m = SuggestionMatch {
            domains: g.domains.clone(),
            keywords: g.keywords.clone(),
            device_classes: g.device_classes.clone(),
        };
        check_match(&m, owned, &at).or_else(|e| bad(&e))?;
        let mut section = json!({"id": format!("s{i}"), "title": g.title, "cards": []});
        if let Some(c) = g.columns {
            section["columns"] = c.into();
        }
        if let Some(n) = g.span {
            section["span"] = n.into();
        }
        if let Some(c) = &g.card {
            section["cards"] = Value::Array(
                sample_cards(c, &g.domains, owned, i)
                    .map_err(|e| format!("invalid dashboard_suggestion: {at}.card: {e}"))?,
            );
        }
        sections.push(section);
    }
    let mut d = json!({"format": 1, "id": "suggestion", "title": s.title, "icon": s.icon, "sections": sections});
    if let Some(c) = s.columns {
        d["columns"] = c.into();
    }
    if let Err(e) = crate::dashboard::validate_dashboard(&d) {
        return bad(&e.join("; "));
    }
    Ok(())
}

/// The cards a section's recipe makes, on stand-in entities of its domains.
fn sample_cards(c: &SuggestedCard, domains: &[String], owned: &[String], section: usize) -> Result<Vec<Value>, String> {
    if !SUGGESTED_CARD_TYPES.contains(&c.kind.as_str()) {
        return Err(format!("type must be one of {}", SUGGESTED_CARD_TYPES.join(", ")));
    }
    if c.options.contains_key("asset") || c.feature.as_ref().is_some_and(|f| f.options.contains_key("asset")) {
        return Err("a plugin's suggestion shows its devices, not pictures".into());
    }
    let domains = if domains.is_empty() { owned } else { domains };
    let Some(first) = domains.first() else { return Err("the plugin has no entity domains".into()) };
    let per_entity = PER_ENTITY_CARD_TYPES.contains(&c.kind.as_str());
    let card = |id: &str, w: Option<u8>, h: Option<u8>, options: Map<String, Value>, entity: &str| {
        let mut v = json!({"id": format!("s{section}-{id}"), "type": c.kind});
        if per_entity {
            v["entity"] = entity.into();
        } else {
            v["entities"] = json!(
                domains
                    .iter()
                    .take(crate::dashboard::MAX_CARD_ENTITIES)
                    .map(|d| format!("{d}.suggestion"))
                    .collect::<Vec<_>>()
            );
        }
        if let Some(w) = w {
            v["w"] = w.into();
        }
        if let Some(h) = h {
            v["h"] = h.into();
        }
        if let Some(t) = &c.title {
            v["title"] = t.as_str().into();
        }
        if !options.is_empty() {
            v["options"] = Value::Object(options);
        }
        v
    };
    // Every domain must suit the card type (an image card shows cameras, not sensors).
    let mut cards: Vec<Value> = if per_entity {
        domains
            .iter()
            .enumerate()
            .map(|(i, d)| card(&format!("c{i}"), c.w, c.h, c.options.clone(), &format!("{d}.suggestion")))
            .collect()
    } else {
        vec![card("c", c.w, c.h, c.options.clone(), "")]
    };
    if let Some(f) = &c.feature {
        if !per_entity {
            return Err(format!("only {} cards can feature an entity", PER_ENTITY_CARD_TYPES.join(" and ")));
        }
        if f.prefer_device_class.as_deref().is_some_and(|p| !device_class(p)) {
            return Err("prefer_device_class must be a device class like doorbell".into());
        }
        let mut options = c.options.clone();
        options.extend(f.options.clone());
        cards.push(card("feature", f.w.or(c.w), f.h.or(c.h), options, &format!("{first}.suggestion")));
    }
    Ok(cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned() -> Vec<String> {
        ["camera", "binary_sensor", "sensor", "event"].map(String::from).to_vec()
    }

    fn check(v: Value) -> Result<(), String> {
        let s: DashboardSuggestion = serde_json::from_value(v).map_err(|e| e.to_string())?;
        validate(&s, &owned())
    }

    fn security() -> Value {
        json!({"title": "Security", "icon": "mdi:cctv", "columns": 2,
        "badges": {"domains": ["sensor"], "device_classes": ["enum"]},
        "sections": [
            {"title": "Cameras", "icon": "mdi:cctv", "domains": ["camera"], "span": 2,
             "card": {"type": "image", "w": 2, "h": 2,
                      "feature": {"w": 4, "h": 3, "options": {"camera_view": "live"}, "prefer_device_class": "doorbell"}}},
            {"title": "Now", "icon": "mdi:motion-sensor", "domains": ["binary_sensor"],
             "device_classes": ["motion", "occupancy"], "keywords": ["ring"],
             "card": {"type": "list", "w": 6, "h": 2, "options": {"filter": "active", "empty": "All quiet"}}},
            {"title": "Activity", "icon": "mdi:history", "domains": ["event"],
             "card": {"type": "logbook", "title": "Last 24 hours", "w": 6, "h": 3, "options": {"hours": 24, "limit": 15}}},
            {"title": "Doors", "icon": "mdi:door", "domains": ["binary_sensor"], "device_classes": ["door"]}
        ]})
    }

    #[test]
    fn a_full_recipe_is_accepted() {
        check(security()).unwrap();
    }

    #[test]
    fn the_first_format_still_reads_and_writes_the_same() {
        let old = json!({"title": "Pool", "icon": "mdi:pool", "sections": [
            {"title": "Pool & spa", "icon": "mdi:hot-tub", "domains": ["sensor"], "keywords": []}
        ]});
        check(old.clone()).unwrap();
        let s: DashboardSuggestion = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&s).unwrap(), old);
    }

    #[test]
    fn rooms_are_asked_for_and_kept_only_when_set() {
        let mut v = security();
        v["sections"][3]["by_area"] = json!(true);
        check(v.clone()).unwrap();
        let s: DashboardSuggestion = serde_json::from_value(v).unwrap();
        assert!(s.sections[3].by_area && !s.sections[0].by_area);
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["sections"][3]["by_area"], json!(true));
        assert!(back["sections"][0].get("by_area").is_none());
    }

    #[test]
    fn cards_follow_the_dashboard_rules() {
        let cases: Vec<(&str, Value)> = vec![
            ("/sections/0/card/type", json!("iframe")),
            ("/sections/0/card/type", json!("button-row")),
            ("/sections/0/card/w", json!(13)),
            ("/sections/0/card/h", json!(7)),
            ("/sections/0/card/feature/options/camera_view", json!("hd")),
            ("/sections/0/card/feature/options/asset", json!("asset:abc")),
            ("/sections/0/card/feature/prefer_device_class", json!("Door Bell")),
            ("/sections/0/columns", json!(1)),
            ("/sections/0/span", json!(5)),
            ("/sections/1/card/options/filter", json!("open")),
            ("/sections/1/card/feature", json!({"w": 6})),
            ("/sections/2/card/options/limit", json!(500)),
            ("/sections/2/card/title", json!("x".repeat(61))),
            ("/sections/3/device_classes", json!(["Door"])),
            ("/sections/3/domains", json!(["lock"])),
            ("/badges/domains", json!(["lock"])),
            ("/columns", json!(5)),
        ];
        for (path, bad) in cases {
            let mut v = security();
            let (parent, key) = path.rsplit_once('/').unwrap();
            v.pointer_mut(parent).unwrap()[key] = bad;
            assert!(check(v).is_err(), "{path} should be refused");
        }
    }

    #[test]
    fn image_cards_only_take_pictures() {
        let mut v = security();
        v["sections"][0]["domains"] = json!(["camera", "sensor"]);
        assert!(check(v).is_err());
        let mut v = security();
        v["sections"][0]["domains"] = json!([]);
        assert!(check(v).is_err(), "all of the plugin's domains include sensors");
    }

    #[test]
    fn shipped_suggestions_are_valid() {
        for manifest in [
            include_str!("../../../plugins/unifi-protect/pkg/runewatt-plugin.json"),
            include_str!("../../../plugins/iaqualink/pkg/runewatt-plugin.json"),
            include_str!("../../../plugins/sonos/pkg/runewatt-plugin.json"),
            include_str!("../../../plugins/powerview/pkg/runewatt-plugin.json"),
            include_str!("../../../plugins/kasa/pkg/runewatt-plugin.json"),
            include_str!("../../../plugins/lutron/pkg/runewatt-plugin.json"),
            include_str!("../../../plugins/hue/pkg/runewatt-plugin.json"),
            include_str!("../../../plugins/ecobee/pkg/runewatt-plugin.json"),
            include_str!("../../../plugins/google-cast/pkg/runewatt-plugin.json"),
        ] {
            let m: Value = serde_json::from_str(manifest).unwrap();
            let owned: Vec<String> = serde_json::from_value(m["entity_domains"].clone()).unwrap();
            let s: DashboardSuggestion = serde_json::from_value(m["dashboard_suggestion"].clone()).unwrap();
            validate(&s, &owned).unwrap();
        }
    }

    #[test]
    fn unknown_fields_are_refused() {
        let mut v = security();
        v["sections"][0]["card"]["claim"] = json!(false);
        assert!(check(v).is_err());
    }
}
