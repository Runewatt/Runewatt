//! Soak: a real server under steady load for a long time, with faults injected along the way.
//! Ignored by default; `soak.yml` runs it on cloud runners for 30 minutes or more:
//!
//! ```sh
//! RUNEWATT_SOAK_SECS=1800 cargo test --release -p runewatt-server --test soak -- --ignored --nocapture
//! ```
//!
//! The run has three segments, with a restart between each one (same config dir), each on a
//! runtime of its own that is dropped at the restart, as `main.rs` runs each generation. Each
//! segment has state writes, service calls, automation runs, history reads, WebSocket clients
//! that come and go (some drop mid-stream), and a stream of bad requests. The middle segment
//! also damages `history.db` (in place) and `traces.db` (rewritten) while they're open.
//!
//! What must hold: a health probe never fails or times out; no handler or loop panics; the live
//! heap stops growing; history still reaches the disk after the damage; the files check clean.
//!
//! The server runs inside the test process, so rss is the server plus the load. The live heap
//! (bytes allocated and not yet freed, counted at the global allocator) is what's checked: rss
//! also holds freed memory the allocator keeps for reuse, which glibc's malloc does in large
//! amounts under this load (a single thread arena holding 160 MiB with 3 MiB in use), so rss is
//! logged for information only. Each minute, and after each shutdown, the log has both.

use futures::{SinkExt, StreamExt};
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// Counts live heap bytes at the global allocator, so the figure means the same whichever
/// allocator is underneath. The count is spread over cache lines by thread, so counting doesn't
/// make every allocation in the process contend for one.
#[allow(unsafe_code, reason = "a global allocator that passes every call through and counts bytes")]
mod live {
    use std::alloc::{GlobalAlloc, Layout};
    use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

    /// The allocator underneath: the server's own (main.rs).
    static INNER: mimalloc::MiMalloc = mimalloc::MiMalloc;

    const STRIPES: usize = 64;

    #[repr(align(128))]
    struct Stripe(AtomicIsize);

    static COUNTS: [Stripe; STRIPES] = [const { Stripe(AtomicIsize::new(0)) }; STRIPES];

    fn stripe() -> &'static AtomicIsize {
        // A const thread-local without a destructor: reading its address never allocates or
        // fails, even while a thread is being torn down.
        thread_local! { static MARK: u8 = const { 0 }; }
        let at = MARK.with(|m| std::ptr::from_ref(m) as usize);
        &COUNTS[(at.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) % STRIPES].0
    }

    pub struct Counting;

    // SAFETY: every call goes to INNER unchanged; the counting touches no allocator state.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller's contract, passed on.
            let p = unsafe { INNER.alloc(layout) };
            if !p.is_null() {
                stripe().fetch_add(layout.size() as isize, Relaxed);
            }
            p
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller's contract, passed on.
            let p = unsafe { INNER.alloc_zeroed(layout) };
            if !p.is_null() {
                stripe().fetch_add(layout.size() as isize, Relaxed);
            }
            p
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: the caller's contract, passed on.
            unsafe { INNER.dealloc(ptr, layout) };
            stripe().fetch_sub(layout.size() as isize, Relaxed);
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            // SAFETY: the caller's contract, passed on.
            let p = unsafe { INNER.realloc(ptr, layout, new_size) };
            if !p.is_null() {
                stripe().fetch_add(new_size as isize - layout.size() as isize, Relaxed);
            }
            p
        }
    }

    /// Bytes allocated and not yet freed, across the process.
    pub fn bytes() -> u64 {
        COUNTS.iter().map(|s| s.0.load(Relaxed)).sum::<isize>().max(0) as u64
    }
}

#[global_allocator]
static ALLOCATOR: live::Counting = live::Counting;

/// The live heap, in MiB.
fn live_mib() -> u64 {
    live::bytes() >> 20
}

