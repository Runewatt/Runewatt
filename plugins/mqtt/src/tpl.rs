//! A deliberately small subset of Jinja for MQTT value templates.
//!
//! Supported: `{{ value }}`, `{{ value_json.a.b }}`, `{{ value_json['a b'] }}`,
//! `{{ value_json.list[0] }}`, and filters `float`, `int`, `round(n)`,
//! `lower`, `upper`, `string`, `tojson`, `default(x)` / `d(x)`. Plain text around the
//! expressions is kept. Anything else returns `None`.

use runewatt_plugin_sdk::Value;

pub fn render(template: &str, payload: &str) -> Option<String> {
    let json: Option<Value> = runewatt_plugin_sdk::serde_json::from_str(payload).ok();
    let mut out = String::new();
    let mut rest = template;
    if rest.contains("{%") {
        return None;
    }
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let end = rest[start..].find("}}")? + start;
        out.push_str(&expr(rest[start + 2..end].trim(), payload, json.as_ref())?);
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    Some(out.trim().to_string())
}

fn expr(e: &str, payload: &str, json: Option<&Value>) -> Option<String> {
    let mut parts = e.split('|').map(str::trim);
    let head = parts.next()?;
    let mut v: Option<Value> = if head == "value" {
        Some(Value::String(payload.to_string()))
    } else if let Some(path) = head.strip_prefix("value_json") {
        lookup(json?, path)
    } else if let Ok(n) = head.parse::<f64>() {
        Some(Value::from(n))
    } else if head.len() >= 2
        && (head.starts_with('\'') && head.ends_with('\'') || head.starts_with('"') && head.ends_with('"'))
    {
        Some(Value::String(head[1..head.len() - 1].to_string()))
    } else {
        return None;
    };
    for f in parts {
        let (name, arg) = match f.split_once('(') {
            Some((n, a)) => (n.trim(), Some(a.trim_end_matches(')').trim().trim_matches(|c| c == '\'' || c == '"'))),
            None => (f, None),
        };
        v = match name {
            "default" | "d" => v
                .filter(|x| !x.is_null())
                .or_else(|| arg.map(|a| a.parse::<f64>().map(Value::from).unwrap_or(Value::String(a.into())))),
            "float" => Some(Value::from(num(v.as_ref()).unwrap_or(0.0))),
            "int" => Some(Value::from(num(v.as_ref()).unwrap_or(0.0).trunc() as i64)),
            "round" => {
                let p: i32 = arg.and_then(|a| a.parse().ok()).unwrap_or(0);
                let m = 10f64.powi(p);
                Some(Value::from((num(v.as_ref())? * m).round() / m))
            }
            "lower" => Some(Value::String(text(v.as_ref()?).to_lowercase())),
            "upper" => Some(Value::String(text(v.as_ref()?).to_uppercase())),
            "string" => Some(Value::String(text(v.as_ref()?))),
            "tojson" if arg.is_none() => Some(Value::String(v.as_ref()?.to_string())),
            _ => return None,
        };
    }
    Some(text(&v?))
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(*b as u8 as f64),
        _ => None,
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

fn lookup(root: &Value, mut path: &str) -> Option<Value> {
    let mut cur = root;
    while !path.is_empty() {
        if let Some(r) = path.strip_prefix('.') {
            let end = r.find(['.', '[']).unwrap_or(r.len());
            cur = cur.get(&r[..end])?;
            path = &r[end..];
        } else {
            let r = path.strip_prefix('[')?;
            let end = r.find(']')?;
            let key = r[..end].trim();
            cur = if let Ok(i) = key.parse::<usize>() {
                cur.get(i)?
            } else {
                cur.get(key.trim_matches(|c| c == '\'' || c == '"'))?
            };
            path = &r[end + 1..];
        }
    }
    Some(cur.clone())
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn subset() {
        let p = r#"{"temperature": 21.456, "contact": false, "a b": {"x": [5, 6]}, "state": "ON"}"#;
        assert_eq!(render("{{ value_json.temperature }}", p).unwrap(), "21.456");
        assert_eq!(render("{{ value_json.temperature | round(1) }}", p).unwrap(), "21.5");
        assert_eq!(render("{{ value_json.contact }}", p).unwrap(), "false");
        assert_eq!(render("{{ value_json['a b'].x[1] }}", p).unwrap(), "6");
        assert_eq!(render("{{ value_json.state | lower }}", p).unwrap(), "on");
        assert_eq!(render("{{ value_json.missing | default('n/a') }}", p).unwrap(), "n/a");
        assert_eq!(render("{{ value | int }}", "42.9").unwrap(), "42");
        assert_eq!(render("{{ value }}", "online").unwrap(), "online");
        assert!(render("{% if value_json.x %}1{% endif %}", p).is_none());
        assert!(render("{{ value_json.missing }}", p).is_none());
    }
}
