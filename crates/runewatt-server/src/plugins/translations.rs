//! Home Assistant's `frontend/get_translations`, answered from plugin translation files and
//! the common dictionary (docs/localization.md), so HA clients show plugin entity names,
//! services and states in the user's language.

use super::bridge::PluginText;
use runewatt_pkg::i18n;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// States per entity platform that the common dictionary names (`state.<key>`), used for
/// `component.<platform>.entity_component._.state.<state>`.
const PLATFORM_STATES: &[(&str, &[&str])] = &[
    ("light", &["on", "off"]),
    ("switch", &["on", "off"]),
    ("fan", &["on", "off"]),
    ("siren", &["on", "off"]),
    ("humidifier", &["on", "off"]),
    ("binary_sensor", &["on", "off"]),
    ("cover", &["open", "closed", "opening", "closing", "stopped"]),
    ("valve", &["open", "closed", "opening", "closing", "stopped"]),
    ("lock", &["locked", "unlocked", "locking", "unlocking", "jammed", "open", "opening"]),
    ("media_player", &["on", "off", "idle", "playing", "paused", "buffering", "standby"]),
    ("climate", &["off", "heat", "cool", "heat_cool", "auto", "dry", "fan_only"]),
    (
        "alarm_control_panel",
        &[
            "disarmed",
            "armed_home",
            "armed_away",
            "armed_night",
            "armed_vacation",
            "armed_custom_bypass",
            "arming",
            "disarming",
            "pending",
            "triggered",
        ],
    ),
    ("vacuum", &["cleaning", "docked", "returning", "idle", "paused", "error"]),
    ("device_tracker", &["home", "not_home"]),
    ("person", &["home", "not_home"]),
];

/// Binary sensor device classes whose `on`/`off` read differently (`state.<key>` for each).
const BINARY_SENSOR_CLASSES: &[(&str, &str, &str)] = &[
    ("door", "open", "closed"),
    ("window", "open", "closed"),
    ("garage_door", "open", "closed"),
    ("opening", "open", "closed"),
    ("motion", "detected", "clear"),
    ("occupancy", "detected", "clear"),
    ("presence", "home", "not_home"),
    ("smoke", "detected", "clear"),
    ("moisture", "wet", "dry_state"),
    ("battery", "low", "normal"),
    ("battery_charging", "charging", "not_charging"),
    ("connectivity", "connected", "disconnected"),
    ("problem", "problem", "ok"),
    ("lock", "unlocked", "locked"),
];

fn common(lang: &str, path: &str) -> Option<String> {
    i18n::common_lookup(lang, path).map(|v| i18n::render(v, lang, &[]))
}

/// The `resources` map for one request. `integrations` limits it to those components
/// (plugin ids, plugin domains or entity platforms).
pub fn resources(
    plugins: &[(String, Arc<PluginText>)],
    lang: &str,
    category: &str,
    integrations: Option<&[String]>,
) -> Value {
    let wanted = |c: &str| integrations.is_none_or(|l| l.iter().any(|x| x == c));
    let mut out = Map::new();
    let mut put = |k: String, v: String| {
        out.insert(k, Value::String(v));
    };
    match category {
        "title" => {
            for (id, p) in plugins {
                if wanted(id) {
                    put(
                        format!("component.{id}.title"),
                        p.catalog.text(lang, &["name"], Some(&p.name), &[]).unwrap_or_default(),
                    );
                }
            }
            for (platform, _) in PLATFORM_STATES {
                if wanted(platform)
                    && let Some(t) = common(lang, &format!("entity.{platform}"))
                {
                    put(format!("component.{platform}.title"), t);
                }
            }
        }
        // Entities are registered with `platform` = the plugin id, so HA clients look up
        // `component.<plugin id>.entity.<domain>.<translation_key>.*`.
        "entity" => {
            for (id, p) in plugins {
                if !wanted(id) {
                    continue;
                }
                for (k, v) in p.catalog.flatten(lang) {
                    if k.starts_with("entity.") {
                        put(format!("component.{id}.{k}"), v);
                    }
                }
            }
        }
        // Services live under the plugin's own domains.
        "services" => {
            for (_, p) in plugins {
                let flat = p.catalog.flatten(lang);
                for d in p.domains.iter().filter(|d| wanted(d)) {
                    for (k, v) in &flat {
                        if k.starts_with("services.") {
                            put(format!("component.{d}.{k}"), v.clone());
                        }
                    }
                }
            }
        }
        "entity_component" => {
            for (platform, states) in PLATFORM_STATES {
                if !wanted(platform) {
                    continue;
                }
                if let Some(t) = common(lang, &format!("entity.{platform}")) {
                    put(format!("component.{platform}.entity_component._.name"), t);
                }
                for s in *states {
                    if let Some(t) = common(lang, &format!("state.{s}")) {
                        put(format!("component.{platform}.entity_component._.state.{s}"), t);
                    }
                }
            }
            if wanted("binary_sensor") {
                for (class, on, off) in BINARY_SENSOR_CLASSES {
                    for (state, key) in [("on", on), ("off", off)] {
                        if let Some(t) = common(lang, &format!("state.{key}")) {
                            put(format!("component.binary_sensor.entity_component.{class}.state.{state}"), t);
                        }
                    }
                    if let Some(t) = common(lang, &format!("device_class.{class}")) {
                        put(format!("component.binary_sensor.entity_component.{class}.name"), t);
                    }
                }
            }
        }
        _ => {}
    }
    json!({ "resources": out })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn plugin() -> (String, Arc<PluginText>) {
        let fr = json!({
            "name": "Démo",
            "entity": {"sensor": {"outside": {"name": "Extérieur", "state": {"ok": "Bien"}}}},
            "services": {"refresh": {"name": "Actualiser"}}
        });
        let text = PluginText {
            catalog: i18n::Catalog::from_files(BTreeMap::from([("fr".to_string(), fr)])),
            name: "Demo".into(),
            domains: vec!["demo".into()],
        };
        ("io.github.alice.demo".into(), Arc::new(text))
    }

    #[test]
    fn answers_each_category() {
        let p = [plugin()];
        let r = resources(&p, "fr", "entity", None);
        assert_eq!(r["resources"]["component.io.github.alice.demo.entity.sensor.outside.name"], "Extérieur");
        assert_eq!(r["resources"]["component.io.github.alice.demo.entity.sensor.outside.state.ok"], "Bien");
        let r = resources(&p, "fr", "services", None);
        assert_eq!(r["resources"]["component.demo.services.refresh.name"], "Actualiser");
        let r = resources(&p, "fr", "title", Some(&["io.github.alice.demo".to_string()]));
        assert_eq!(r["resources"].as_object().unwrap().len(), 1);
        assert_eq!(r["resources"]["component.io.github.alice.demo.title"], "Démo");
        let r = resources(&p, "en", "title", Some(&["io.github.alice.demo".to_string()]));
        assert_eq!(r["resources"]["component.io.github.alice.demo.title"], "Demo");
        let r = resources(&p, "fr", "entity_component", None);
        assert_eq!(r["resources"]["component.lock.entity_component._.state.locked"], "Verrouillé");
        assert_eq!(r["resources"]["component.binary_sensor.entity_component.door.state.on"], "Ouvert");
        assert_eq!(r["resources"]["component.binary_sensor.entity_component.moisture.state.off"], "Sec");
        let r = resources(&p, "fr", "nonsense", None);
        assert!(r["resources"].as_object().unwrap().is_empty());
    }
}
