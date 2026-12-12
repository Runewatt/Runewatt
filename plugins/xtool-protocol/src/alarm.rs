//! Reported alarms are observations, never commands or inferred successful job results.
use crate::{Error, Result};
use serde_json::{Value, json};

fn text(value: &Value, max: usize) -> Option<String> {
    let value = value.as_str()?;
    (!value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)).then(|| value.to_owned())
}

fn legacy_category(module: &str, kind: &str) -> Option<(&'static str, &'static str)> {
    Some(match (module, kind) {
        ("FIRE_RECOGNITION", "FIND_EXCEPTION") => ("fire", "Flame reported"),
        ("CONTROLLER", "TMP_HIGH") => ("temperature", "Controller temperature high"),
        ("WATER_TMP", "TMP_HIGH") => ("water_cooling", "Cooling water temperature high"),
        ("WATER_TMP", "TMP_LOW") => ("water_cooling", "Cooling water temperature low"),
        ("WATER_TMP", "ELEMENT_NOT_FOUND") => ("water_cooling", "Water temperature sensor fault"),
        ("WATER_LINE", "VALUE_LOW") => ("water_cooling", "Cooling water level low"),
        ("WATER_FLOW", "VALUE_LOW") => ("water_cooling", "Cooling water flow low"),
        ("WATER_PUMP", "CUR_LOW" | "CUR_HIGH" | "CUR_ABNORMAL") => ("water_cooling", "Water pump fault"),
        ("WATER_FAN", "CUR_ABNORMAL") => ("water_cooling", "Cooling fan fault"),
        ("FIRMWARE", "NOT_MATCHED") => ("firmware", "Firmware information missing"),
        ("BOARDS", "ELEMENT_NOT_FOUND") => ("board", "Board communication fault"),
        ("MOTOR_DRIVER", "ELEMENT_ABNORMAL") => ("motion", "Axis driver fault"),
        ("MOTOR_LIMIT", "ELEMENT_NOT_FOUND" | "OPERATION_FAILED") => ("motion", "Axis limit or homing fault"),
        _ => return None,
    })
}

fn report(value: &Value, category: (&str, &str)) -> Option<Value> {
    let module = text(&value["module"], 64)?;
    let kind = text(&value["type"], 64)?;
    let detail = text(&value["info"], 256).or_else(|| value["info"].as_i64().map(|n| n.to_string()));
    Some(json!({"category":category.0,"message":category.1,"module":module,"type":kind,
        "detail":detail,"level":text(&value["level"],32)}))
}

pub fn push(url: &str, value: &Value) -> Option<Value> {
    let category = match url {
        "/legacy/alarm" => legacy_category(value["module"].as_str()?, value["type"].as_str()?)?,
        "/fire/alarm" if value["module"] == "FIRE_RECOGNITION" => ("fire", "Flame reported"),
        "/temperature/alarm" => ("temperature", "Temperature alarm"),
        "/gyro/alarm" => ("tilt", "Tilt alarm"),
        "/laser_head/alarm" => ("laser_head", "Laser head alarm"),
        "/z_axis/alarm" | "/u_axis/alarm" => ("motion", "Axis alarm"),
        _ => return None,
    };
    report(value, category)
}

/// Only an explicit list can establish that no active alarms are reported.
pub fn snapshot(value: &Value) -> Result<Option<Vec<Value>>> {
    let Some(info) = value.get("curAlarmInfo") else {
        return Ok(None);
    };
    let Some(raw) = info.get("alarm") else {
        return Err(Error::InvalidResponse);
    };
    let entries = raw.as_array().filter(|entries| entries.len() <= 32).ok_or(Error::InvalidResponse)?;
    entries
        .iter()
        .map(|entry| {
            let category = entry["module"]
                .as_str()
                .zip(entry["type"].as_str())
                .and_then(|(module, kind)| legacy_category(module, kind))
                .unwrap_or(("other", "Device warning"));
            report(entry, category).ok_or(Error::InvalidResponse)
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}
