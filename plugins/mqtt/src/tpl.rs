//! Bounded MQTT templates, including Zigbee2MQTT presence guards.
//! Every branch is parsed before evaluation; templates cannot perform I/O.
use runewatt_plugin_sdk::{Value, serde_json};

const MAX_TEMPLATE: usize = 8192;
const MAX_OUTPUT: usize = 16384;
type Checked<T> = Result<T, &'static str>;

enum Node {
    Text(String),
    Expr(Expr),
    If(Condition, Vec<Node>, Vec<Node>),
}
enum Head {
    Input(String),
    Json(Vec<Key>),
    Literal(Value),
    Select(Box<Condition>, Box<Expr>, Box<Expr>),
    Object(Vec<(String, Expr)>),
    Clock(String, bool),
}
enum Key {
    Name(String),
    Index(usize),
}
struct Expr {
    head: Head,
    filters: Vec<(String, Option<Value>)>,
}
enum Condition {
    HasKey(String, Vec<Key>),
    Defined(Expr, bool),
    Truthy(Expr),
    Compare(Expr, Expr, bool),
}
struct Parser<'a> {
    rest: &'a str,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn section(&mut self, depth: usize) -> Checked<(Vec<Node>, Option<&'a str>)> {
        if depth > 8 {
            return Err("Template nesting exceeds 8 levels");
        }
        let mut out = Vec::new();
        while !self.rest.is_empty() {
            self.nodes += 1;
            if self.nodes > 256 {
                return Err("Template exceeds 256 parts");
            }
            let next = [self.rest.find("{{"), self.rest.find("{%"), self.rest.find("{#")].into_iter().flatten().min();
            let Some(start) = next else {
                out.push(Node::Text(self.rest.into()));
                self.rest = "";
                break;
            };
            if start > 0 {
                self.nodes += 1;
                if self.nodes > 256 {
                    return Err("Template exceeds 256 parts");
                }
                out.push(Node::Text(self.rest[..start].into()));
            }
            let expr = self.rest[start..].starts_with("{{");
            if self.rest[start..].starts_with("{#") {
                return Err("Template comments are not supported");
            }
            let close = if expr { "}}" } else { "%}" };
            let body = &self.rest[start + 2..];
            let end = outside(body, close).ok_or("Unclosed template expression or block")?;
            let body_text = body[..end].trim();
            self.rest = &body[end + 2..];
            if expr {
                out.push(Node::Expr(expression(body_text)?));
            } else if matches!(body_text, "else" | "endif") {
                return Ok((out, Some(body_text)));
            } else if let Some(cond) = body_text.strip_prefix("if ") {
                let cond = condition(cond.trim())?;
                let (yes, end) = self.section(depth + 1)?;
                let no = match end {
                    Some("else") => {
                        let (no, end) = self.section(depth + 1)?;
                        if end != Some("endif") {
                            return Err("Expected endif after else");
                        }
                        no
                    }
                    Some("endif") => Vec::new(),
                    _ => return Err("Missing endif"),
                };
                out.push(Node::If(cond, yes, no));
            } else {
                return Err("Only if, else and endif blocks are supported");
            }
        }
        Ok((out, None))
    }
}

