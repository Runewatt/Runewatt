//! Home Assistant's template commands: `render_template` over the WebSocket, a subscription
//! that renders a template now and again whenever what it reads changes, and
//! `POST /api/template`, which renders one once.
//!
//! Templates read states with the token's permissions: reading an entity it can't read is an
//! error, and iterating `states` skips what it can't read. Share links can't use them.

use axum::body::Bytes;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use runewatt_api::Authed;
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::{Need, ScopeSet};
use runewatt_automation::CanRead;
use runewatt_automation::template::{Reader, Renderer, Seen};
use runewatt_core::Runewatt;
use runewatt_core::event::event_types::STATE_CHANGED;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// Longest template accepted (bytes).
const MAX_TEMPLATE: usize = 64 * 1024;
/// Templates rendering again at once, across every connection: each render runs on a blocking
/// thread, and the rest wait their turn, so subscriptions can't keep the server's async threads
/// busy (v0.4 review).
const RENDERS_AT_ONCE: usize = 2;

static RENDERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(RENDERS_AT_ONCE);

/// [`Template::eval`] on a blocking thread, waiting for a turn ([`RENDERS_AT_ONCE`]).
async fn eval_in_turn(t: &Arc<Template>) -> (Result<Value, String>, Seen) {
    let Ok(_turn) = RENDERS.acquire().await else { return t.eval() };
    let t = t.clone();
    match tokio::task::spawn_blocking(move || t.eval()).await {
        Ok(r) => r,
        Err(e) => (Err(format!("the render stopped: {e}")), Seen::default()),
    }
}

/// A template, its variables, and who it reads for.
struct Template {
    runewatt: Runewatt,
    src: String,
    vars: Map<String, Value>,
    can_read: CanRead,
    /// It may know every area, floor, label and device.
    sees_registry: bool,
}

impl Template {
    fn new(runewatt: Runewatt, msg: &Value, scopes: Arc<ScopeSet>) -> Result<Self, String> {
        let src = msg.get("template").and_then(Value::as_str).ok_or("template is required")?;
        if src.len() > MAX_TEMPLATE {
            return Err(format!("the template is longer than {} KiB", MAX_TEMPLATE / 1024));
        }
        let vars = match msg.get("variables") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err("variables must be an object".into()),
        };
        let sees_registry = scopes.reads_registry() || scopes.reads_all_entities();
        let can_read: CanRead = Arc::new(move |id| scopes.can_read_entity(id));
        Ok(Self { runewatt, src: src.to_owned(), vars, can_read, sees_registry })
    }

    fn renderer(&self) -> Renderer {
        let tz = self.runewatt.config.read().time_zone.parse().unwrap_or(chrono_tz::UTC);
        let reader =
            Reader::new(Some(self.runewatt.states.clone()), HashMap::new(), self.can_read.clone(), Utc::now(), tz)
                .with_registries(self.runewatt.registries.clone(), self.sees_registry);
        Renderer::new(reader, &self.vars)
    }

    /// Its value (a number or list keeps its type), and what it read.
    fn eval(&self) -> (Result<Value, String>, Seen) {
        let r = self.renderer();
        let out = r.eval(&self.src);
        (out, r.seen())
    }

    /// Rendered to text.
    fn text(&self) -> Result<String, String> {
        self.renderer().render_str(&self.src)
    }
}

/// What a render read, in Home Assistant's `listeners` shape.
fn listeners(seen: &Seen) -> Value {
    json!({"all": seen.all, "domains": seen.domains, "entities": seen.entities, "time": seen.now})
}

/// The event for one render; None when it failed and errors aren't wanted.
fn event_of(out: &Result<Value, String>, seen: &Seen, report_errors: bool) -> Option<Value> {
    match out {
        Ok(v) => Some(json!({"result": v, "listeners": listeners(seen)})),
        Err(e) if report_errors => Some(json!({"error": e, "level": "ERROR"})),
        Err(_) => None,
    }
}

