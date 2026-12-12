//! Bringing an entity to a state: the service calls that would do it (Home Assistant's
//! "reproduce state"), and the state an entity is in now, written the same way. Scenes are
//! made of these, and permission checks use [`calls`] to see what applying one would do.
//!
//! A target is a state, `"on"`, or a state with attributes, `{"state": "on", "brightness":
//! 120}`, as in Home Assistant's scenes. Only the attributes a domain's services can set are
//! used; the rest are ignored, so a captured state with read-only attributes still applies.

use serde_json::{Map, Value, json};

/// The domains a scene can set, and how.
pub const DOMAINS: &[&str] = &[
    "alarm_control_panel",
    "climate",
    "counter",
    "cover",
    "fan",
    "humidifier",
    "input_boolean",
    "input_datetime",
    "input_number",
    "input_select",
    "input_text",
    "light",
    "lock",
    "media_player",
    "number",
    "remote",
    "select",
    "siren",
    "switch",
    "text",
    "vacuum",
    "valve",
    "water_heater",
];

/// A state to bring an entity to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Target {
    /// `None`: only attributes (a light with a brightness is on).
    pub state: Option<String>,
    pub attributes: Map<String, Value>,
}

/// A target as a scene writes it: `"on"`, a number, or `{"state": ..., <attributes>}`.
pub fn parse_target(v: &Value) -> Result<Target, String> {
    match v {
        Value::String(s) => Ok(Target { state: Some(s.clone()), attributes: Map::new() }),
        Value::Bool(b) => Ok(Target { state: Some(if *b { "on" } else { "off" }.into()), attributes: Map::new() }),
        Value::Number(n) => Ok(Target { state: Some(n.to_string()), attributes: Map::new() }),
        Value::Object(m) => {
            let mut attributes = m.clone();
            let state = match attributes.remove("state") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s),
                Some(Value::Bool(b)) => Some(if b { "on" } else { "off" }.into()),
                Some(Value::Number(n)) => Some(n.to_string()),
                Some(_) => return Err("state must be a string".into()),
            };
            if state.is_none() && attributes.is_empty() {
                return Err("give a state, or attributes to set".into());
            }
            Ok(Target { state, attributes })
        }
        _ => Err("a state is a string, or an object with a state and attributes".into()),
    }
}

/// A light's color, from the attributes, as `turn_on` takes it: the one the color mode names,
/// else the first given.
const LIGHT_COLORS: &[(&str, &str, &str)] = &[
    ("color_temp", "color_temp_kelvin", "color_temp_kelvin"),
    ("hs", "hs_color", "hs_color"),
    ("rgb", "rgb_color", "rgb_color"),
    ("rgbw", "rgbw_color", "rgbw_color"),
    ("rgbww", "rgbww_color", "rgbww_color"),
    ("xy", "xy_color", "xy_color"),
];

/// Attributes each domain's services set (and so the ones compared and captured).
fn settable(domain: &str) -> &'static [&'static str] {
    match domain {
        "light" => &[
            "brightness",
            "color_temp_kelvin",
            "hs_color",
            "rgb_color",
            "rgbw_color",
            "rgbww_color",
            "xy_color",
            "effect",
        ],
        "fan" => &["percentage", "preset_mode", "oscillating", "direction"],
        "humidifier" => &["humidity", "mode"],
        "media_player" => &["volume_level", "is_volume_muted", "source"],
        "climate" => &[
            "temperature",
            "target_temp_high",
            "target_temp_low",
            "preset_mode",
            "fan_mode",
            "humidity",
            "swing_mode",
            "swing_horizontal_mode",
        ],
        "cover" | "valve" => &["current_position"],
        "water_heater" => &["temperature"],
        _ => &[],
    }
}

type Calls = Vec<(&'static str, Map<String, Value>)>;

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn copy(attrs: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    keys.iter().filter_map(|k| attrs.get(*k).filter(|v| !v.is_null()).map(|v| ((*k).to_owned(), v.clone()))).collect()
}

fn one_of<'a>(state: &str, allowed: &[&'a str]) -> Result<&'a str, String> {
    allowed.iter().copied().find(|a| *a == state).ok_or_else(|| format!("the state is one of {}", allowed.join(", ")))
}

fn number(state: &str) -> Result<Value, String> {
    let n: f64 = state.trim().parse().map_err(|_| format!("{state:?} isn't a number"))?;
    Ok(if n.fract() == 0.0 && n.abs() < 1e15 { json!(n as i64) } else { json!(n) })
}

