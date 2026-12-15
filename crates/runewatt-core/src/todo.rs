//! To-do action and response validation shared by provider routing and read APIs.
use crate::{ServiceError, calendar::instant, service::TARGET_KEYS};
use chrono::{NaiveDate, TimeZone};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const MAX_ITEMS: usize = 10_000;
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub const STATUSES: [&str; 2] = ["needs_action", "completed"];

fn invalid(message: &str) -> ServiceError {
    ServiceError::Validation(message.into())
}

fn text(value: &Value, max: usize, empty: bool, multiline: bool) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() <= max
            && (empty || !s.trim().is_empty())
            && !s.chars().any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
    })
}

fn date(value: &str) -> bool {
    value.len() == 10 && NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok_and(|d| d.to_string() == value)
}

/// Normalize fields before any provider can act. Expected revisions are an optional
/// Runewatt extension: providers that advertise it must refuse a stale update/removal.
pub fn normalize_action<T: TimeZone>(
    service: &str,
    data: &mut Map<String, Value>,
    zone: &T,
) -> Result<(), ServiceError> {
    let fields: &[&str] = match service {
        "get_items" => &["status"],
        "add_item" => &["item", "due_date", "due_datetime", "description"],
        "update_item" => &["item", "rename", "status", "due_date", "due_datetime", "description", "expected_revision"],
        "remove_item" => &["item", "expected_revision"],
        "remove_completed_items" => &[],
        // A Runewatt extension, HA's `todo/item/move`: put `item` just after `previous_uid`, or
        // first without one. Only lists with the move feature (8) take it.
        "move_item" => &["item", "previous_uid"],
        _ => return Err(invalid("Unknown to-do action")),
    };
    if data.keys().any(|k| !fields.contains(&k.as_str()) && !TARGET_KEYS.contains(&k.as_str())) {
        return Err(invalid("Unknown field for this to-do action"));
    }
    if service == "get_items" {
        let values = match data.get("status") {
            None => vec![json!("needs_action")],
            Some(Value::String(s)) => vec![json!(s)],
            Some(Value::Array(v)) if !v.is_empty() && v.len() <= 2 => v.clone(),
            _ => return Err(invalid("Select needs_action, completed, or both statuses")),
        };
        if values.iter().any(|v| v.as_str().is_none_or(|s| !STATUSES.contains(&s))) {
            return Err(invalid("Unknown to-do status"));
        }
        data.insert("status".into(), json!(values));
        return Ok(());
    }
    if matches!(service, "add_item" | "update_item" | "remove_item" | "move_item")
        && !data.get("item").is_some_and(|v| text(v, 1024, false, false))
    {
        return Err(invalid("Enter an item name or UID, at most 1024 bytes"));
    }
    if service == "update_item"
        && !["rename", "status", "due_date", "due_datetime", "description"].iter().any(|k| data.contains_key(*k))
    {
        return Err(invalid("Choose at least one item field to update"));
    }
    if data.get("rename").is_some_and(|v| !text(v, 1024, false, false)) {
        return Err(invalid("Enter a nonempty item name, at most 1024 bytes"));
    }
    if data.get("status").is_some_and(|v| v.as_str().is_none_or(|s| !STATUSES.contains(&s))) {
        return Err(invalid("Unknown to-do status"));
    }
    if data
        .get("description")
        .is_some_and(|v| !(text(v, 8192, true, true) || (service == "update_item" && v.is_null())))
    {
        return Err(invalid("Item descriptions must be text of at most 8 KiB"));
    }
    if data.get("previous_uid").is_some_and(|v| !(v.is_null() || text(v, 1024, false, false))) {
        return Err(invalid("Invalid previous item UID"));
    }
    if data.get("expected_revision").is_some_and(|v| !text(v, 1024, false, false)) {
        return Err(invalid("Invalid expected item revision"));
    }
    if data.contains_key("due_date") && data.contains_key("due_datetime") {
        return Err(invalid("Set a due date or a due date/time, not both"));
    }
    if let Some(v) = data.get("due_date")
        && !(v.as_str().is_some_and(date) || (service == "update_item" && v.is_null()))
    {
        return Err(invalid("Use YYYY-MM-DD for the due date"));
    }
    if let Some(v) = data.get("due_datetime")
        && !(service == "update_item" && v.is_null())
    {
        let at = v
            .as_str()
            .filter(|s| s.len() > 10)
            .and_then(|s| instant(s, zone))
            .ok_or_else(|| invalid("Invalid due time; use an explicit offset for ambiguous local times"))?;
        data.insert("due_datetime".into(), json!(at.to_rfc3339()));
    }
    Ok(())
}

