//! RFC 5545 content lines and components, read leniently but within bounds. Only what a
//! calendar entity needs is kept: events, and the timezone definitions they refer to.

/// Largest feed read, the host's own response cap.
pub const MAX_FEED_BYTES: usize = 4 * 1024 * 1024;
/// Events one feed may hold; a larger feed is refused instead of read in part.
pub const MAX_EVENTS: usize = 20_000;
/// Timezone definitions one feed may hold.
pub const MAX_ZONES: usize = 256;
/// Nesting deeper than this is not a calendar.
const MAX_DEPTH: usize = 8;
/// One unfolded line longer than this is skipped (counted, not read in part).
const MAX_LINE: usize = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prop {
    pub name: String,
    /// Parameter names upper-cased, values with their quotes removed.
    pub params: Vec<(String, String)>,
    pub value: String,
}

impl Prop {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Component {
    pub props: Vec<Prop>,
    pub children: Vec<Component>,
}

impl Component {
    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> + 'a {
        self.props.iter().filter(move |p| p.name == name)
    }
}

/// What a feed holds, merged across every VCALENDAR in it.
#[derive(Debug, Default)]
pub struct Document {
    pub events: Vec<Component>,
    pub zones: Vec<Component>,
    /// Lines that weren't content lines, or were too long to keep.
    pub skipped_lines: usize,
}

/// Properties kept per component; everything else (alarms, attendees, attachments) is
/// dropped while reading, so a feed's size bounds the memory it takes.
fn kept(component: &str, prop: &str) -> bool {
    match component {
        "VEVENT" => matches!(
            prop,
            "UID"
                | "SUMMARY"
                | "DESCRIPTION"
                | "LOCATION"
                | "DTSTART"
                | "DTEND"
                | "DURATION"
                | "RRULE"
                | "RDATE"
                | "EXDATE"
                | "EXRULE"
                | "RECURRENCE-ID"
                | "STATUS"
                | "TRANSP"
        ),
        "VTIMEZONE" => prop == "TZID",
        "STANDARD" | "DAYLIGHT" => matches!(prop, "DTSTART" | "TZOFFSETFROM" | "TZOFFSETTO" | "RRULE" | "RDATE"),
        _ => false,
    }
}

/// Is this component (at this place) one we keep?
fn kept_component(parent: Option<&str>, name: &str) -> bool {
    matches!(
        (parent, name),
        (None, "VCALENDAR")
            | (Some("VCALENDAR"), "VEVENT" | "VTIMEZONE")
            | (Some("VTIMEZONE"), "STANDARD" | "DAYLIGHT")
    )
}

/// RFC 5545 section 3.1: lines end in CRLF (bare LF is accepted too) and a line starting
/// with a space or tab continues the previous one.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        match raw.as_bytes().first() {
            Some(b' ' | b'\t') if !lines.is_empty() => {
                let last = lines.last_mut().expect("checked");
                // Stop growing a line past the cap; it is skipped as a whole later.
                if last.len() <= MAX_LINE {
                    last.push_str(&raw[1..]);
                }
            }
            _ => lines.push(raw.to_owned()),
        }
    }
    lines
}

/// One content line: `NAME;PARAM=value;PARAM="quoted:value":VALUE`.
pub fn content_line(line: &str) -> Option<Prop> {
    let name_end = line.find([';', ':'])?;
    let name = &line[..name_end];
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let mut params = Vec::new();
    let mut rest = &line[name_end..];
    while let Some(after) = rest.strip_prefix(';') {
        let eq = after.find('=')?;
        let key = &after[..eq];
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        let mut value = String::new();
        let mut chars = after[eq + 1..].char_indices();
        let mut quoted = false;
        let mut end = None;
        for (i, c) in chars.by_ref() {
            match c {
                '"' => quoted = !quoted,
                ';' | ':' if !quoted => {
                    end = Some(i);
                    break;
                }
                c => value.push(c),
            }
        }
        let end = end? + eq + 1;
        params.push((key.to_ascii_uppercase(), value));
        rest = &after[end..];
    }
    let value = rest.strip_prefix(':')?;
    Some(Prop { name: name.to_ascii_uppercase(), params, value: value.to_owned() })
}

/// Parse a feed. Structural problems (no calendar, unbalanced components, too many events)
/// are errors; a line that isn't a content line is skipped and counted.
pub fn parse(text: &str) -> Result<Document, String> {
    if text.len() > MAX_FEED_BYTES {
        return Err("The calendar feed is larger than 4 MiB".into());
    }
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if !text.get(..15).is_some_and(|s| s.eq_ignore_ascii_case("BEGIN:VCALENDAR")) {
        return Err(not_calendar(text));
    }
    let mut doc = Document::default();
    // (name, kept?, component) for each open component.
    let mut stack: Vec<(String, bool, Component)> = Vec::new();
    let mut calendars = 0usize;
    for line in unfold(text) {
        if line.trim().is_empty() {
            continue;
        }
        if line.len() > MAX_LINE {
            doc.skipped_lines += 1;
            continue;
        }
        let Some(prop) = content_line(&line) else {
            doc.skipped_lines += 1;
            continue;
        };
        match prop.name.as_str() {
            "BEGIN" => {
                let name = prop.value.trim().to_ascii_uppercase();
                if stack.len() >= MAX_DEPTH {
                    return Err("The calendar feed nests components too deeply to be a calendar".into());
                }
                if stack.is_empty() && name != "VCALENDAR" {
                    return Err(malformed());
                }
                let parent_kept = stack.last().is_none_or(|(_, kept, _)| *kept);
                let keep = parent_kept && kept_component(stack.last().map(|(n, _, _)| n.as_str()), &name);
                if name == "VEVENT" && keep && doc.events.len() >= MAX_EVENTS {
                    return Err(format!(
                        "The calendar feed has more than {MAX_EVENTS} events. Use a feed with fewer events"
                    ));
                }
                if name == "VTIMEZONE" && keep && doc.zones.len() >= MAX_ZONES {
                    return Err("The calendar feed defines too many timezones".into());
                }
                stack.push((name, keep, Component::default()));
            }
            "END" => {
                let name = prop.value.trim().to_ascii_uppercase();
                let (open, keep, component) = stack.pop().ok_or_else(malformed)?;
                if open != name {
                    return Err(malformed());
                }
                if !keep {
                    continue;
                }
                match (stack.last_mut(), name.as_str()) {
                    (None, _) => calendars += 1,
                    (Some(_), "VEVENT") => doc.events.push(component),
                    (Some(_), "VTIMEZONE") => doc.zones.push(component),
                    (Some((_, _, parent)), _) => parent.children.push(component),
                }
            }
            _ => match stack.last_mut() {
                Some((name, true, component)) if kept(name, &prop.name) => component.props.push(prop),
                Some(_) => {}
                // Text after the last END:VCALENDAR; ignore it.
                None => {}
            },
        }
    }
    if !stack.is_empty() {
        return Err("The calendar feed ended early; it may have been cut off. Try again later".into());
    }
    if calendars == 0 {
        return Err(malformed());
    }
    Ok(doc)
}

