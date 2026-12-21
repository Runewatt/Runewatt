//! Tests for crate::dashboard (kept apart to keep that file short).

use super::*;
use serde_json::json;

fn base() -> Value {
    json!({
        "format": 1, "id": "home", "title": "Home",
        "sections": [{"id": "living", "title": "Living room", "cards": [
            {"id": "c1", "type": "tile", "entity": "light.ceiling"},
            {"id": "c2", "type": "value-text", "w": 2, "options": {"template": "It is {{ state(sensor.temp) | round(1) }}° in {{ name(sensor.temp) | lower }}"}},
            {"id": "c3", "type": "button-row", "actions": [{"label": "All off", "service": "light.turn_off", "target": {"entity_id": ["light.ceiling"]}}]},
        ]}]
    })
}

#[test]
fn valid_dashboard() {
    let d = validate_dashboard(&base()).unwrap();
    assert_eq!(d["sections"][0]["cards"][0]["w"], 1);
    assert_eq!(dashboard_actions(&d), vec![("light.turn_off".to_string(), false)]);
}

#[test]
fn rejects() {
    let cases: Vec<(&str, Value)> = vec![
        ("/sections/0/cards/0/type", json!("iframe")),
        ("/sections/0/cards/0/entity", json!("not an id")),
        ("/sections/0/cards/1/options/template", json!("{{ states.sensor.temp }}")),
        ("/sections/0/cards/1/options/template", json!("{{ state(sensor.temp) | safe }}")),
        ("/sections/0/cards/1/options/template", json!("{% for x in y %}")),
        ("/sections/0/cards/1/options/template", json!("{{ state(sensor.temp) ")),
        ("/sections/0/cards/2/actions/0/service", json!("lock.unlock")),
        ("/sections/0/cards/2/actions/0/target", json!({"entity_id": "all"})),
        ("/sections/0/cards/2/actions/0/target", json!({"area_id": ["kitchen"]})),
        ("/sections/0/cards/2/actions/0/data", json!({"x": {"nested": true}})),
        ("/sections/0/cards/0/w", json!(13)),
        ("/theme", json!("https://evil.example/theme.json")),
        ("/sections/0/cards/0/html", json!("<script>")),
    ];
    for (ptr, val) in cases {
        let mut d = base();
        let (parent, key) = ptr.rsplit_once('/').unwrap();
        let target = if parent.is_empty() { &mut d } else { d.pointer_mut(parent).unwrap() };
        target.as_object_mut().unwrap().insert(key.to_string(), val.clone());
        assert!(validate_dashboard(&d).is_err(), "{ptr} = {val} should be rejected");
    }
}

/// v0.3 review L5: the server and the UI must agree on what's blank and what's a whole
/// number, or the owner can save something the UI then refuses to re-save (or the reverse).
#[test]
fn agrees_with_the_ui_validator() {
    for (ptr, val) in [
        ("/title", json!("\u{feff}")),
        ("/title", json!(" \u{feff} ")),
        ("/sections/0/cards/2/actions/0/label", json!("\u{feff}")),
    ] {
        let mut d = base();
        *d.pointer_mut(ptr).unwrap() = val.clone();
        assert!(validate_dashboard(&d).is_err(), "{ptr} = {val:?} should be blank");
    }
    let mut d = base();
    d["title"] = json!("\u{feff}Home\u{feff}");
    d["sections"][0]["cards"][1]["w"] = serde_json::from_str("2.0").unwrap();
    d["format"] = serde_json::from_str("1e0").unwrap();
    let d = validate_dashboard(&d).unwrap();
    assert_eq!(d["title"], "Home");
    assert_eq!(d["sections"][0]["cards"][1]["w"], 2);
    let mut d = base();
    d["sections"][0]["cards"][1]["w"] = json!(2.5);
    assert!(validate_dashboard(&d).is_err());
}

#[test]
fn sensitive_actions_need_confirm() {
    let mut d = base();
    d["sections"][0]["cards"][2]["actions"][0] = json!({"label": "Unlock", "service": "lock.unlock", "target": {"entity_id": ["lock.front_door"]}, "confirm": true});
    let ok = validate_dashboard(&d).unwrap();
    assert_eq!(dashboard_actions(&ok), vec![("lock.unlock".to_string(), true)]);
}

