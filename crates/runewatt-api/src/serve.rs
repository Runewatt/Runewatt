//! Serving the router over HTTP/1.1, with limits that keep misbehaving clients from taking
//! the server down (docs/resilience.md, "Connections"):
//!
//! - **A request's head must arrive within `header_timeout`.** That closes sockets that never
//!   send anything, send a request a byte at a time, or sit idle after a response. Without it
//!   each one would hold a socket forever.
//! - **At most `max_connections` sockets are open at once,** WebSockets included (a socket
//!   holds its slot until it closes, even after the upgrade). Past that, new connections wait
//!   in the kernel's queue until one closes. The server always keeps file handles for its own
//!   files, databases and plugins.
//! - **Accept errors don't end the loop.** Out of file handles (`EMFILE`) waits a moment and
//!   tries again.
//!
//! An authenticated WebSocket is no longer HTTP, so the header timeout doesn't apply to it.
//! Instead the server pings it every `ws_heartbeat` and closes it after three of those with
//! nothing heard (`ws.rs`).

use axum::Router;
use axum::extract::ConnectInfo;
use hyper::body::Incoming;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tower::ServiceExt;

/// Connection limits (see the module docs).
#[derive(Debug, Clone)]
pub struct ServeOptions {
    /// Most sockets open at once. `None`: [`default_max_connections`], read when serving
    /// starts.
    pub max_connections: Option<usize>,
    /// How long a client has to send a request's head, counted from when the server starts
    /// waiting for it (after connecting, or after the previous response).
    pub header_timeout: Duration,
    /// How often an idle WebSocket is pinged. One that sends nothing back, not even the pong,
    /// for three of these is closed: its client is gone (a phone that left the network sends
    /// no close).
    pub ws_heartbeat: Duration,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self { max_connections: None, header_timeout: Duration::from_secs(30), ws_heartbeat: Duration::from_secs(30) }
    }
}

/// Half of the open-file limit, between 64 and 4096: the other half is for the server's own
/// files, databases and plugins. 4096 where there's no such limit to read (Windows).
pub fn default_max_connections() -> usize {
    open_file_limit().map_or(4096, |files| (files / 2).clamp(64, 4096))
}

/// This process's open-file limit (the soft limit).
#[cfg(unix)]
#[allow(unsafe_code, reason = "getrlimit, which libc only offers as an unsafe call")]
fn open_file_limit() -> Option<usize> {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit only writes the struct it's given.
    (unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } == 0)
        .then(|| usize::try_from(lim.rlim_cur).unwrap_or(usize::MAX))
}

#[cfg(not(unix))]
fn open_file_limit() -> Option<usize> {
    None
}

/// Raises this process's open-file limit to the most it's allowed (the hard limit, at most
/// 1 << 20). Containers and shells often start with a soft limit of 1024, which a few hundred
/// clients and plugins would use up. Returns the limit now in force. Unix only; elsewhere
/// it does nothing and returns `None`.
#[cfg(unix)]
#[allow(unsafe_code, reason = "getrlimit and setrlimit, which libc only offers as unsafe calls")]
pub fn raise_open_file_limit() -> Option<usize> {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit and setrlimit only read or write the struct they're given.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) != 0 {
            return None;
        }
        let want = lim.rlim_max.min(1 << 20);
        if lim.rlim_cur < want {
            let raised = libc::rlimit { rlim_cur: want, rlim_max: lim.rlim_max };
            // If this fails, the limit stays as it was.
            libc::setrlimit(libc::RLIMIT_NOFILE, &raised);
        }
    }
    open_file_limit()
}

#[cfg(not(unix))]
pub fn raise_open_file_limit() -> Option<usize> {
    None
}

/// Serves `app` on `listener` until `shutdown` completes, then stops accepting, asks open
/// connections to finish their current request, and returns once they have. Upgraded
/// connections (WebSockets) aren't waited for.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    opts: ServeOptions,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let max = opts.max_connections.unwrap_or_else(default_max_connections).max(1);
    let slots = Arc::new(Semaphore::new(max));
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(opts.header_timeout);
    // Tells connections to finish up; each connection holds a receiver, so `closed()` on the
    // sender completes once every connection has ended.
    let (stop_tx, stop_rx) = watch::channel(());
    let mut shutdown = std::pin::pin!(shutdown);

    loop {
        if slots.available_permits() == 0 {
            warn_full(max);
        }
        let slot = tokio::select! {
            slot = slots.clone().acquire_owned() => slot.expect("the semaphore is never closed"),
            () = &mut shutdown => break,
        };
        let (tcp, addr) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(e) => {
                    accept_failed(e).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        // Without TCP_NODELAY, a WebSocket event sent right after another waits for the client
        // to acknowledge the first (Nagle), and clients delay acknowledgements by up to 40 ms
        // (200 ms on Windows): state changes would arrive late, in clumps.
        if let Err(e) = tcp.set_nodelay(true) {
            tracing::debug!("setting TCP_NODELAY: {e}");
        }
        let app = app.clone();
        let service = tower::service_fn(move |mut req: hyper::Request<Incoming>| {
            req.extensions_mut().insert(ConnectInfo(addr));
            app.clone().oneshot(req)
        });
        let io = TokioIo::new(Slotted { tcp, _slot: slot });
        let conn = http.serve_connection(io, TowerToHyperService::new(service)).with_upgrades();
        let mut stop = stop_rx.clone();
        tokio::spawn(async move {
            let mut conn = std::pin::pin!(conn);
            tokio::select! {
                result = conn.as_mut() => return log_conn_end(result),
                _ = stop.changed() => conn.as_mut().graceful_shutdown(),
            }
            log_conn_end(conn.await);
        });
    }

    drop(listener);
    drop(stop_rx);
    let _ = stop_tx.send(());
    stop_tx.closed().await;
}

fn log_conn_end(result: Result<(), hyper::Error>) {
    if let Err(e) = result {
        // A client that went away, or one that was too slow with its request's head.
        tracing::trace!("connection ended: {e}");
    }
}

/// The errors axum's own `serve` also skips straight past: one client's connection failed
/// before it was accepted. Anything else (out of file handles, say) waits a second, so the
/// loop doesn't spin while nothing can be accepted.
async fn accept_failed(e: io::Error) {
    if matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
    ) {
        return;
    }
    if rate_ok(&LAST_ACCEPT_WARN) {
        tracing::warn!("can't accept connections ({e}); trying again every second");
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
}

static LAST_ACCEPT_WARN: AtomicU64 = AtomicU64::new(0);
static LAST_FULL_WARN: AtomicU64 = AtomicU64::new(0);

fn warn_full(max: usize) {
    if rate_ok(&LAST_FULL_WARN) {
        tracing::warn!("{max} connections are open, the most allowed: new ones wait until one closes");
    }
}

/// True at most once a minute per `last`.
fn rate_ok(last: &AtomicU64) -> bool {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let prev = last.load(Ordering::Relaxed);
    now >= prev + 60 && last.compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

/// A socket that holds its connection slot until it's dropped. An upgrade keeps the socket
/// (inside hyper's `Upgraded`), so a WebSocket holds its slot for as long as it's open.
struct Slotted {
    tcp: TcpStream,
    _slot: OwnedSemaphorePermit,
}

impl AsyncRead for Slotted {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_read(cx, buf)
    }
}

impl AsyncWrite for Slotted {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.tcp).poll_write(cx, buf)
    }
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.tcp).poll_write_vectored(cx, bufs)
    }
    fn is_write_vectored(&self) -> bool {
        self.tcp.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_shutdown(cx)
    }
}
