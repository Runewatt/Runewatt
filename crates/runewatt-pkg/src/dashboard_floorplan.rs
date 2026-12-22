//! Options of the floor plan card (docs/dashboards.md): a picture of the home from the picture
//! library, devices placed on it and rooms drawn over it. Positions are fractions of the
//! picture (0 to 1 from its left and top edge), so a plan scales to any card size. The web app
//! checks the same rules in `web/src/dashboards/model.ts`; the shared cases are in
//! `tests/fixtures/dashboards/parity.json`.

use crate::dashboard_theme::{V, valid_asset_ref};
use serde_json::{Map, Value};
use std::sync::OnceLock;

/// Option keys of the floor plan card.
pub(crate) const OPTIONS: &[&str] =
    &["asset", "floor", "image", "items", "rooms", "in_3d", "width_m", "openings", "furniture"];
/// Devices on one plan.
pub const MAX_PLAN_ITEMS: usize = 48;
/// Rooms drawn on one plan.
pub const MAX_PLAN_ROOMS: usize = 16;
/// Corners of one room's outline.
pub const MAX_ROOM_POINTS: usize = 24;
/// An item's own label.
pub const MAX_ITEM_LABEL_LEN: usize = 40;
/// What an item shows next to its icon.
pub const ITEM_SHOWS: &[&str] = &["icon", "name", "state"];
/// What tints a room: its lights being on, motion in it, or its temperature.
pub const ROOM_TINTS: &[&str] = &["lights", "motion", "temperature", "none"];
/// How the picture is drawn: as it is, or as a line drawing that follows the theme (dark
/// lines on light themes, light lines on dark ones).
pub const IMAGE_KINDS: &[&str] = &["photo", "drawing"];
/// How wide the whole plan is in the real home, in meters.
pub const PLAN_WIDTH_M: (f64, f64) = (3.0, 100.0);
/// Doors, windows and gaps in the walls of one plan.
pub const MAX_OPENINGS: usize = 48;
/// Pieces of furniture on one plan.
pub const MAX_FURNITURE: usize = 96;
/// How far a wall can bulge, against half its length: 1 is a half circle.
pub const MAX_CURVE: f64 = 1.0;
/// What a room's floor is made of, in 3D.
pub const ROOM_FLOORS: &[&str] = &["wood", "tile", "carpet", "stone", "grass"];

/// What a plan is furnished with in 3D: each kind of door, window, lamp, TV and so on, its settings
/// with their limits, and its ready-made styles. One model per kind, shaped by its settings. The web
/// app has the same file (`web/src/dashboards/plan3d/elements.json`; its tests compare the two).
fn elements() -> &'static Value {
    static ELEMENTS: OnceLock<Value> = OnceLock::new();
    ELEMENTS.get_or_init(|| serde_json::from_str(include_str!("plan_elements.json")).expect("plan_elements.json"))
}

fn registry_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A coordinate: a fraction of the picture's width or height.
fn coord(v: &mut V, path: &str, x: Option<&Value>) -> Option<f64> {
    match x {
        Some(x) => v.num(path, x, 0.0, 1.0),
        None => {
            v.err(path, "is required");
            None
        }
    }
}

