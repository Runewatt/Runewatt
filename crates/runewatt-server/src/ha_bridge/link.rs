//! A small Home Assistant WebSocket client: sign in with a token, send commands and wait for
//! their results, and receive subscribed events.

use futures::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

/// How long a command may take to answer.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// How long connecting and signing in may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
pub enum LinkError {
    /// Home Assistant refused the token.
    Auth(String),
    /// A command failed on the other side (HA's error code and message).
    Remote {
        code: String,
        message: String,
    },
    /// The connection closed.
    Closed,
    Timeout,
    /// Couldn't connect, or the other side doesn't speak the protocol.
    Connect(String),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::Auth(m) => write!(f, "Home Assistant refused the access token ({m})"),
            LinkError::Remote { code, message } => write!(f, "{message} ({code})"),
            LinkError::Closed => write!(f, "the connection to Home Assistant closed"),
            LinkError::Timeout => write!(f, "Home Assistant didn't answer in time"),
            LinkError::Connect(m) => write!(f, "{m}"),
        }
    }
}

type Reply = oneshot::Sender<Result<Value, LinkError>>;
type Pending = Arc<Mutex<HashMap<u64, Reply>>>;

/// Stops the connection's tasks when the last [`Link`] goes.
struct Tasks(Vec<JoinHandle<()>>);

impl Drop for Tasks {
    fn drop(&mut self) {
        for t in &self.0 {
            t.abort();
        }
    }
}

/// A signed-in connection. Clones share it; it closes when the last clone is dropped.
#[derive(Clone)]
pub struct Link {
    out: mpsc::UnboundedSender<Message>,
    next_id: Arc<AtomicU64>,
    pending: Pending,
    _tasks: Arc<Tasks>,
}

/// What signing in learned.
pub struct Hello {
    pub ha_version: String,
}

impl Link {
    /// Send a command (an `id` is added) and wait for its result.
    pub async fn call(&self, mut msg: Value) -> Result<Value, LinkError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        msg["id"] = json!(id);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(id, tx);
        if self.out.send(Message::text(msg.to_string())).is_err() {
            self.pending.lock().remove(&id);
            return Err(LinkError::Closed);
        }
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(LinkError::Closed),
            Err(_) => {
                self.pending.lock().remove(&id);
                Err(LinkError::Timeout)
            }
        }
    }
}

/// Connect to `url` (a `ws://` or `wss://` address ending in `/api/websocket`) and sign in.
/// Events of every subscription arrive on the returned receiver, which closes when the
/// connection does.
pub async fn connect(url: &str, token: &str) -> Result<(Link, mpsc::UnboundedReceiver<Value>, Hello), LinkError> {
    let (ws, hello) = tokio::time::timeout(CONNECT_TIMEOUT, async {
        let (mut ws, _) =
            tokio_tungstenite::connect_async(url).await.map_err(|e| LinkError::Connect(connect_error(&e)))?;
        let first = next_json(&mut ws).await?;
        if first["type"] != "auth_required" {
            return Err(LinkError::Connect("that address doesn't speak Home Assistant's WebSocket API".into()));
        }
        ws.send(Message::text(json!({"type": "auth", "access_token": token}).to_string()))
            .await
            .map_err(|_| LinkError::Closed)?;
        let answer = next_json(&mut ws).await?;
        match answer["type"].as_str() {
            Some("auth_ok") => {
                let ha_version = answer["ha_version"].as_str().unwrap_or_default().to_owned();
                Ok((ws, Hello { ha_version }))
            }
            Some("auth_invalid") => {
                Err(LinkError::Auth(answer["message"].as_str().unwrap_or("invalid token").to_owned()))
            }
            _ => Err(LinkError::Connect("unexpected answer while signing in".into())),
        }
    })
    .await
    .map_err(|_| LinkError::Timeout)??;
    let (mut sink, mut stream) = ws.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<Value>();
    let pending: Pending = Arc::default();

    let writer = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if sink.send(m).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    let p = pending.clone();
    let out_for_pong = out_tx.clone();
    let reader = tokio::spawn(async move {
        while let Some(frame) = stream.next().await {
            let text = match frame {
                Ok(Message::Text(t)) => t,
                Ok(Message::Ping(d)) => {
                    let _ = out_for_pong.send(Message::Pong(d));
                    continue;
                }
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
            // HA may coalesce several messages into one array.
            let msgs = match v {
                Value::Array(a) => a,
                one => vec![one],
            };
            for m in msgs {
                dispatch(m, &p, &ev_tx);
            }
        }
        // Fail everything still waiting; dropping `ev_tx` tells the session.
        for (_, tx) in p.lock().drain() {
            let _ = tx.send(Err(LinkError::Closed));
        }
    });
    let link = Link {
        out: out_tx,
        next_id: Arc::new(AtomicU64::new(1)),
        pending,
        _tasks: Arc::new(Tasks(vec![writer, reader])),
    };
    Ok((link, ev_rx, hello))
}

fn dispatch(m: Value, pending: &Pending, events: &mpsc::UnboundedSender<Value>) {
    match m["type"].as_str() {
        Some("event") => {
            let _ = events.send(m["event"].clone());
        }
        Some("result" | "pong") => {
            let Some(id) = m["id"].as_u64() else { return };
            let Some(tx) = pending.lock().remove(&id) else { return };
            let r = if m["type"] == "pong" {
                Ok(Value::Null)
            } else if m["success"].as_bool() == Some(true) {
                Ok(m["result"].clone())
            } else {
                Err(LinkError::Remote {
                    code: m["error"]["code"].as_str().unwrap_or("unknown_error").to_owned(),
                    message: m["error"]["message"].as_str().unwrap_or("the command failed").to_owned(),
                })
            };
            let _ = tx.send(r);
        }
        _ => {}
    }
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn next_json(ws: &mut Ws) -> Result<Value, LinkError> {
    loop {
        match ws.next().await {
            Some(Ok(Message::Text(t))) => {
                return serde_json::from_str(&t).map_err(|_| {
                    LinkError::Connect("that address doesn't speak Home Assistant's WebSocket API".into())
                });
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => continue,
            Some(Ok(Message::Binary(_))) => {
                return Err(LinkError::Connect("that address doesn't speak Home Assistant's WebSocket API".into()));
            }
            Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(LinkError::Closed),
        }
    }
}

/// A connection error in words, without the token or other request details.
fn connect_error(e: &tokio_tungstenite::tungstenite::Error) -> String {
    use tokio_tungstenite::tungstenite::Error as E;
    match e {
        E::Http(r) if r.status().as_u16() == 404 => {
            "nothing answers at that address's /api/websocket; is it Home Assistant?".into()
        }
        E::Http(r) => format!("the address answered with HTTP {}", r.status()),
        E::Io(io) => format!("couldn't reach Home Assistant at that address ({})", io.kind()),
        E::Tls(t) => format!("secure connection failed: {t}"),
        E::Url(u) => format!("bad address: {u}"),
        other => format!("couldn't connect: {other}"),
    }
}