/// v0.3 review M4: `data` can't widen the call, and sensitivity is by domain.
#[test]
fn action_data_cannot_carry_targets_and_sensitivity_is_by_domain() {
    for key in TARGET_KEYS {
        let mut d = base();
        d["sections"][0]["cards"][2]["actions"][0] = json!({
            "label": "Lights", "service": "light.turn_on",
            "target": {"entity_id": ["light.ceiling"]}, "data": {*key: "garage"}
        });
        let e = validate_dashboard(&d).unwrap_err();
        assert!(e.iter().any(|m| m.contains(&format!("data.{key}"))), "{key}: {e:?}");
    }
    // Equivalents the old service denylist missed now need confirm: true.
    for (svc, target) in [
        ("cover.set_cover_position", "cover.garage_door"),
        ("valve.set_valve_position", "valve.main"),
        ("button.press", "button.garage_opener"),
        ("homeassistant.turn_on", "lock.front_door"),
        ("switch.turn_on", "lock.front_door"),
    ] {
        let mut d = base();
        d["sections"][0]["cards"][2]["actions"][0] =
            json!({"label": "Go", "service": svc, "target": {"entity_id": [target]}, "data": {"position": 100}});
        assert!(validate_dashboard(&d).is_err(), "{svc} on {target} must need confirm");
        d["sections"][0]["cards"][2]["actions"][0]["confirm"] = json!(true);
        validate_dashboard(&d).unwrap_or_else(|e| panic!("{svc}: {e:?}"));
    }
    // Making things safer needs no confirmation.
    let mut d = base();
    d["sections"][0]["cards"][2]["actions"][0] =
        json!({"label": "Lock", "service": "lock.lock", "target": {"entity_id": ["lock.front_door"]}});
    validate_dashboard(&d).unwrap();
}

#[test]
fn caps() {
    let cards: Vec<Value> =
        (0..61).map(|i| json!({"id": format!("c{i}"), "type": "tile", "entity": "light.x"})).collect();
    let d = json!({"format": 1, "id": "big", "title": "Big", "sections": [{"id": "s", "cards": cards}]});
    assert!(validate_dashboard(&d).is_err());
    let huge = json!({"format": 1, "id": "huge", "title": "x".repeat(300_000), "sections": []});
    assert!(validate_dashboard(&huge).is_err());
}

#[test]
fn image_cards_show_pack_artwork() {
    let id = "b".repeat(64);
    let d = json!({"format": 1, "id": "art", "title": "Art", "sections": [{"id": "s", "cards": [
        {"id": "hero", "type": "image", "title": "Home", "options": {"asset": "assets/window.webp", "layout": "hero", "subtitle": "Golden hour"}},
        {"id": "again", "type": "image", "options": {"asset": "assets/window.webp"}},
        {"id": "cam", "type": "image", "entity": "camera.porch"},
    ]}]});
    let mut d = validate_dashboard(&d).unwrap();
    assert_eq!(d["sections"][0]["cards"][0]["options"]["layout"], "hero");
    assert_eq!(card_assets(&d), vec!["assets/window.webp".to_owned()]);
    let map = std::collections::BTreeMap::from([("assets/window.webp".to_owned(), id.clone())]);
    rewrite_card_assets(&mut d, &map);
    assert_eq!(card_assets(&d), vec![format!("asset:{id}")]);
    // Without artwork an image card still needs a device.
    let bare = json!({"format": 1, "id": "art", "title": "Art", "sections": [{"id": "s", "cards": [
        {"id": "hero", "type": "image", "options": {"layout": "hero"}},
    ]}]});
    assert!(validate_dashboard(&bare).unwrap_err().iter().any(|e| e.contains("entity")));
}