fn compile(template: &str) -> Checked<Vec<Node>> {
    if template.len() > MAX_TEMPLATE {
        return Err("Template exceeds 8 KiB");
    }
    let (nodes, end) = Parser { rest: template, nodes: 0 }.section(0)?;
    if end.is_some() {
        return Err("Unexpected else or endif");
    }
    Ok(nodes)
}
pub fn check(template: &str) -> Checked<()> {
    compile(template).map(|_| ())
}
pub fn render(template: &str, payload: &str) -> Option<String> {
    render_input(template, payload, "value")
}
pub fn render_input(template: &str, payload: &str, input: &str) -> Option<String> {
    render_message(template, payload, input).filter(|(_, emitted)| *emitted).map(|(s, _)| s)
}
pub fn render_message(template: &str, payload: &str, input: &str) -> Option<(String, bool)> {
    render_with(template, payload, input, &Value::Null, "")
}
pub fn render_variables(template: &str, payload: &str, variables: &Value) -> Option<String> {
    render_with(template, payload, "value", variables, "").filter(|(_, emitted)| *emitted).map(|(s, _)| s)
}
pub fn render_message_variables(template: &str, payload: &str, variables: &Value) -> Option<(String, bool)> {
    render_with(template, payload, "value", variables, "")
}
pub fn render_sensor_message(template: &str, payload: &str, variables: &Value) -> Option<(String, bool)> {
    render_with(template, payload, "value", variables, "None")
}
fn render_with(
    template: &str,
    payload: &str,
    input: &str,
    variables: &Value,
    null_text: &str,
) -> Option<(String, bool)> {
    if payload.len() > 65536 {
        return None;
    }
    let nodes = compile(template).ok()?;
    let json = serde_json::from_str(payload).ok();
    let mut out = String::new();
    let emitted = render_nodes(&nodes, payload, input, &json, variables, &mut out, null_text)?;
    Some((out.trim().into(), emitted))
}
fn render_nodes(
    nodes: &[Node],
    payload: &str,
    input: &str,
    json: &Option<Value>,
    variables: &Value,
    out: &mut String,
    null_text: &str,
) -> Option<bool> {
    let mut emitted = false;
    for node in nodes {
        let value = match node {
            Node::Text(t) if t.trim().is_empty() => {
                if out.len().saturating_add(t.len()) > MAX_OUTPUT {
                    return None;
                }
                out.push_str(t);
                continue;
            }
            Node::Text(t) => t.clone(),
            Node::Expr(e) => {
                let value = e.eval(payload, input, json, variables)?;
                if value.is_null() { null_text.into() } else { text(&value) }
            }
            Node::If(c, yes, no) => {
                let yes_branch = c.eval(payload, input, json, variables)?;
                emitted |=
                    render_nodes(if yes_branch { yes } else { no }, payload, input, json, variables, out, null_text)?;
                continue;
            }
        };
        emitted = true;
        if out.len().saturating_add(value.len()) > MAX_OUTPUT {
            return None;
        }
        out.push_str(&value);
    }
    Some(emitted)
}
impl Condition {
    fn eval(&self, payload: &str, input: &str, json: &Option<Value>, variables: &Value) -> Option<bool> {
        Some(match self {
            Self::HasKey(key, path) => lookup(json.as_ref(), path)?.as_object()?.contains_key(key),
            Self::Defined(e, positive) => e.eval(payload, input, json, variables).is_some() == *positive,
            Self::Truthy(e) => e.eval(payload, input, json, variables).as_ref().is_some_and(truthy),
            Self::Compare(a, b, equal) => {
                let a = a.eval(payload, input, json, variables)?;
                let b = b.eval(payload, input, json, variables)?;
                let same = if a.is_number() && b.is_number() { numbers_equal(&a, &b) } else { a == b };
                same == *equal
            }
        })
    }
}
fn numbers_equal(a: &Value, b: &Value) -> bool {
    if let (Some(a), Some(b)) = (a.as_i64(), b.as_i64()) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (a.as_u64(), b.as_u64()) {
        return a == b;
    }
    let (integer, float) = if a.is_f64() {
        (b, a.as_f64().unwrap())
    } else if b.is_f64() {
        (a, b.as_f64().unwrap())
    } else {
        return false;
    };
    if integer.is_f64() {
        return integer.as_f64() == Some(float);
    }
    if float.fract() != 0.0 {
        return false;
    }
    if let Some(n) = integer.as_i64() {
        float >= i64::MIN as f64 && float < -(i64::MIN as f64) && float as i64 == n
    } else if let Some(n) = integer.as_u64() {
        float >= 0.0 && float < u64::MAX as f64 && float as u64 == n
    } else {
        false
    }
}
fn budget(depth: usize, nodes: &mut usize) -> Checked<()> {
    *nodes += 1;
    if depth > 8 || *nodes > 256 {
        return Err("Expression exceeds 8 levels or 256 parts");
    }
    Ok(())
}
fn condition(src: &str) -> Checked<Condition> {
    condition_at(src, 0, &mut 0)
}
fn condition_at(src: &str, depth: usize, nodes: &mut usize) -> Checked<Condition> {
    budget(depth, nodes)?;
    if src.starts_with(['\'', '"']) {
        let (key, rest) = quoted(src)?;
        if let Some(object) = rest.trim_start().strip_prefix("in ") {
            let Some(path) = object.trim().strip_prefix("value_json") else {
                return Err("Presence guards require a JSON object");
            };
            return Ok(Condition::HasKey(key, parse_path(path)?));
        }
    }
    for (op, equal) in [("==", true), ("!=", false)] {
        if let Some(i) = outside(src, op) {
            return Ok(Condition::Compare(
                expression_at(src[..i].trim(), depth + 1, nodes)?,
                expression_at(src[i + op.len()..].trim(), depth + 1, nodes)?,
                equal,
            ));
        }
    }
    if let Some(e) = src.strip_suffix(" is defined") {
        return Ok(Condition::Defined(expression_at(e.trim(), depth + 1, nodes)?, true));
    }
    if let Some(e) = src.strip_suffix(" is not defined") {
        return Ok(Condition::Defined(expression_at(e.trim(), depth + 1, nodes)?, false));
    }
    Ok(Condition::Truthy(expression_at(src, depth + 1, nodes)?))
}
fn expression(src: &str) -> Checked<Expr> {
    expression_at(src, 0, &mut 0)
}
fn expression_at(src: &str, depth: usize, nodes: &mut usize) -> Checked<Expr> {
    budget(depth, nodes)?;
    if let Some(i) = outside(src, " if ") {
        let rest = &src[i + 4..];
        let end = outside(rest, " else ").ok_or("Conditional expressions require else")?;
        return Ok(Expr {
            head: Head::Select(
                Box::new(condition_at(rest[..end].trim(), depth + 1, nodes)?),
                Box::new(expression_at(src[..i].trim(), depth + 1, nodes)?),
                Box::new(expression_at(rest[end + 6..].trim(), depth + 1, nodes)?),
            ),
            filters: vec![],
        });
    }
    let mut parts = Vec::new();
    let mut rest = src;
    while let Some(i) = outside(rest, "|") {
        parts.push(rest[..i].trim());
        rest = &rest[i + 1..];
    }
    parts.push(rest.trim());
    if parts.len() > 17 {
        return Err("Template expression exceeds 16 filters");
    }
    let head = match parts[0] {
        "value" | "position" | "red" | "green" | "blue" | "white" | "cold_white" | "warm_white" | "hue" | "sat"
        | "x" | "y" | "tilt_position" | "position_open" | "position_closed" | "tilt_min" | "tilt_max" | "entity_id"
        | "code" | "action" | "state" | "tone" | "duration" | "volume_level" | "timings" | "modulation"
        | "repeat_count" | "brightness" | "color_temp" | "effect" | "flash" | "transition" => {
            Head::Input(parts[0].into())
        }
        s if s.starts_with("value_json") => Head::Json(parse_path(&s[10..])?),
        s if s.starts_with('{') => {
            let mut rest = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')).ok_or("Unclosed object")?.trim();
            let mut entries = Vec::new();
            while !rest.is_empty() {
                if entries.len() >= 32 {
                    return Err("Object exceeds 32 entries");
                }
                let end = outside(rest, ",").unwrap_or(rest.len());
                let entry = rest[..end].trim();
                let split = outside(entry, ":").ok_or("Object entries require a key and value")?;
                let key = literal(entry[..split].trim())?.as_str().ok_or("Object keys must be strings")?.to_string();
                if entries.iter().any(|(k, _)| k == &key) {
                    return Err("Duplicate object key");
                }
                entries.push((key, expression_at(entry[split + 1..].trim(), depth + 1, nodes)?));
                rest = if end < rest.len() { rest[end + 1..].trim() } else { "" };
            }
            Head::Object(entries)
        }
        s if s.starts_with("now().strftime(") || s.starts_with("utcnow().strftime(") => {
            let utc = s.starts_with("utcnow()");
            let arg = s
                .split_once('(')
                .unwrap()
                .1
                .strip_prefix(").strftime(")
                .and_then(|s| s.strip_suffix(')'))
                .ok_or("Invalid clock format expression")?;
            let format = literal(arg.trim())?.as_str().ok_or("Clock format must be a string")?.to_string();
            if format.len() > 128
                || chrono::format::StrftimeItems::new(&format).any(|i| matches!(i, chrono::format::Item::Error))
            {
                return Err("Invalid or oversized clock format");
            }
            // Some strftime directives are accepted for parsing only. Reject them
            // before a message arrives rather than letting formatting panic.
            let mut probe = String::new();
            let epoch = chrono::DateTime::from_timestamp(0, 0).unwrap();
            if std::fmt::write(&mut probe, format_args!("{}", epoch.format(&format))).is_err() {
                return Err("Unsupported clock format directive");
            }
            Head::Clock(format, utc)
        }
        s => Head::Literal(literal(s)?),
    };
    let mut filters = Vec::new();
    for filter in &parts[1..] {
        let (name, arg) = match filter.split_once('(') {
            Some((name, arg)) => {
                let arg = arg.strip_suffix(')').ok_or("Unclosed filter arguments")?.trim();
                (name.trim(), Some(literal(arg)?))
            }
            None => (*filter, None),
        };
        match name {
            "lower" | "upper" | "string" | "tojson" | "to_json" if arg.is_none() => {}
            "join" if arg.as_ref().is_none_or(Value::is_string) => {}
            "default" | "d" if arg.is_some() => {}
            "float" | "int" if arg.as_ref().is_none_or(|a| num(a).is_some()) => {}
            "round" if arg.as_ref().is_none_or(|a| a.as_i64().is_some_and(|p| (-8..=8).contains(&p))) => {}
            _ => return Err("Unsupported filter or filter arguments"),
        }
        filters.push((name.into(), arg));
    }
    Ok(Expr { head, filters })
}
impl Expr {
    fn eval(&self, payload: &str, input: &str, json: &Option<Value>, variables: &Value) -> Option<Value> {
        let mut v = match &self.head {
            Head::Input(name) => variables
                .get(name)
                .cloned()
                .or_else(|| (name == input || name == "value").then(|| Value::String(payload.into()))),
            Head::Json(path) => lookup(json.as_ref(), path).cloned(),
            Head::Literal(v) => Some(v.clone()),
            Head::Select(c, yes, no) => {
                if c.eval(payload, input, json, variables)? { yes } else { no }.eval(payload, input, json, variables)
            }
            Head::Object(entries) => {
                let mut map = serde_json::Map::new();
                let mut size = 2;
                for (key, expr) in entries {
                    let value = expr.eval(payload, input, json, variables)?;
                    size += key.len() * 6 + value.to_string().len() + 4;
                    if size > MAX_OUTPUT {
                        return None;
                    }
                    map.insert(key.clone(), value);
                }
                Some(Value::Object(map))
            }
            Head::Clock(format, utc) => {
                let now = chrono::DateTime::from_timestamp_millis(
                    i64::try_from(runewatt_plugin_sdk::timers::now_ms()).ok()?,
                )?;
                let zone = if *utc {
                    chrono_tz::UTC
                } else {
                    runewatt_plugin_sdk::locale::current().time_zone.parse::<chrono_tz::Tz>().ok()?
                };
                let mut rendered = String::new();
                std::fmt::write(&mut rendered, format_args!("{}", now.with_timezone(&zone).format(format))).ok()?;
                Some(Value::String(rendered))
            }
        };
        for (name, arg) in &self.filters {
            v = match name.as_str() {
                "default" | "d" => v.filter(|v| !v.is_null()).or_else(|| arg.clone()),
                "int" => Some(Value::from(v.as_ref().and_then(integer).or_else(|| arg.as_ref().and_then(integer))?)),
                "float" => {
                    let n = v.as_ref().and_then(num).or_else(|| arg.as_ref().and_then(num))?;
                    Some(Value::from(n))
                }
                "round" => {
                    let scale = 10_f64.powi(arg.as_ref().and_then(Value::as_i64).unwrap_or(0) as i32);
                    let n = (num(v.as_ref()?)? * scale).round() / scale;
                    if !n.is_finite() {
                        return None;
                    }
                    Some(Value::from(n))
                }
                "lower" => Some(Value::String(text(v.as_ref()?).to_lowercase())),
                "upper" => Some(Value::String(text(v.as_ref()?).to_uppercase())),
                "string" => Some(Value::String(text(v.as_ref()?))),
                "tojson" | "to_json" => Some(Value::String(v.as_ref()?.to_string())),
                "join" => {
                    let items = v.as_ref()?.as_array()?;
                    let separator = arg.as_ref().and_then(Value::as_str).unwrap_or("");
                    let mut joined = String::new();
                    for (i, item) in items.iter().enumerate() {
                        if item.is_array() || item.is_object() {
                            return None;
                        }
                        let part = text(item);
                        let sep = if i == 0 { "" } else { separator };
                        if joined.len() + sep.len() + part.len() > MAX_OUTPUT {
                            return None;
                        }
                        joined.push_str(sep);
                        joined.push_str(&part);
                    }
                    Some(Value::String(joined))
                }
                _ => return None,
            };
        }
        v
    }
}
fn num(v: &Value) -> Option<f64> {
    let n = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse().ok()?,
        Value::Bool(b) => *b as u8 as f64,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

fn integer(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_i64().or_else(|| v.as_str()?.parse().ok()) {
        return Some(n);
    }
    let n = num(v)?.trunc();
    (n >= i64::MIN as f64 && n < -(i64::MIN as f64)).then_some(n as i64)
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}
pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        Value::Null => String::new(),
        other => other.to_string(),
    }
}
fn literal(src: &str) -> Checked<Value> {
    if src.starts_with(['\'', '"']) {
        let (s, rest) = quoted(src)?;
        if !rest.is_empty() {
            return Err("Unexpected text after a quoted value");
        }
        return Ok(Value::String(s));
    }
    match src {
        "true" | "True" => Ok(Value::Bool(true)),
        "false" | "False" => Ok(Value::Bool(false)),
        "none" | "None" => Ok(Value::Null),
        _ => {
            let n: f64 = src.parse().map_err(|_| "Unsupported expression or variable")?;
            if !n.is_finite() {
                return Err("Numbers must be finite");
            }
            Ok(src.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::from(n)))
        }
    }
}
fn quoted(src: &str) -> Checked<(String, &str)> {
    let quote = src.chars().next().ok_or("Expected a quoted string")?;
    if !matches!(quote, '\'' | '"') {
        return Err("Expected a quoted string");
    }
    let mut chars = src[1..].char_indices();
    let mut out = String::new();
    while let Some((i, ch)) = chars.next() {
        if ch == quote {
            return Ok((out, &src[i + 2..]));
        }
        if ch == '\\' {
            let (_, escaped) = chars.next().ok_or("Unclosed string escape")?;
            out.push(match escaped {
                '\\' | '\'' | '"' => escaped,
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                _ => return Err("Unsupported string escape"),
            });
        } else {
            out.push(ch);
        }
    }
    Err("Unclosed quoted string")
}
/// Find a delimiter outside strings and nested expressions/objects.
fn outside(src: &str, delimiter: &str) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    let mut groups = Vec::new();
    for (i, ch) in src.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
        } else if matches!(ch, '\'' | '"') {
            quote = Some(ch);
        } else if groups.is_empty() && src[i..].starts_with(delimiter) {
            return Some(i);
        } else if matches!(ch, '(' | '[' | '{') {
            groups.push(ch);
        } else if matches!(ch, ')' | ']' | '}') {
            let expected = match ch {
                ')' => '(',
                ']' => '[',
                _ => '{',
            };
            if groups.pop() != Some(expected) {
                return None;
            }
        }
    }
    None
}
fn parse_path(mut path: &str) -> Checked<Vec<Key>> {
    let mut out = Vec::new();
    while !path.is_empty() {
        if out.len() >= 32 {
            return Err("JSON path exceeds 32 levels");
        }
        if let Some(rest) = path.strip_prefix('.') {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
            let key = &rest[..end];
            if key.is_empty() || key.starts_with(|c: char| c.is_ascii_digit()) {
                return Err("Invalid JSON field name");
            }
            out.push(Key::Name(key.into()));
            path = &rest[end..];
        } else if let Some(rest) = path.strip_prefix('[') {
            let rest = rest.trim_start();
            if rest.starts_with(['\'', '"']) {
                let (key, rest) = quoted(rest)?;
                path = rest.trim_start().strip_prefix(']').ok_or("Unclosed JSON key")?;
                out.push(Key::Name(key));
            } else {
                let (index, rest) = rest.split_once(']').ok_or("Unclosed JSON index")?;
                out.push(Key::Index(index.trim().parse().map_err(|_| "JSON indices must be nonnegative integers")?));
                path = rest;
            }
        } else {
            return Err("Unsupported JSON path operation");
        }
    }
    Ok(out)
}
fn lookup<'a>(mut value: Option<&'a Value>, path: &[Key]) -> Option<&'a Value> {
    for key in path {
        value = match key {
            Key::Name(k) => value?.get(k),
            Key::Index(i) => value?.get(*i),
        };
    }
    value
}
/// Diagnostics omit payload/template contents and have a fixed size bound.
pub fn issues(config: &Value) -> Value {
    let mut issues = serde_json::Map::new();
    if let Some(config) = config.as_object() {
        for (key, value) in config {
            if key.ends_with("template") {
                let reason = value.as_str().ok_or("Template must be text").and_then(check);
                if let Err(reason) = reason {
                    issues.insert(key.chars().take(80).collect(), Value::from(reason));
                }
            }
            if issues.len() >= 16 {
                break;
            }
        }
    }
    for (i, entry) in config["availability"].as_array().into_iter().flatten().enumerate() {
        if issues.len() >= 16 {
            break;
        }
        if let Some(t) = entry.get("value_template")
            && let Err(reason) = t.as_str().ok_or("Template must be text").and_then(check)
        {
            issues.insert(format!("availability[{i}].value_template"), Value::from(reason));
        }
    }
    Value::Object(issues)
}
