//! Home Assistant's YAML files (`automations.yaml`, `scripts.yaml`, `scenes.yaml`) as JSON, read
//! the way HA reads them: YAML 1.1's booleans (`yes`, `no`, `on`, `off`), anchors, aliases and
//! `<<` merges. HA's own tags (`!secret`, `!include`, `!env_var`, `!input`, ...) can't be followed
//! from here, so each tagged value becomes `{"!secret": "name"}`, which [`tags`] finds so the
//! importer can say what it left out rather than bring over a wrong value.
//!
//! Dates and times stay strings, as HA's validation turns them back into strings anyway.

use serde_json::{Map, Number, Value};
use std::collections::{BTreeSet, HashMap};
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser, Tag};
use yaml_rust2::scanner::{Marker, TScalarStyle};

/// A YAML file larger than this isn't read.
pub const MAX_BYTES: u64 = 16 << 20;
/// Values in one file, counting each alias's copy (so a few aliases can't make billions). A long
/// string counts once per [`SCALAR_BYTES`], so aliases of one can't make terabytes either (v0.4
/// review): at most about 128 MiB of text in all.
const MAX_NODES: usize = 2_000_000;
/// The bytes of a string that count as one value.
const SCALAR_BYTES: usize = 64;
/// Nesting deeper than this isn't a real configuration.
const MAX_DEPTH: usize = 200;

const CORE: &str = "tag:yaml.org,2002:";

/// The first document in `text`, as JSON (`null` for an empty file).
pub fn parse(text: &str) -> Result<Value, String> {
    let mut b = Builder::default();
    Parser::new_from_str(text).load(&mut b, false).map_err(|e| e.to_string())?;
    if let Some(e) = b.error {
        return Err(e);
    }
    Ok(b.root.unwrap_or(Value::Null))
}

