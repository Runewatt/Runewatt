//! The server's own log, kept in memory for Settings › Logs (docs/logs.md).
//!
//! A [`tracing_subscriber`] layer (main.rs puts it beside the console's) copies each info,
//! warning and error record into a ring buffer, capped by count ([`MAX_RECORDS`]) and size
//! ([`MAX_BYTES`]): the oldest go first. Nothing is written to disk; the console log
//! (`docker logs`, `journalctl -u runewatt`) stays the full record.
//!
//! What goes in is redacted first ([`redact`]): access tokens, `Bearer` and `Authorization`
//! values, passwords, secrets and keys given as `name=value` or `"name": "value"`, logins in
//! URLs, and webhook ids. A field whose name says it's a secret (`token`, `password`, ...)
//! keeps its name only. Records the console alone should see are logged with the target
//! [`SHELL_ONLY`] (a backup restore's confirmation code, which proves access to the server
//! itself), and plugin output with [`PLUGIN_OUTPUT`]: each plugin's own log has it
//! (`runewatt/plugins/logs`), so it isn't kept twice.
//!
//! WebSocket, admins only: `runewatt/logs` reads it, with a minimum level and a text to find;
//! `runewatt/logs/subscribe` sends new records as they come. REST: `GET /api/error_log`, the
//! same records as text, as Home Assistant's API has it.

use axum::response::IntoResponse;
use futures::FutureExt as _;
use parking_lot::Mutex;
use regex::Regex;
use runewatt_api::Authed;
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// Records kept at most.
pub const MAX_RECORDS: usize = 2000;
/// Bytes of text kept at most (messages and targets).
pub const MAX_BYTES: usize = 1 << 20;
/// A longer message is cut to this many bytes.
const MAX_MESSAGE: usize = 4096;
/// The longest text `runewatt/logs` searches for.
const MAX_QUERY: usize = 200;
/// Target for records only the console may show.
pub const SHELL_ONLY: &str = "runewatt::shell_only";
/// Target plugin output is logged with (plugins/bridge.rs).
pub const PLUGIN_OUTPUT: &str = "runewatt_server::plugin_output";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warning,
    Error,
}

impl LogLevel {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "info" => Some(Self::Info),
            "warning" | "warn" => Some(Self::Warning),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warning => "WARNING",
            Self::Error => "ERROR",
        }
    }
}

/// One log record.
#[derive(Debug, Clone, Serialize)]
pub struct Record {
    /// Counts up from 1 for each record this process kept.
    pub seq: u64,
    /// When, in milliseconds since 1970.
    pub at: i64,
    pub level: LogLevel,
    /// Where in the server it came from (a Rust module path).
    pub target: String,
    pub message: String,
}

impl Record {
    fn bytes(&self) -> usize {
        self.message.len() + self.target.len() + 32
    }

    /// One line of text (`/api/error_log`, Copy and Download in the app).
    pub fn line(&self) -> String {
        let at = chrono::DateTime::from_timestamp_millis(self.at).unwrap_or_default();
        format!("{} {} ({}) {}", at.format("%Y-%m-%d %H:%M:%S%.3f"), self.level.as_str(), self.target, self.message)
    }
}

/// What to show: at least `level`, and containing `query` (any case).
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub level: Option<LogLevel>,
    pub query: String,
}

impl Filter {
    fn from_msg(msg: &Value) -> Result<Self, WsError> {
        let level = match msg.get("level") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s == "all" => None,
            Some(Value::String(s)) => {
                Some(LogLevel::parse(s).ok_or_else(|| WsError::invalid("level is info, warning or error"))?)
            }
            Some(_) => return Err(WsError::invalid("level is info, warning or error")),
        };
        let query = match msg.get("query") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) if s.chars().count() <= MAX_QUERY => s.trim().to_lowercase(),
            Some(_) => return Err(WsError::invalid(format!("query is text of at most {MAX_QUERY} characters"))),
        };
        Ok(Self { level, query })
    }

    pub fn matches(&self, r: &Record) -> bool {
        self.level.is_none_or(|l| r.level >= l)
            && (self.query.is_empty()
                || r.message.to_lowercase().contains(&self.query)
                || r.target.to_lowercase().contains(&self.query))
    }
}

