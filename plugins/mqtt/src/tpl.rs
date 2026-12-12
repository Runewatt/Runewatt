//! Bounded MQTT templates, including Zigbee2MQTT presence guards.
//! Every branch is parsed before evaluation; templates cannot perform I/O.
use runewatt_plugin_sdk::{Value, serde_json};
use std::{cmp::Ordering, collections::BTreeSet};

const MAX_TEMPLATE: usize = 8192;
const MAX_OUTPUT: usize = 16384;
type Checked<T> = Result<T, &'static str>;

enum Node {
    Text(String),
    Expr(Expr),
    If(Condition, Vec<Node>, Vec<Node>),
    Set(String, Expr),
}
enum Head {
    Input(String),
    Json(Vec<Key>),
    Literal(Value),
    Select(Box<Condition>, Box<Expr>, Box<Expr>),
    Object(Vec<(String, Expr)>),
    Clock(String, bool),
    Local(String, Vec<Key>),
    Group(Box<Expr>),
    Array(Vec<Expr>),
    Arithmetic(char, Box<Expr>, Box<Expr>),
    Signed(bool, Box<Expr>),
}
enum Key {
    Name(String),
    Index(usize),
}
struct Expr {
    head: Head,
    filters: Vec<(String, Vec<Value>)>,
}
enum Condition {
    HasKey(String, Vec<Key>),
    Defined(Expr, bool),
    Truthy(Expr),
    Compare(Expr, Expr, String),
    And(Box<Condition>, Box<Condition>),
    Or(Box<Condition>, Box<Condition>),
    Not(Box<Condition>),
}
struct Parser<'a> {
    rest: &'a str,
    nodes: usize,
    locals: BTreeSet<String>,
}

struct Context<'a> {
    payload: &'a str,
    input: &'a str,
    json: Option<Value>,
    variables: &'a Value,
    locals: serde_json::Map<String, Value>,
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
                out.push(Node::Expr(expression_at(body_text, 0, &mut 0, &self.locals)?));
            } else if matches!(body_text, "else" | "endif") {
                return Ok((out, Some(body_text)));
            } else if let Some(cond) = body_text.strip_prefix("if ") {
                let cond = condition_at(cond.trim(), 0, &mut 0, &self.locals)?;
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
            } else if let Some(assignment) = body_text.strip_prefix("set ") {
                let (name, value) = assignment.split_once('=').ok_or("Assignments require a name and value")?;
                let name = name.trim();
                if !identifier(name)
                    || builtin(name)
                    || matches!(
                        name,
                        "now"
                            | "utcnow"
                            | "value_json"
                            | "true"
                            | "false"
                            | "none"
                            | "True"
                            | "False"
                            | "None"
                            | "and"
                            | "or"
                            | "not"
                            | "if"
                            | "else"
                    )
                {
                    return Err("Assignments require a local variable name");
                }
                let value = expression_at(value.trim(), 0, &mut 0, &self.locals)?;
                self.locals.insert(name.into());
                if self.locals.len() > 32 {
                    return Err("Template exceeds 32 local variables");
                }
                out.push(Node::Set(name.into(), value));
            } else {
                return Err("Only set, if, else and endif blocks are supported");
            }
        }
        Ok((out, None))
    }
}