fn malformed() -> String {
    "The calendar feed is not a valid iCalendar file".into()
}

fn not_calendar(text: &str) -> String {
    if text.starts_with('<') || text.get(..200).is_some_and(|s| s.to_ascii_lowercase().contains("<html")) {
        "The address returned a web page, not a calendar. Use the calendar's private address in iCal format".into()
    } else {
        "The address did not return an iCalendar file. Use the calendar's private address in iCal format".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_lines_keep_quoted_separators() {
        let p = content_line(r#"DTSTART;TZID="America/New_York";VALUE=DATE-TIME:20260101T090000"#).unwrap();
        assert_eq!(p.name, "DTSTART");
        assert_eq!(p.param("TZID"), Some("America/New_York"));
        assert_eq!(p.param("VALUE"), Some("DATE-TIME"));
        assert_eq!(p.value, "20260101T090000");
        let p = content_line(r#"attendee;cn="Doe; Jane: QA":mailto:j@example.com"#).unwrap();
        assert_eq!((p.name.as_str(), p.param("CN")), ("ATTENDEE", Some("Doe; Jane: QA")));
        assert_eq!(p.value, "mailto:j@example.com");
        assert_eq!(content_line("SUMMARY:a:b").unwrap().value, "a:b");
        for bad in ["no colon", ":value", "BAD NAME:x", "X;=1:y", "X;P:y", r#"X;P="open:y"#] {
            assert!(content_line(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn unfolding_joins_continuations_without_trimming() {
        let doc = parse(
            "\u{feff}BEGIN:VCALENDAR\nBEGIN:VEVENT\r\nSUMMARY:Long \r\n  title\r\nDESCRIPTION:a\r\n\tb\r\nEND:VEVENT\r\nEND:VCALENDAR",
        )
        .unwrap();
        let event = &doc.events[0];
        assert_eq!(event.prop("SUMMARY").unwrap().value, "Long  title");
        assert_eq!(event.prop("DESCRIPTION").unwrap().value, "ab");
    }

    #[test]
    fn unknown_components_are_skipped_and_structure_is_checked() {
        let doc = parse(
            "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Home\r\nBEGIN:VEVENT\r\nUID:1\r\nATTENDEE:mailto:x\r\nBEGIN:VALARM\r\nUID:alarm\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:X-THING\r\nBEGIN:VEVENT\r\nUID:hidden\r\nEND:VEVENT\r\nEND:X-THING\r\nnot a line\r\nEND:VCALENDAR\r\nBEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:2\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        )
        .unwrap();
        let uids: Vec<_> = doc.events.iter().map(|e| e.prop("UID").unwrap().value.as_str()).collect();
        assert_eq!(uids, ["1", "2"]);
        assert_eq!(doc.events[0].props.len(), 1, "attendees and alarms are dropped");
        assert_eq!(doc.skipped_lines, 1);
        for bad in [
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nEND:VCALENDAR\r\n",
            "BEGIN:VCALENDAR\r\nEND:VEVENT\r\n",
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n",
            "<html><body>Sign in</body></html>",
            "",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse("<!doctype html>").unwrap_err().contains("web page"));
        let deep = format!("BEGIN:VCALENDAR\r\n{}", "BEGIN:X\r\n".repeat(20));
        assert!(parse(&deep).unwrap_err().contains("deeply"));
    }

    #[test]
    fn event_count_and_size_are_bounded() {
        let mut feed = String::from("BEGIN:VCALENDAR\r\n");
        for i in 0..=MAX_EVENTS {
            feed.push_str(&format!("BEGIN:VEVENT\r\nUID:{i}\r\nEND:VEVENT\r\n"));
        }
        feed.push_str("END:VCALENDAR\r\n");
        assert!(parse(&feed).unwrap_err().contains("more than 20000 events"));
        let huge = format!("BEGIN:VCALENDAR\r\nX:{}\r\nEND:VCALENDAR", "a".repeat(MAX_FEED_BYTES));
        assert!(parse(&huge).unwrap_err().contains("4 MiB"));
        let long = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:x\r\nDESCRIPTION:{}\r\nEND:VEVENT\r\nEND:VCALENDAR",
            "a".repeat(MAX_LINE + 10)
        );
        let doc = parse(&long).unwrap();
        assert_eq!((doc.events[0].props.len(), doc.skipped_lines), (1, 1));
    }
}
