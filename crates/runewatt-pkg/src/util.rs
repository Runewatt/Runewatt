use sha2::{Digest, Sha256};

/// `sha256:<hex>` digest of `bytes`.
pub fn sha256_digest(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

/// Minimal glob: `*` matches any run of characters (including none). No other
/// metacharacters. Used for entity-id, event-type and host patterns.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] != '*' && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Validate a relative archive path: `a/b/c.ext`, no `..`, no absolute paths,
/// no backslashes, no empty segments, conservative charset.
pub(crate) fn validate_rel_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > 255 {
        return Err(format!("bad path length: {path:?}"));
    }
    if path.starts_with('/') || path.contains('\\') || path.contains(':') {
        return Err(format!("path must be relative with '/' separators: {path:?}"));
    }
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(format!("path has an empty, '.' or '..' segment: {path:?}"));
        }
        if !seg.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | '+')) {
            return Err(format!("path has disallowed characters: {path:?}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match("*", "anything"));
        assert!(glob_match("sensor.*", "sensor.temp"));
        assert!(!glob_match("sensor.*", "switch.temp"));
        assert!(glob_match("*.example.com", "api.example.com"));
        assert!(!glob_match("*.example.com", "example.com"));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(glob_match("state_changed", "state_changed"));
    }

    #[test]
    fn paths() {
        assert!(validate_rel_path("plugin.wasm").is_ok());
        assert!(validate_rel_path("assets/icon.svg").is_ok());
        assert!(validate_rel_path("../etc/passwd").is_err());
        assert!(validate_rel_path("/abs").is_err());
        assert!(validate_rel_path("a//b").is_err());
        assert!(validate_rel_path("a\\b").is_err());
        assert!(validate_rel_path("C:x").is_err());
    }
}