/// The calls that bring `entity_id` to `target`, in order (an error says why it can't be).
pub fn calls(entity_id: &str, target: &Target) -> Result<Calls, String> {
    let domain = entity_id.split_once('.').map(|(d, _)| d).ok_or_else(|| format!("{entity_id} isn't an entity id"))?;
    let a = &target.attributes;
    let state = target.state.as_deref();
    let need = || state.ok_or_else(|| "give the state".to_owned());
    let mut out: Calls = Vec::new();
    match domain {
        "light" => match state.unwrap_or("on") {
            "off" => out.push(("turn_off", Map::new())),
            "on" => {
                let mut data = copy(a, &["brightness", "effect"]);
                let mode = a.get("color_mode").and_then(Value::as_str);
                let chosen = LIGHT_COLORS
                    .iter()
                    .find(|(m, attr, _)| Some(*m) == mode && a.get(*attr).is_some_and(|v| !v.is_null()))
                    .or_else(|| LIGHT_COLORS.iter().find(|(_, attr, _)| a.get(*attr).is_some_and(|v| !v.is_null())));
                if let Some((_, attr, key)) = chosen {
                    data.insert((*key).into(), a[*attr].clone());
                } else if let Some(m) = a.get("color_temp").and_then(Value::as_f64).filter(|m| *m > 0.0) {
                    // Mireds, as older captures have them.
                    data.insert("color_temp_kelvin".into(), json!((1_000_000.0 / m).round() as i64));
                }
                out.push(("turn_on", data));
            }
            s => return Err(format!("a light is on or off, not {s:?}")),
        },
        "switch" | "input_boolean" | "siren" | "remote" => {
            out.push((if one_of(need()?, &["on", "off"])? == "on" { "turn_on" } else { "turn_off" }, Map::new()));
        }
        "fan" => {
            if one_of(state.unwrap_or("on"), &["on", "off"])? == "off" {
                out.push(("turn_off", Map::new()));
            } else {
                out.push(("turn_on", Map::new()));
                if let Some(p) = a.get("percentage").filter(|v| v.is_number()) {
                    out.push(("set_percentage", obj(json!({"percentage": p}))));
                }
                if let Some(p) = a.get("preset_mode").filter(|v| v.is_string()) {
                    out.push(("set_preset_mode", obj(json!({"preset_mode": p}))));
                }
                if let Some(o) = a.get("oscillating").filter(|v| v.is_boolean()) {
                    out.push(("oscillate", obj(json!({"oscillating": o}))));
                }
                if let Some(d) = a.get("direction").filter(|v| v.is_string()) {
                    out.push(("set_direction", obj(json!({"direction": d}))));
                }
            }
        }
        "humidifier" => {
            if one_of(state.unwrap_or("on"), &["on", "off"])? == "off" {
                out.push(("turn_off", Map::new()));
            } else {
                out.push(("turn_on", Map::new()));
                if let Some(h) = a.get("humidity").filter(|v| v.is_number()) {
                    out.push(("set_humidity", obj(json!({"humidity": h}))));
                }
                if let Some(m) = a.get("mode").filter(|v| v.is_string()) {
                    out.push(("set_mode", obj(json!({"mode": m}))));
                }
            }
        }
        "media_player" => {
            let s = one_of(state.unwrap_or("on"), &["off", "standby", "on", "idle", "playing", "paused"])?;
            if matches!(s, "off" | "standby") {
                out.push(("turn_off", Map::new()));
            } else {
                out.push(("turn_on", Map::new()));
                if let Some(v) = a.get("volume_level").filter(|v| v.is_number()) {
                    out.push(("volume_set", obj(json!({"volume_level": v}))));
                }
                if let Some(m) = a.get("is_volume_muted").filter(|v| v.is_boolean()) {
                    out.push(("volume_mute", obj(json!({"is_volume_muted": m}))));
                }
                if let Some(src) = a.get("source").filter(|v| v.is_string()) {
                    out.push(("select_source", obj(json!({"source": src}))));
                }
                match s {
                    "playing" => out.push(("media_play", Map::new())),
                    "paused" => out.push(("media_pause", Map::new())),
                    _ => {}
                }
            }
        }
        "climate" => {
            if let Some(s) = state {
                let mode = one_of(s, &["off", "heat", "cool", "heat_cool", "auto", "dry", "fan_only"])?;
                out.push(("set_hvac_mode", obj(json!({"hvac_mode": mode}))));
            }
            if mode_is_off(state) {
                return Ok(out);
            }
            let temps = copy(a, &["target_temp_high", "target_temp_low"]);
            if !temps.is_empty() {
                out.push(("set_temperature", temps));
            } else if let Some(t) = a.get("temperature").filter(|v| v.is_number()) {
                out.push(("set_temperature", obj(json!({"temperature": t}))));
            }
            for (attr, svc) in [
                ("preset_mode", "set_preset_mode"),
                ("fan_mode", "set_fan_mode"),
                ("humidity", "set_humidity"),
                ("swing_mode", "set_swing_mode"),
                ("swing_horizontal_mode", "set_swing_horizontal_mode"),
            ] {
                if let Some(v) = a.get(attr).filter(|v| !v.is_null()) {
                    out.push((svc, obj(json!({ attr: v }))));
                }
            }
            if out.is_empty() {
                return Err("give the mode (heat, cool, off, ...) or a temperature".into());
            }
        }
        "cover" | "valve" => {
            let s = state.map(|s| match s {
                "opening" => "open",
                "closing" => "closed",
                s => s,
            });
            if let Some(s) = s {
                one_of(s, &["open", "closed"])?;
            }
            let pos = a.get("current_position").or_else(|| a.get("position")).filter(|v| v.is_number());
            match (s, pos) {
                (Some("closed"), _) => {
                    out.push((if domain == "cover" { "close_cover" } else { "close_valve" }, Map::new()));
                }
                (_, Some(p)) => out.push((
                    if domain == "cover" { "set_cover_position" } else { "set_valve_position" },
                    obj(json!({"position": p})),
                )),
                (Some(_), None) => out.push((if domain == "cover" { "open_cover" } else { "open_valve" }, Map::new())),
                (None, None) => return Err("give the state: open or closed".into()),
            }
        }
        "lock" => out.push(match one_of(need()?, &["locked", "unlocked", "open"])? {
            "locked" => ("lock", Map::new()),
            "unlocked" => ("unlock", Map::new()),
            _ => ("open", Map::new()),
        }),
        "input_number" | "number" => out.push(("set_value", obj(json!({"value": number(need()?)?})))),
        "counter" => {
            let n = number(need()?)?;
            if !n.is_i64() {
                return Err("a counter's state is a whole number".into());
            }
            out.push(("set_value", obj(json!({"value": n}))));
        }
        "input_select" | "select" => out.push(("select_option", obj(json!({"option": need()?})))),
        "input_text" | "text" => out.push(("set_value", obj(json!({"value": need()?})))),
        "input_datetime" => {
            let s = need()?;
            let key = if s.contains(' ') || s.contains('T') {
                "datetime"
            } else if s.contains(':') {
                "time"
            } else {
                "date"
            };
            out.push(("set_datetime", obj(json!({ key: s }))));
        }
        "alarm_control_panel" => out.push((
            match one_of(need()?, &["disarmed", "armed_home", "armed_away", "armed_night"])? {
                "disarmed" => "alarm_disarm",
                "armed_home" => "alarm_arm_home",
                "armed_away" => "alarm_arm_away",
                _ => "alarm_arm_night",
            },
            Map::new(),
        )),
        "vacuum" => out.push((
            match one_of(need()?, &["cleaning", "docked", "returning", "paused", "idle"])? {
                "cleaning" => "start",
                "docked" | "returning" => "return_to_base",
                "paused" => "pause",
                _ => "stop",
            },
            Map::new(),
        )),
        "water_heater" => {
            if let Some(s) = state {
                out.push(("set_operation_mode", obj(json!({"operation_mode": s}))));
            }
            if let Some(t) = a.get("temperature").filter(|v| v.is_number()) {
                out.push(("set_temperature", obj(json!({"temperature": t}))));
            }
            if out.is_empty() {
                return Err("give the operation mode or a temperature".into());
            }
        }
        d => return Err(format!("a scene can't set {d} entities")),
    }
    Ok(out)
}