/// Check a floor plan card's options into `om`; `op` is the options path for messages.
pub(crate) fn check_options(v: &mut V, op: &str, opts: &Map<String, Value>, om: &mut Map<String, Value>) {
    if let Some(a) = opts.get("asset") {
        match a.as_str() {
            Some(s) if valid_asset_ref(s) => {
                om.insert("asset".into(), s.into());
            }
            _ => v.err(
                &format!("{op}.asset"),
                "must be a picture from the library (asset:<id>), or in a pack's template a PNG, WebP or JPEG inside the pack (assets/…); URLs are never allowed",
            ),
        }
    }
    if let Some(f) = opts.get("floor") {
        match f.as_str() {
            Some(s) if registry_id(s) => {
                om.insert("floor".into(), s.into());
            }
            _ => v.err(&format!("{op}.floor"), "must be a floor id like ground_floor"),
        }
    }
    if let Some(k) = opts.get("image")
        && let Some(k) = v.choice(&format!("{op}.image"), k, IMAGE_KINDS)
    {
        om.insert("image".into(), k.into());
    }
    if let Some(list) = opts.get("items") {
        match list {
            Value::Array(a) if a.len() <= MAX_PLAN_ITEMS => {
                let items: Vec<Value> =
                    a.iter().enumerate().filter_map(|(i, x)| item(v, &format!("{op}.items[{i}]"), x)).collect();
                om.insert("items".into(), Value::Array(items));
            }
            _ => v.err(&format!("{op}.items"), format!("must be a list of at most {MAX_PLAN_ITEMS} devices")),
        }
    }
    if let Some(list) = opts.get("rooms") {
        match list {
            Value::Array(a) if a.len() <= MAX_PLAN_ROOMS => {
                let rooms: Vec<Value> =
                    a.iter().enumerate().filter_map(|(i, x)| room(v, &format!("{op}.rooms[{i}]"), x)).collect();
                om.insert("rooms".into(), Value::Array(rooms));
            }
            _ => v.err(&format!("{op}.rooms"), format!("must be a list of at most {MAX_PLAN_ROOMS} rooms")),
        }
    }
    // Whether it opens as a house in 3D, raised from its rooms.
    if let Some(b) = opts.get("in_3d")
        && let Some(b) = v.boolean(&format!("{op}.in_3d"), b)
    {
        om.insert("in_3d".into(), b.into());
    }
    if let Some(w) = opts.get("width_m")
        && let Some(w) = v.num(&format!("{op}.width_m"), w, PLAN_WIDTH_M.0, PLAN_WIDTH_M.1)
    {
        om.insert("width_m".into(), w.into());
    }
    if let Some(list) = opts.get("openings") {
        match list {
            Value::Array(a) if a.len() <= MAX_OPENINGS => {
                let all: Vec<Value> = a
                    .iter()
                    .enumerate()
                    .filter_map(|(i, x)| element(v, &format!("{op}.openings[{i}]"), x, "opening", true))
                    .collect();
                om.insert("openings".into(), Value::Array(all));
            }
            _ => {
                v.err(&format!("{op}.openings"), format!("must be a list of at most {MAX_OPENINGS} doors and windows"));
            }
        }
    }
    if let Some(list) = opts.get("furniture") {
        match list {
            Value::Array(a) if a.len() <= MAX_FURNITURE => {
                let all: Vec<Value> = a
                    .iter()
                    .enumerate()
                    .filter_map(|(i, x)| element(v, &format!("{op}.furniture[{i}]"), x, "furniture", true))
                    .collect();
                om.insert("furniture".into(), Value::Array(all));
            }
            _ => v.err(&format!("{op}.furniture"), format!("must be a list of at most {MAX_FURNITURE} pieces")),
        }
    }
}