#[test]
fn button_rows_draw_big_tiles() {
    let d = json!({"format": 1, "id": "t", "title": "T", "sections": [{"id": "s", "cards": [
        {"id": "scenes", "type": "button-row", "options": {"layout": "tiles"}, "actions": [
            {"label": "Morning", "subtitle": "Lights up, blinds open", "icon": "sun", "service": "scene.turn_on", "target": {"entity_id": "scene.morning"}},
        ]},
    ]}]});
    let out = validate_dashboard(&d).unwrap();
    let card = &out["sections"][0]["cards"][0];
    assert_eq!(card["options"]["layout"], "tiles");
    assert_eq!(card["actions"][0]["subtitle"], "Lights up, blinds open");
    for (bad, why) in [
        (json!({"layout": "hero"}), "layout"),
        (json!({"layout": "grid"}), "layout"),
        (json!({"subtitle": "x"}), "subtitle"),
    ] {
        let mut d = d.clone();
        d["sections"][0]["cards"][0]["options"] = bad;
        assert!(validate_dashboard(&d).unwrap_err().iter().any(|e| e.contains(why)));
    }
    for sub in [json!(""), json!("x".repeat(41)), json!("a\u{7}b"), json!(3)] {
        let mut d = d.clone();
        d["sections"][0]["cards"][0]["actions"][0]["subtitle"] = sub;
        assert!(validate_dashboard(&d).is_err());
    }
}

/// The same cases run in web/src/dashboards/lovelace.test.ts, so both validators agree.
#[test]
fn shared_parity_cases() {
    let doc: Value = serde_json::from_str(include_str!("../tests/fixtures/dashboards/parity.json")).unwrap();
    let wrap =
        |cards: Value| json!({"format": 1, "id": "p", "title": "Parity", "sections": [{"id": "s", "cards": cards}]});
    validate_dashboard(&wrap(doc["accept_cards"].clone())).unwrap_or_else(|e| panic!("accept_cards: {e:#?}"));
    let mut d = json!({"format": 1, "id": "p", "title": "P", "sections": doc["accept_sections"].clone()});
    for (k, x) in doc["accept_dashboard"].as_object().unwrap() {
        d[k] = x.clone();
    }
    validate_dashboard(&d).unwrap_or_else(|e| panic!("accept_sections/accept_dashboard: {e:#?}"));
    for c in doc["reject_cards"].as_array().unwrap() {
        assert!(validate_dashboard(&wrap(json!([c["card"]]))).is_err(), "should refuse: {}", c["why"]);
    }
    for c in doc["reject_sections"].as_array().unwrap() {
        let d = json!({"format": 1, "id": "p", "title": "P", "sections": [c["section"]]});
        assert!(validate_dashboard(&d).is_err(), "should refuse: {}", c["why"]);
    }
    for c in doc["reject_dashboards"].as_array().unwrap() {
        let mut d = wrap(json!([]));
        for (k, x) in c["fields"].as_object().unwrap() {
            d[k] = x.clone();
        }
        assert!(validate_dashboard(&d).is_err(), "should refuse: {}", c["why"]);
    }
}

/// JSON equality where 400 and 400.0 are the same number.
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(Value::Array(x)), Some(Value::Array(y))) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(Some(p), Some(q)))
        }
        (Some(Value::Object(x)), Some(Value::Object(y))) => {
            x.len() == y.len() && x.iter().all(|(k, p)| same(Some(p), y.get(k)))
        }
        (x, y) => x == y,
    }
}

/// The web demo's showcase dashboards and themes pass the server's rules too.
#[test]
fn web_showcase_is_valid() {
    let doc: Value = serde_json::from_str(include_str!("../../../web/src/dashboards/demo/showcase.json")).unwrap();
    for t in doc["themes"].as_array().unwrap() {
        crate::dashboard_theme::validate_theme(t, None).unwrap_or_else(|e| panic!("theme {}: {e:#?}", t["id"]));
    }
    for d in doc["dashboards"].as_array().unwrap() {
        let ok = validate_dashboard(d).unwrap_or_else(|e| panic!("dashboard {}: {e:#?}", d["id"]));
        // Normalizing keeps every card and section field the UI relies on.
        for (s, so) in d["sections"].as_array().unwrap().iter().zip(ok["sections"].as_array().unwrap()) {
            for k in ["span", "icon", "badges", "visible"] {
                assert!(same(s.get(k), so.get(k)), "{} section {} {k}", d["id"], s["id"]);
            }
            for (c, co) in s["cards"].as_array().unwrap().iter().zip(so["cards"].as_array().unwrap()) {
                for k in ["tap_action", "hold_action", "visible", "options", "entities"] {
                    assert!(
                        same(c.get(k), co.get(k)),
                        "{} card {} {k}: {:?} vs {:?}",
                        d["id"],
                        c["id"],
                        c.get(k),
                        co.get(k)
                    );
                }
            }
        }
    }
}