/// Every service [`calls`] may use for a domain (for a state only known when it's captured).
pub fn services(domain: &str) -> &'static [&'static str] {
    match domain {
        "light" | "switch" | "input_boolean" | "siren" | "remote" => &["turn_on", "turn_off"],
        "fan" => &["turn_on", "turn_off", "set_percentage", "set_preset_mode", "oscillate", "set_direction"],
        "humidifier" => &["turn_on", "turn_off", "set_humidity", "set_mode"],
        "media_player" => {
            &["turn_on", "turn_off", "volume_set", "volume_mute", "select_source", "media_play", "media_pause"]
        }
        "climate" => &[
            "set_hvac_mode",
            "set_temperature",
            "set_preset_mode",
            "set_fan_mode",
            "set_humidity",
            "set_swing_mode",
            "set_swing_horizontal_mode",
        ],
        "cover" => &["open_cover", "close_cover", "set_cover_position"],
        "valve" => &["open_valve", "close_valve", "set_valve_position"],
        "lock" => &["lock", "unlock", "open"],
        "input_number" | "number" | "counter" | "input_text" | "text" => &["set_value"],
        "input_select" | "select" => &["select_option"],
        "input_datetime" => &["set_datetime"],
        "alarm_control_panel" => &["alarm_disarm", "alarm_arm_home", "alarm_arm_away", "alarm_arm_night"],
        "vacuum" => &["start", "return_to_base", "pause", "stop"],
        "water_heater" => &["set_operation_mode", "set_temperature"],
        _ => &[],
    }
}

