//! The bits of IPP (RFC 8010/8011) a status reader needs: building a Get-Printer-Attributes
//! request and reading the attributes out of the answer.
//!
//! A message is a version (2 bytes), an operation or status code (2), a request id (4), then
//! attribute groups. Each group starts with a delimiter tag (0x01 operation, 0x04 printer ...)
//! and ends at the next one; 0x03 ends the message. An attribute is a value tag, a name, and a
//! value; more values of the same attribute follow with an empty name. Collections
//! (0x34 ... 0x37) are skipped whole: nothing read here needs them.

use std::collections::BTreeMap;

pub const GET_PRINTER_ATTRIBUTES: u16 = 0x000B;

/// One attribute value.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Int(i32),
    Bool(bool),
    Text(String),
    /// A type not read here (dates, resolutions, ranges, octet strings ...).
    Other,
    /// `no-value`, `unknown` or `unsupported`.
    None,
}

impl Val {
    pub fn int(&self) -> Option<i32> {
        if let Val::Int(i) = self { Some(*i) } else { None }
    }
    pub fn text(&self) -> Option<&str> {
        if let Val::Text(s) = self { Some(s) } else { None }
    }
}

/// A decoded answer: its status code and every attribute outside a collection, by name.
#[derive(Debug, Default)]
pub struct Answer {
    pub status: u16,
    pub request_id: u32,
    pub attrs: BTreeMap<String, Vec<Val>>,
}

impl Answer {
    pub fn ok(&self) -> bool {
        self.status < 0x0100
    }
    pub fn first(&self, name: &str) -> Option<&Val> {
        self.attrs.get(name).and_then(|v| v.first())
    }
    pub fn text(&self, name: &str) -> Option<&str> {
        self.first(name).and_then(Val::text).map(str::trim).filter(|s| !s.is_empty())
    }
    pub fn int(&self, name: &str) -> Option<i32> {
        self.first(name).and_then(Val::int)
    }
    pub fn texts(&self, name: &str) -> Vec<&str> {
        self.attrs.get(name).map(|v| v.iter().map(|v| v.text().unwrap_or("")).collect()).unwrap_or_default()
    }
    /// Integer values, `None` where a value isn't an integer.
    pub fn ints(&self, name: &str) -> Vec<Option<i32>> {
        self.attrs.get(name).map(|v| v.iter().map(Val::int).collect()).unwrap_or_default()
    }
}

fn attr(out: &mut Vec<u8>, tag: u8, name: &str, value: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&(name.len() as u16).to_be_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&(value.len() as u16).to_be_bytes());
    out.extend_from_slice(value);
}

/// A Get-Printer-Attributes request for `uri` asking for `wanted`.
pub fn get_printer_attributes(id: u32, uri: &str, wanted: &[&str]) -> Vec<u8> {
    let mut out = vec![2, 0];
    out.extend_from_slice(&GET_PRINTER_ATTRIBUTES.to_be_bytes());
    out.extend_from_slice(&id.to_be_bytes());
    out.push(0x01);
    attr(&mut out, 0x47, "attributes-charset", b"utf-8");
    attr(&mut out, 0x48, "attributes-natural-language", b"en");
    attr(&mut out, 0x45, "printer-uri", uri.as_bytes());
    for (i, w) in wanted.iter().enumerate() {
        attr(&mut out, 0x44, if i == 0 { "requested-attributes" } else { "" }, w.as_bytes());
    }
    out.push(0x03);
    out
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("the answer is cut short")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
}