/// A door, window, piece of furniture or a device's body: its `kind`, one of `group`'s, a ready-made
/// `style`, and any settings of its own over that style's. `placed`: it also has a spot on the plan.
fn element(v: &mut V, path: &str, val: &Value, group: &str, placed: bool) -> Option<Value> {
    let o = v.obj(path, val)?;
    let spec = &elements()[group];
    let mut m = Map::new();
    // Furniture shares one set of settings, and `kinds` has each kind's styles; everything else has
    // its kind's own of both.
    let shared = spec.get("kinds");
    let kinds: Vec<&str> = shared.unwrap_or(spec).as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect();
    let Some(kind) = o.get("kind") else {
        v.err(&format!("{path}.kind"), "is required");
        return None;
    };
    let kind = v.choice(&format!("{path}.kind"), kind, &kinds)?;
    let (params, styles) = match shared {
        Some(all) => (&spec["params"], &all[kind.as_str()]),
        None => (&spec[kind.as_str()]["params"], &spec[kind.as_str()]["styles"]),
    };
    m.insert("kind".into(), kind.into());
    if placed {
        for k in ["x", "y"] {
            if let Some(n) = coord(v, &format!("{path}.{k}"), o.get(k)) {
                m.insert(k.into(), n.into());
            }
        }
    }
    for (k, x) in o {
        let at = format!("{path}.{k}");
        if k == "kind" || (placed && (k == "x" || k == "y")) {
            continue;
        }
        if k == "style"
            && let Some(styles) = styles.as_object()
        {
            let names: Vec<&str> = styles.keys().map(String::as_str).collect();
            if let Some(s) = v.choice(&at, x, &names) {
                m.insert("style".into(), s.into());
            }
            continue;
        }
        let Some(p) = params.get(k) else {
            v.only(path, &Map::from_iter([(k.clone(), Value::Null)]), &[]);
            continue;
        };
        let checked: Option<Value> = if let Some(of) = p["of"].as_array() {
            let of: Vec<&str> = of.iter().filter_map(Value::as_str).collect();
            v.choice(&at, x, &of).map(Value::from)
        } else if p["color"] == true {
            v.color(&at, x, false).map(Value::from)
        } else {
            let (min, max) = (p["min"].as_f64().unwrap_or(0.0), p["max"].as_f64().unwrap_or(0.0));
            if p["whole"] == true {
                v.int(&at, x, min as i64, max as i64).map(Value::from)
            } else {
                v.num(&at, x, min, max).map(Value::from)
            }
        };
        if let Some(c) = checked {
            m.insert(k.clone(), c);
        }
    }
    Some(Value::Object(m))
}

/// Whether a dashboard, template or theme has a plan with anything only the 3D view uses.
pub fn uses_3d(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            let here = m.get("type").and_then(Value::as_str) == Some("floorplan")
                && m.get("options").and_then(Value::as_object).is_some_and(|o| {
                    let any = |list: &str, keys: &[&str]| {
                        o.get(list)
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().any(|x| keys.iter().any(|k| x.get(k).is_some())))
                    };
                    ["in_3d", "width_m", "openings", "furniture"].iter().any(|k| o.contains_key(*k))
                        || any("rooms", &["material", "open", "curves", "wall_color", "floor_color"])
                        || any("items", &["body"])
                });
            here || m.values().any(uses_3d)
        }
        Value::Array(a) => a.iter().any(uses_3d),
        _ => false,
    }
}

/// One device on the plan: where it is, what it shows, and what a tap and a hold do (the same
/// actions a button card takes, its entity standing in for the card's).
fn item(v: &mut V, path: &str, val: &Value) -> Option<Value> {
    let o = v.obj(path, val)?;
    v.only(path, o, &["entity", "x", "y", "label", "show", "icon", "body", "tap_action", "hold_action"]);
    let mut m = Map::new();
    let ent = crate::dashboard::entity(v, &format!("{path}.entity"), o.get("entity"), true);
    if let Some(e) = &ent {
        m.insert("entity".into(), e.clone().into());
    }
    for k in ["x", "y"] {
        if let Some(n) = coord(v, &format!("{path}.{k}"), o.get(k)) {
            m.insert(k.into(), n.into());
        }
    }
    if let Some(l) = o.get("label")
        && let Some(l) = crate::theme_text::text_field(v, &format!("{path}.label"), l, MAX_ITEM_LABEL_LEN)
    {
        m.insert("label".into(), l.into());
    }
    if let Some(s) = o.get("show")
        && let Some(s) = v.choice(&format!("{path}.show"), s, ITEM_SHOWS)
    {
        m.insert("show".into(), s.into());
    }
    if let Some(i) = o.get("icon")
        && let Some(i) = crate::dashboard::icon_name(v, &format!("{path}.icon"), i)
    {
        m.insert("icon".into(), i.into());
    }
    if let Some(b) = o.get("body")
        && let Some(b) = element(v, &format!("{path}.body"), b, "body", false)
    {
        m.insert("body".into(), b);
    }
    for k in ["tap_action", "hold_action"] {
        if let Some(t) = o.get(k)
            && let Some(t) = crate::dashboard::tap(v, &format!("{path}.{k}"), t, ent.as_deref())
        {
            m.insert(k.into(), t);
        }
    }
    Some(Value::Object(m))
}