fn mode_is_off(state: Option<&str>) -> bool {
    state == Some("off")
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
            (x - y).abs() <= 1e-3 * x.abs().max(y.abs()).max(1.0)
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        _ => a == b,
    }
}

/// Whether an entity in `state` with `attributes` already is `target`, so applying it would
/// change nothing.
pub fn matches(entity_id: &str, state: &str, attributes: &Map<String, Value>, target: &Target) -> bool {
    let domain = entity_id.split_once('.').map_or("", |(d, _)| d);
    let want = match (domain, target.state.as_deref()) {
        ("light" | "fan" | "humidifier", None) => Some("on"),
        ("media_player", Some("on")) => None, // any state but off: compared below
        (_, s) => s,
    };
    if let Some(w) = want
        && w != state
    {
        return false;
    }
    if domain == "media_player" && target.state.as_deref() == Some("on") && matches!(state, "off" | "standby") {
        return false;
    }
    if want == Some("off") {
        return true;
    }
    settable(domain).iter().filter_map(|k| target.attributes.get(*k).filter(|v| !v.is_null()).map(|v| (*k, v))).all(
        |(k, v)| {
            let k = if k == "current_position" && !attributes.contains_key(k) { "position" } else { k };
            attributes.get(k).is_some_and(|cur| same(cur, v))
        },
    )
}