fn utf8(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn value(tag: u8, v: &[u8]) -> Val {
    match tag {
        0x10 | 0x12 | 0x13 => Val::None,
        0x21 | 0x23 if v.len() == 4 => Val::Int(i32::from_be_bytes([v[0], v[1], v[2], v[3]])),
        0x22 if v.len() == 1 => Val::Bool(v[0] != 0),
        // textWithLanguage / nameWithLanguage: a language, then the text, each with a length.
        0x35 | 0x36 => {
            let lang = v.get(..2).map(|l| u16::from_be_bytes([l[0], l[1]]) as usize).unwrap_or(usize::MAX);
            let text = v.get(2 + lang..).and_then(|r| {
                let n = u16::from_be_bytes([*r.first()?, *r.get(1)?]) as usize;
                r.get(2..2 + n)
            });
            text.map(|t| Val::Text(utf8(t))).unwrap_or(Val::Other)
        }
        0x41..=0x49 => Val::Text(utf8(v)),
        _ => Val::Other,
    }
}

/// Reads an IPP answer.
pub fn parse(b: &[u8]) -> Result<Answer, String> {
    let mut r = Reader { b, at: 0 };
    let major = r.u8()?;
    let _minor = r.u8()?;
    if major == 0 || major > 2 {
        return Err(format!("not an IPP answer (version {major})"));
    }
    let mut a = Answer { status: r.u16()?, request_id: r.u32()?, attrs: BTreeMap::new() };
    let mut depth = 0u32;
    let mut last = String::new();
    loop {
        let tag = r.u8()?;
        if tag == 0x03 {
            break;
        }
        if tag < 0x10 {
            // The start of another group.
            depth = 0;
            last.clear();
            continue;
        }
        let n = r.u16()? as usize;
        let name = utf8(r.take(n)?);
        let n = r.u16()? as usize;
        let v = r.take(n)?;
        match tag {
            0x34 => {
                if depth == 0 && !name.is_empty() {
                    last.clear();
                }
                depth += 1;
                continue;
            }
            0x37 => {
                depth = depth.saturating_sub(1);
                continue;
            }
            _ if depth > 0 => continue,
            _ => {}
        }
        if !name.is_empty() {
            last = name;
        }
        if last.is_empty() {
            continue;
        }
        a.attrs.entry(last.clone()).or_default().push(value(tag, v));
    }
    Ok(a)
}

/// What an IPP status code means, for a log line.
pub fn status_text(code: u16) -> String {
    match code {
        0x0400 => "the printer rejected the request".into(),
        0x0401 => "the printer refused: access is forbidden".into(),
        0x0402 => "the printer wants a user name and password".into(),
        0x0403 => "the printer refused: not authorized".into(),
        0x0406 => "no printer at that address (check the path)".into(),
        0x0500..=0x05FF => format!("the printer had an internal error (0x{code:04x})"),
        _ => format!("the printer answered status 0x{code:04x}"),
    }
}

/// `printer-state`: 3 idle, 4 processing, 5 stopped.
pub const STATES: &[&str] = &["idle", "printing", "stopped", "unknown"];

pub fn state(v: Option<i32>) -> &'static str {
    match v {
        Some(3) => "idle",
        Some(4) => "printing",
        Some(5) => "stopped",
        _ => "unknown",
    }
}

/// How serious a `printer-state-reasons` keyword is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    None,
    Report,
    Warning,
    Error,
}

/// RFC 8011 §5.4.12: a reason without a suffix counts as an error. `paused` is the printer
/// stopped on purpose, and shows in the state instead.
pub fn severity(reason: &str) -> Severity {
    let r = reason.trim();
    if r.is_empty() || r == "none" || r == "paused" || r == "moving-to-paused" {
        Severity::None
    } else if r.ends_with("-report") {
        Severity::Report
    } else if r.ends_with("-warning") {
        Severity::Warning
    } else {
        Severity::Error
    }
}

/// A reason in words: `media-empty-error` → `media empty`.
pub fn reason_words(reason: &str) -> String {
    let r = reason.trim();
    let r = ["-error", "-warning", "-report"].iter().fold(r, |r, s| r.strip_suffix(s).unwrap_or(r));
    r.replace('-', " ")
}

/// A marker level: `marker-levels` uses -1 for unavailable, -2 for unknown and -3 for "some
/// left" (RFC 3805 prtMarkerSuppliesLevel).
pub fn level(v: Option<i32>) -> Option<u8> {
    v.filter(|l| (0..=100).contains(l)).map(|l| l as u8)
}

