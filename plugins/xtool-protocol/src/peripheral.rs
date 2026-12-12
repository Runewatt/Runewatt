//! Read-only P2/P2S peripheral routes and explicitly reported readings.
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Lid,
    Baseplate,
    LidLock,
    SafetyKey,
    WaterPump,
    WaterLevel,
    WaterTemperature,
    WaterFlow,
    CoolingFan,
    ExhaustFan,
}

pub const LEGACY: &[Kind] = &[
    Kind::Baseplate,
    Kind::LidLock,
    Kind::WaterPump,
    Kind::WaterTemperature,
    Kind::WaterFlow,
    Kind::CoolingFan,
    Kind::ExhaustFan,
];
pub const V2: &[Kind] = &[
    Kind::Lid,
    Kind::Baseplate,
    Kind::SafetyKey,
    Kind::WaterPump,
    Kind::WaterLevel,
    Kind::WaterTemperature,
    Kind::WaterFlow,
];

impl Kind {
    pub fn legacy_path(self) -> Option<&'static str> {
        Some(match self {
            Self::Lid => "/peripheral/gap",
            Self::Baseplate => "/peripheral/drawer",
            Self::LidLock => "/peripheral/digital_lock",
            Self::WaterPump => "/peripheral/water_pump?action=get",
            Self::WaterTemperature => "/peripheral/water_tmp?action=get",
            Self::WaterFlow => "/peripheral/water_flow?action=get",
            Self::CoolingFan => "/peripheral/cooling_fan?action=get",
            Self::ExhaustFan => "/peripheral/smoking_fan?action=get",
            _ => return None,
        })
    }
    pub fn v2_type(self) -> Option<&'static str> {
        Some(match self {
            Self::Lid => "gap",
            Self::Baseplate => "drawer",
            Self::SafetyKey => "machine_lock",
            Self::WaterPump => "water_pump",
            Self::WaterLevel => "water_line",
            Self::WaterTemperature => "water_tmp",
            Self::WaterFlow => "water_flow",
            _ => return None,
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum Reading {
    Binary(bool),
    Number(f64),
}

pub fn parse(kind: Kind, value: &Value) -> Option<Reading> {
    let value = value.get("data").unwrap_or(value);
    if !value.is_object() {
        return None;
    }
    let keys: &[&str] = match kind {
        Kind::WaterTemperature => &["temp", "value", "temperature", "tmp"],
        Kind::WaterFlow => &["flow", "value", "rate"],
        _ => {
            let raw = ["state", "stateMCU", "stateRK3562"]
                .into_iter()
                .find_map(|key| value.get(key).filter(|v| !v.is_null()))?;
            return match raw.as_str()?.to_ascii_lowercase().as_str() {
                "on" => Some(Reading::Binary(true)),
                "off" => Some(Reading::Binary(false)),
                _ => None,
            };
        }
    };
    let raw = keys.iter().find_map(|key| value.get(key).filter(|v| !v.is_null()))?;
    let number = raw.as_f64().or_else(|| raw.as_str()?.parse::<f64>().ok())?;
    (number.is_finite() && number >= if kind == Kind::WaterTemperature { -273.15 } else { 0.0 })
        .then_some(Reading::Number(number))
}

/// V2 live peripheral reports use `info`, with explicit booleans also accepted
/// on that channel. Unknown strings are not interpreted as OFF.
pub fn pushed(url: &str, value: &Value) -> Option<(Kind, Reading)> {
    let kind = match url.strip_prefix("/peripheral/")? {
        "gap" => Kind::Lid,
        "drawer" => Kind::Baseplate,
        "water_pump" => Kind::WaterPump,
        "water_line" => Kind::WaterLevel,
        "water_tmp" => Kind::WaterTemperature,
        "water_flow" => Kind::WaterFlow,
        "cooling_fan" => Kind::CoolingFan,
        "smoking_fan" => Kind::ExhaustFan,
        _ => return None,
    };
    let info = &value["info"];
    if matches!(kind, Kind::WaterTemperature | Kind::WaterFlow) {
        return parse(kind, info).map(|reading| (kind, reading));
    }
    let state = if info.is_object() { info.get("state").or_else(|| info.get("value"))? } else { info };
    let reading =
        if let Some(state) = state.as_bool() { Reading::Binary(state) } else { parse(kind, &json!({"state":state}))? };
    Some((kind, reading))
}
