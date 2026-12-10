//! Unfolded Circle Remote Two and Remote 3, and the docks paired with them, as IR blasters.
//!
//! Each IR emitter the remote knows (`GET /api/ir/emitters`: its own, each dock's, an external
//! blaster's) becomes a blaster here, and codes go out with
//! `PUT /api/ir/emitters/{device_id}/send` and `{"code": "<Pronto>", "format": "PRONTO",
//! "repeat": n, "port_id": "..."}`. Signing in is HTTP basic auth as `web-configurator` with
//! the PIN the remote shows for its web configurator, or an API key as a bearer token.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;

const TIMEOUT: Duration = Duration::from_secs(5);
/// Most repeats the remote's send takes.
const MAX_REPEAT: u8 = 20;

/// One IR emitter on a remote.
#[derive(Debug, Clone, PartialEq)]
pub struct Emitter {
    pub device_id: String,
    pub name: String,
    /// `DOCK`, `INTERNAL`, `IR_BLASTER` or `OTHER`.
    pub kind: String,
    /// Port ids that aren't turned off.
    pub ports: Vec<String>,
}

impl Emitter {
    /// What to call it: the remote's own emitter has a generic name.
    pub fn title(&self) -> String {
        match self.kind.as_str() {
            "INTERNAL" if self.name.trim().is_empty() || self.name.eq_ignore_ascii_case("internal") => {
                "Unfolded Circle remote".into()
            }
            _ if self.name.trim().is_empty() => format!("Unfolded Circle {}", self.device_id),
            _ => self.name.trim().to_string(),
        }
    }

    pub fn model(&self) -> &'static str {
        match self.kind.as_str() {
            "DOCK" => "Dock",
            "INTERNAL" => "Remote",
            "IR_BLASTER" => "IR blaster",
            _ => "IR emitter",
        }
    }
}

/// `http://host/api` from what was typed: `192.168.1.70`, `remote3.local`, `http://x:8080/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let h = h.strip_suffix("/api").unwrap_or(h);
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (s.to_ascii_lowercase(), r)
        }
        Some(_) => return None,
        None => ("http".to_string(), h),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("{scheme}://{authority}/api"))
}

/// The `Authorization` header for a PIN (digits only: basic auth as `web-configurator`) or an
/// API key (bearer).
pub fn authorization(key: &str) -> String {
    let k = key.trim();
    if !k.is_empty() && k.len() <= 8 && k.chars().all(|c| c.is_ascii_digit()) {
        format!("Basic {}", runewatt_ir::base64_encode(format!("web-configurator:{k}").as_bytes()))
    } else {
        format!("Bearer {k}")
    }
}

/// Emitters from `GET /api/ir/emitters`: a list, or a page with the list in `items`.
pub fn parse_emitters(v: &Value) -> Vec<Emitter> {
    let list = v.as_array().or_else(|| v["items"].as_array());
    list.into_iter()
        .flatten()
        .filter(|e| e["active"].as_bool() != Some(false))
        .filter_map(|e| {
            let ports = e["ports"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["state"].as_str() != Some("DISABLED"))
                .filter_map(|p| p["port_id"].as_str().map(str::to_string))
                .collect();
            Some(Emitter {
                device_id: e["device_id"].as_str()?.to_string(),
                name: e["name"].as_str().unwrap_or_default().to_string(),
                kind: e["type"].as_str().unwrap_or("OTHER").to_string(),
                ports,
            })
        })
        .collect()
}

/// The body that sends one Pronto code `times` times (1 or more).
pub fn send_body(pronto: &str, times: u8, port: Option<&str>) -> Value {
    let mut b = json!({ "code": pronto, "format": "PRONTO", "repeat": times.max(1).saturating_sub(1).min(MAX_REPEAT) });
    if let Some(p) = port.filter(|p| !p.trim().is_empty()) {
        b["port_id"] = json!(p.trim());
    }
    b
}

fn send(r: Request, key: &str) -> Result<Response> {
    let r = r.header("Authorization", authorization(key)).timeout(TIMEOUT).send_lan(Trust::TrustOnFirstUse)?;
    if matches!(r.status, 401 | 403) {
        bail!(
            "the remote turned the PIN or API key down; use the web configurator PIN the remote shows, or a new API key"
        );
    }
    r.error_for_status()
}

/// The IR emitters of the remote at `base`.
pub fn emitters(base: &str, key: &str) -> Result<Vec<Emitter>> {
    let r = send(Request::get(format!("{base}/ir/emitters")).query("limit", "100"), key)
        .map_err(|e| Error::msg(format!("{base}: {e}")))?;
    Ok(parse_emitters(&r.json()?))
}

/// Sends a Pronto code through one emitter.
pub fn send_pronto(base: &str, key: &str, emitter: &str, pronto: &str, times: u8, port: Option<&str>) -> Result<()> {
    let body = send_body(pronto, times, port);
    send(Request::put(format!("{base}/ir/emitters/{emitter}/send")).json(&body)?, key)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.70").as_deref(), Some("http://192.168.1.70/api"));
        assert_eq!(base_url("http://remote3.local:8080/api/").as_deref(), Some("http://remote3.local:8080/api"));
        assert_eq!(base_url("ftp://x"), None);
    }

    #[test]
    fn pin_or_key() {
        assert_eq!(authorization("1234"), "Basic d2ViLWNvbmZpZ3VyYXRvcjoxMjM0");
        assert_eq!(authorization(" abc.def "), "Bearer abc.def");
    }

    #[test]
    fn reads_emitters() {
        let v = json!([
            { "device_id": "UC-DOCK-1", "type": "DOCK", "name": "Living room dock", "active": true,
              "ports": [ { "port_id": "1", "state": "ACTIVE" }, { "port_id": "2", "state": "DISABLED" }, { "port_id": "3", "state": "ACTIVE" } ] },
            { "device_id": "int", "type": "INTERNAL", "name": "Internal", "active": true, "ports": [] },
            { "device_id": "gone", "type": "DOCK", "name": "Old dock", "active": false, "ports": [] }
        ]);
        let e = parse_emitters(&v);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].ports, ["1", "3"]);
        assert_eq!(e[0].title(), "Living room dock");
        assert_eq!(e[1].title(), "Unfolded Circle remote");
        assert_eq!(parse_emitters(&json!({ "items": v })).len(), 2);
    }

    #[test]
    fn body() {
        assert_eq!(send_body("0000 006D", 1, None), json!({ "code": "0000 006D", "format": "PRONTO", "repeat": 0 }));
        assert_eq!(send_body("x", 40, Some("3"))["repeat"], 20);
        assert_eq!(send_body("x", 2, Some("3"))["port_id"], "3");
    }
}
