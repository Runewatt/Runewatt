//! The NUT network protocol (upsd, TCP 3493): one line per request, answers either one line
//! (`OK`, `ERR <reason>`, `VAR ...`) or a `BEGIN LIST ...` / `END LIST ...` block.
//! Words are separated by spaces; a word with spaces is in double quotes, with `\"` and `\\`
//! escaped inside.

/// The words of one line.
pub fn words(line: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let (mut quoted, mut escaped, mut started) = (false, false, false);
    for c in line.trim_end_matches(['\r', '\n']).chars() {
        if escaped {
            cur.push(c);
            escaped = false;
        } else if c == '\\' && quoted {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
            started = true;
        } else if c == ' ' && !quoted {
            if started {
                out.push(std::mem::take(&mut cur));
                started = false;
            }
        } else {
            cur.push(c);
            started = true;
        }
    }
    if started {
        out.push(cur);
    }
    out
}

/// A word to send: quoted when it needs to be.
pub fn quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\') {
        return s.to_string();
    }
    let mut q = String::from("\"");
    for c in s.chars().filter(|c| !c.is_control()) {
        if c == '"' || c == '\\' {
            q.push('\\');
        }
        q.push(c);
    }
    q.push('"');
    q
}

/// What upsd's `ERR` reasons mean, in words.
pub fn reason(code: &str) -> String {
    match code {
        "ACCESS-DENIED" => "the user name or password is wrong, or that user may not do this".into(),
        "UNKNOWN-UPS" => "the server has no UPS by that name".into(),
        "CMD-NOT-SUPPORTED" => "this UPS doesn't have that command".into(),
        "DATA-STALE" => "the server hasn't heard from this UPS lately".into(),
        "DRIVER-NOT-CONNECTED" => "the server's driver for this UPS isn't running".into(),
        "USERNAME-REQUIRED" | "PASSWORD-REQUIRED" => "this needs a user name and password".into(),
        "INVALID-USERNAME" | "INVALID-PASSWORD" => "the user name or password isn't accepted".into(),
        other => format!("the server said {}", other.to_ascii_lowercase().replace('-', " ")),
    }
}

/// `ups.status` flags in words: the one state a sensor shows, most pressing first.
pub fn status(flags: &[&str]) -> &'static str {
    let has = |f: &str| flags.contains(&f);
    if has("FSD") {
        "shutting_down"
    } else if has("OB") && has("LB") {
        "low_battery"
    } else if has("OB") {
        "on_battery"
    } else if has("OVER") {
        "overloaded"
    } else if has("BYPASS") {
        "bypass"
    } else if has("CAL") {
        "calibrating"
    } else if has("OFF") {
        "off"
    } else if has("OL") && has("CHRG") {
        "charging"
    } else if has("OL") {
        "online"
    } else {
        "unknown"
    }
}

/// The states [`status`] can give.
pub const STATES: [&str; 10] = [
    "online",
    "charging",
    "on_battery",
    "low_battery",
    "overloaded",
    "bypass",
    "calibrating",
    "off",
    "shutting_down",
    "unknown",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_quotes() {
        assert_eq!(words("VAR ups battery.charge \"100\"\n"), ["VAR", "ups", "battery.charge", "100"]);
        assert_eq!(words(r#"UPS rack "APC \"Smart\" 1500""#), ["UPS", "rack", r#"APC "Smart" 1500"#]);
        assert_eq!(words(r#"VAR ups ups.id """#), ["VAR", "ups", "ups.id", ""]);
        assert_eq!(words("  OK  "), ["OK"]);
        assert_eq!(quote("hunter2"), "hunter2");
        assert_eq!(quote(r#"a "b" \c"#), r#""a \"b\" \\c""#);
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote("x\ny"), "\"xy\"", "no line breaks get through");
        assert_eq!(words(&format!("PASSWORD {}", quote(r#"p "w""#))), ["PASSWORD", r#"p "w""#]);
    }

    #[test]
    fn status_flags() {
        assert_eq!(status(&["OL"]), "online");
        assert_eq!(status(&["OL", "CHRG"]), "charging");
        assert_eq!(status(&["OB", "DISCHRG"]), "on_battery");
        assert_eq!(status(&["OB", "LB"]), "low_battery");
        assert_eq!(status(&["OL", "LB", "FSD"]), "shutting_down");
        assert_eq!(status(&[]), "unknown");
        assert!(reason("ACCESS-DENIED").contains("password"));
        assert_eq!(reason("FOO-BAR"), "the server said foo bar");
    }
}
