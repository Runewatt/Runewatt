//! ubus over HTTP: uhttpd's JSON-RPC endpoint (`POST /ubus`), as LuCI uses it.
//!
//! Every call is `{"method":"call","params":[session, object, method, args]}`. A login is a
//! call to `session login` with the all-zero session; it answers an rpcd session id that
//! lasts `expires` seconds after its last use. Answers are `{"result":[0, data]}`, a bare
//! ubus status (`{"result":[6]}` is "permission denied"), or a JSON-RPC error such as
//! `-32002 Access denied` for an expired session or a call the user's ACL doesn't allow.

use runewatt_plugin_sdk::{Value, json};

/// The session a login is made with.
pub const NO_SESSION: &str = "00000000000000000000000000000000";

/// What one ubus call came back with.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Data(Value),
    /// The session expired, or the user may not make this call.
    Denied,
    /// No such object or method: the package behind it isn't installed, or the interface
    /// is down.
    NotFound,
    /// Any other ubus status or JSON-RPC error, as text.
    Failed(String),
}

/// The JSON-RPC body of one call.
pub fn call_body(id: u64, session: &str, object: &str, method: &str, args: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "call", "params": [session, object, method, args]})
}

/// The body of a login. `password` stays in the request body only.
pub fn login_body(id: u64, username: &str, password: &str) -> Value {
    call_body(id, NO_SESSION, "session", "login", &json!({"username": username, "password": password}))
}

/// Read one JSON-RPC answer.
pub fn parse_reply(body: &[u8]) -> Reply {
    let Ok(v) = runewatt_plugin_sdk::serde_json::from_slice::<Value>(body) else {
        return Reply::Failed("the router's answer isn't JSON".into());
    };
    if let Some(e) = v.get("error") {
        return match e.get("code").and_then(Value::as_i64) {
            Some(-32002 | -32001) => Reply::Denied,
            Some(-32000 | -32601) => Reply::NotFound,
            Some(-32003) => Reply::Failed("the router timed out answering".into()),
            Some(code) => Reply::Failed(format!("JSON-RPC error {code}")),
            None => Reply::Failed("JSON-RPC error".into()),
        };
    }
    let Some(result) = v.get("result").and_then(Value::as_array) else {
        return Reply::Failed("the router's answer has no result".into());
    };
    match result.first().and_then(Value::as_u64) {
        Some(0) => Reply::Data(result.get(1).cloned().unwrap_or_else(|| json!({}))),
        // UBUS_STATUS_METHOD_NOT_FOUND, UBUS_STATUS_NOT_FOUND
        Some(3 | 4) => Reply::NotFound,
        // UBUS_STATUS_PERMISSION_DENIED
        Some(6) => Reply::Denied,
        Some(status) => Reply::Failed(format!("ubus status {status} ({})", status_name(status))),
        None => Reply::Failed("the router's answer has no status".into()),
    }
}

fn status_name(status: u64) -> &'static str {
    match status {
        1 => "invalid command",
        2 => "invalid argument",
        5 => "no data",
        7 => "timeout",
        8 => "not supported",
        10 => "connection failed",
        _ => "unknown error",
    }
}

/// A session from a login's data: its id and how long it lasts unused, in seconds.
pub fn session(data: &Value) -> Option<(String, u64)> {
    let id = data.get("ubus_rpc_session")?.as_str()?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) || id == NO_SESSION {
        return None;
    }
    let timeout = data.get("timeout").or_else(|| data.get("expires")).and_then(Value::as_u64).unwrap_or(300);
    Some((id.to_owned(), timeout.clamp(30, 86_400)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_answers_a_session() {
        let Reply::Data(data) = parse_reply(include_bytes!("fixtures/login.json")) else { panic!() };
        assert_eq!(session(&data), Some(("8f1dbe17c0a6e6a2f83ab1e5d8d6a3b1".into(), 300)));
    }

    #[test]
    fn a_wrong_password_is_denied() {
        assert_eq!(parse_reply(include_bytes!("fixtures/login_refused.json")), Reply::Denied);
    }

    #[test]
    fn errors_and_statuses() {
        assert_eq!(parse_reply(include_bytes!("fixtures/access_denied.json")), Reply::Denied);
        assert_eq!(parse_reply(include_bytes!("fixtures/object_not_found.json")), Reply::NotFound);
        assert_eq!(parse_reply(br#"{"jsonrpc":"2.0","id":4,"result":[4]}"#), Reply::NotFound);
        assert_eq!(parse_reply(br#"{"jsonrpc":"2.0","id":4,"result":[0]}"#), Reply::Data(json!({})));
        assert_eq!(
            parse_reply(br#"{"jsonrpc":"2.0","id":4,"result":[7]}"#),
            Reply::Failed("ubus status 7 (timeout)".into())
        );
        assert!(matches!(parse_reply(b"<html>"), Reply::Failed(_)));
    }

    #[test]
    fn sessions_are_checked() {
        assert_eq!(session(&json!({"ubus_rpc_session": NO_SESSION})), None);
        assert_eq!(session(&json!({"ubus_rpc_session": "not-hex"})), None);
        assert_eq!(
            session(&json!({"ubus_rpc_session": "0123456789abcdef0123456789abcdef", "expires": 5})),
            Some(("0123456789abcdef0123456789abcdef".into(), 30))
        );
    }

    #[test]
    fn bodies() {
        let b = login_body(1, "root", "secret");
        assert_eq!(b["params"][0], NO_SESSION);
        assert_eq!(b["params"][1], "session");
        assert_eq!(b["params"][3]["username"], "root");
        let c = call_body(2, "abc", "iwinfo", "assoclist", &json!({"device": "phy0-ap0"}));
        assert_eq!(
            c,
            json!({"jsonrpc":"2.0","id":2,"method":"call","params":["abc","iwinfo","assoclist",{"device":"phy0-ap0"}]})
        );
    }
}