/// An entity's current state written as a target: its state and the attributes its services
/// set (a light that's off is just `{"state": "off"}`).
pub fn capture(entity_id: &str, state: &str, attributes: &Map<String, Value>) -> Value {
    let domain = entity_id.split_once('.').map_or("", |(d, _)| d);
    let mut m = Map::new();
    m.insert("state".into(), json!(state));
    if state != "off" {
        m.extend(copy(attributes, settable(domain)));
        if domain == "light"
            && let Some(mode) = attributes.get("color_mode").filter(|v| v.is_string())
        {
            m.insert("color_mode".into(), mode.clone());
        }
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(v: Value) -> Target {
        parse_target(&v).unwrap()
    }

    fn names(c: &Calls) -> Vec<&str> {
        c.iter().map(|(s, _)| *s).collect()
    }

    #[test]
    fn targets_are_states_or_states_with_attributes() {
        assert_eq!(t(json!("on")).state.as_deref(), Some("on"));
        assert_eq!(t(json!(21.5)).state.as_deref(), Some("21.5"));
        let x = t(json!({"state": "on", "brightness": 10}));
        assert_eq!((x.state.as_deref(), x.attributes["brightness"].clone()), (Some("on"), json!(10)));
        assert!(parse_target(&json!({})).is_err());
        assert!(parse_target(&json!([1])).is_err());
        assert!(parse_target(&json!({"state": [1]})).is_err());
    }

    #[test]
    fn lights_take_the_color_their_mode_names() {
        let c = calls(
            "light.lamp",
            &t(json!({"state": "on", "brightness": 80, "color_mode": "hs", "hs_color": [30, 50], "rgb_color": [255, 0, 0], "friendly_name": "Lamp"})),
        )
        .unwrap();
        assert_eq!(c, vec![("turn_on", obj(json!({"brightness": 80, "hs_color": [30, 50]})))]);
        let c = calls("light.lamp", &t(json!({"color_temp": 250}))).unwrap();
        assert_eq!(c, vec![("turn_on", obj(json!({"color_temp_kelvin": 4000})))]);
        assert_eq!(names(&calls("light.lamp", &t(json!("off"))).unwrap()), ["turn_off"]);
        assert!(calls("light.lamp", &t(json!("dim"))).is_err());
    }

    #[test]
    fn each_domain_maps_to_its_services() {
        let n = |e: &str, v: Value| names(&calls(e, &t(v)).unwrap()).join(",");
        assert_eq!(n("switch.fan", json!("on")), "turn_on");
        assert_eq!(n("fan.ceiling", json!({"state": "on", "percentage": 40})), "turn_on,set_percentage");
        assert_eq!(
            n("media_player.tv", json!({"state": "playing", "volume_level": 0.3})),
            "turn_on,volume_set,media_play"
        );
        assert_eq!(n("climate.hall", json!({"state": "heat", "temperature": 21})), "set_hvac_mode,set_temperature");
        assert_eq!(n("climate.hall", json!({"state": "off", "temperature": 21})), "set_hvac_mode");
        assert_eq!(n("cover.blind", json!({"state": "open", "current_position": 40})), "set_cover_position");
        assert_eq!(n("cover.blind", json!("closed")), "close_cover");
        assert_eq!(n("cover.blind", json!("opening")), "open_cover");
        assert_eq!(n("lock.door", json!("locked")), "lock");
        assert_eq!(n("input_select.mode", json!("Away")), "select_option");
        assert_eq!(n("alarm_control_panel.house", json!("armed_away")), "alarm_arm_away");
        let c = calls("input_number.level", &t(json!("7"))).unwrap();
        assert_eq!(c[0].1["value"], json!(7));
        let c = calls("input_datetime.wake", &t(json!("07:30:00"))).unwrap();
        assert!(c[0].1.contains_key("time"));
        assert!(calls("sensor.temp", &t(json!("20"))).is_err());
        assert!(calls("counter.n", &t(json!("1.5"))).is_err());
        assert!(calls("lock.door", &t(json!("wide"))).is_err());
        assert!(calls("switch.fan", &t(json!({"brightness": 2}))).is_err());
    }

    #[test]
    fn climate_scenes_capture_and_restore_horizontal_swing_and_partial_ranges() {
        let target = capture(
            "climate.hall",
            "heat_cool",
            &obj(json!({"target_temp_low":18,"target_temp_high":null,"swing_horizontal_mode":"wide"})),
        );
        let commands = calls("climate.hall", &t(target)).unwrap();
        assert_eq!(
            commands,
            vec![
                ("set_hvac_mode", obj(json!({"hvac_mode":"heat_cool"}))),
                ("set_temperature", obj(json!({"target_temp_low":18}))),
                ("set_swing_horizontal_mode", obj(json!({"swing_horizontal_mode":"wide"}))),
            ]
        );
        assert!(commands.iter().all(|(service, _)| services("climate").contains(service)));
    }

    #[test]
    fn matching_states_need_no_calls() {
        let a = obj(json!({"brightness": 80, "hs_color": [30.0, 50.0], "friendly_name": "Lamp"}));
        assert!(matches("light.lamp", "on", &a, &t(json!({"state": "on", "brightness": 80, "hs_color": [30, 50]}))));
        assert!(!matches("light.lamp", "on", &a, &t(json!({"state": "on", "brightness": 81}))));
        assert!(!matches("light.lamp", "off", &Map::new(), &t(json!({"brightness": 80}))));
        assert!(matches("light.lamp", "off", &a, &t(json!({"state": "off", "brightness": 3}))));
        assert!(matches(
            "cover.blind",
            "open",
            &obj(json!({"current_position": 40})),
            &t(json!({"state": "open", "current_position": 40}))
        ));
        assert!(!matches("media_player.tv", "off", &Map::new(), &t(json!("on"))));
        assert!(matches("media_player.tv", "playing", &Map::new(), &t(json!("on"))));
    }

    #[test]
    fn captures_apply_back_to_the_same_state() {
        let a = obj(
            json!({"brightness": 120, "color_mode": "color_temp", "color_temp_kelvin": 2700, "hs_color": [27, 60], "friendly_name": "Lamp", "supported_color_modes": ["color_temp", "hs"]}),
        );
        let cap = capture("light.lamp", "on", &a);
        assert_eq!(
            cap,
            json!({"state": "on", "brightness": 120, "color_mode": "color_temp", "color_temp_kelvin": 2700, "hs_color": [27, 60]})
        );
        let target = parse_target(&cap).unwrap();
        assert_eq!(
            calls("light.lamp", &target).unwrap(),
            vec![("turn_on", obj(json!({"brightness": 120, "color_temp_kelvin": 2700})))]
        );
        assert!(matches("light.lamp", "on", &a, &target));
        assert_eq!(capture("light.lamp", "off", &a), json!({"state": "off"}));
    }
}