/// The HA tags used anywhere in `v` (`!secret`, `!include`), each once.
pub fn tags(v: &Value) -> Vec<String> {
    fn walk(v: &Value, out: &mut BTreeSet<String>) {
        match v {
            Value::Object(m) => {
                if m.len() == 1
                    && let Some(k) = m.keys().next().filter(|k| k.starts_with('!'))
                {
                    out.insert(k.clone());
                }
                m.values().for_each(|x| walk(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    walk(v, &mut out);
    out.into_iter().collect()
}

enum Frame {
    Seq {
        items: Vec<Value>,
        anchor: usize,
        tag: Option<Tag>,
        start: usize,
    },
    Map {
        map: Map<String, Value>,
        key: Option<String>,
        merges: Vec<Value>,
        anchor: usize,
        tag: Option<Tag>,
        start: usize,
    },
}

#[derive(Default)]
struct Builder {
    stack: Vec<Frame>,
    root: Option<Value>,
    /// Anchored values, with how many values each holds.
    anchors: HashMap<usize, (Value, usize)>,
    nodes: usize,
    error: Option<String>,
}

impl Builder {
    fn fail(&mut self, mark: Marker, msg: &str) {
        if self.error.is_none() {
            self.error = Some(format!("{msg} at line {} column {}", mark.line(), mark.col() + 1));
        }
    }

    fn count(&mut self, n: usize, mark: Marker) -> bool {
        self.nodes = self.nodes.saturating_add(n);
        if self.nodes > MAX_NODES {
            self.fail(mark, "too many values (aliases expanding too far?)");
            return false;
        }
        true
    }

    /// A finished value: into its parent, or the document.
    fn put(&mut self, v: Value, anchor: usize, size: usize, mark: Marker) {
        if anchor > 0 {
            self.anchors.insert(anchor, (v.clone(), size));
        }
        match self.stack.last_mut() {
            None => {
                if self.root.is_none() {
                    self.root = Some(v);
                }
            }
            Some(Frame::Seq { items, .. }) => items.push(v),
            Some(Frame::Map { map, key, merges, .. }) => match key.take() {
                None => match v {
                    Value::String(s) => *key = Some(s),
                    Value::Null => *key = Some(String::new()),
                    Value::Bool(_) | Value::Number(_) => *key = Some(v.to_string()),
                    _ => self.fail(mark, "a key is a plain value, not a list or a mapping"),
                },
                Some(k) if k == "<<" => merges.push(v),
                Some(k) => {
                    map.insert(k, v);
                }
            },
        }
    }

    /// Whether the next scalar is a mapping's key (kept as written: `on: x` has the key "on").
    fn at_key(&self) -> bool {
        matches!(self.stack.last(), Some(Frame::Map { key: None, .. }))
    }
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, ev: Event, mark: Marker) {
        if self.error.is_some() || (self.root.is_some() && self.stack.is_empty()) {
            return;
        }
        match ev {
            Event::Scalar(text, style, anchor, tag) => {
                let weight = 1 + text.len() / SCALAR_BYTES;
                if !self.count(weight, mark) {
                    return;
                }
                let v = if self.at_key() && tag.is_none() { Value::String(text) } else { scalar(text, style, tag) };
                self.put(v, anchor, weight, mark);
            }
            Event::Alias(id) => match self.anchors.get(&id).cloned() {
                Some((v, size)) => {
                    if self.count(size, mark) {
                        self.put(v, 0, size, mark);
                    }
                }
                None => self.fail(mark, "an alias to an anchor that isn't defined"),
            },
            Event::SequenceStart(anchor, tag) | Event::MappingStart(anchor, tag) if self.stack.len() >= MAX_DEPTH => {
                let _ = (anchor, tag);
                self.fail(mark, "nested too deeply");
            }
            Event::SequenceStart(anchor, tag) => {
                if self.count(1, mark) {
                    let start = self.nodes;
                    self.stack.push(Frame::Seq { items: Vec::new(), anchor, tag, start });
                }
            }
            Event::MappingStart(anchor, tag) => {
                if self.count(1, mark) {
                    let start = self.nodes;
                    self.stack.push(Frame::Map { map: Map::new(), key: None, merges: Vec::new(), anchor, tag, start });
                }
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let Some(frame) = self.stack.pop() else { return };
                let (v, anchor, tag, start) = match frame {
                    Frame::Seq { items, anchor, tag, start } => (Value::Array(items), anchor, tag, start),
                    Frame::Map { mut map, merges, anchor, tag, start, .. } => {
                        // `<<: *base` (or a list of them): keys written here win, then earlier merges.
                        for m in merges {
                            let list = match m {
                                Value::Array(a) => a,
                                other => vec![other],
                            };
                            for part in list {
                                match part {
                                    Value::Object(p) => {
                                        for (k, x) in p {
                                            map.entry(k).or_insert(x);
                                        }
                                    }
                                    _ => return self.fail(mark, "<< merges mappings only"),
                                }
                            }
                        }
                        (Value::Object(map), anchor, tag, start)
                    }
                };
                let size = self.nodes - start + 1;
                self.put(wrap(v, tag), anchor, size, mark);
            }
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentStart | Event::DocumentEnd => {}
        }
    }
}

/// A value under a tag that isn't one of YAML's own: `{"!secret": value}`.
fn wrap(v: Value, tag: Option<Tag>) -> Value {
    match tag {
        Some(t) if t.handle != CORE => {
            let mut m = Map::new();
            m.insert(format!("{}{}", t.handle, t.suffix), v);
            Value::Object(m)
        }
        _ => v,
    }
}

fn scalar(text: String, style: TScalarStyle, tag: Option<Tag>) -> Value {
    match &tag {
        Some(t) if t.handle == CORE => {
            return match t.suffix.as_str() {
                "str" => Value::String(text),
                "null" => Value::Null,
                "bool" => boolean(&text).map_or(Value::String(text), Value::Bool),
                "int" => int(&text).map_or(Value::String(text), Value::Number),
                "float" => float(&text).or_else(|| int(&text)).map_or(Value::String(text), Value::Number),
                _ => Value::String(text),
            };
        }
        Some(_) => return wrap(Value::String(text), tag),
        None => {}
    }
    if style != TScalarStyle::Plain {
        return Value::String(text);
    }
    if matches!(text.as_str(), "" | "~" | "null" | "Null" | "NULL") {
        return Value::Null;
    }
    if let Some(b) = boolean(&text) {
        return Value::Bool(b);
    }
    if let Some(n) = int(&text).or_else(|| float(&text)) {
        return Value::Number(n);
    }
    Value::String(text)
}

/// YAML 1.1's booleans, as HA's loader (PyYAML) reads them.
fn boolean(s: &str) -> Option<bool> {
    match s {
        "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => Some(true),
        "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => Some(false),
        _ => None,
    }
}

/// `42`, `-7`, `1_000`, `0x1F`. A leading zero (`0755`) stays a string: zero-padded codes are
/// what that usually is, though YAML 1.1 calls it octal.
fn int(s: &str) -> Option<Number> {
    let (neg, body) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let digits: String = body.chars().filter(|c| *c != '_').collect();
    let n = if let Some(hex) = digits.strip_prefix("0x") {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        i64::from_str_radix(hex, 16).ok()?
    } else {
        if digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || (digits.len() > 1 && digits.starts_with('0'))
        {
            return None;
        }
        digits.parse::<i64>().ok()?
    };
    Some(Number::from(if neg { -n } else { n }))
}

/// `1.5`, `-.5`, `6.02e+23` (a dot is needed, as in YAML 1.1). Infinity and NaN stay strings.
fn float(s: &str) -> Option<Number> {
    let body = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (mantissa, exp) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let (whole, frac) = mantissa.split_once('.')?;
    let ok = |p: &str| p.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    if !ok(whole) || !ok(frac) || (whole.is_empty() && frac.is_empty()) || whole.starts_with('_') {
        return None;
    }
    if let Some(e) = exp {
        let digits = e.strip_prefix(['-', '+'])?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    let f: f64 = s.replace('_', "").parse().ok()?;
    Number::from_f64(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_what_home_assistant_writes() {
        let v = parse(
            "- id: '1700000000000'\n  alias: Wake up\n  triggers:\n  - trigger: time\n    at: 07:30:00\n  actions:\n  - action: light.turn_on\n    target:\n      entity_id: light.bedroom\n    data:\n      brightness_pct: 40\n      transition: 2.5\n  mode: single\n",
        )
        .unwrap();
        assert_eq!(
            v,
            json!([{"id": "1700000000000", "alias": "Wake up", "triggers": [{"trigger": "time", "at": "07:30:00"}],
                "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.bedroom"}, "data": {"brightness_pct": 40, "transition": 2.5}}],
                "mode": "single"}])
        );
        assert_eq!(parse("").unwrap(), Value::Null);
        assert_eq!(parse("[]").unwrap(), json!([]));
    }

    #[test]
    fn scalars_as_yaml_1_1() {
        let v = parse("a: on\nb: 'on'\nc: No\nd: ~\ne: 0x1F\nf: 1_000\ng: 0755\nh: -.5\ni: 1e3\nj: .inf\nk: 2024-01-01\nl: !!str 12\nm: |\n  two\n  lines\n").unwrap();
        assert_eq!(
            v,
            json!({"a": true, "b": "on", "c": false, "d": null, "e": 31, "f": 1000, "g": "0755", "h": -0.5, "i": "1e3",
                "j": ".inf", "k": "2024-01-01", "l": "12", "m": "two\nlines\n"})
        );
        // Keys stay as written.
        assert_eq!(parse("on: 1\n1: x\n").unwrap(), json!({"on": 1, "1": "x"}));
    }

    #[test]
    fn anchors_aliases_and_merges() {
        let v = parse("base: &b\n  mode: single\n  max: 3\none:\n  <<: *b\n  max: 5\ntwo: *b\n").unwrap();
        assert_eq!(v["one"], json!({"mode": "single", "max": 5}));
        assert_eq!(v["two"], json!({"mode": "single", "max": 3}));
        let v = parse("a: &a {x: 1}\nb: &b {x: 2, y: 2}\nc:\n  <<: [*a, *b]\n").unwrap();
        assert_eq!(v["c"], json!({"x": 1, "y": 2}));
        assert!(parse("a: *nope\n").is_err());
    }

    #[test]
    fn home_assistant_tags_are_kept_to_be_found() {
        let v = parse("password: !secret alarm_code\nmore: !include more.yaml\nlist: !include_dir_list dir\n").unwrap();
        assert_eq!(v["password"], json!({"!secret": "alarm_code"}));
        assert_eq!(tags(&v), ["!include", "!include_dir_list", "!secret"]);
        assert!(tags(&json!({"a": [{"b": 1}]})).is_empty());
    }

    /// A real file cut short at every byte, and with each character swapped for YAML's special
    /// ones: always a value or an error, never a panic.
    #[test]
    fn damaged_files_never_panic() {
        let good = "- id: '1'\n  alias: \"Wake up\"\n  triggers: &t\n  - trigger: time\n    at: 07:30:00\n  actions:\n  - action: light.turn_on\n    data: {brightness: 40, rgb: [1, 2, 3]}\n    target: *t\n  description: |\n    multi\n    line\n- <<: {a: 1}\n  b: !secret x\n";
        assert!(parse(good).is_ok());
        let mut runs = 0;
        for cut in 0..=good.len() {
            if good.is_char_boundary(cut) {
                let _ = parse(&good[..cut]);
                runs += 1;
            }
        }
        for (i, _) in good.char_indices() {
            for swap in
                ['[', ']', '{', '}', ':', '-', '&', '*', '!', '|', '>', '"', '\'', '#', '\t', '?', ',', '%', '@', '`']
            {
                let mut s = good.to_owned();
                s.replace_range(i..i + 1, &swap.to_string());
                let _ = parse(&s);
                runs += 1;
            }
        }
        assert!(runs > 4000, "{runs}");
    }

    #[test]
    fn hostile_files_fail_cleanly() {
        // Each level doubles the last: billions of values if expanded.
        let mut s = String::from("a0: &a0 [x, x]\n");
        for i in 1..40 {
            s.push_str(&format!("a{i}: &a{i} [*a{}, *a{}]\n", i - 1, i - 1));
        }
        assert!(parse(&s).unwrap_err().contains("too many values"));
        // One long string, aliased: each copy counts its length.
        let mut s = format!(
            "a: &big \"{}\"
b: [",
            "x".repeat(1 << 20)
        );
        s.push_str(&vec!["*big"; 200].join(", "));
        s.push_str(
            "]
",
        );
        assert!(parse(&s).unwrap_err().contains("too many values"));
        let fine = format!(
            "a: &big \"{}\"
b: [*big, *big]
",
            "x".repeat(1 << 20)
        );
        assert!(parse(&fine).is_ok());
        let deep = "[".repeat(5000) + &"]".repeat(5000);
        assert!(parse(&deep).is_err());
        assert!(parse("a: [1, 2\n").is_err());
        assert!(parse("? [a]\n: b\n").unwrap_err().contains("plain value"));
    }
}
