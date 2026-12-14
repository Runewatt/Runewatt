//! The Gotify message API as data: settings, the JSON for one message and what the answer
//! means. No host calls here, so it all runs in native unit tests.
//! Reference: the Gotify REST API (POST /message, GET /health).
use runewatt_plugin_sdk::serde_json::{Map, Value, json};

pub const MESSAGE_MAX: usize = 4096;
pub const TITLE_MAX: usize = 200;
pub const PRIORITY_MAX: u64 = 10;
const TOKEN_MAX: usize = 128;
const SERVER_MAX: usize = 2048;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The server's base URL, always ending in `/`.
    pub server: String,
    pub local: bool,
    pub token: String,
}

/// Gotify generates tokens from letters, digits, `.`, `-` and `_`.
pub fn token_ok(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= TOKEN_MAX
        && token.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn settings(config: &Value) -> Result<Settings, String> {
    let server = config.get("server").and_then(Value::as_str).unwrap_or("").trim();
    let local = config.get("local").and_then(Value::as_bool).unwrap_or(false);
    if server.is_empty() {
        return Err("Enter your Gotify server URL, such as https://gotify.example.com".into());
    }
    if server.len() > SERVER_MAX || server.chars().any(char::is_control) {
        return Err("Enter a server URL without control characters".into());
    }
    let mut url =
        url::Url::parse(server).map_err(|_| "Enter your Gotify server URL, such as https://gotify.example.com")?;
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https" || (local && url.scheme() == "http"))
    {
        return Err(
            "Use an HTTPS server URL without credentials, query or fragment. Local servers also support HTTP".into()
        );
    }
    let path = format!("{}/", url.path().trim_end_matches('/'));
    url.set_path(&path);
    let token = config.get("app_token").and_then(Value::as_str).unwrap_or("").trim();
    if !token_ok(token) {
        return Err("Enter the token of a Gotify application (letters, numbers, dots, dashes or underscores)".into());
    }
    Ok(Settings { server: url.into(), local, token: token.into() })
}

/// The JSON body for one message. Priority is left out unless given, so the application's
/// default priority on the server applies.
pub fn message(data: &Value) -> Result<Value, String> {
    let data: &Map<String, Value> = data.as_object().ok_or("Enter a message")?;
    if let Some(k) = data.keys().find(|k| !matches!(k.as_str(), "message" | "title" | "priority")) {
        return Err(format!("Unknown notification field {k:?}"));
    }
    let message = data
        .get("message")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= MESSAGE_MAX)
        .ok_or_else(|| format!("Enter a message of at most {MESSAGE_MAX} UTF-8 bytes"))?;
    let mut body = json!({"message": message});
    match data.get("title") {
        None => {}
        Some(Value::String(s)) if s.chars().count() <= TITLE_MAX => {
            if !s.trim().is_empty() {
                body["title"] = json!(s.trim());
            }
        }
        _ => return Err(format!("Title must be text of at most {TITLE_MAX} characters")),
    }
    match data.get("priority") {
        None => {}
        Some(p) => match p.as_u64().filter(|p| *p <= PRIORITY_MAX) {
            Some(p) => body["priority"] = json!(p),
            None => return Err(format!("Priority must be a whole number from 0 to {PRIORITY_MAX}")),
        },
    }
    Ok(body)
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// Settings or message fields the server refused: fix them before trying again.
    Rejected(String),
    /// The server didn't confirm; the message may or may not have been stored.
    Unconfirmed(String),
}

fn parse(body: &[u8]) -> Value {
    if body.len() > 64 * 1024 {
        return Value::Null;
    }
    runewatt_plugin_sdk::serde_json::from_slice(body).unwrap_or(Value::Null)
}

