//! Calendar reads for people looking at a calendar: REST `GET /api/calendars` and
//! `/api/calendars/{entity_id}`, and the WebSocket command `runewatt/calendars/events` that the
//! web app's calendar and coming-up cards use (docs/calendars.md).
//!
//! All of them need only `states:read` for each calendar (a share link holds it for the
//! calendars its dashboard shows), never `services:call`. They read through
//! `calendar.get_events`, so providers, ranges and limits are the same as the action's.
//! Unreadable or missing calendars answer "not found" and a provider's own error text is never
//! passed on: it can hold credentials or calendar contents.

use crate::scope::ScopeSet;
use chrono::{DateTime, Utc};
use runewatt_core::calendar::{CalendarRange, MAX_RESPONSE_BYTES};
use runewatt_core::{Context, Runewatt};
use serde_json::{Map, Value, json};

/// Calendars one `runewatt/calendars/events` request may read (a card shows at most 24).
pub const MAX_CALENDARS: usize = 24;

/// Calendar entities `scopes` may read, as `{entity_id, name}`, ordered by id.
pub fn list(rw: &Runewatt, scopes: &ScopeSet) -> Vec<Value> {
    let mut calendars: Vec<_> = rw
        .states
        .all_in_domain("calendar")
        .into_iter()
        .filter(|state| scopes.can_read_entity(state.entity_id.as_str()))
        .map(|state| {
            let name =
                state.attributes.get("friendly_name").and_then(Value::as_str).unwrap_or(state.entity_id.as_str());
            json!({"entity_id": state.entity_id, "name": name})
        })
        .collect();
    calendars.sort_by(|a, b| a["entity_id"].as_str().cmp(&b["entity_id"].as_str()));
    calendars
}

/// Is `entity_id` a calendar that exists and that `scopes` may read?
pub fn readable(rw: &Runewatt, scopes: &ScopeSet, entity_id: &str) -> bool {
    entity_id.starts_with("calendar.")
        && scopes.can_read_entity(entity_id)
        && rw.states.get_str(entity_id).is_some_and(|s| s.entity_id.domain() == "calendar")
}

/// A timestamp with an explicit UTC offset (RFC 3339), at most 64 characters.
pub fn timestamp(value: Option<&str>) -> Option<DateTime<Utc>> {
    let v = value.filter(|v| v.len() <= 64)?;
    DateTime::parse_from_rfc3339(v).ok().map(|t| t.with_timezone(&Utc))
}

/// One calendar's events in `range`, as the action answers them (plain ISO strings; all-day
/// events keep their `YYYY-MM-DD` dates). `None` when its provider couldn't answer.
pub async fn events(rw: &Runewatt, entity_id: &str, range: CalendarRange, context: Context) -> Option<Vec<Value>> {
    let mut data = Map::new();
    range.write_data(&mut data);
    data.insert("entity_id".into(), json!(entity_id));
    match rw.services.call("calendar", "get_events", data, None, context, true).await {
        Ok(Some(value)) => value.get(entity_id)?.get("events")?.as_array().cloned(),
        _ => None,
    }
}