#[derive(Default)]
struct Ring {
    records: VecDeque<Arc<Record>>,
    bytes: usize,
    seq: u64,
    /// Records that made way for newer ones.
    dropped: u64,
}

/// The ring buffer. One per process ([`global`]); tests make their own.
pub struct LogBuffer {
    ring: Mutex<Ring>,
    tx: broadcast::Sender<Arc<Record>>,
    max_records: usize,
    max_bytes: usize,
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::with_caps(MAX_RECORDS, MAX_BYTES)
    }
}

static GLOBAL: LazyLock<Arc<LogBuffer>> = LazyLock::new(Arc::default);

/// The process's log buffer, which [`layer`] fills.
pub fn global() -> Arc<LogBuffer> {
    GLOBAL.clone()
}

/// The layer that fills [`global`], with its own level filter (info and up, whatever the
/// console shows; `tower_http` from warnings; nothing [`SHELL_ONLY`] or [`PLUGIN_OUTPUT`]).
pub fn layer<S>() -> impl Layer<S>
where
    S: Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    use tracing_subscriber::filter::{LevelFilter, Targets};
    let filter = Targets::new()
        .with_default(LevelFilter::INFO)
        .with_target("tower_http", LevelFilter::WARN)
        .with_target(SHELL_ONLY, LevelFilter::OFF)
        .with_target(PLUGIN_OUTPUT, LevelFilter::OFF);
    RingLayer(global()).with_filter(filter)
}

impl LogBuffer {
    pub fn with_caps(max_records: usize, max_bytes: usize) -> Self {
        let (tx, _) = broadcast::channel(256);
        Self { ring: Mutex::new(Ring::default()), tx, max_records, max_bytes }
    }

    /// Keep a record (redacted here). Returns its sequence number.
    pub fn push(&self, level: LogLevel, target: &str, message: &str) -> u64 {
        let message = redact(message);
        let target: String = target.chars().take(128).collect();
        let at = runewatt_core::time::now().timestamp_millis();
        let record = {
            let mut r = self.ring.lock();
            r.seq += 1;
            let record = Arc::new(Record { seq: r.seq, at, level, target, message });
            r.bytes += record.bytes();
            r.records.push_back(record.clone());
            while r.records.len() > self.max_records || (r.bytes > self.max_bytes && r.records.len() > 1) {
                let Some(old) = r.records.pop_front() else { break };
                r.bytes -= old.bytes();
                r.dropped += 1;
            }
            record
        };
        let seq = record.seq;
        // Sent outside the lock: nothing else is held while subscribers wake.
        let _ = self.tx.send(record);
        seq
    }

    /// The records `f` matches, oldest first, at most `limit` (the newest of them).
    pub fn read(&self, f: &Filter, limit: usize) -> Vec<Arc<Record>> {
        let r = self.ring.lock();
        let mut out: Vec<_> = r.records.iter().rev().filter(|x| f.matches(x)).take(limit).cloned().collect();
        out.reverse();
        out
    }

    /// How many records are kept, their size, and how many made way for newer ones.
    pub fn usage(&self) -> (usize, usize, u64) {
        let r = self.ring.lock();
        (r.records.len(), r.bytes, r.dropped)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Record>> {
        self.tx.subscribe()
    }
}

struct RingLayer(Arc<LogBuffer>);

impl<S: Subscriber> Layer<S> for RingLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let level = match *meta.level() {
            Level::ERROR => LogLevel::Error,
            Level::WARN => LogLevel::Warning,
            Level::INFO => LogLevel::Info,
            _ => return,
        };
        if meta.target() == SHELL_ONLY || meta.target() == PLUGIN_OUTPUT {
            return;
        }
        let mut v = Text::default();
        event.record(&mut v);
        self.0.push(level, meta.target(), &v.finish());
    }
}