/// Preserve provider order and distinct UIDs. Incomplete/duplicate/malformed results are
/// failures, never a successful empty list. Filtering happens only after validation.
pub fn normalize_items<T: TimeZone>(value: &Value, statuses: &[String], zone: &T) -> Result<Vec<Value>, ServiceError> {
    let bad = || ServiceError::Failed("To-do provider returned invalid or excessive item data".into());
    let items = value.as_array().filter(|v| v.len() <= MAX_ITEMS).ok_or_else(bad)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let mut item = item.as_object().cloned().ok_or_else(bad)?;
        let uid = item.get("uid").filter(|v| text(v, 1024, false, false)).and_then(Value::as_str).ok_or_else(bad)?;
        if !seen.insert(uid.to_owned()) || !item.get("summary").is_some_and(|v| text(v, 1024, true, false)) {
            return Err(bad());
        }
        let status =
            item.get("status").and_then(Value::as_str).filter(|s| STATUSES.contains(s)).ok_or_else(bad)?.to_owned();
        if item.len() > 16 || item.iter().any(|(k, v)| k.len() > 64 || !(v.is_null() || text(v, 8192, true, true))) {
            return Err(bad());
        }
        if let Some(v) = item.get("due").filter(|v| !v.is_null()) {
            let due = v.as_str().ok_or_else(bad)?;
            if due.len() == 10 {
                if !date(due) {
                    return Err(bad());
                }
            } else {
                let at = instant(due, zone).ok_or_else(bad)?;
                item.insert("due".into(), json!(at.to_rfc3339()));
            }
        }
        if statuses.contains(&status) {
            out.push(Value::Object(item));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn actions_validate_before_mutations_and_normalize_due_times() {
        let mut data = json!({"item":"uid","status":"completed","due_datetime":"2026-01-02T09:00:00-05:00","expected_revision":"v1"}).as_object().unwrap().clone();
        normalize_action("update_item", &mut data, &Utc).unwrap();
        assert_eq!(data["due_datetime"], "2026-01-02T14:00:00+00:00");
        for (action, data) in [
            ("update_item", json!({"item":"uid"})),
            ("add_item", json!({"item":""})),
            ("add_item", json!({"item":"x","due_date":"2026-02-30"})),
            ("add_item", json!({"item":"x","due_date":"2026-01-01","due_datetime":null})),
            ("update_item", json!({"item":"x","status":"cancelled"})),
            ("remove_item", json!({"item":["one","two"]})),
            ("get_items", json!({"status":"invalid"})),
            ("remove_completed_items", json!({"item":"one"})),
        ] {
            assert!(
                normalize_action(action, &mut data.as_object().unwrap().clone(), &Utc).is_err(),
                "{action}: {data}"
            );
        }
        let mut clear = json!({"item":"uid","due_date":null,"description":null}).as_object().unwrap().clone();
        normalize_action("update_item", &mut clear, &Utc).unwrap();
        let mut data = Map::new();
        normalize_action("get_items", &mut data, &Utc).unwrap();
        assert_eq!(data["status"], json!(["needs_action"]));
    }

    #[test]
    fn item_validation_checks_hidden_statuses_and_distinct_uids() {
        let one = json!({"uid":"one","summary":"Same name","status":"needs_action","due":"2026-01-02"});
        let two = json!({"uid":"two","summary":"Same name","status":"completed"});
        assert_eq!(normalize_items(&json!([one, two]), &["needs_action".into()], &Utc).unwrap(), vec![one.clone()]);
        assert!(normalize_items(&json!([one, one]), &["completed".into()], &Utc).is_err());
        let bad = json!({"uid":"three","summary":"Bad due","status":"completed","due":"not-a-date"});
        assert!(normalize_items(&json!([bad]), &["needs_action".into()], &Utc).is_err());
    }
}