/// Why a `runewatt/calendars/events` request was refused: an error code and its message.
pub type Refusal = (&'static str, String);

/// Check a `runewatt/calendars/events` request: `entity_ids` (1 to [`MAX_CALENDARS`] distinct,
/// each readable) and `start`/`end` (RFC 3339, at most 366 days apart, as for the action).
pub fn check_request(rw: &Runewatt, scopes: &ScopeSet, msg: &Value) -> Result<(Vec<String>, CalendarRange), Refusal> {
    let invalid = |m: &str| ("invalid_format", m.to_owned());
    let list = msg.get("entity_ids").and_then(Value::as_array).ok_or_else(|| invalid("entity_ids is required"))?;
    if list.is_empty() || list.len() > MAX_CALENDARS {
        return Err(invalid(&format!("entity_ids must list 1 to {MAX_CALENDARS} calendars")));
    }
    let mut ids: Vec<String> = Vec::with_capacity(list.len());
    for v in list {
        let id = v.as_str().ok_or_else(|| invalid("entity_ids must be calendar entity ids"))?;
        if !readable(rw, scopes, id) {
            // The same answer for a calendar that doesn't exist and one the token can't see.
            return Err(("not_found", "Calendar not found".into()));
        }
        if !ids.iter().any(|x| x == id) {
            ids.push(id.to_owned());
        }
    }
    let (Some(start), Some(end)) =
        (timestamp(msg.get("start").and_then(Value::as_str)), timestamp(msg.get("end").and_then(Value::as_str)))
    else {
        return Err(invalid("start and end must be timestamps with UTC offsets"));
    };
    let range = CalendarRange::new(start, end).map_err(|e| ("invalid_format", e.to_string()))?;
    Ok((ids, range))
}

/// Read every calendar of a checked request at once. Each answers `{"events": [...]}`, or
/// `{"error": "unavailable"}` when its provider couldn't, so one broken account doesn't blank
/// the others. Refused as a whole past [`MAX_RESPONSE_BYTES`].
pub async fn read_many(
    rw: &Runewatt,
    ids: &[String],
    range: CalendarRange,
    context: Context,
) -> Result<Value, Refusal> {
    let answers = futures::future::join_all(ids.iter().map(|id| events(rw, id, range, context.clone()))).await;
    let mut out = Map::new();
    let mut bytes = 0usize;
    for (id, answer) in ids.iter().zip(answers) {
        let entry = match answer {
            Some(events) => json!({"events": events}),
            None => json!({"error": "unavailable"}),
        };
        bytes = bytes.saturating_add(entry.to_string().len());
        if bytes > MAX_RESPONSE_BYTES {
            return Err(("too_large", "Calendar response exceeds 4 MiB; request a shorter range".into()));
        }
        out.insert(id.clone(), entry);
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use runewatt_core::{Attributes, EntityId, ServiceDescription, ServiceError, SetStateOptions, SupportsResponse};

    fn home() -> Runewatt {
        let rw = Runewatt::new_in_memory();
        for (id, name) in [("calendar.family", "Family"), ("calendar.work", "Work"), ("calendar.broken", "Broken")] {
            let mut a = Attributes::new();
            a.insert("friendly_name".into(), json!(name));
            rw.states.set(EntityId::new(id).unwrap(), "off", a, SetStateOptions::default()).unwrap();
        }
        rw.states
            .set(EntityId::new("light.calendar").unwrap(), "on", Attributes::new(), SetStateOptions::default())
            .unwrap();
        let desc = ServiceDescription { supports_response: SupportsResponse::Only, ..Default::default() };
        // A provider that answers for whichever calendar it's asked about, except the broken one.
        rw.services
            .register_fn("calendar", "get_events", desc, |call| async move {
                let ids = call.entity_ids.clone().unwrap_or_default();
                if ids.iter().any(|e| e.as_str() == "calendar.broken") {
                    return Err(ServiceError::Failed("secret://user:password@example".into()));
                }
                let mut out = Map::new();
                for e in ids {
                    let start = call.data["start_date_time"].as_str().unwrap_or_default().to_owned();
                    out.insert(
                        e.to_string(),
                        json!({"events": [{"summary": format!("{e} event"), "start": start, "end": call.data["end_date_time"]}]}),
                    );
                }
                Ok(Some(Value::Object(out)))
            })
            .unwrap();
        rw
    }

    fn scopes(list: &[&str]) -> ScopeSet {
        ScopeSet::parse_all(list).unwrap()
    }

    #[test]
    fn lists_only_readable_calendars() {
        let rw = home();
        let some = scopes(&["states:read:calendar.work", "states:read:light.*"]);
        assert_eq!(list(&rw, &some), vec![json!({"entity_id": "calendar.work", "name": "Work"})]);
        let all = scopes(&["states:read:*"]);
        let ids: Vec<_> = list(&rw, &all).iter().map(|c| c["entity_id"].as_str().unwrap().to_owned()).collect();
        assert_eq!(ids, ["calendar.broken", "calendar.family", "calendar.work"]);
    }

    #[test]
    fn requests_are_checked_and_bounded() {
        let rw = home();
        let s = scopes(&["states:read:calendar.family", "states:read:calendar.work", "states:read:light.*"]);
        let req = |ids: Value, start: &str, end: &str| json!({"entity_ids": ids, "start": start, "end": end});
        let ok = check_request(
            &rw,
            &s,
            &req(
                json!(["calendar.family", "calendar.work", "calendar.family"]),
                "2026-03-01T00:00:00Z",
                "2026-03-08T00:00:00-05:00",
            ),
        )
        .unwrap();
        assert_eq!(ok.0, ["calendar.family", "calendar.work"], "each calendar once");
        assert_eq!(ok.1.end.to_rfc3339(), "2026-03-08T05:00:00+00:00");
        let code = |m: Value| check_request(&rw, &s, &m).unwrap_err().0;
        let (a, b) = ("2026-03-01T00:00:00Z", "2026-03-02T00:00:00Z");
        // Unreadable, missing or not a calendar: all "not found", so nothing is revealed.
        assert_eq!(code(req(json!(["calendar.broken"]), a, b)), "not_found");
        assert_eq!(code(req(json!(["calendar.nope"]), a, b)), "not_found");
        assert_eq!(code(req(json!(["light.calendar"]), a, b)), "not_found");
        assert_eq!(code(req(json!([]), a, b)), "invalid_format");
        assert_eq!(code(req(json!(vec!["calendar.family"; 25]), a, b)), "invalid_format");
        assert_eq!(code(req(json!([7]), a, b)), "invalid_format");
        assert_eq!(code(json!({"start": a, "end": b})), "invalid_format");
        // Offsets are required; ranges are positive and at most 366 days.
        assert_eq!(code(req(json!(["calendar.family"]), "2026-03-01T00:00:00", b)), "invalid_format");
        assert_eq!(code(req(json!(["calendar.family"]), b, a)), "invalid_format");
        assert_eq!(code(req(json!(["calendar.family"]), a, a)), "invalid_format");
        assert_eq!(code(req(json!(["calendar.family"]), a, "2027-03-02T00:00:01Z")), "invalid_format");
        assert!(check_request(&rw, &s, &req(json!(["calendar.family"]), a, "2027-03-01T00:00:00Z")).is_ok());
    }

    #[tokio::test]
    async fn reads_each_calendar_and_keeps_provider_errors_private() {
        let rw = home();
        let start = timestamp(Some("2026-03-01T00:00:00Z")).unwrap();
        let range = CalendarRange::new(start, start + Duration::days(7)).unwrap();
        let ids = vec!["calendar.family".to_owned(), "calendar.broken".to_owned()];
        let out = read_many(&rw, &ids, range, Context::new()).await.unwrap();
        assert_eq!(out["calendar.family"]["events"][0]["summary"], "calendar.family event");
        assert_eq!(out["calendar.family"]["events"][0]["start"], "2026-03-01T00:00:00+00:00");
        assert_eq!(out["calendar.broken"], json!({"error": "unavailable"}));
        assert!(!out.to_string().contains("password"));
        assert!(events(&rw, "calendar.broken", range, Context::new()).await.is_none());
    }
}