/// The highest live heap seen since the last call, in MiB, sampled every 50 ms by a thread
/// that starts with the first call. Catches peaks that come and go between log lines.
fn peak_mib() -> u64 {
    static PEAK: AtomicU64 = AtomicU64::new(0);
    static SAMPLER: std::sync::Once = std::sync::Once::new();
    SAMPLER.call_once(|| {
        std::thread::spawn(|| {
            loop {
                PEAK.fetch_max(live::bytes(), Relaxed);
                std::thread::sleep(Duration::from_millis(50));
            }
        });
    });
    PEAK.swap(live::bytes(), Relaxed).max(live::bytes()) >> 20
}
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio_tungstenite::tungstenite::Message;

const LAMP: &str = "light.living_room_lamp";
/// Distinct entities the writers cycle through.
const SENSORS: u64 = 300;

async fn start(dir: std::path::PathBuf) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir,
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions { enabled: false, ..Default::default() },
        history_days: 7,
        trace_days: 7,
        ..Default::default()
    })
    .await
    .unwrap()
}

/// Resident memory of this process, in MiB (0 where it can't be read cheaply).
fn rss_mib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .map_or(0, |kb| kb / 1024)
}

/// What glibc's malloc holds, in MiB: `used` is in allocations (arena chunks plus big mmapped
/// blocks), `free` is freed memory it keeps for reuse instead of returning to the system. Zero
/// where the allocator isn't glibc's.
#[derive(Clone, Copy, Debug, Default)]
struct Heap {
    used: u64,
    free: u64,
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[allow(unsafe_code, reason = "glibc's allocator counters (mallinfo2, malloc_trim, malloc_stats)")]
mod glibc {
    use super::Heap;

    pub fn heap() -> Heap {
        // SAFETY: mallinfo2 only reads the allocator's own counters (glibc 2.33+).
        let m = unsafe { libc::mallinfo2() };
        let mib = |b: usize| (b >> 20) as u64;
        Heap { used: mib(m.uordblks + m.hblkhd), free: mib(m.fordblks) }
    }

    pub fn trim() {
        // SAFETY: malloc_trim only hands free pages the allocator holds back to the system.
        unsafe { libc::malloc_trim(0) };
    }

    /// Per-arena totals, on stderr (in the soak log under --nocapture).
    pub fn arena_stats() {
        // SAFETY: malloc_stats only prints the allocator's counters.
        unsafe { libc::malloc_stats() };
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
mod glibc {
    use super::Heap;

    pub fn heap() -> Heap {
        Heap::default()
    }

    pub fn trim() {}

    pub fn arena_stats() {}
}

use glibc::{arena_stats, heap};

/// SQLite's own memory, in MiB, and the most it held since the last call. SQLite allocates
/// with the C allocator, past the counting wrapper, and keeps temp tables and sorts in memory.
#[allow(unsafe_code, reason = "SQLite's memory counters")]
fn sqlite_mib() -> (u64, u64) {
    // SAFETY: both only read SQLite's counters (the second also resets its high-water mark).
    let (used, peak) = unsafe { (rusqlite::ffi::sqlite3_memory_used(), rusqlite::ffi::sqlite3_memory_highwater(1)) };
    ((used.max(0) as u64) >> 20, (peak.max(0) as u64) >> 20)
}

/// Hands freed memory back to the system; returns rss afterwards.
fn trim() -> u64 {
    glibc::trim();
    rss_mib()
}

fn open_fds() -> usize {
    std::fs::read_dir("/proc/self/fd").map_or(0, Iterator::count)
}

/// One line of memory figures for the log; `server` is the server's runtime while it runs.
fn memory_line(server: Option<&tokio::runtime::Runtime>) -> String {
    let h = heap();
    let tasks = |rt: &tokio::runtime::Handle| rt.metrics().num_alive_tasks();
    let server_tasks = server.map_or_else(|| "-".to_owned(), |rt| tasks(rt.handle()).to_string());
    let (sqlite, sqlite_peak) = sqlite_mib();
    format!(
        "rss {} MiB, live heap {} MiB (peak {}); sqlite {} MiB (peak {}); glibc in use {} MiB, held free {} MiB; tasks: {} server, {} load; {} fds, {} threads",
        rss_mib(),
        live_mib(),
        peak_mib(),
        sqlite,
        sqlite_peak,
        h.used,
        h.free,
        server_tasks,
        tasks(&tokio::runtime::Handle::current()),
        open_fds(),
        threads()
    )
}

fn threads() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find(|l| l.starts_with("Threads:")).and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

/// Overwrite every page after the header with garbage while the server has the file open:
/// in place, as a failing disk might, or by rewriting the whole file, which truncates it for a
/// moment, as a careless backup or copy might.
fn damage(path: &Path, in_place: bool) -> bool {
    use std::io::{Seek, Write};
    let Ok(mut bytes) = std::fs::read(path) else { return false };
    if bytes.len() < 2 * 4096 {
        return false;
    }
    let page = (u16::from_be_bytes([bytes[16], bytes[17]]) as usize).clamp(512, 65536);
    for (i, b) in bytes[page..].iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(31) ^ 0xA5;
    }
    if !in_place {
        return std::fs::write(path, &bytes).is_ok();
    }
    let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(path) else { return false };
    f.seek(std::io::SeekFrom::Start(page as u64)).is_ok() && f.write_all(&bytes[page..]).is_ok()
}

fn set_aside(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".corrupt-"))
        .count()
}

