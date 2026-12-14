//! A gauge card's options: its scale, unit and color bands, how it draws its value, its color, and
//! the levels where its reading turns to a warning (`web/src/dashboards/model.ts` checks the same).

use crate::app_theme::METER_STYLES;
use crate::dashboard_theme::V;
use serde_json::{Map, Value};

/// Which end of a gauge's scale is bad: a low reading (ink, a battery) or a high one (a load), or
/// `none` for a gauge that never warns (unset, an entity's own `low` level makes it warn).
pub const SEVERITY_ENDS: &[&str] = &["low", "high", "none"];
/// A gauge's `color` can name the entity's own color attribute instead of a hex color.
pub const ENTITY_COLOR: &str = "entity";
/// The most color bands a gauge takes.
const MAX_BANDS: usize = 5;

/// The option keys a gauge card accepts.
pub const GAUGE_OPTIONS: &[&str] = &["min", "max", "unit", "bands", "style", "color", "severity", "warn", "danger"];

/// Check a gauge card's options at `op` and copy the valid ones into `om`.
pub(crate) fn gauge_options(v: &mut V, op: &str, opts: &Map<String, Value>, om: &mut Map<String, Value>) {
    for k in ["min", "max", "warn", "danger"] {
        if let Some(x) = opts.get(k)
            && let Some(n) = v.num(&format!("{op}.{k}"), x, -1e9, 1e9)
        {
            om.insert(k.into(), n.into());
        }
    }
    if let Some(u) = opts.get("unit")
        && let Some(u) = v.text(&format!("{op}.unit"), u, 0, 8)
    {
        om.insert("unit".into(), u.into());
    }
    for (k, list) in [("style", METER_STYLES), ("severity", SEVERITY_ENDS)] {
        if let Some(x) = opts.get(k)
            && let Some(c) = v.choice(&format!("{op}.{k}"), x, list)
        {
            om.insert(k.into(), c.into());
        }
    }
    if let Some(c) = opts.get("color") {
        if c.as_str() == Some(ENTITY_COLOR) {
            om.insert("color".into(), ENTITY_COLOR.into());
        } else if let Some(c) = v.color(&format!("{op}.color"), c, false) {
            om.insert("color".into(), c.into());
        }
    }
    if let Some(b) = opts.get("bands") {
        match b {
            Value::Array(a) if a.len() <= MAX_BANDS => {
                let mut bands = Vec::new();
                for (i, band) in a.iter().enumerate() {
                    let bp = format!("{op}.bands[{i}]");
                    if let Some(bo) = v.obj(&bp, band) {
                        v.only(&bp, bo, &["from", "color"]);
                        let from = v.num(&format!("{bp}.from"), bo.get("from").unwrap_or(&Value::Null), -1e9, 1e9);
                        let color = v.color(&format!("{bp}.color"), bo.get("color").unwrap_or(&Value::Null), false);
                        if let (Some(f), Some(c)) = (from, color) {
                            bands.push(serde_json::json!({"from": f, "color": c}));
                        }
                    }
                }
                om.insert("bands".into(), Value::Array(bands));
            }
            _ => v.err(&format!("{op}.bands"), format!("must be a list of at most {MAX_BANDS} bands")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(opts: Value) -> Result<Value, Vec<String>> {
        let mut v = V::new();
        let mut om = Map::new();
        let o = opts.as_object().unwrap();
        v.only("options", o, GAUGE_OPTIONS);
        gauge_options(&mut v, "options", o, &mut om);
        if v.errors.is_empty() { Ok(Value::Object(om)) } else { Err(v.errors) }
    }

    #[test]
    fn styles_colors_and_levels() {
        let out = check(json!({"min": 0, "max": 100, "unit": "%", "style": "segments", "color": "#FF00FF", "severity": "low", "warn": 20, "danger": 10}))
            .unwrap();
        assert_eq!(out["style"], "segments");
        assert_eq!(out["color"], "#ff00ff");
        assert_eq!(out["severity"], "low");
        assert_eq!(out["warn"], 20.0);
        assert_eq!(out["danger"], 10.0);
        // The entity's own color.
        assert_eq!(check(json!({"color": "entity"})).unwrap()["color"], "entity");
        assert_eq!(check(json!({"bands": [{"from": 0, "color": "#00ff00"}]})).unwrap()["bands"][0]["from"], 0.0);
    }

    #[test]
    fn rejects_bad_options() {
        for bad in [
            json!({"style": "dial"}),
            json!({"color": "magenta"}),
            json!({"color": "#ff00ff80"}),
            json!({"color": "var(--accent)"}),
            json!({"severity": "middle"}),
            json!({"warn": "low"}),
            json!({"danger": 1e12}),
            json!({"bands": [{"from": 0, "color": "#000"}, {"from": 1, "color": "#000"}, {"from": 2, "color": "#000"}, {"from": 3, "color": "#000"}, {"from": 4, "color": "#000"}, {"from": 5, "color": "#000"}]}),
            json!({"glow": true}),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
    }
}
