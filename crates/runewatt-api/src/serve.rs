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
//! - **One address may hold only so many of them** (`per_address`; an IPv6 address counts by
//!   its /64). This machine, the home's tailnet and trusted proxies, which many clients reach
//!   the server through, get a wider share (`per_local_address`), still short of all of them.
//!   A connection past its address's share is closed at once.
//! - **A request's body must keep coming** (`body_floor`, `body_min_rate`): the time spent
//!   waiting for it may be at most the floor plus the time its bytes so far would take at the
//!   minimum rate. A client that trickles a body is cut off; large uploads (backups, plugin
//!   packages) over a slow link still arrive, however long they take, as long as they keep up
//!   the rate. Time the handler spends between reads doesn't count against the client.
//! - **Accept errors don't end the loop.** Out of file handles (`EMFILE`) waits a moment and
//!   tries again.
//!
//! An authenticated WebSocket is no longer HTTP, so the header timeout doesn't apply to it.
//! Instead the server pings it every `ws_heartbeat` and closes it after three of those with
//! nothing heard (`ws.rs`).

use axum::Router;
use axum::extract::ConnectInfo;
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::time::{Instant, Sleep};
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
    /// Most sockets one address (an IPv6 /64) may hold open at once. `None`: a sixteenth of
    /// `max_connections`, between 16 and 128 (and no more than `per_local_address`).
    pub per_address: Option<usize>,
    /// The same for this machine, the tailnet (100.64.0.0/10, fd7a:115c:a1e0::/48) and the
    /// addresses [`ServeOptions::shared`] names, which many clients reach the server through.
    /// `None`: half of `max_connections`.
    pub per_local_address: Option<usize>,
    /// Addresses many clients share, such as trusted reverse proxies; asked at each connection.
    pub shared: SharedAddresses,
    /// How long a request body may keep the server waiting before any of it counts.
    pub body_floor: Duration,
    /// Bytes per second a request body must keep up, on average, past `body_floor`.
    pub body_min_rate: u64,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            max_connections: None,
            header_timeout: Duration::from_secs(30),
            ws_heartbeat: Duration::from_secs(30),
            per_address: None,
            per_local_address: None,
            shared: SharedAddresses::default(),
            body_floor: Duration::from_secs(60),
            body_min_rate: 4096,
        }
    }
}

/// Which addresses many clients share (see [`ServeOptions::shared`]).
#[derive(Clone, Default)]
pub struct SharedAddresses(pub Option<Arc<dyn Fn(IpAddr) -> bool + Send + Sync>>);

impl std::fmt::Debug for SharedAddresses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "SharedAddresses(..)" } else { "SharedAddresses(none)" })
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
    let per_local = opts.per_local_address.unwrap_or(max / 2).clamp(1, max);
    let per_address = opts.per_address.unwrap_or((max / 16).clamp(16, 128)).clamp(1, per_local);
    let counts = Arc::new(Mutex::new(HashMap::new()));
    let pace = Pace { floor: opts.body_floor, rate: opts.body_min_rate.max(1) };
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
        let ip = addr.ip();
        let share = if is_local(ip) || opts.shared.0.as_ref().is_some_and(|f| f(ip)) { per_local } else { per_address };
        let Some(counted) = Counted::take(&counts, ip, share) else {
            warn_address_full(ip, share);
            continue; // dropping the socket closes it, and frees the slot
        };
        // Without TCP_NODELAY, a WebSocket event sent right after another waits for the client
        // to acknowledge the first (Nagle), and clients delay acknowledgments by up to 40 ms
        // (200 ms on Windows): state changes would arrive late, in clumps.
        if let Err(e) = tcp.set_nodelay(true) {
            tracing::debug!("setting TCP_NODELAY: {e}");
        }
        let app = app.clone();
        let service = tower::service_fn(move |req: hyper::Request<Incoming>| {
            let mut req = req.map(|body| axum::body::Body::new(Paced::new(body, pace)));
            req.extensions_mut().insert(ConnectInfo(addr));
            app.clone().oneshot(req)
        });
        let io = TokioIo::new(Slotted { tcp, _slot: slot, _counted: counted });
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
static LAST_ADDRESS_WARN: AtomicU64 = AtomicU64::new(0);

fn warn_address_full(ip: IpAddr, share: usize) {
    if rate_ok(&LAST_ADDRESS_WARN) {
        tracing::warn!(
            address = %ip,
            "{share} connections are open from one address, the most it may have: new ones from there are closed"
        );
    }
}

/// This machine and the tailnet (Tailscale's addresses).
fn is_local(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || (v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1])),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            v6.is_loopback() || (s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0)
        }
    }
}

/// Connections open per address (an IPv6 /64).
type Counts = Arc<Mutex<HashMap<IpAddr, usize>>>;

/// One connection counted against its address until it's dropped.
struct Counted {
    counts: Counts,
    key: IpAddr,
}

impl Counted {
    /// Counts a connection from `ip`, unless its address has `share` open already.
    fn take(counts: &Counts, ip: IpAddr, share: usize) -> Option<Self> {
        let key = crate::auth::address_of(ip);
        let mut m = counts.lock();
        let n = m.entry(key).or_insert(0);
        if *n >= share {
            return None;
        }
        *n += 1;
        Some(Self { counts: counts.clone(), key })
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        let mut m = self.counts.lock();
        if let Some(n) = m.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.key);
            }
        }
    }
}

/// How fast a request body must arrive (see [`ServeOptions::body_min_rate`]).
#[derive(Debug, Clone, Copy)]
struct Pace {
    floor: Duration,
    rate: u64,
}