/// A send's answer: the id the server gave the stored message. The server's own error text
/// is never repeated.
pub fn sent(status: u16, body: &[u8]) -> Result<u64, Failure> {
    if status == 200 {
        return parse(body)["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(|| Failure::Unconfirmed("Gotify did not confirm the message; delivery is unconfirmed".into()));
    }
    let hint = match status {
        401 | 403 => {
            "Check the application token. It must be an application's token (they start with A), not a client's (C)"
        }
        400 => "The server refused the message fields",
        404 => "Check the server URL, including any base path",
        413 => "The server refused the message size",
        429 => "Rate limited; try again later",
        300..=399 => "Use the server's final URL; redirects are not followed",
        500..=599 => "The server is having trouble; delivery is unconfirmed",
        _ => "Check the server URL and token",
    };
    let text = format!("Gotify refused the notification (HTTP {status}). {hint}");
    if matches!(status, 400 | 401 | 403 | 404 | 413) {
        Err(Failure::Rejected(text))
    } else {
        Err(Failure::Unconfirmed(text))
    }
}

/// The health check's answer: the server and its database both report green.
pub fn healthy(status: u16, body: &[u8]) -> Result<(), Failure> {
    let body = parse(body);
    if status == 200 && body["health"] == "green" && body["database"] == "green" {
        return Ok(());
    }
    if body.get("health").is_some() {
        return Err(Failure::Unconfirmed(format!(
            "Gotify reported a problem (health {}, database {})",
            word(&body["health"]),
            word(&body["database"])
        )));
    }
    if (300..400).contains(&status) {
        return Err(Failure::Rejected(format!(
            "Gotify health check failed (HTTP {status}). Use the server's final URL; redirects are not followed"
        )));
    }
    Err(Failure::Unconfirmed(format!(
        "Gotify health check failed (HTTP {status}). Check the server address, including any base path"
    )))
}

/// A health word from the server, kept only if it is one Gotify uses.
fn word(v: &Value) -> &'static str {
    match v.as_str() {
        Some("green") => "green",
        Some("orange") => "orange",
        Some("red") => "red",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_accept_internet_https_and_local_http_with_base_paths() {
        let s = settings(&json!({"server":" https://push.example.com ", "app_token":"AbC.d-e_F123"})).unwrap();
        assert_eq!(
            s,
            Settings { server: "https://push.example.com/".into(), local: false, token: "AbC.d-e_F123".into() }
        );
        let s =
            settings(&json!({"server":"http://192.168.1.20:8080/gotify/", "local":true, "app_token":"A1"})).unwrap();
        assert_eq!(s.server, "http://192.168.1.20:8080/gotify/");
        assert!(s.local);
        assert_eq!(
            settings(&json!({"server":"https://example.com/base", "app_token":"A1"})).unwrap().server,
            "https://example.com/base/"
        );
    }

    #[test]
    fn settings_refuse_unsafe_servers_and_tokens() {
        for bad in [
            json!({"app_token":"A1"}),
            json!({"server":"", "app_token":"A1"}),
            json!({"server":"192.168.1.10", "app_token":"A1"}),
            json!({"server":"http://push.example.com", "app_token":"A1"}),
            json!({"server":"ftp://push.example.com", "local":true, "app_token":"A1"}),
            json!({"server":"https://user:pass@push.example.com", "app_token":"A1"}),
            json!({"server":"https://push.example.com/?token=A1", "app_token":"A1"}),
            json!({"server":"https://push.example.com/#x", "app_token":"A1"}),
            json!({"server":"https://push.example.com/a\tb", "app_token":"A1"}),
            json!({"server":"https://push.example.com"}),
            json!({"server":"https://push.example.com", "app_token":"has space"}),
            json!({"server":"https://push.example.com", "app_token":"bad\nheader"}),
            json!({"server":"https://push.example.com", "app_token":"A".repeat(129)}),
            json!({"server":"https://push.example.com", "app_token":7}),
        ] {
            assert!(settings(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn messages_send_only_what_was_given() {
        assert_eq!(message(&json!({"message":" Door\nopen "})).unwrap(), json!({"message":" Door\nopen "}));
        assert_eq!(
            message(&json!({"message":"Leak 💧", "title":" Basement ", "priority":8})).unwrap(),
            json!({"message":"Leak 💧", "title":"Basement", "priority":8})
        );
        assert_eq!(
            message(&json!({"message":"m", "title":"  ", "priority":0})).unwrap(),
            json!({"message":"m", "priority":0})
        );
        assert!(message(&json!({"message":"x".repeat(MESSAGE_MAX), "title":"é".repeat(TITLE_MAX)})).is_ok());
        for bad in [
            json!("text"),
            json!({}),
            json!({"message":"  "}),
            json!({"message":"💡".repeat(MESSAGE_MAX / 4 + 1)}),
            json!({"message":"m", "title":"t".repeat(TITLE_MAX + 1)}),
            json!({"message":"m", "title":3}),
            json!({"message":"m", "priority":11}),
            json!({"message":"m", "priority":-1}),
            json!({"message":"m", "priority":1.5}),
            json!({"message":"m", "priority":"5"}),
            json!({"message":"m", "extras":{}}),
            json!({"message":"m", "token":"A1"}),
        ] {
            assert!(message(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn answers_are_read_without_echoing_server_text() {
        assert_eq!(sent(200, br#"{"id":25,"appid":5,"message":"m","priority":5}"#), Ok(25));
        for body in [&b"{}"[..], br#"{"id":0}"#, br#"{"id":"25"}"#, b"<html>"] {
            assert!(matches!(sent(200, body), Err(Failure::Unconfirmed(_))));
        }
        let Err(Failure::Rejected(e)) = sent(401, br#"{"error":"Unauthorized","errorDescription":"secret"}"#) else {
            panic!("a bad token is the settings' fault");
        };
        assert!(e.contains("client") && !e.contains("secret"), "{e}");
        assert!(matches!(sent(500, b"oops"), Err(Failure::Unconfirmed(e)) if !e.contains("oops")));
        assert!(matches!(sent(429, b""), Err(Failure::Unconfirmed(_))));
        assert_eq!(healthy(200, br#"{"health":"green","database":"green"}"#), Ok(()));
        let Err(Failure::Unconfirmed(e)) = healthy(500, br#"{"health":"orange","database":"red"}"#) else { panic!() };
        assert!(e.contains("orange") && e.contains("red"));
        let Err(Failure::Unconfirmed(e)) = healthy(200, br#"{"health":"<script>","database":"green"}"#) else {
            panic!()
        };
        assert!(e.contains("unknown") && !e.contains("script"));
        assert!(matches!(healthy(200, b"{}"), Err(Failure::Unconfirmed(_))));
        assert!(matches!(healthy(301, b""), Err(Failure::Rejected(_))));
    }
}