#[derive(Default)]
struct Counts {
    writes: AtomicU64,
    calls: AtomicU64,
    reads: AtomicU64,
    events: AtomicU64,
    ws_sessions: AtomicU64,
    abuse: AtomicU64,
    /// Failures of requests that should have worked.
    failures: AtomicU64,
    probes: AtomicU64,
    probe_failures: AtomicU64,
    probe_max_ms: AtomicU64,
}

impl Counts {
    fn fail(&self, what: &str, e: impl std::fmt::Display) {
        if self.failures.fetch_add(1, Relaxed) < 20 {
            eprintln!("SOAK failure: {what}: {e}");
        }
    }
}

struct Load {
    base: String,
    addr: std::net::SocketAddr,
    token: String,
    http: reqwest::Client,
    counts: Arc<Counts>,
    stop: Arc<AtomicBool>,
}

impl Load {
    fn running(&self) -> bool {
        !self.stop.load(Relaxed)
    }

    async fn ok(&self, what: &str, rb: reqwest::RequestBuilder) -> Option<reqwest::Response> {
        match rb.bearer_auth(&self.token).timeout(Duration::from_secs(10)).send().await {
            Ok(r) if r.status().is_success() => Some(r),
            Ok(r) => {
                self.counts.fail(what, r.status());
                None
            }
            Err(e) => {
                self.counts.fail(what, format!("{e:?}"));
                None
            }
        }
    }

    async fn writer(self: Arc<Self>, n: u64) {
        let mut i = n;
        while self.running() {
            let id = format!("sensor.soak_{}", i % SENSORS);
            let body = json!({"state": (i % 1000).to_string(), "attributes": {"unit_of_measurement": "W", "seq": i, "pad": "x".repeat((i % 7) as usize * 40)}});
            if self.ok("write", self.http.post(format!("{}/api/states/{id}", self.base)).json(&body)).await.is_some() {
                self.counts.writes.fetch_add(1, Relaxed);
            }
            i += 7;
        }
    }