/// One room drawn on the plan: an outline of 3 to [`MAX_ROOM_POINTS`] corners, linked to an
/// area, and what tints it.
fn room(v: &mut V, path: &str, val: &Value) -> Option<Value> {
    let o = v.obj(path, val)?;
    v.only(path, o, &["area", "points", "curves", "tint", "material", "open", "wall_color", "floor_color"]);
    let mut m = Map::new();
    match o.get("area").and_then(Value::as_str) {
        Some(a) if registry_id(a) => {
            m.insert("area".into(), a.into());
        }
        Some(_) => v.err(&format!("{path}.area"), "must be an area id like living_room"),
        None => v.err(&format!("{path}.area"), "is required"),
    }
    match o.get("points") {
        Some(Value::Array(pts)) if (3..=MAX_ROOM_POINTS).contains(&pts.len()) => {
            let mut out = Vec::new();
            for (i, p) in pts.iter().enumerate() {
                let pp = format!("{path}.points[{i}]");
                match p.as_array() {
                    Some(xy) if xy.len() == 2 => {
                        let x = v.num(&format!("{pp}[0]"), &xy[0], 0.0, 1.0);
                        let y = v.num(&format!("{pp}[1]"), &xy[1], 0.0, 1.0);
                        if let (Some(x), Some(y)) = (x, y) {
                            out.push(Value::Array(vec![x.into(), y.into()]));
                        }
                    }
                    _ => v.err(&pp, "must be a point [x, y]"),
                }
            }
            m.insert("points".into(), Value::Array(out));
        }
        _ => v.err(&format!("{path}.points"), format!("must be a list of 3 to {MAX_ROOM_POINTS} points [x, y]")),
    }
    // How each wall bulges, from the one after the first corner on: out of the room, or into it (below 0).
    if let Some(c) = o.get("curves") {
        let corners = o.get("points").and_then(Value::as_array).map_or(0, Vec::len);
        match c.as_array() {
            Some(list) if list.len() <= corners => {
                let out: Vec<Value> = list
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| v.num(&format!("{path}.curves[{i}]"), n, -MAX_CURVE, MAX_CURVE))
                    .map(Value::from)
                    .collect();
                m.insert("curves".into(), Value::Array(out));
            }
            _ => v.err(&format!("{path}.curves"), "must be a list of numbers, at most one for each corner"),
        }
    }
    if let Some(t) = o.get("tint")
        && let Some(t) = v.choice(&format!("{path}.tint"), t, ROOM_TINTS)
    {
        m.insert("tint".into(), t.into());
    }
    if let Some(f) = o.get("material")
        && let Some(f) = v.choice(&format!("{path}.material"), f, ROOM_FLOORS)
    {
        m.insert("material".into(), f.into());
    }
    // Outdoors, or part of a bigger room: no walls of its own.
    if let Some(b) = o.get("open")
        && let Some(b) = v.boolean(&format!("{path}.open"), b)
    {
        m.insert("open".into(), b.into());
    }
    for k in ["wall_color", "floor_color"] {
        if let Some(c) = o.get(k)
            && let Some(c) = v.color(&format!("{path}.{k}"), c, false)
        {
            m.insert(k.into(), c.into());
        }
    }
    Some(Value::Object(m))
}

/// The items of a floor plan card (empty for any other card).
pub fn items(c: &Value) -> impl Iterator<Item = &Value> {
    let plan = c.get("type").and_then(Value::as_str) == Some("floorplan");
    c.pointer("/options/items").and_then(Value::as_array).into_iter().flatten().filter(move |_| plan)
}

/// The tap and hold calls of a floor plan's items.
pub fn item_calls(c: &Value) -> impl Iterator<Item = &Value> {
    items(c).flat_map(|i| {
        ["tap_action", "hold_action"]
            .into_iter()
            .filter_map(|k| i.get(k))
            .filter(|t| t.get("action").and_then(Value::as_str) == Some("call"))
            .filter_map(|t| t.get("call"))
    })
}