/// A request body that fails once it has kept the server waiting longer than its pace allows:
/// the floor, plus the time the bytes received so far would take at the minimum rate. Only
/// time spent waiting for the client counts.
struct Paced<B> {
    inner: B,
    pace: Pace,
    received: u64,
    waited: Duration,
    /// When the current wait began, if the last poll was left waiting.
    since: Option<Instant>,
    timer: Option<Pin<Box<Sleep>>>,
}

impl<B> Paced<B> {
    fn new(inner: B, pace: Pace) -> Self {
        Self { inner, pace, received: 0, waited: Duration::ZERO, since: None, timer: None }
    }

    /// When the current wait runs out.
    fn deadline(&self, since: Instant) -> Instant {
        let earned = Duration::from_millis(self.received.saturating_mul(1000) / self.pace.rate);
        since + (self.pace.floor + earned).saturating_sub(self.waited)
    }
}

/// The error a body that came too slowly ends with.
fn too_slow() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "the request body arrived too slowly")
}

impl<B> Body for Paced<B>
where
    B: Body<Data = Bytes> + Unpin,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Data = Bytes;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(frame) => {
                if let Some(since) = this.since.take() {
                    this.waited += since.elapsed();
                }
                if let Some(Ok(f)) = &frame
                    && let Some(data) = f.data_ref()
                {
                    this.received += data.len() as u64;
                }
                Poll::Ready(frame.map(|f| f.map_err(Into::into)))
            }
            Poll::Pending => {
                let since = *this.since.get_or_insert_with(Instant::now);
                let deadline = this.deadline(since);
                let timer = this.timer.get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline)));
                if timer.deadline() != deadline {
                    timer.as_mut().reset(deadline);
                }
                match timer.as_mut().poll(cx) {
                    Poll::Ready(()) => Poll::Ready(Some(Err(too_slow().into()))),
                    Poll::Pending => Poll::Pending,
                }
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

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
    // Fields drop in this order: the address's count must go down before the slot is freed,
    // or the accept loop can take the freed slot, still see the address at its share, and close
    // the next connection from it at once.
    _counted: Counted,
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    /// A body whose bytes arrive when the test sends them.
    struct Fed(mpsc::UnboundedReceiver<Bytes>);

    impl Body for Fed {
        type Data = Bytes;
        type Error = io::Error;
        fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
            self.0.poll_recv(cx).map(|b| b.map(|b| Ok(Frame::data(b))))
        }
    }

    async fn next(body: &mut Paced<Fed>) -> Option<Result<Frame<Bytes>, Box<dyn std::error::Error + Send + Sync>>> {
        std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await
    }

    fn paced(floor_ms: u64, rate: u64) -> (mpsc::UnboundedSender<Bytes>, Paced<Fed>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (tx, Paced::new(Fed(rx), Pace { floor: Duration::from_millis(floor_ms), rate }))
    }

    /// A body that stops arriving fails once the floor has passed.
    #[tokio::test]
    async fn a_stalled_body_fails_after_the_floor() {
        let (_tx, mut body) = paced(200, 1000);
        let started = std::time::Instant::now();
        let err = next(&mut body).await.unwrap().unwrap_err();
        assert!(err.to_string().contains("too slowly"), "{err}");
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(190) && took < Duration::from_secs(5), "{took:?}");
    }

    /// Bytes that arrive buy more time, at the minimum rate; a trickle below it runs out.
    #[tokio::test]
    async fn bytes_buy_time_at_the_minimum_rate() {
        // 300 bytes at 1000 B/s buy 300 ms on top of the 200 ms floor.
        let (tx, mut body) = paced(200, 1000);
        tx.send(Bytes::from(vec![0; 300])).unwrap();
        assert!(next(&mut body).await.unwrap().is_ok());
        let started = std::time::Instant::now();
        let err = next(&mut body).await.unwrap().unwrap_err();
        let took = started.elapsed();
        assert!(err.to_string().contains("too slowly"));
        assert!(took >= Duration::from_millis(450) && took < Duration::from_secs(5), "{took:?}");
    }

    /// A body that keeps up the rate arrives whole, however long it takes in all; the time the
    /// reader spends elsewhere doesn't count.
    #[tokio::test]
    async fn a_body_that_keeps_up_arrives_whole() {
        let (tx, mut body) = paced(100, 1000);
        let feed = tokio::spawn(async move {
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                tx.send(Bytes::from(vec![0; 100])).unwrap();
            }
        });
        let mut got = 0;
        while got < 800 {
            let frame = next(&mut body).await.unwrap().unwrap();
            got += frame.into_data().unwrap().len();
            // A slow reader: the time between reads isn't the client's.
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        feed.await.unwrap();
        assert_eq!(got, 800);
    }

    /// Connections count by address, an IPv6 address by its /64, and free their count when
    /// dropped.
    #[test]
    fn connections_count_by_address() {
        let counts = Counts::default();
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let a = Counted::take(&counts, ip("2001:db8:1:2::1"), 2).unwrap();
        let _b = Counted::take(&counts, ip("2001:db8:1:2:ffff::9"), 2).unwrap();
        assert!(Counted::take(&counts, ip("2001:db8:1:2::3"), 2).is_none(), "same /64");
        let _c = Counted::take(&counts, ip("2001:db8:1:3::1"), 2).unwrap();
        drop(a);
        assert!(Counted::take(&counts, ip("2001:db8:1:2::3"), 2).is_some());
        assert!(is_local(ip("127.0.0.1")) && is_local(ip("::1")) && is_local(ip("::ffff:127.0.0.1")));
        assert!(is_local(ip("100.101.102.103")) && is_local(ip("fd7a:115c:a1e0::5")));
        assert!(!is_local(ip("192.168.1.10")) && !is_local(ip("100.128.0.1")) && !is_local(ip("2001:db8::1")));
    }
}
