//! `/api/webhook/{webhook_id}`: starts automations with a matching webhook trigger, or, for the
//! id a phone registered with, goes to the phone apps (mobile_app.rs).
//!
//! Like Home Assistant, the route needs no token: the id is the secret, so use a long random one.
//! Each trigger also says which methods it accepts (`allowed_methods`, default POST and PUT) and
//! whether calls must come from the local network (`local_only`, default true). The answer is
//! always `200` with an empty body, so callers can't probe which ids exist; what happened is in
//! the server log and the automation's traces.
//!
//! Limits: bodies up to 64 KiB, and each id in use answers at most 30 calls per 10 seconds (`429`
//! after). Calls to an id no automation uses cost nothing to keep: they are answered and forgotten.

use crate::automations::AutomationSystem;
use crate::mobile_app::MobileApps;
use axum::extract::{ConnectInfo, Request};
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_automation::WebhookCall;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Largest body a webhook accepts.
pub const MAX_BODY: usize = 64 * 1024;
const WINDOW: Duration = Duration::from_secs(10);
const MAX_PER_WINDOW: u32 = 30;
const MAX_TRACKED: usize = 1024;

/// Calls per id in the current window.
#[derive(Default)]
struct Limiter(Mutex<HashMap<String, (Instant, u32)>>);

impl Limiter {
    fn allow(&self, id: &str) -> bool {
        let now = Instant::now();
        let mut m = self.0.lock();
        if m.len() > MAX_TRACKED {
            m.retain(|_, (t, _)| now.duration_since(*t) < WINDOW);
        }
        let e = m.entry(id.to_owned()).or_insert((now, 0));
        if now.duration_since(e.0) >= WINDOW {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1 <= MAX_PER_WINDOW
    }
}

/// Loopback, private, link-local and unique-local addresses.
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

fn pairs(s: &str) -> Map<String, Value> {
    serde_urlencoded::from_str::<Vec<(String, String)>>(s)
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, Value::String(v)))
        .collect()
}

async fn handle(
    sys: Arc<AutomationSystem>,
    phones: Option<Arc<MobileApps>>,
    limiter: Arc<Limiter>,
    req: Request,
) -> Response {
    let ok = || StatusCode::OK.into_response();
    let (parts, body) = req.into_parts();
    let id = parts.uri.path().rsplit('/').next().unwrap_or("").to_owned();
    if id.is_empty() || id.len() > 128 {
        return ok();
    }
    if let Some(phones) = phones.filter(|p| p.owns(&id)) {
        if parts.method != Method::POST {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        let Ok(bytes) = axum::body::to_bytes(body, crate::mobile_app::MAX_BODY).await else {
            return (StatusCode::PAYLOAD_TOO_LARGE, "too big").into_response();
        };
        return phones.webhook(&id, &bytes).await;
    }
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "webhook bodies are limited to 64 KiB").into_response();
    };
    // Only ids in use are counted, so made-up ones can't fill the limiter (nor crowd out real ones).
    if !sys.engine().has_webhook(&id) {
        return ok();
    }
    if !limiter.allow(&id) {
        return (StatusCode::TOO_MANY_REQUESTS, "too many calls to this webhook; try again shortly").into_response();
    }
    let local = parts.extensions.get::<ConnectInfo<SocketAddr>>().is_some_and(|c| is_local(c.0.ip()));
    let content_type =
        parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let text = std::str::from_utf8(&bytes).unwrap_or("");
    let json_body = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    let data = if content_type.starts_with("application/x-www-form-urlencoded") {
        Value::Object(pairs(text))
    } else {
        Value::Null
    };
    let method = if parts.method == Method::HEAD { "HEAD".to_owned() } else { parts.method.as_str().to_owned() };
    let call = WebhookCall { method, json: json_body, data, query: pairs(parts.uri.query().unwrap_or("")), local };
    for (automation, r) in sys.engine().webhook(&id, &call) {
        match r {
            Ok(run) => tracing::info!(automation, run, "webhook started a run"),
            Err(e) => tracing::warn!(automation, "webhook call not accepted: {e}"),
        }
    }
    ok()
}

pub fn routes(sys: Arc<AutomationSystem>, phones: Option<Arc<MobileApps>>) -> Vec<RouteSpec> {
    let limiter = Arc::new(Limiter::default());
    let summary = "Start automations with a webhook trigger for this id (no token: the id is the secret)";
    let describe = "Body: JSON (trigger.json) or a form (trigger.data), up to 64 KiB; query parameters are trigger.query. \
                    Always answers 200 with an empty body, whether or not an automation ran (see its traces). Each id \
                    accepts 30 calls per 10 seconds.";
    [Method::POST, Method::PUT, Method::GET]
        .into_iter()
        .map(|m| {
            let (s, l, ph) = (sys.clone(), limiter.clone(), phones.clone());
            let op = format!("webhook_{}", m.as_str().to_lowercase());
            let mm = m.clone();
            RouteSpec::new(m, "/api/webhook/{webhook_id}", &op, "automations", Need::Public, summary, move || {
                let (s, l, ph) = (s.clone(), l.clone(), ph.clone());
                let handler = move |req: Request| handle(s.clone(), ph.clone(), l.clone(), req);
                match mm.as_str() {
                    "POST" => axum::routing::post(handler),
                    "PUT" => axum::routing::put(handler),
                    _ => axum::routing::get(handler),
                }
            })
            .describe(describe)
            .path_param("webhook_id", "The webhook trigger's webhook_id")
            .response(json!({"type": "object"}))
            .not_for_agents()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses() {
        for a in
            ["127.0.0.1", "192.168.1.5", "10.0.0.2", "169.254.1.1", "::1", "fd00::1", "fe80::1", "::ffff:192.168.0.1"]
        {
            assert!(is_local(a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!is_local(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn limits_calls_per_id() {
        let l = Limiter::default();
        assert!((0..MAX_PER_WINDOW).all(|_| l.allow("a")));
        assert!(!l.allow("a"));
        assert!(l.allow("b"));
    }
}