/// Every entity one item shows or acts on: its own, a more-info target and its calls' targets.
pub fn item_entities(i: &Value) -> Vec<String> {
    let mut out: Vec<String> = i.get("entity").and_then(Value::as_str).map(str::to_owned).into_iter().collect();
    for k in ["tap_action", "hold_action"] {
        let Some(t) = i.get(k) else { continue };
        if let Some(e) = t.get("entity").and_then(Value::as_str) {
            out.push(e.into());
        }
        for e in t.pointer("/call/target/entity_id").and_then(Value::as_array).into_iter().flatten() {
            if let Some(e) = e.as_str() {
                out.push(e.into());
            }
        }
    }
    out
}

/// The areas a floor plan's rooms are linked to.
pub fn room_areas(c: &Value) -> Vec<String> {
    if c.get("type").and_then(Value::as_str) != Some("floorplan") {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for r in c.pointer("/options/rooms").and_then(Value::as_array).into_iter().flatten() {
        if let Some(a) = r.get("area").and_then(Value::as_str)
            && !out.iter().any(|x| x == a)
        {
            out.push(a.into());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dashboard::{dashboard_actions, validate_dashboard};
    use serde_json::json;

    fn with(card: Value) -> Result<Value, Vec<String>> {
        validate_dashboard(
            &json!({"format": 1, "id": "home", "title": "Home", "sections": [{"id": "s", "title": "S", "cards": [card]}]}),
        )
    }

    fn plan(options: Value) -> Value {
        json!({"id": "plan", "type": "floorplan", "w": 4, "h": 4, "options": options})
    }

    #[test]
    fn a_plan_keeps_its_picture_items_and_rooms() {
        let d = with(plan(json!({
            "asset": format!("asset:{}", "a".repeat(64)),
            "floor": "ground_floor",
            "image": "drawing",
            "items": [
                {"entity": "light.kitchen", "x": 0.25, "y": 0.5, "show": "name", "label": "Pendants"},
                {"entity": "sensor.kitchen_temperature", "x": 0, "y": 1, "show": "state", "icon": "thermometer"},
                {"entity": "lock.front_door", "x": 1, "y": 0.1,
                 "tap_action": {"action": "more-info"},
                 "hold_action": {"action": "call", "call": {"label": "Lock", "service": "lock.lock", "target": {"entity_id": ["lock.front_door"]}}}},
            ],
            "rooms": [{"area": "kitchen", "points": [[0, 0], [0.5, 0], [0.5, 0.5]], "tint": "temperature"}],
        })))
        .unwrap();
        let o = &d["sections"][0]["cards"][0]["options"];
        assert_eq!(o["items"].as_array().unwrap().len(), 3);
        assert_eq!(o["items"][0]["label"], "Pendants");
        assert_eq!(o["rooms"][0]["points"][1], json!([0.5, 0.0]));
        assert_eq!(o["image"], "drawing");
        // An empty plan is fine too: the card asks for a picture.
        assert!(with(plan(json!({}))).is_ok());
        assert!(with(json!({"id": "plan", "type": "floorplan"})).is_ok());
    }

    #[test]
    fn a_plan_refuses_what_it_cant_draw() {
        let item = |extra: Value| {
            let mut i = json!({"entity": "light.kitchen", "x": 0.5, "y": 0.5});
            i.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            plan(json!({"items": [i]}))
        };
        let room = |r: Value| plan(json!({"rooms": [r]}));
        for bad in [
            plan(json!({"asset": "https://example.com/plan.png"})),
            plan(json!({"asset": "data:image/svg+xml,<svg/>"})),
            plan(json!({"floor": "Ground Floor"})),
            plan(json!({"image": "blueprint"})),
            plan(json!({"items": "light.kitchen"})),
            plan(json!({"items": vec![json!({"entity": "light.a", "x": 0, "y": 0}); MAX_PLAN_ITEMS + 1]})),
            plan(json!({"rooms": vec![json!({"area": "a", "points": [[0, 0], [1, 0], [1, 1]]}); MAX_PLAN_ROOMS + 1]})),
            plan(json!({"zoom": 2})),
            item(json!({"x": 1.5})),
            item(json!({"y": -0.1})),
            item(json!({"x": "0.5"})),
            json!({"id": "plan", "type": "floorplan", "options": {"items": [{"entity": "light.kitchen", "x": 0.5}]}}),
            json!({"id": "plan", "type": "floorplan", "options": {"items": [{"x": 0.5, "y": 0.5}]}}),
            item(json!({"entity": "Kitchen light"})),
            item(json!({"show": "everything"})),
            item(json!({"label": " padded "})),
            item(json!({"label": "x".repeat(MAX_ITEM_LABEL_LEN + 1)})),
            item(json!({"icon": "Not An Icon"})),
            item(json!({"color": "#ff0000"})),
            item(json!({"tap_action": {"action": "launch"}})),
            // A toggle needs something that toggles.
            json!({"id": "plan", "type": "floorplan", "options": {"items": [{"entity": "sensor.t", "x": 0, "y": 0, "tap_action": {"action": "toggle"}}]}}),
            // A sensitive call must confirm.
            item(
                json!({"tap_action": {"action": "call", "call": {"label": "Open", "service": "lock.unlock", "target": {"entity_id": ["lock.front_door"]}}}}),
            ),
            room(json!({"points": [[0, 0], [1, 0], [1, 1]]})),
            room(json!({"area": "Kitchen", "points": [[0, 0], [1, 0], [1, 1]]})),
            room(json!({"area": "kitchen", "points": [[0, 0], [1, 0]]})),
            room(json!({"area": "kitchen", "points": vec![json!([0, 0]); MAX_ROOM_POINTS + 1]})),
            room(json!({"area": "kitchen", "points": [[0, 0], [1, 0], [1, 2]]})),
            room(json!({"area": "kitchen", "points": [[0, 0], [1, 0], [1]]})),
            room(json!({"area": "kitchen", "points": [[0, 0], [1, 0], [1, 1]], "tint": "humidity"})),
            room(json!({"area": "kitchen", "points": [[0, 0], [1, 0], [1, 1]], "name": "Kitchen"})),
            // The plan has its own controls: taps go on its items.
            json!({"id": "plan", "type": "floorplan", "tap_action": {"action": "none"}}),
        ] {
            assert!(with(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_plan_keeps_what_its_3d_view_needs() {
        let options = json!({
            "in_3d": true,
            "width_m": 12.5,
            "openings": [
                {"kind": "door", "style": "sliding-glass", "x": 0.5, "y": 0.25, "panels": 5, "width": 4.5, "color": "#ABC"},
                {"kind": "window", "x": 0, "y": 1},
            ],
            "furniture": [{"kind": "sofa", "style": "corner", "x": 0.3, "y": 0.4, "turn": 270, "width": 2.8, "lift": 0.1, "color": "#335577"}],
            "items": [
                {"entity": "light.kitchen", "x": 0.2, "y": 0.2, "body": {"kind": "lamp", "style": "pendant-row", "count": 4}},
                {"entity": "media_player.tv", "x": 0.2, "y": 0.2, "body": {"kind": "tv", "inches": 75, "screen": "app"}},
            ],
            "rooms": [{"area": "patio", "points": [[0, 0], [1, 0], [1, 1]], "curves": [0, 0.4, -1], "material": "stone", "open": true, "wall_color": "#ffeedd"}],
        });
        let d = with(plan(options.clone())).unwrap();
        let o = &d["sections"][0]["cards"][0]["options"];
        assert_eq!(o["in_3d"], true);
        assert_eq!(o["openings"][0]["panels"], 5);
        assert_eq!(o["openings"][0]["color"], "#aabbcc");
        assert_eq!(o["openings"][1], json!({"kind": "window", "x": 0.0, "y": 1.0}));
        assert_eq!(o["furniture"][0]["turn"], 270);
        assert_eq!(o["furniture"][0]["style"], "corner");
        assert_eq!(o["furniture"][0]["lift"], 0.1);
        assert_eq!(o["items"][0]["body"], json!({"kind": "lamp", "style": "pendant-row", "count": 4}));
        assert_eq!(o["rooms"][0]["curves"], json!([0.0, 0.4, -1.0]));
        assert!(uses_3d(&d));
        assert!(!uses_3d(&with(plan(json!({"items": [{"entity": "light.a", "x": 0, "y": 0}]}))).unwrap()));
        for bad in [
            json!({"openings": vec![json!({"kind": "door", "x": 0, "y": 0}); MAX_OPENINGS + 1]}),
            json!({"furniture": vec![json!({"kind": "bed", "x": 0, "y": 0}); MAX_FURNITURE + 1]}),
        ] {
            assert!(with(plan(bad.clone())).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_ready_made_style_keeps_to_its_settings() {
        for (group, placed) in [("opening", true), ("body", false)] {
            for (kind, spec) in elements()[group].as_object().unwrap() {
                for (style, set) in spec["styles"].as_object().unwrap() {
                    let mut e = set.as_object().unwrap().clone();
                    e.insert("kind".into(), kind.as_str().into());
                    e.insert("style".into(), style.as_str().into());
                    let opts = if placed {
                        e.insert("x".into(), 0.into());
                        e.insert("y".into(), 0.into());
                        json!({"openings": [e]})
                    } else {
                        json!({"items": [{"entity": "light.a", "x": 0, "y": 0, "body": e}]})
                    };
                    assert!(with(plan(opts)).is_ok(), "{kind} {style}");
                }
            }
        }
        for (kind, styles) in elements()["furniture"]["kinds"].as_object().unwrap() {
            for (style, set) in styles.as_object().unwrap() {
                let mut e = set.as_object().unwrap().clone();
                e.extend(json!({"kind": kind, "style": style, "x": 0, "y": 0}).as_object().unwrap().clone());
                assert!(with(plan(json!({"furniture": [e]}))).is_ok(), "{kind} {style}");
            }
        }
    }

    #[test]
    fn item_calls_reach_the_consent_list_and_entities_are_collected() {
        let d = with(plan(json!({
            "items": [{"entity": "light.kitchen", "x": 0.2, "y": 0.2,
                "tap_action": {"action": "more-info", "entity": "sensor.kitchen_temperature"},
                "hold_action": {"action": "call", "call": {"label": "Open", "service": "cover.open_cover", "target": {"entity_id": ["cover.garage"]}, "confirm": true}}}],
            "rooms": [{"area": "kitchen", "points": [[0, 0], [1, 0], [1, 1]]}, {"area": "kitchen", "points": [[0, 0], [0, 1], [1, 1]]}],
        })))
        .unwrap();
        assert_eq!(dashboard_actions(&d), vec![("cover.open_cover".to_owned(), true)]);
        let card = &d["sections"][0]["cards"][0];
        let item = items(card).next().unwrap();
        assert_eq!(item_entities(item), ["light.kitchen", "sensor.kitchen_temperature", "cover.garage"]);
        assert_eq!(room_areas(card), ["kitchen"]);
        assert_eq!(item_calls(card).count(), 1);
        // Another card's options never count as a plan's.
        let other = json!({"type": "image", "options": {"items": [{"entity": "light.x"}], "rooms": [{"area": "x"}]}});
        assert_eq!(items(&other).count(), 0);
        assert!(room_areas(&other).is_empty());
    }

    #[test]
    fn a_plan_picture_counts_as_a_card_asset() {
        let id = "b".repeat(64);
        let d = with(plan(json!({"asset": format!("asset:{id}")}))).unwrap();
        assert_eq!(crate::dashboard::card_assets(&d), [format!("asset:{id}")]);
        let mut t = with(plan(json!({"asset": "assets/plan.png"}))).unwrap();
        crate::dashboard::rewrite_card_assets(&mut t, &[("assets/plan.png".to_owned(), id.clone())].into());
        assert_eq!(t["sections"][0]["cards"][0]["options"]["asset"], format!("asset:{id}"));
    }
}