/// A record's message, then its other fields as `name=value`.
#[derive(Default)]
struct Text {
    message: String,
    fields: String,
}

/// Field names whose values are never kept.
fn secret_field(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["token", "password", "passwd", "secret", "authorization", "cookie", "api_key", "apikey", "credential", "private"]
        .iter()
        .any(|s| n.contains(s))
}

impl Text {
    fn add(&mut self, field: &Field, value: &dyn std::fmt::Display) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value}");
            return;
        }
        if field.name().starts_with("log.") {
            return; // where a `log` crate record came from
        }
        if secret_field(field.name()) {
            let _ = write!(self.fields, " {}=[redacted]", field.name());
        } else {
            let _ = write!(self.fields, " {}={value}", field.name());
        }
    }
    fn finish(self) -> String {
        if self.message.is_empty() { self.fields.trim_start().to_owned() } else { self.message + &self.fields }
    }
}

impl Visit for Text {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.add(field, &value);
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.add(field, &format_args!("{value:?}"));
    }
}

static REDACTIONS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    let r = |p: &str| Regex::new(p).expect("redaction pattern");
    vec![
        // An Authorization header's whole value, whatever its scheme.
        (r(r#"(?i)(authorization["']?\s*[:=]\s*["']?)[^"'\r\n,}]+"#), "${1}[redacted]"),
        (r(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]+"), "${1} [redacted]"),
        // name=value, name: value, "name": "value", for names that hold secrets.
        (
            r(
                r#"(?i)([A-Za-z0-9_-]*(?:token|password|passwd|pwd|secret|api[_-]?key|apikey|auth[_-]?code|\bkey|cookie|credentials?)["']?\s*[:=]\s*)("[^"]*"|'[^']*'|[^\s"'&,;})]+)"#,
            ),
            "${1}[redacted]",
        ),
        // Runewatt's access tokens, wherever they appear.
        (r(r"runewatt_[A-Za-z0-9_-]{32,}"), "runewatt_[redacted]"),
        // JSON web tokens.
        (r(r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*"), "[redacted]"),
        // user:password@ in URLs.
        (r(r"([A-Za-z][A-Za-z0-9+.-]*://)[^/\s:@]+:[^/\s@]+@"), "${1}[redacted]@"),
        // A webhook's id is its password.
        (r(r"(/api/webhook/)[^\s/?#'\x22]+"), "${1}[redacted]"),
    ]
});

/// `text` with secrets taken out, control characters other than newlines and tabs escaped,
/// cut to [`MAX_MESSAGE`] bytes.
pub fn redact(text: &str) -> String {
    let mut s = std::borrow::Cow::Borrowed(text);
    for (re, with) in REDACTIONS.iter() {
        if let std::borrow::Cow::Owned(o) = re.replace_all(&s, *with) {
            s = std::borrow::Cow::Owned(o);
        }
    }
    let mut out = String::with_capacity(s.len().min(MAX_MESSAGE) + 4);
    for c in s.chars() {
        if out.len() >= MAX_MESSAGE {
            out.push('…');
            break;
        }
        if c.is_control() && c != '\n' && c != '\t' {
            let _ = write!(out, "\\u{{{:x}}}", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

/// `runewatt/logs` and `runewatt/logs/subscribe`.
pub struct LogsExt(pub Arc<LogBuffer>);

fn params() -> Value {
    json!({"type": "object", "properties": {
        "level": {"enum": ["all", "info", "warning", "error"], "description": "The lowest level shown (default all)"},
        "query": {"type": "string", "maxLength": MAX_QUERY, "description": "Text the message or target contains, any case"},
        "limit": {"type": "integer", "minimum": 1, "maximum": MAX_RECORDS},
    }})
}

impl WsExtension for LogsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "runewatt/logs",
                Need::Admin,
                "The server's recent log records (info and up, secrets redacted), oldest first",
            )
            .params(params()),
            WsCommandSpec::new("runewatt/logs/subscribe", Need::Admin, "New server log records as they are written")
                .params(params())
                .subscription(),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "runewatt/logs" {
            return None;
        }
        let buf = self.0.clone();
        Some(
            async move {
                let f = Filter::from_msg(&req.msg)?;
                let limit = match req.msg.get("limit") {
                    None | Some(Value::Null) => MAX_RECORDS,
                    Some(v) => v
                        .as_u64()
                        .filter(|n| (1..=MAX_RECORDS as u64).contains(n))
                        .ok_or_else(|| WsError::invalid(format!("limit is 1 to {MAX_RECORDS}")))?
                        as usize,
                };
                let (kept, bytes, dropped) = buf.usage();
                Ok(json!({
                    "records": buf.read(&f, limit).iter().map(|r| &**r).collect::<Vec<&Record>>(),
                    "kept": kept,
                    "bytes": bytes,
                    "dropped": dropped,
                    "max_records": buf.max_records,
                    "max_bytes": buf.max_bytes,
                }))
            }
            .boxed(),
        )
    }

    fn subscribe(&self, ty: &str, req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        if ty != "runewatt/logs/subscribe" {
            return None;
        }
        let f = match Filter::from_msg(&req.msg) {
            Ok(f) => f,
            Err(e) => return Some(Err(e)),
        };
        let mut rx = self.0.subscribe();
        Some(Ok(Box::new(move |sink: EventSink| {
            tokio::spawn(async move {
                loop {
                    let ev = match rx.recv().await {
                        Ok(r) if f.matches(&r) => json!({"records": [&*r]}),
                        Ok(_) => continue,
                        // Too many at once: say how many were missed; the app reads them again.
                        Err(broadcast::error::RecvError::Lagged(n)) => json!({"records": [], "missed": n}),
                        Err(broadcast::error::RecvError::Closed) => break,
                    };
                    if !sink(ev) {
                        break;
                    }
                }
            })
        })))
    }
}

/// `GET /api/error_log`: the records as text, oldest first.
pub fn routes(buf: Arc<LogBuffer>) -> Vec<RouteSpec> {
    vec![
        RouteSpec::get(
            "/api/error_log",
            "get_error_log",
            "logs",
            Need::Admin,
            "The server's recent log records as text",
            move || {
                let buf = buf.clone();
                axum::routing::get(move |Authed(_): Authed| {
                    let buf = buf.clone();
                    async move {
                        let mut text = String::new();
                        for r in buf.read(&Filter::default(), MAX_RECORDS) {
                            text.push_str(&r.line());
                            text.push('\n');
                        }
                        (
                            [
                                (axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                                (axum::http::header::CACHE_CONTROL, "no-store"),
                            ],
                            text,
                        )
                            .into_response()
                    }
                })
            },
        )
        .describe(
            "Info, warning and error records the server kept in memory (at most 2000, 1 MiB), with access tokens, \
             passwords, Authorization values and other secrets redacted. The console log has everything.",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt as _;

    #[test]
    fn secrets_never_reach_the_buffer() {
        let token = format!("runewatt_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8S9t0U1v");
        for (text, secret) in [
            (format!("signed in with {token}"), token.as_str()),
            ("request had Authorization: Bearer abc.def-ghi".to_owned(), "abc.def-ghi"),
            ("headers: {\"authorization\": \"Basic dXNlcjpwYXNz\"}".to_owned(), "dXNlcjpwYXNz"),
            ("GET /api/states?access_token=s3cr3tvalue&x=1".to_owned(), "s3cr3tvalue"),
            ("config {\"password\":\"hunter 2\",\"host\":\"a\"}".to_owned(), "hunter 2"),
            ("Config { api_key: \"k-123456\" }".to_owned(), "k-123456"),
            ("fetching https://ann:pa55w0rd@cam.local/snap".to_owned(), "pa55w0rd"),
            ("token=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.c2lnbmF0dXJl".to_owned(), "eyJzdWIiOiIxMjMifQ"),
            ("POST /api/webhook/my-secret-hook-id from 10.0.0.2".to_owned(), "my-secret-hook-id"),
            ("client_secret: zzz-top".to_owned(), "zzz-top"),
        ] {
            let out = redact(&text);
            assert!(!out.contains(secret), "{text:?} became {out:?}");
            assert!(out.contains("[redacted]"), "{out}");
        }
        // Names and ids stay readable.
        let plain = "token tok_01H created for Kitchen tablet; key_id=ab12; runewatt_server started";
        assert_eq!(redact(plain), plain);
        // No forged lines or terminal escapes; newlines in a panic message stay.
        assert_eq!(redact("a\x1b[2Jb\nc"), "a\\u{1b}[2Jb\nc");
    }

    #[test]
    fn the_layer_keeps_info_and_up_and_redacts_secret_fields() {
        let buf = Arc::new(LogBuffer::default());
        let sub = tracing_subscriber::registry().with(RingLayer(buf.clone()));
        tracing::subscriber::with_default(sub, || {
            tracing::debug!("not kept");
            tracing::info!(user = "ann", token = "runewatt_whatever", "signed in");
            tracing::warn!(password = %"hunter2", "login failed with Bearer abc123");
            tracing::error!("broke");
            tracing::warn!(target: SHELL_ONLY, "restore code ABCD-EFGH");
            tracing::info!(target: PLUGIN_OUTPUT, plugin = "x", "plugin said hi");
        });
        let all = buf.read(&Filter::default(), 100);
        let text: Vec<_> = all.iter().map(|r| (r.level, r.message.as_str())).collect();
        assert_eq!(
            text,
            [
                (LogLevel::Info, "signed in user=ann token=[redacted]"),
                (LogLevel::Warning, "login failed with Bearer [redacted] password=[redacted]"),
                (LogLevel::Error, "broke"),
            ]
        );
        let warn = Filter { level: Some(LogLevel::Warning), query: String::new() };
        assert_eq!(buf.read(&warn, 100).len(), 2);
        let find = Filter { level: None, query: "BROKE".to_lowercase() };
        assert_eq!(buf.read(&find, 100).len(), 1);
        assert_eq!(buf.read(&Filter::default(), 1)[0].message, "broke", "the newest");
    }

    #[test]
    fn the_buffer_is_capped_by_count_and_bytes() {
        let buf = LogBuffer::with_caps(3, 10_000);
        for i in 0..5 {
            buf.push(LogLevel::Info, "t", &format!("m{i}"));
        }
        let kept: Vec<_> = buf.read(&Filter::default(), 10).iter().map(|r| r.message.clone()).collect();
        assert_eq!(kept, ["m2", "m3", "m4"]);
        assert_eq!(buf.usage().2, 2);
        let buf = LogBuffer::with_caps(100, 300);
        for _ in 0..10 {
            buf.push(LogLevel::Info, "t", &"x".repeat(100));
        }
        let (n, bytes, _) = buf.usage();
        assert!(n <= 3 && bytes <= 300, "{n} records, {bytes} bytes");
        // Every message is cut.
        buf.push(LogLevel::Info, "t", &"y".repeat(10_000));
        assert!(buf.read(&Filter::default(), 1)[0].message.len() <= MAX_MESSAGE + 4);
    }

    #[test]
    fn filters_are_checked() {
        assert!(Filter::from_msg(&json!({"level": "debug"})).is_err());
        assert!(Filter::from_msg(&json!({"query": "x".repeat(MAX_QUERY + 1)})).is_err());
        let f = Filter::from_msg(&json!({"level": "warning", "query": " Zone "})).unwrap();
        assert_eq!((f.level, f.query.as_str()), (Some(LogLevel::Warning), "zone"));
        assert!(Filter::from_msg(&json!({"level": "all"})).unwrap().level.is_none());
    }

    #[tokio::test]
    async fn subscribers_get_new_records() {
        let buf = Arc::new(LogBuffer::default());
        let mut rx = buf.subscribe();
        buf.push(LogLevel::Warning, "t", "careful");
        assert_eq!(rx.recv().await.unwrap().message, "careful");
    }
}