#[test]
fn alarm_panels_and_tap_calls_are_listed_for_consent() {
    let d = json!({"format": 1, "id": "d", "title": "D", "sections": [{"id": "s", "cards": [
        {"id": "a", "type": "alarm-panel", "entity": "alarm_control_panel.home", "options": {"modes": ["night", "custom_bypass", "vacation"]}},
        {"id": "b", "type": "button", "hold_action": {"action": "call", "call": {"label": "Open", "service": "switch.turn_on", "target": {"entity_id": ["lock.front_door"]}, "confirm": true}}},
    ]}]});
    let ok = validate_dashboard(&d).unwrap();
    assert_eq!(
        dashboard_actions(&ok),
        vec![
            ("alarm_control_panel.alarm_arm_night".to_string(), true),
            ("alarm_control_panel.alarm_arm_custom_bypass".to_string(), true),
            ("alarm_control_panel.alarm_arm_vacation".to_string(), true),
            ("alarm_control_panel.alarm_disarm".to_string(), true),
            ("switch.turn_on".to_string(), true),
        ]
    );
}

#[test]
fn templates() {
    assert_eq!(check_template("plain text").unwrap(), Vec::<String>::new());
    assert_eq!(check_template("{{ attr(light.a, brightness) }}").unwrap(), vec!["light.a"]);
    for bad in [
        "{{ }}",
        "{{ state(x) }}",
        "}} oops",
        "{{ state(light.a) | round(9) }}",
        "{{ state(light.a) | e }}",
        "{{ {{ }} }}",
    ] {
        assert!(check_template(bad).is_err(), "{bad}");
    }
}

#[test]
fn home_cards_validate_and_list_their_calls() {
    let art = format!("asset:{}", "b".repeat(64));
    let d = json!({"format": 1, "id": "d", "title": "D",
        "hero": {"eyebrow": "Your own little world", "tagline": "A softer pace."},
        "sections": [{"id": "s", "cards": [
        {"id": "p", "type": "image", "w": 4, "h": 3, "options": {"asset": art, "layout": "poster", "chip": "A place to call yours", "chip_icon": "heart"}, "title": "Lovely"},
        {"id": "c", "type": "climate", "entities": ["sensor.a_temperature", "sensor.a_humidity"], "options": {"combine": "first", "comfort_low": 68, "comfort_high": 76}},
        {"id": "t", "type": "climate", "entity": "climate.hall"},
        {"id": "m", "type": "mood", "entity": "select.home_mode", "options": {"labels": {"home": "At home"}, "icons": {"night": "moon"}, "show": ["home", "night"]}},
        {"id": "n", "type": "mood", "entities": ["scene.evening", "script.goodnight"]},
    ]}]});
    let ok = validate_dashboard(&d).unwrap();
    assert_eq!(ok["hero"]["eyebrow"], "Your own little world");
    assert_eq!(
        dashboard_actions(&ok),
        vec![
            ("climate.set_temperature".to_string(), false),
            ("climate.set_hvac_mode".to_string(), false),
            ("select.select_option".to_string(), false),
            ("scene.turn_on".to_string(), false),
            ("script.turn_on".to_string(), false),
        ]
    );
}

