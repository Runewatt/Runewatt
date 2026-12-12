use caldav_common::{
    TaskResource, bad,
    values::{date, property, text},
};
use chrono::{DateTime, Timelike, Utc};
use chrono_tz::Tz;
use runewatt_plugin_sdk::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Serialize)]
pub struct Item {
    pub uid: String,
    pub summary: String,
    pub status: String,
    pub due: Option<String>,
    pub description: String,
    pub revision: String,
}

pub struct Task {
    pub item: Item,
    pub resource: TaskResource,
    sequence: u32,
}

fn unfold(value: &str) -> Result<String> {
    if value.len() > 128 * 1024 || value.contains('\0') {
        return Err(Error::msg("Task data exceeds 128 KiB or is invalid"));
    }
    let normalized = value.replace("\r\n", "\n");
    if normalized.contains('\r') {
        return Err(bad());
    }
    Ok(normalized.replace("\n ", "").replace("\n\t", ""))
}

fn clean_title(value: &str) -> bool {
    value.len() <= 1024 && !value.chars().any(char::is_control)
}

pub fn parse(resources: Vec<TaskResource>, zone: Tz) -> Result<Vec<Task>> {
    let mut tasks = Vec::new();
    let mut seen = HashSet::new();
    for resource in resources {
        let raw = unfold(&resource.data)?;
        let mut parser = ical::IcalParser::new(std::io::Cursor::new(raw.as_bytes()));
        let mut calendar = parser.next().ok_or_else(bad)?.map_err(|_| bad())?;
        if parser.next().is_some()
            || calendar.todos.len() != 1
            || !calendar.events.is_empty()
            || !calendar.journals.is_empty()
            || !calendar.free_busys.is_empty()
            || !calendar.alarms.is_empty()
        {
            return Err(Error::msg(
                "Each task resource must contain one task; recurrence overrides in a shared resource are not supported",
            ));
        }
        // The generic parser trims physical lines. TEXT values may intentionally
        // end in spaces; restore them from the unfolded input, excluding alarms.
        let props = &mut calendar.todos[0].properties;
        let mut stack = Vec::new();
        for line in raw.lines() {
            if stack.as_slice() == ["VCALENDAR", "VTODO"] {
                let name = line.split([';', ':']).next().unwrap_or("");
                if matches!(name, "SUMMARY" | "DESCRIPTION" | "UID") {
                    let mut quoted = false;
                    let colon = line
                        .char_indices()
                        .find_map(|(i, c)| {
                            if c == '"' {
                                quoted = !quoted;
                            }
                            (c == ':' && !quoted).then_some(i)
                        })
                        .ok_or_else(bad)?;
                    for prop in props.iter_mut().filter(|p| p.name == name) {
                        prop.value = Some(line[colon + 1..].into());
                    }
                }
            }
            if let Some(kind) = line.strip_prefix("BEGIN:") {
                stack.push(kind);
            }
            if let Some(kind) = line.strip_prefix("END:")
                && stack.pop() != Some(kind)
            {
                return Err(bad());
            }
        }
        if property(props, "RECURRENCE-ID")?.is_some() {
            return Err(Error::msg("Individual recurring-task overrides are not supported"));
        }
        let uid = text(property(props, "UID")?)?;
        let summary = text(property(props, "SUMMARY")?)?;
        if uid.is_empty() || !clean_title(&uid) || !clean_title(&summary) || !seen.insert(uid.clone()) {
            return Err(Error::msg("Task names or identities are invalid or duplicated"));
        }
        let status = match text(property(props, "STATUS")?)?.as_str() {
            "COMPLETED" | "CANCELLED" => "completed",
            "" | "NEEDS-ACTION" | "IN-PROCESS" => "needs_action",
            _ => return Err(bad()),
        };
        let due = property(props, "DUE")?.map(|p| date(p, zone)).transpose()?;
        if let (Some(start), Some((_, end, end_day))) = (property(props, "DTSTART")?, &due) {
            let (_, start, start_day) = date(start, zone)?;
            if start_day != *end_day || *end < start {
                return Err(Error::msg("The task due time must not precede its start and must use the same date type"));
            }
        }
        if due.is_some() && property(props, "DURATION")?.is_some() {
            return Err(bad());
        }
        let sequence = property(props, "SEQUENCE")?
            .map(|p| p.value.as_deref().unwrap_or("").parse::<u32>().map_err(|_| bad()))
            .transpose()?
            .unwrap_or(0);
        tasks.push(Task {
            item: Item {
                uid,
                summary,
                status: status.into(),
                due: due.map(|d| d.0),
                description: text(property(props, "DESCRIPTION")?)?,
                revision: resource.etag.clone(),
            },
            resource,
            sequence,
        });
    }
    tasks.sort_by(|a, b| {
        (a.item.summary.to_lowercase(), &a.item.uid).cmp(&(b.item.summary.to_lowercase(), &b.item.uid))
    });
    Ok(tasks)
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\\n")
        .replace(';', "\\;")
        .replace(',', "\\,")
}

fn render(lines: Vec<String>) -> String {
    let mut out = String::new();
    for line in lines {
        let mut used = 0;
        for c in line.chars() {
            if used + c.len_utf8() > 75 {
                out.push_str("\r\n ");
                used = 1;
            }
            out.push(c);
            used += c.len_utf8();
        }
        out.push_str("\r\n");
    }
    out
}