/// Render `t` again as what it reads changes, sending each new result: at most once a second
/// for entities and domains, and each minute when it reads the time or iterates every state.
async fn follow(t: Template, report_errors: bool, sink: EventSink) {
    let t = Arc::new(t);
    let mut sub = t.runewatt.bus.subscribe(Some(STATE_CHANGED));
    let (mut out, mut seen) = eval_in_turn(&t).await;
    if let Some(ev) = event_of(&out, &seen, report_errors)
        && !sink(ev)
    {
        return;
    }
    // Renders happen on whole seconds from here, as many as once a second. The task sleeps
    // until one is due, or until the minute turns if the template reads the time, rather than
    // waking every second to check.
    let start = tokio::time::Instant::now();
    let next_second = || start + Duration::from_secs(start.elapsed().as_secs() + 1);
    let mut minute = Utc::now().timestamp() / 60;
    let mut dirty = false;
    loop {
        let mut wake = dirty.then(next_second);
        if seen.now || seen.all {
            let to_minute = ((minute + 1) * 60_000 - Utc::now().timestamp_millis()).clamp(0, 60_000);
            let at = tokio::time::Instant::now() + Duration::from_millis(to_minute as u64);
            wake = Some(wake.map_or(at, |w| w.min(at)));
        }
        tokio::select! {
            ev = sub.recv() => {
                let Some(ev) = ev else { return };
                if !seen.all && ev.data["entity_id"].as_str().is_some_and(|e| seen.cares_about(e)) {
                    dirty = true;
                }
            }
            () = tokio::time::sleep_until(wake.unwrap_or(start)), if wake.is_some() => {
                let now = Utc::now().timestamp() / 60;
                if now != minute {
                    minute = now;
                    dirty |= seen.now || seen.all;
                }
                if !std::mem::take(&mut dirty) {
                    continue;
                }
                let (next, next_seen) = eval_in_turn(&t).await;
                let changed = next != out;
                (out, seen) = (next, next_seen);
                if changed
                    && let Some(ev) = event_of(&out, &seen, report_errors)
                    && !sink(ev)
                {
                    return;
                }
            }
        }
    }
}

pub struct TemplatesExt(pub Runewatt);

impl WsExtension for TemplatesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "render_template",
                Need::StatesRead,
                "Render a template now and again whenever what it reads changes, with the token's permissions",
            )
            .params(json!({"type": "object", "required": ["template"], "properties": {
                "template": {"type": "string"},
                "variables": {"type": "object"},
                "report_errors": {"type": "boolean", "description": "send errors as events instead of failing the command"},
                "timeout": {"type": "number", "description": "accepted, not used"},
                "strict": {"type": "boolean", "description": "accepted, not used"},
                "entity_ids": {"type": ["string", "array"], "description": "accepted, not used: what it reads is worked out"},
            }}))
            .result(json!({"type": "object", "properties": {
                "result": {}, "listeners": {"type": "object"}, "error": {"type": "string"}, "level": {"type": "string"}}}))
            .subscription(),
        ]
    }

    fn command(&self, _ty: &str, _req: WsRequest) -> Option<WsFuture> {
        None
    }

    fn subscribe(&self, ty: &str, req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        if ty != "render_template" {
            return None;
        }
        if req.scopes.is_share() {
            return Some(Err(WsError::unauthorized()));
        }
        let t = match Template::new(self.0.clone(), &req.msg, req.scopes.clone()) {
            Ok(t) => t,
            Err(e) => return Some(Err(WsError::invalid(e))),
        };
        let report_errors = req.msg.get("report_errors").and_then(Value::as_bool).unwrap_or(false);
        if !report_errors && let (Err(e), _) = t.eval() {
            return Some(Err(WsError::new("template_error", e)));
        }
        Some(Ok(Box::new(move |sink: EventSink| tokio::spawn(follow(t, report_errors, sink)))))
    }
}

fn message(status: StatusCode, text: String) -> Response {
    (status, axum::Json(json!({"message": text}))).into_response()
}

/// `POST /api/template`: the template rendered once, as text.
fn render_once(runewatt: &Runewatt, scopes: Arc<ScopeSet>, body: &[u8]) -> Response {
    if scopes.is_share() {
        return message(StatusCode::UNAUTHORIZED, "A share link can't render templates".into());
    }
    let msg: Value = match serde_json::from_slice(body) {
        Ok(v @ Value::Object(_)) => v,
        _ => return message(StatusCode::BAD_REQUEST, "The body must be a JSON object with a template".into()),
    };
    let t = match Template::new(runewatt.clone(), &msg, scopes) {
        Ok(t) => t,
        Err(e) => return message(StatusCode::BAD_REQUEST, e),
    };
    match t.text() {
        Ok(s) => ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], s).into_response(),
        Err(e) => message(StatusCode::BAD_REQUEST, format!("Error rendering template: {e}")),
    }
}

pub fn routes(runewatt: Runewatt) -> Vec<RouteSpec> {
    vec![
        RouteSpec::post(
            "/api/template",
            "render_template",
            "states",
            Need::StatesRead,
            "Render a template once, as text, with the token's permissions",
            move || {
                let r = runewatt.clone();
                axum::routing::post(move |Authed(p): Authed, body: Bytes| {
                    let r = r.clone();
                    // Off the async workers: a render can take a while within its fuel.
                    async move {
                        tokio::task::spawn_blocking(move || render_once(&r, p.scopes.clone(), &body))
                            .await
                            .unwrap_or_else(|_| message(StatusCode::INTERNAL_SERVER_ERROR, "The render failed".into()))
                    }
                })
            },
        )
        .body(json!({"type": "object", "required": ["template"], "properties": {
            "template": {"type": "string"}, "variables": {"type": "object"}}}))
        .response(json!({"type": "string"})),
    ]
}