fn compile(template: &str) -> Checked<Vec<Node>> {
    if template.len() > MAX_TEMPLATE {
        return Err("Template exceeds 8 KiB");
    }
    let (nodes, end) = Parser { rest: template, nodes: 0, locals: BTreeSet::new() }.section(0)?;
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
    let mut context =
        Context { payload, input, json: serde_json::from_str(payload).ok(), variables, locals: serde_json::Map::new() };
    let mut out = String::new();
    let emitted = render_nodes(&nodes, &mut context, &mut out, null_text)?;
    Some((out.trim().into(), emitted))
}
fn render_nodes(nodes: &[Node], context: &mut Context<'_>, out: &mut String, null_text: &str) -> Option<bool> {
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
                let value = e.eval(context)?;
                if value.is_null() { null_text.into() } else { text(&value) }
            }
            Node::If(c, yes, no) => {
                let yes_branch = c.eval(context)?;
                emitted |= render_nodes(if yes_branch { yes } else { no }, context, out, null_text)?;
                continue;
            }
            Node::Set(name, expression) => {
                let value = expression.eval(context)?;
                let size = name.len()
                    + value.to_string().len()
                    + context
                        .locals
                        .iter()
                        .filter(|(key, _)| *key != name)
                        .map(|(key, value)| key.len() + value.to_string().len())
                        .sum::<usize>();
                if size > 65536 {
                    return None;
                }
                context.locals.insert(name.clone(), value);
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
    fn eval(&self, context: &Context<'_>) -> Option<bool> {
        Some(match self {
            Self::HasKey(key, path) => lookup(context.json.as_ref(), path)?.as_object()?.contains_key(key),
            Self::Defined(e, positive) => e.eval(context).is_some() == *positive,
            Self::Truthy(e) => e.eval(context).as_ref().is_some_and(truthy),
            Self::And(a, b) => a.eval(context)? && b.eval(context)?,
            Self::Or(a, b) => a.eval(context)? || b.eval(context)?,
            Self::Not(c) => !c.eval(context)?,
            Self::Compare(a, b, op) => {
                let a = a.eval(context)?;
                let b = b.eval(context)?;
                let same = if a.is_number() && b.is_number() { numbers_equal(&a, &b) } else { a == b };
                match op.as_str() {
                    "==" => same,
                    "!=" => !same,
                    ">" => numeric_order(&a, &b)? == Ordering::Greater,
                    "<" => numeric_order(&a, &b)? == Ordering::Less,
                    ">=" => numeric_order(&a, &b)? != Ordering::Less,
                    "<=" => numeric_order(&a, &b)? != Ordering::Greater,
                    _ => return None,
                }
            }
        })
    }
}
fn numbers_equal(a: &Value, b: &Value) -> bool {
    numeric_order(a, b) == Some(Ordering::Equal)
}
fn builtin(name: &str) -> bool {
    matches!(
        name,
        "value"
            | "position"
            | "red"
            | "green"
            | "blue"
            | "white"
            | "cold_white"
            | "warm_white"
            | "hue"
            | "sat"
            | "x"
            | "y"
            | "tilt_position"
            | "position_open"
            | "position_closed"
            | "tilt_min"
            | "tilt_max"
            | "entity_id"
            | "code"
            | "action"
            | "state"
            | "tone"
            | "duration"
            | "volume_level"
            | "timings"
            | "modulation"
            | "repeat_count"
            | "brightness"
            | "color_temp"
            | "effect"
            | "flash"
            | "transition"
    )
}
fn budget(depth: usize, nodes: &mut usize) -> Checked<()> {
    *nodes += 1;
    if depth > 8 || *nodes > 256 {
        return Err("Expression exceeds 8 levels or 256 parts");
    }
    Ok(())
}
fn condition_at(src: &str, depth: usize, nodes: &mut usize, locals: &BTreeSet<String>) -> Checked<Condition> {
    budget(depth, nodes)?;
    if let Some(inner) = grouped(src) {
        return condition_at(inner.trim(), depth + 1, nodes, locals);
    }
    for (op, and) in [(" or ", false), (" and ", true)] {
        if let Some(i) = outside(src, op) {
            let a = Box::new(condition_at(src[..i].trim(), depth + 1, nodes, locals)?);
            let b = Box::new(condition_at(src[i + op.len()..].trim(), depth + 1, nodes, locals)?);
            return Ok(if and { Condition::And(a, b) } else { Condition::Or(a, b) });
        }
    }
    if let Some(rest) = src.strip_prefix("not ").or_else(|| src.strip_prefix("not").filter(|r| r.starts_with('('))) {
        return Ok(Condition::Not(Box::new(condition_at(rest.trim(), depth + 1, nodes, locals)?)));
    }
    if src.starts_with(['\'', '"']) {
        let (key, rest) = quoted(src)?;
        if let Some(object) = rest.trim_start().strip_prefix("in ") {
            let Some(path) = object.trim().strip_prefix("value_json") else {
                return Err("Presence guards require a JSON object");
            };
            return Ok(Condition::HasKey(key, parse_path(path)?));
        }
    }
    for op in ["==", "!=", ">=", "<=", ">", "<"] {
        if let Some(i) = outside(src, op) {
            return Ok(Condition::Compare(
                expression_at(src[..i].trim(), depth + 1, nodes, locals)?,
                expression_at(src[i + op.len()..].trim(), depth + 1, nodes, locals)?,
                op.into(),
            ));
        }
    }
    if let Some(e) = src.strip_suffix(" is defined") {
        return Ok(Condition::Defined(expression_at(e.trim(), depth + 1, nodes, locals)?, true));
    }
    if let Some(e) = src.strip_suffix(" is not defined") {
        return Ok(Condition::Defined(expression_at(e.trim(), depth + 1, nodes, locals)?, false));
    }
    Ok(Condition::Truthy(expression_at(src, depth + 1, nodes, locals)?))
}
fn expression_at(src: &str, depth: usize, nodes: &mut usize, locals: &BTreeSet<String>) -> Checked<Expr> {
    budget(depth, nodes)?;
    if let Some(i) = outside(src, " if ") {
        let rest = &src[i + 4..];
        let end = outside(rest, " else ").ok_or("Conditional expressions require else")?;
        return Ok(Expr {
            head: Head::Select(
                Box::new(condition_at(rest[..end].trim(), depth + 1, nodes, locals)?),
                Box::new(expression_at(src[..i].trim(), depth + 1, nodes, locals)?),
                Box::new(expression_at(rest[end + 6..].trim(), depth + 1, nodes, locals)?),
            ),
            filters: vec![],
        });
    }
    for ops in ["+-", "*/%"] {
        if let Some((i, op)) = arithmetic_operator(src, ops) {
            let a = expression_at(src[..i].trim(), depth + 1, nodes, locals)?;
            let b = expression_at(src[i + 1..].trim(), depth + 1, nodes, locals)?;
            for operand in [&a, &b] {
                if let Head::Literal(value) = &operand.head
                    && arithmetic('+', value, &Value::from(0)).is_none()
                {
                    return Err("Arithmetic operands must be numeric");
                }
            }
            return Ok(Expr { head: Head::Arithmetic(op, Box::new(a), Box::new(b)), filters: vec![] });
        }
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
        s if grouped(s).is_some() => {
            Head::Group(Box::new(expression_at(grouped(s).unwrap().trim(), depth + 1, nodes, locals)?))
        }
        s if s.starts_with('-') => {
            Head::Signed(true, Box::new(expression_at(s[1..].trim(), depth + 1, nodes, locals)?))
        }
        s if s.starts_with('+') => {
            Head::Signed(false, Box::new(expression_at(s[1..].trim(), depth + 1, nodes, locals)?))
        }
        s if builtin(s) => Head::Input(s.into()),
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
                entries.push((key, expression_at(entry[split + 1..].trim(), depth + 1, nodes, locals)?));
                rest = if end < rest.len() { rest[end + 1..].trim() } else { "" };
            }
            Head::Object(entries)
        }
        s if s.starts_with('[') => {
            let mut rest = s.strip_prefix('[').and_then(|s| s.strip_suffix(']')).ok_or("Unclosed array")?.trim();
            let mut entries = Vec::new();
            while !rest.is_empty() {
                if entries.len() >= 32 {
                    return Err("Array exceeds 32 entries");
                }
                let end = outside(rest, ",").unwrap_or(rest.len());
                entries.push(expression_at(rest[..end].trim(), depth + 1, nodes, locals)?);
                rest = if end < rest.len() { rest[end + 1..].trim() } else { "" };
            }
            Head::Array(entries)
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
        s => {
            let end = s.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(s.len());
            if locals.contains(&s[..end]) {
                Head::Local(s[..end].into(), parse_path(&s[end..])?)
            } else {
                Head::Literal(literal(s)?)
            }
        }
    };
    let mut filters = Vec::new();
    for filter in &parts[1..] {
        let (name, arg) = match filter.split_once('(') {
            Some((name, arg)) => {
                let arg = arg.strip_suffix(')').ok_or("Unclosed filter arguments")?.trim();
                let args = match outside(arg, ",") {
                    Some(i) => vec![literal(arg[..i].trim())?, literal(arg[i + 1..].trim())?],
                    None => vec![literal(arg)?],
                };
                (name.trim(), args)
            }
            None => (*filter, vec![]),
        };
        match name {
            "lower" | "upper" | "string" | "tojson" | "to_json" | "min" | "max" if arg.is_empty() => {}
            "join" if arg.len() <= 1 && arg.first().is_none_or(Value::is_string) => {}
            "default" | "d" if arg.len() == 1 || (arg.len() == 2 && arg[1].is_boolean()) => {}
            "float" | "int" if arg.len() <= 1 && arg.first().is_none_or(|a| num(a).is_some()) => {}
            "round"
                if arg.len() <= 1 && arg.first().is_none_or(|a| a.as_i64().is_some_and(|p| (-8..=8).contains(&p))) => {}
            _ => return Err("Unsupported filter or filter arguments"),
        }
        filters.push((name.into(), arg));
    }
    Ok(Expr { head, filters })
}
impl Expr {
    fn eval(&self, context: &Context<'_>) -> Option<Value> {
        let mut v =
            match &self.head {
                Head::Input(name) => context.variables.get(name).cloned().or_else(|| {
                    (name == context.input || name == "value").then(|| Value::String(context.payload.into()))
                }),
                Head::Json(path) => lookup(context.json.as_ref(), path).cloned(),
                Head::Literal(v) => Some(v.clone()),
                Head::Local(name, path) => lookup(context.locals.get(name), path).cloned(),
                Head::Group(e) => e.eval(context),
                Head::Signed(negative, e) => {
                    arithmetic(if *negative { '-' } else { '+' }, &Value::from(0), &e.eval(context)?)
                }
                Head::Arithmetic(op, a, b) => arithmetic(*op, &a.eval(context)?, &b.eval(context)?),
                Head::Array(entries) => {
                    let mut out = Vec::new();
                    let mut size = 2;
                    for e in entries {
                        let v = e.eval(context)?;
                        size += v.to_string().len() + 1;
                        if size > MAX_OUTPUT {
                            return None;
                        }
                        out.push(v);
                    }
                    Some(Value::Array(out))
                }
                Head::Select(c, yes, no) => if c.eval(context)? { yes } else { no }.eval(context),
                Head::Object(entries) => {
                    let mut map = serde_json::Map::new();
                    let mut size = 2;
                    for (key, expr) in entries {
                        let value = expr.eval(context)?;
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
                "default" | "d" => v
                    .filter(|v| !v.is_null() && (arg.get(1) != Some(&Value::Bool(true)) || truthy(v)))
                    .or_else(|| arg.first().cloned()),
                "int" => Some(Value::from(v.as_ref().and_then(integer).or_else(|| arg.first().and_then(integer))?)),
                "float" => {
                    let n = v.as_ref().and_then(num).or_else(|| arg.first().and_then(num))?;
                    Some(Value::from(n))
                }
                "round" => {
                    let scale = 10_f64.powi(arg.first().and_then(Value::as_i64).unwrap_or(0) as i32);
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
                    let separator = arg.first().and_then(Value::as_str).unwrap_or("");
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
                "min" | "max" => {
                    let items = v.as_ref()?.as_array()?;
                    if items.is_empty() || items.len() > 32 {
                        return None;
                    }
                    let mut selected = &items[0];
                    numeric_order(selected, selected)?;
                    for item in &items[1..] {
                        let order = numeric_order(item, selected)?;
                        if order == (if name == "min" { Ordering::Less } else { Ordering::Greater }) {
                            selected = item;
                        }
                    }
                    Some(selected.clone())
                }
                _ => return None,
            };
        }
        v
    }
}
fn identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with("__")
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}
fn grouped(src: &str) -> Option<&str> {
    let rest = src.strip_prefix('(')?;
    (outside(rest, ")")? == rest.len() - 1).then(|| &rest[..rest.len() - 1])
}
/// Last top-level operator gives left associativity. Signs on operands and scientific
/// notation are not binary operators; quoted strings and nested groups are skipped.
fn arithmetic_operator(src: &str, operators: &str) -> Option<(usize, char)> {
    let mut found = None;
    for op in operators.chars() {
        let mut start = 0;
        while let Some(at) = outside(&src[start..], &op.to_string()) {
            let i = start + at;
            let prefix = src[..i].trim_end();
            let previous = prefix.chars().next_back();
            let unary = previous.is_none_or(|c| "+-*/%|<>=!,:(".contains(c));
            let exponent = if prefix.ends_with(['e', 'E']) {
                let number =
                    prefix[..prefix.len() - 1].rsplit(|c: char| !c.is_ascii_digit() && c != '.').next().unwrap_or("");
                let before = &prefix[..prefix.len() - 1 - number.len()];
                !before.chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                    && number.parse::<f64>().is_ok()
            } else {
                false
            };
            if !(matches!(op, '+' | '-') && (unary || exponent)) && found.is_none_or(|(last, _)| i > last) {
                found = Some((i, op));
            }
            start = i + 1;
        }
    }
    found
}
fn wide_integer(v: &Value) -> Option<i128> {
    v.as_i64().map(i128::from).or_else(|| v.as_u64().map(i128::from))
}
fn numeric_order(a: &Value, b: &Value) -> Option<Ordering> {
    if !a.is_number() || !b.is_number() {
        return None;
    }
    match (wide_integer(a), wide_integer(b)) {
        (Some(a), Some(b)) => Some(a.cmp(&b)),
        (Some(a), None) => {
            let b = b.as_f64()?;
            if b < i64::MIN as f64 {
                return Some(Ordering::Greater);
            }
            if b >= u64::MAX as f64 {
                return Some(Ordering::Less);
            }
            match a.cmp(&(b.trunc() as i128)) {
                Ordering::Equal => 0.0_f64.partial_cmp(&b.fract()),
                other => Some(other),
            }
        }
        (None, Some(_)) => numeric_order(b, a).map(Ordering::reverse),
        (None, None) => a.as_f64()?.partial_cmp(&b.as_f64()?),
    }
}
fn arithmetic(op: char, a: &Value, b: &Value) -> Option<Value> {
    fn number(v: &Value) -> Option<Value> {
        match v {
            Value::Number(_) => Some(v.clone()),
            Value::String(s) => literal(s.trim()).ok().filter(Value::is_number),
            _ => None,
        }
    }
    let (a, b) = (number(a)?, number(b)?);
    if op != '/'
        && let (Some(a), Some(b)) = (wide_integer(&a), wide_integer(&b))
    {
        let n = match op {
            '+' => a.checked_add(b)?,
            '-' => a.checked_sub(b)?,
            '*' => a.checked_mul(b)?,
            '%' => {
                let rem = a.checked_rem(b)?;
                if rem != 0 && (rem < 0) != (b < 0) { rem.checked_add(b)? } else { rem }
            }
            _ => return None,
        };
        return i64::try_from(n).map(Value::from).or_else(|_| u64::try_from(n).map(Value::from)).ok();
    }
    let (a, b) = (a.as_f64()?, b.as_f64()?);
    let n = match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        '/' => a / b,
        '%' => {
            let rem = a % b;
            if rem != 0.0 && (rem < 0.0) != (b < 0.0) { rem + b } else { rem }
        }
        _ => return None,
    };
    n.is_finite().then(|| Value::from(n))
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
            Ok(src
                .parse::<i64>()
                .map(Value::from)
                .or_else(|_| src.parse::<u64>().map(Value::from))
                .unwrap_or_else(|_| Value::from(n)))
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