fn due_line(data: &Value) -> Result<Option<String>> {
    if data.get("due_date").is_some() && data.get("due_datetime").is_some() {
        return Err(Error::invalid("Choose a due date or date/time"));
    }
    if let Some(v) = data.get("due_date") {
        if v.is_null() {
            return Ok(None);
        }
        let raw = v.as_str().ok_or_else(bad)?;
        let value = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| bad())?;
        if value.to_string() != raw {
            return Err(bad());
        }
        return Ok(Some(format!("DUE;VALUE=DATE:{}", value.format("%Y%m%d"))));
    }
    if let Some(v) = data.get("due_datetime") {
        if v.is_null() {
            return Ok(None);
        }
        let value = v
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .ok_or_else(|| Error::invalid("Use a normalized due date/time with an offset"))?;
        if value.nanosecond() != 0 {
            return Err(Error::invalid("Task due times use whole seconds"));
        }
        return Ok(Some(format!("DUE:{}", value.with_timezone(&Utc).format("%Y%m%dT%H%M%SZ"))));
    }
    Ok(None)
}

fn text_field(data: &Value, name: &str, max: usize, empty: bool, multiline: bool) -> Result<String> {
    let value = data.get(name).and_then(Value::as_str).ok_or_else(|| Error::invalid(format!("{name} must be text")))?;
    if value.len() > max
        || (!empty && value.trim().is_empty())
        || value.chars().any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
    {
        return Err(Error::invalid(format!("{name} is empty, invalid or too long")));
    }
    Ok(value.into())
}

pub fn create(data: &Value, now: DateTime<Utc>) -> Result<(String, String)> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| Error::msg("Could not generate a task identity"))?;
    let uid: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let mut lines = vec![
        "BEGIN:VCALENDAR".into(),
        "VERSION:2.0".into(),
        "PRODID:-//Runewatt//Tasks//EN".into(),
        "BEGIN:VTODO".into(),
        format!("UID:{uid}"),
        format!("DTSTAMP:{}", now.format("%Y%m%dT%H%M%SZ")),
        "SEQUENCE:0".into(),
        "STATUS:NEEDS-ACTION".into(),
        format!("SUMMARY:{}", escape(&text_field(data, "item", 1024, false, false)?)),
    ];
    if let Some(due) = due_line(data)? {
        lines.push(due);
    }
    if data.get("description").is_some() {
        lines.push(format!("DESCRIPTION:{}", escape(&text_field(data, "description", 8192, true, true)?)));
    }
    lines.extend(["END:VTODO".into(), "END:VCALENDAR".into()]);
    Ok((uid, render(lines)))
}

pub fn update(task: &Task, data: &Value, now: DateTime<Utc>, zone: Tz) -> Result<String> {
    let mut changes: BTreeMap<&str, Option<String>> = BTreeMap::new();
    if data.get("rename").is_some() {
        changes
            .insert("SUMMARY", Some(format!("SUMMARY:{}", escape(&text_field(data, "rename", 1024, false, false)?))));
    }
    if let Some(status) = data.get("status") {
        let status = match status.as_str() {
            Some("completed") => "COMPLETED",
            Some("needs_action") => "NEEDS-ACTION",
            _ => return Err(Error::invalid("Unknown task status")),
        };
        changes.insert("STATUS", Some(format!("STATUS:{status}")));
        changes.insert(
            "COMPLETED",
            (status == "COMPLETED").then(|| format!("COMPLETED:{}", now.format("%Y%m%dT%H%M%SZ"))),
        );
        // Do not leave a stale partial-completion percentage after an explicit status change.
        changes.insert(
            "PERCENT-COMPLETE",
            Some(format!("PERCENT-COMPLETE:{}", if status == "COMPLETED" { 100 } else { 0 })),
        );
    }
    if data.get("description").is_some() {
        changes.insert(
            "DESCRIPTION",
            if data["description"].is_null() {
                None
            } else {
                Some(format!("DESCRIPTION:{}", escape(&text_field(data, "description", 8192, true, true)?)))
            },
        );
    }
    if data.get("due_date").is_some() || data.get("due_datetime").is_some() {
        changes.insert("DUE", due_line(data)?);
        changes.insert("DURATION", None);
    }
    if changes.is_empty() {
        return Err(Error::invalid("Choose a task field to update"));
    }
    changes.insert("SEQUENCE", Some(format!("SEQUENCE:{}", task.sequence.checked_add(1).ok_or_else(bad)?)));
    changes.insert("LAST-MODIFIED", Some(format!("LAST-MODIFIED:{}", now.format("%Y%m%dT%H%M%SZ"))));
    changes.insert("DTSTAMP", Some(format!("DTSTAMP:{}", now.format("%Y%m%dT%H%M%SZ"))));
    let mut stack = Vec::new();
    let mut lines = Vec::new();
    let mut changed = false;
    for line in unfold(&task.resource.data)?.lines() {
        if line == "END:VTODO" {
            if stack.as_slice() != ["VCALENDAR", "VTODO"] || changed {
                return Err(bad());
            }
            lines.extend(changes.values().flatten().cloned());
            changed = true;
        }
        let key = line.split([';', ':']).next().unwrap_or("");
        if stack.as_slice() != ["VCALENDAR", "VTODO"] || !changes.contains_key(key) {
            lines.push(line.to_owned());
        }
        if let Some(kind) = line.strip_prefix("BEGIN:") {
            stack.push(kind.to_owned());
        }
        if let Some(kind) = line.strip_prefix("END:")
            && stack.pop().as_deref() != Some(kind)
        {
            return Err(bad());
        }
    }
    if !changed || !stack.is_empty() {
        return Err(bad());
    }
    let data = render(lines);
    parse(vec![TaskResource { data: data.clone(), ..task.resource.clone() }], zone)?;
    Ok(data)
}