#[test]
fn home_cards_refuse_bad_shapes() {
    let cases: Vec<Value> = vec![
        json!({"id": "c", "type": "climate"}),
        json!({"id": "c", "type": "climate", "entities": ["light.a"]}),
        json!({"id": "c", "type": "climate", "entities": ["sensor.a"], "options": {"comfort_low": 80, "comfort_high": 70}}),
        json!({"id": "c", "type": "climate", "entities": ["sensor.a"], "options": {"combine": "max"}}),
        json!({"id": "m", "type": "mood"}),
        json!({"id": "m", "type": "mood", "entity": "select.a", "entities": ["scene.b"]}),
        json!({"id": "m", "type": "mood", "entity": "light.a"}),
        json!({"id": "m", "type": "mood", "entities": ["light.a"]}),
        json!({"id": "m", "type": "mood", "entity": "select.a", "options": {"show": []}}),
        json!({"id": "m", "type": "mood", "entity": "select.a", "options": {"show": ["a", "a"]}}),
        json!({"id": "m", "type": "mood", "entity": "select.a", "options": {"labels": {"a": "two\nlines"}}}),
        json!({"id": "m", "type": "mood", "entity": "select.a", "options": {"icons": {"a": "no such icon!"}}}),
        json!({"id": "p", "type": "image", "options": {"asset": "assets/w.webp", "chip": "x".repeat(41)}}),
        json!({"id": "p", "type": "image", "options": {"asset": "assets/w.webp", "layout": "billboard"}}),
    ];
    for card in cases {
        let d = json!({"format": 1, "id": "d", "title": "D", "sections": [{"id": "s", "cards": [card.clone()]}]});
        assert!(validate_dashboard(&d).is_err(), "{card} should be rejected");
    }
    for hero in [json!("hi"), json!({"eyebrow": 3}), json!({"tagline": "x".repeat(121)}), json!({"other": "x"})] {
        let d = json!({"format": 1, "id": "d", "title": "D", "hero": hero.clone(), "sections": []});
        assert!(validate_dashboard(&d).is_err(), "hero {hero} should be rejected");
    }
}

#[test]
fn screen_mode_shows_a_card_of_the_dashboard() {
    let slides =
        json!({"id": "art", "type": "slideshow", "options": {"source": "hallway", "interval": 60, "fit": "contain"}});
    let d = json!({"format": 1, "id": "d", "title": "D", "screen": {"card": "art"}, "sections": [{"id": "s", "cards": [slides]}]});
    let out = validate_dashboard(&d).unwrap();
    assert_eq!(out["screen"], json!({"card": "art"}));
    assert_eq!(out["sections"][0]["cards"][0]["options"]["source"], "hallway");
    let mut gone = d.clone();
    gone["sections"][0]["cards"] = json!([]);
    assert!(validate_dashboard(&gone).is_err(), "the screen's card must be on the dashboard");
    for screen in [json!("art"), json!({}), json!({"card": 3})] {
        let mut bad = d.clone();
        bad["screen"] = screen.clone();
        assert!(validate_dashboard(&bad).is_err(), "screen {screen} should be rejected");
    }
}

#[test]
fn picture_cards_take_their_own_pictures() {
    let with = |card: Value| {
        validate_dashboard(&json!({"format": 1, "id": "d", "title": "D", "sections": [{"id": "s", "cards": [card]}]}))
    };
    let id = "a".repeat(64);
    let d = with(json!({"id": "v", "type": "device", "entity": "vacuum.x", "options": {"art": "vacuum", "asset": format!("asset:{id}"), "fit": "cover"}})).unwrap();
    assert_eq!(d["sections"][0]["cards"][0]["options"]["fit"], "cover");
    assert_eq!(card_assets(&d), vec![format!("asset:{id}")]);
    let f = with(json!({"id": "f", "type": "power-flow", "options": {
        "asset": format!("asset:{id}"),
        "spots": {"solar": [0.3, 0.2], "hub": [0.5, 0.55]}
    }}))
    .unwrap();
    assert_eq!(f["sections"][0]["cards"][0]["options"]["spots"]["hub"], json!([0.5, 0.55]));
    for bad in [
        json!({"id": "v", "type": "device", "entity": "vacuum.x", "options": {"asset": "https://example.com/v.png"}}),
        json!({"id": "v", "type": "device", "entity": "vacuum.x", "options": {"fit": "stretch"}}),
        json!({"id": "f", "type": "power-flow", "options": {"spots": {"roof": [0.1, 0.1]}}}),
        json!({"id": "f", "type": "power-flow", "options": {"spots": {"solar": [1.2, 0.1]}}}),
        json!({"id": "f", "type": "power-flow", "options": {"spots": {"solar": [0.1]}}}),
        json!({"id": "f", "type": "power-flow", "options": {"spots": [0.1, 0.1]}}),
    ] {
        assert!(with(bad.clone()).is_err(), "{bad} should be rejected");
    }
}