    async fn caller(self: Arc<Self>) {
        while self.running() {
            let r =
                self.http.post(format!("{}/api/services/light/toggle", self.base)).json(&json!({"entity_id": LAMP}));
            if self.ok("service call", r).await.is_some() {
                self.counts.calls.fetch_add(1, Relaxed);
            }
            // Automation runs (each one is a trace for traces.db).
            if self.ok("event", self.http.post(format!("{}/api/events/soak_go", self.base))).await.is_some() {
                self.counts.calls.fetch_add(1, Relaxed);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn reader(self: Arc<Self>) {
        let mut i = 0u64;
        while self.running() {
            let ids: Vec<String> = (0..10).map(|k| format!("sensor.soak_{}", (i * 10 + k) % SENSORS)).collect();
            let start = (chrono::Utc::now() - chrono::Duration::days(2)).format("%Y-%m-%dT%H:%M:%SZ");
            let url = format!("{}/api/runewatt/history?entity_ids={}&start_time={start}", self.base, ids.join(","));
            let r = self.http.get(url);
            if self.ok("history", r).await.is_some() {
                self.counts.reads.fetch_add(1, Relaxed);
            }
            if self.ok("states", self.http.get(format!("{}/api/states", self.base))).await.is_some() {
                self.counts.reads.fetch_add(1, Relaxed);
            }
            let traces = self.http.get(format!("{}/api/runewatt/automations/soak_echo/traces", self.base));
            if self.ok("traces", traces).await.is_some() {
                self.counts.reads.fetch_add(1, Relaxed);
            }
            i += 1;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Connect, subscribe, read for a while, then leave: politely, abruptly, or after
    /// sending junk.
    async fn websocket(self: Arc<Self>, n: u64) {
        let mut round = n;
        while self.running() {
            round += 1;
            let Ok(Ok((mut ws, _))) = tokio::time::timeout(
                Duration::from_secs(10),
                tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", self.addr)),
            )
            .await
            else {
                self.counts.fail("websocket connect", "timed out or refused");
                continue;
            };
            let _ = ws.next().await;
            let _ =
                ws.send(Message::Text(json!({"type": "auth", "access_token": self.token}).to_string().into())).await;
            let _ = ws.next().await;
            let _ = ws
                .send(Message::Text(
                    json!({"id": 1, "type": "subscribe_events", "event_type": "state_changed"}).to_string().into(),
                ))
                .await;
            self.counts.ws_sessions.fetch_add(1, Relaxed);
            let until = Instant::now() + Duration::from_millis(300 + (round * 397) % 2700);
            while Instant::now() < until && self.running() {
                match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
                    Ok(Some(Ok(Message::Text(_)))) => {
                        self.counts.events.fetch_add(1, Relaxed);
                    }
                    Ok(Some(Ok(_))) => {}
                    Ok(Some(Err(e))) => {
                        self.counts.fail("websocket read", e);
                        break;
                    }
                    Ok(None) => {
                        self.counts.fail("websocket read", "closed by the server");
                        break;
                    }
                    Err(_) => {}
                }
            }
            match round % 4 {
                0 => {
                    let _ = ws.close(None).await;
                }
                1 => {
                    let _ = ws.send(Message::Text("{not json".into())).await;
                    let _ = ws.send(Message::Binary(vec![0xFF; 64].into())).await;
                }
                2 => {
                    let _ = ws.send(Message::Text(json!({"id": 1, "type": "ping"}).to_string().into())).await;
                }
                // Dropped without a close frame, mid-stream.
                _ => {}
            }
        }
    }

    /// Requests that must be refused without hurting anything else.
    async fn abuse(self: Arc<Self>) {
        let mut i = 0u64;
        while self.running() {
            i += 1;
            let base = &self.base;
            match i % 6 {
                0 => {
                    let _ = self
                        .http
                        .post(format!("{base}/api/states/sensor.x"))
                        .bearer_auth(&self.token)
                        .body("{trunc")
                        .send()
                        .await;
                }
                1 => {
                    let big = "x".repeat(3 << 20);
                    let _ = self
                        .http
                        .post(format!("{base}/api/events/big"))
                        .bearer_auth(&self.token)
                        .body(big)
                        .send()
                        .await;
                }
                2 => {
                    let _ = self.http.get(format!("{base}/api/states")).bearer_auth("hth_not_a_token").send().await;
                }
                3 => {
                    // Half a request, then gone.
                    if let Ok(mut s) = tokio::net::TcpStream::connect(self.addr).await {
                        let _ = s
                            .write_all(
                                b"POST /api/states/sensor.y HTTP/1.1\r\nHost: x\r\nContent-Length: 1000\r\n\r\n{\"st",
                            )
                            .await;
                    }
                }
                4 => {
                    // A WebSocket that never authenticates (the server times it out).
                    let addr = self.addr;
                    let stop = self.stop.clone();
                    tokio::spawn(async move {
                        if let Ok((mut ws, _)) =
                            tokio_tungstenite::connect_async(format!("ws://{addr}/api/websocket")).await
                        {
                            while !stop.load(Relaxed) && ws.next().await.is_some_and(|m| m.is_ok()) {}
                        }
                    });
                }
                _ => {
                    let _ = self
                        .http
                        .post(format!("{base}/api/services/light/turn_on"))
                        .bearer_auth(&self.token)
                        .json(&json!({"entity_id": ["light.nope", 3, null], "brightness": "very"}))
                        .send()
                        .await;
                }
            }
            self.counts.abuse.fetch_add(1, Relaxed);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn probe(self: Arc<Self>) {
        while self.running() {
            let t = Instant::now();
            let r = self
                .http
                .get(format!("{}/api/", self.base))
                .bearer_auth(&self.token)
                .timeout(Duration::from_secs(5))
                .send()
                .await;
            let ms = t.elapsed().as_millis() as u64;
            self.counts.probes.fetch_add(1, Relaxed);
            self.counts.probe_max_ms.fetch_max(ms, Relaxed);
            if !r.is_ok_and(|r| r.status().is_success()) {
                self.counts.probe_failures.fetch_add(1, Relaxed);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

async fn put_automation(server: &Server, token: &str) {
    let r = reqwest::Client::new()
        .put(format!("http://{}/api/runewatt/automations/soak_echo", server.local_addr))
        .bearer_auth(token)
        .json(&json!({"id": "soak_echo", "alias": "Soak echo", "mode": "parallel", "max": 50,
            "triggers": [{"trigger": "event", "event_type": "soak_go"}],
            "actions": [{"action": "light.turn_on", "target": {"entity_id": LAMP}}]}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}: {}", r.status(), r.text().await.unwrap_or_default());
}

/// Rows in `history.db` written at or after `since`, read straight from the file.
fn rows_since(dir: &Path, since: chrono::DateTime<chrono::Utc>) -> (i64, String) {
    let c = rusqlite::Connection::open(dir.join("history.db")).unwrap();
    let check: String = c.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).unwrap_or_else(|e| e.to_string());
    let n = c
        .query_row("SELECT count(*) FROM states WHERE ts >= ?1", [since.timestamp_micros()], |r| r.get(0))
        .unwrap_or(-1);
    (n, check)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "long: run by soak.yml, or by hand with --ignored"]
async fn soak() {
    let filter = std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into());
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_test_writer().try_init();
    let total =
        Duration::from_secs(std::env::var("RUNEWATT_SOAK_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(30));
    let segment = total / 3;
    let dir = tempfile::tempdir().unwrap();
    let panics_before = runewatt_core::guard::panics();
    let mut token = None;
    // Live heap at each segment's end (load stopped) and after each shutdown.
    let mut ends = Vec::new();
    let mut afters = Vec::new();

    let mut last_start = chrono::Utc::now();

    for seg in 0..3 {
        // The server's own runtime, as main.rs gives each generation: dropping it at the restart
        // ends whatever the server left running. The load runs on the test's runtime.
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().unwrap();
        let server = rt.spawn(start(dir.path().to_owned())).await.unwrap();
        let token = token.get_or_insert_with(|| server.initial_token.clone().unwrap()).clone();
        put_automation(&server, &token).await;
        let counts = Arc::new(Counts::default());
        let stop = Arc::new(AtomicBool::new(false));
        let load = Arc::new(Load {
            base: format!("http://{}", server.local_addr),
            addr: server.local_addr,
            token: token.clone(),
            http: reqwest::Client::new(),
            counts: counts.clone(),
            stop: stop.clone(),
        });
        let mut tasks = Vec::new();
        for n in 0..4 {
            tasks.push(tokio::spawn(load.clone().writer(n)));
            tasks.push(tokio::spawn(load.clone().websocket(n)));
        }
        for _ in 0..2 {
            tasks.push(tokio::spawn(load.clone().caller()));
            tasks.push(tokio::spawn(load.clone().reader()));
        }
        tasks.push(tokio::spawn(load.clone().abuse()));
        tasks.push(tokio::spawn(load.clone().probe()));

        let started = Instant::now();
        last_start = chrono::Utc::now();
        let mut damaged = false;
        // A line every 10 s in the first minute (where a restart's peak is), then every minute.
        println!("SOAK segment {seg} at 0:00: {}", memory_line(Some(&rt)));
        let mut next = 10;
        while started.elapsed() < segment {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let secs = started.elapsed().as_secs();
            if secs >= next {
                println!("SOAK segment {seg} at {}:{:02}: {}", secs / 60, secs % 60, memory_line(Some(&rt)));
                next = if next < 60 { next + 10 } else { next + 60 };
            }
            if seg == 1 && !damaged && started.elapsed() >= segment / 3 {
                let h = damage(&dir.path().join("history.db"), true);
                let t = damage(&dir.path().join("traces.db"), false);
                eprintln!("SOAK damaged history.db: {h}, traces.db: {t}");
                damaged = true;
            }
        }
        stop.store(true, Relaxed);
        for t in tasks {
            tokio::time::timeout(Duration::from_secs(30), t)
                .await
                .expect("a load task hung")
                .expect("a load task panicked");
        }
        ends.push(live_mib());
        let c = &counts;
        let line = format!(
            "segment {seg}: {} writes, {} calls, {} reads, {} ws sessions / {} messages, {} bad requests; \
             {} failures; probe {} ok of {}, slowest {} ms; live heap {} MiB, rss {} MiB, {} threads",
            c.writes.load(Relaxed),
            c.calls.load(Relaxed),
            c.reads.load(Relaxed),
            c.ws_sessions.load(Relaxed),
            c.events.load(Relaxed),
            c.abuse.load(Relaxed),
            c.failures.load(Relaxed),
            c.probes.load(Relaxed) - c.probe_failures.load(Relaxed),
            c.probes.load(Relaxed),
            c.probe_max_ms.load(Relaxed),
            ends.last().unwrap(),
            rss_mib(),
            threads(),
        );
        println!("SOAK {line}");
        println!("SOAK segment {seg} end: {}", memory_line(Some(&rt)));

        assert_eq!(c.probe_failures.load(Relaxed), 0, "the health probe failed during segment {seg}");
        assert!(
            c.writes.load(Relaxed) > 0 && c.events.load(Relaxed) > 0 && c.reads.load(Relaxed) > 0,
            "no load got through"
        );
        // Requests that should work, failing while the databases are being replaced, are
        // tolerated in the damaged segment only (at most a handful).
        let allowed = if seg == 1 { 10 } else { 0 };
        assert!(c.failures.load(Relaxed) <= allowed, "{} requests failed in segment {seg}", c.failures.load(Relaxed));
        arena_stats();
        rt.spawn(server.shutdown()).await.unwrap().unwrap();
        tokio::task::spawn_blocking(move || rt.shutdown_timeout(Duration::from_secs(5))).await.unwrap();
        drop(load);
        // What outlives the server: anything still in use here is held by something other
        // than a running server (a leak across restarts, or the load's own client state).
        tokio::time::sleep(Duration::from_secs(2)).await;
        afters.push(live_mib());
        println!("SOAK segment {seg} after shutdown: {}", memory_line(None));
    }
    let before = rss_mib();
    println!("SOAK end: rss {before} MiB, {} MiB after returning freed memory to the system", trim());

    let (rows, check) = rows_since(dir.path(), last_start);
    let check = check.replace('\n', " ");
    let aside = set_aside(dir.path());
    let panics = runewatt_core::guard::panics() - panics_before;
    println!(
        "SOAK after: {rows} history rows from the last segment on disk, quick_check {check}, {aside} damaged files set aside, {panics} panics"
    );
    assert_eq!(panics, 0, "a handler or loop panicked");
    assert_eq!(check, "ok", "history.db is damaged after the run");
    assert!(rows > 0, "history stopped reaching the disk");
    assert!(aside >= 1, "the damage was never noticed");
    // Memory is bounded: past the first segment (caches warm), the live heap levels off, and a
    // stopped server leaves nothing behind. Seen on cloud runs: a live heap of about 100 MiB at
    // each segment's end, and 86-88 MiB after each shutdown while all three servers shared one
    // runtime (about 1 MiB more per restart). The bounds leave room for noise, not for a leak.
    let grew = |v: &[u64]| v[2].saturating_sub(v[0]);
    assert!(
        grew(&ends) < 64,
        "the live heap grew {} MiB from the first segment's end to the last ({ends:?})",
        grew(&ends)
    );
    assert!(
        grew(&afters) < 32,
        "stopped servers left {} MiB more live heap behind by the last restart ({afters:?})",
        grew(&afters)
    );
}