/// `MFG:HP;MDL:OfficeJet Pro 9010;...` → the value for `key` (`MFG`, `MANUFACTURER`, `MDL`).
pub fn device_id(id: &str, keys: &[&str]) -> Option<String> {
    id.split(';').find_map(|kv| {
        let (k, v) = kv.split_once(':')?;
        keys.iter().any(|w| k.trim().eq_ignore_ascii_case(w)).then(|| v.trim().to_string()).filter(|v| !v.is_empty())
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Writes an answer the way a printer would.
    pub fn answer(status: u16, id: u32, attrs: &[(u8, &str, &[u8])]) -> Vec<u8> {
        let mut out = vec![2, 0];
        out.extend_from_slice(&status.to_be_bytes());
        out.extend_from_slice(&id.to_be_bytes());
        out.push(0x01);
        attr(&mut out, 0x47, "attributes-charset", b"utf-8");
        out.push(0x04);
        for (tag, name, v) in attrs {
            attr(&mut out, *tag, name, v);
        }
        out.push(0x03);
        out
    }

    #[test]
    fn builds_a_request() {
        let b = get_printer_attributes(7, "ipp://10.0.0.5:631/ipp/print", &["printer-state", "marker-levels"]);
        assert_eq!(&b[..8], &[2, 0, 0, 0x0B, 0, 0, 0, 7]);
        assert_eq!(b[8], 0x01);
        assert_eq!(*b.last().unwrap(), 0x03);
        // It reads back as the same attributes.
        let mut back = b.clone();
        back[2..4].copy_from_slice(&[0, 0]);
        let a = parse(&back).unwrap();
        assert_eq!(a.request_id, 7);
        assert_eq!(a.text("printer-uri"), Some("ipp://10.0.0.5:631/ipp/print"));
        assert_eq!(a.texts("requested-attributes"), vec!["printer-state", "marker-levels"]);
    }

    #[test]
    fn reads_values_and_skips_collections() {
        let mut lang_text = vec![0, 2];
        lang_text.extend_from_slice(b"en");
        lang_text.extend_from_slice(&[0, 5]);
        lang_text.extend_from_slice(b"Hello");
        let b = answer(
            0,
            9,
            &[
                (0x23, "printer-state", &3i32.to_be_bytes()),
                (0x44, "printer-state-reasons", b"toner-low-warning"),
                (0x44, "", b"media-empty-error"),
                // A collection with a nested member that has a name we'd otherwise keep.
                (0x34, "printer-input-tray-col", b""),
                (0x4A, "", b"marker-levels"),
                (0x21, "", &50i32.to_be_bytes()),
                (0x37, "", b""),
                (0x21, "marker-levels", &80i32.to_be_bytes()),
                (0x21, "", &(-3i32).to_be_bytes()),
                (0x35, "printer-info", &lang_text),
                (0x13, "printer-location", b""),
            ],
        );
        let a = parse(&b).unwrap();
        assert!(a.ok());
        assert_eq!(a.int("printer-state"), Some(3));
        assert_eq!(a.texts("printer-state-reasons"), vec!["toner-low-warning", "media-empty-error"]);
        assert_eq!(a.ints("marker-levels"), vec![Some(80), Some(-3)]);
        assert_eq!(a.text("printer-info"), Some("Hello"));
        assert_eq!(a.text("printer-location"), None);
        assert!(!a.attrs.contains_key("printer-input-tray-col"));
        assert!(parse(&b[..b.len() - 4]).is_err());
        assert!(parse(b"<html>").is_err());
    }

    #[test]
    fn words_for_states_and_reasons() {
        assert_eq!(state(Some(4)), "printing");
        assert_eq!(state(None), "unknown");
        assert_eq!(severity("none"), Severity::None);
        assert_eq!(severity("toner-low-warning"), Severity::Warning);
        assert_eq!(severity("media-jam"), Severity::Error);
        assert_eq!(severity("cover-open-error"), Severity::Error);
        assert_eq!(severity("paused"), Severity::None);
        assert_eq!(severity("other-report"), Severity::Report);
        assert_eq!(reason_words("media-empty-error"), "media empty");
        assert_eq!(level(Some(55)), Some(55));
        assert_eq!(level(Some(-3)), None);
        let id = "MFG:HP;MDL:OfficeJet Pro 9010 series;CMD:PCL,PJL;";
        assert_eq!(device_id(id, &["MANUFACTURER", "MFG"]).as_deref(), Some("HP"));
        assert_eq!(device_id(id, &["MDL"]).as_deref(), Some("OfficeJet Pro 9010 series"));
        assert_eq!(device_id(id, &["SN"]), None);
    }
}
