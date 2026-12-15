//! Options of the two calendar cards (docs/dashboards.md, docs/calendars.md): `calendar`, a
//! month/week/day/list calendar, and `coming-up`, the week ahead and the big things further
//! out. Both show calendar entities only. The web app checks the same rules in
//! `web/src/dashboards/model.ts`; the shared cases are in `tests/fixtures/dashboards/parity.json`.

use crate::dashboard_theme::V;
use serde_json::{Map, Value};

/// Option keys of a calendar card type (empty for other types).
pub(crate) fn option_keys(ty: &str) -> &'static [&'static str] {
    match ty {
        "calendar" => &["view", "week_start", "day_start", "day_end", "colors"],
        "coming-up" => &["days", "months", "long_hours", "colors"],
        _ => &[],
    }
}

/// Domains a card's `entities` may be in (`None`: any).
pub(crate) fn list_domains(ty: &str) -> Option<&'static [&'static str]> {
    match ty {
        // People, their trackers, and zones.
        "map" => Some(&["person", "device_tracker", "zone"]),
        // Who's home: people only.
        "people" => Some(&["person"]),
        "calendar" | "coming-up" => Some(&["calendar"]),
        _ => None,
    }
}

/// Check a calendar card's options into `om`; `op` is the options path for messages.
pub(crate) fn check_options(v: &mut V, op: &str, ty: &str, opts: &Map<String, Value>, om: &mut Map<String, Value>) {
    let mut int = |v: &mut V, k: &str, lo: i64, hi: i64| {
        if let Some(x) = opts.get(k)
            && let Some(n) = v.int(&format!("{op}.{k}"), x, lo, hi)
        {
            om.insert(k.into(), n.into());
        }
    };
    if ty == "calendar" {
        int(v, "day_start", 0, 12);
        int(v, "day_end", 12, 24);
        for (k, list) in
            [("view", &["month", "week", "day", "list"][..]), ("week_start", &["sunday", "monday", "saturday"])]
        {
            if let Some(x) = opts.get(k)
                && let Some(c) = v.choice(&format!("{op}.{k}"), x, list)
            {
                om.insert(k.into(), c.into());
            }
        }
    } else {
        int(v, "days", 3, 14);
        int(v, "months", 1, 12);
        int(v, "long_hours", 1, 12);
    }
    if let Some(c) = opts.get("colors") {
        match c {
            Value::Array(a) if a.len() <= crate::dashboard::MAX_CARD_ENTITIES => {
                let colors: Vec<Value> = a
                    .iter()
                    .enumerate()
                    .filter_map(|(i, x)| v.color(&format!("{op}.colors[{i}]"), x, false).map(Value::String))
                    .collect();
                om.insert("colors".into(), Value::Array(colors));
            }
            _ => v.err(
                &format!("{op}.colors"),
                format!("must be a list of at most {} colors", crate::dashboard::MAX_CARD_ENTITIES),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::dashboard::validate_dashboard;
    use serde_json::{Value, json};

    fn with(card: Value) -> Result<Value, Vec<String>> {
        validate_dashboard(
            &json!({"format": 1, "id": "wall", "title": "Wall", "sections": [{"id": "s", "title": "S", "cards": [card]}]}),
        )
    }

    #[test]
    fn calendar_cards_take_calendars_and_bounded_options() {
        let d = with(json!({"id": "c", "type": "calendar", "entities": ["calendar.family", "calendar.work"],
            "options": {"view": "month", "week_start": "monday", "day_start": 6, "day_end": 23, "colors": ["#ABC", "#336699"]}}))
        .unwrap();
        let o = &d["sections"][0]["cards"][0]["options"];
        assert_eq!(o["colors"], json!(["#aabbcc", "#336699"]));
        assert_eq!(o["view"], "month");
        let d = with(json!({"id": "c", "type": "coming-up", "entities": ["calendar.family"],
            "options": {"days": 7, "months": 12, "long_hours": 3}}))
        .unwrap();
        assert_eq!(d["sections"][0]["cards"][0]["options"]["months"], 12);
        for bad in [
            json!({"id": "c", "type": "calendar"}),
            json!({"id": "c", "type": "calendar", "entities": ["light.kitchen"]}),
            json!({"id": "c", "type": "calendar", "entities": ["calendar.a"], "options": {"view": "year"}}),
            json!({"id": "c", "type": "calendar", "entities": ["calendar.a"], "options": {"day_end": 30}}),
            json!({"id": "c", "type": "calendar", "entities": ["calendar.a"], "options": {"colors": ["red"]}}),
            json!({"id": "c", "type": "calendar", "entities": ["calendar.a"], "options": {"colors": "#fff"}}),
            json!({"id": "c", "type": "calendar", "entities": ["calendar.a"], "options": {"months": 3}}),
            json!({"id": "c", "type": "coming-up", "entities": ["calendar.a"], "options": {"months": 13}}),
            json!({"id": "c", "type": "coming-up", "entities": ["calendar.a"], "options": {"days": 1}}),
            json!({"id": "c", "type": "coming-up", "entities": ["calendar.a"], "options": {"view": "week"}}),
        ] {
            assert!(with(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn map_cards_still_take_only_places() {
        assert!(with(json!({"id": "m", "type": "map", "entities": ["person.alex", "zone.home"]})).is_ok());
        assert!(with(json!({"id": "m", "type": "map", "entities": ["calendar.family"]})).is_err());
    }
}
