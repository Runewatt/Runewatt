//! Clients that connect and then misbehave can't hold the server down (docs/resilience.md,
//! "Connections"): sockets that never finish a request are closed, and the number open at once
//! is capped, WebSockets included, so the server never runs out of file handles. A WebSocket
//! whose client goes silent is closed too.

use futures::{SinkExt, StreamExt};
use runewatt_api::serve::ServeOptions;
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

async fn start(dir: &Path, max_connections: usize) -> Server {
    start_with(dir, max_connections, Duration::from_secs(30)).await
}

async fn start_with(dir: &Path, max_connections: usize, ws_heartbeat: Duration) -> Server {
    start_opts(
        dir,
        ServeOptions {
            max_connections: Some(max_connections),
            header_timeout: Duration::from_secs(1),
            ws_heartbeat,
            // These tests connect from one address; the share per address has its own test.
            per_local_address: Some(max_connections),
            ..Default::default()
        },
    )
    .await
}

async fn start_opts(dir: &Path, http: ServeOptions) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { enabled: false, ..Default::default() },
        history_days: 0,
        trace_days: 0,
        http,
        ..Default::default()
    })
    .await
    .unwrap()
}

async fn get(addr: SocketAddr, token: &str, wait: Duration) -> Result<reqwest::StatusCode, reqwest::Error> {
    reqwest::Client::builder()
        .timeout(wait)
        .build()
        .unwrap()
        .get(format!("http://{addr}/api/"))
        .bearer_auth(token)
        .send()
        .await
        .map(|r| r.status())
}

/// Waits for the server to close `sock`, returning how long that took, or panics after `wait`.
async fn closed_within(sock: &mut TcpStream, wait: Duration) -> Duration {
    let start = Instant::now();
    let mut buf = [0u8; 4096];
    loop {
        match tokio::time::timeout(wait.saturating_sub(start.elapsed()), sock.read(&mut buf)).await {
            Ok(Ok(0) | Err(_)) => return start.elapsed(),
            Ok(Ok(_)) => continue, // a response (408, say) before the close
            Err(_) => panic!("the server kept the socket open for {wait:?}"),
        }
    }
}

/// Sockets that connect and send nothing, or stop halfway through a request's head, are closed
/// once the header timeout passes. More of them than the connection cap only delays a real
/// request, which gets through as soon as they're closed. Before, each one stayed open for good:
/// enough of them would use up the server's file handles, and with them its saves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sockets_that_never_finish_a_request_are_closed() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path(), 16).await;
    let token = s.initial_token.clone().unwrap();
    let addr = s.local_addr;

    let mut socks = Vec::new();
    for i in 0..40 {
        let mut sock = TcpStream::connect(addr).await.unwrap();
        if i % 2 == 1 {
            sock.write_all(b"GET /api/ HTTP/1.1\r\nHost: runewatt\r\nAuthor").await.unwrap();
        }
        socks.push(sock);
    }
    // 40 stalled sockets against 16 slots: three rounds of 1 s timeouts at most.
    let started = Instant::now();
    assert_eq!(get(addr, &token, Duration::from_secs(20)).await.unwrap(), 200);
    assert!(started.elapsed() < Duration::from_secs(10), "took {:?}", started.elapsed());
    for sock in &mut socks {
        closed_within(sock, Duration::from_secs(15)).await;
    }
    s.shutdown().await.unwrap();
}

/// A keep-alive connection left idle after its response is closed too.
#[tokio::test]
async fn an_idle_keep_alive_connection_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path(), 16).await;
    let token = s.initial_token.clone().unwrap();
    let mut sock = TcpStream::connect(s.local_addr).await.unwrap();
    let req = format!("GET /api/ HTTP/1.1\r\nHost: runewatt\r\nAuthorization: Bearer {token}\r\n\r\n");
    sock.write_all(req.as_bytes()).await.unwrap();
    let mut head = [0u8; 12];
    sock.read_exact(&mut head).await.unwrap();
    assert_eq!(&head, b"HTTP/1.1 200");
    let took = closed_within(&mut sock, Duration::from_secs(10)).await;
    assert!(took >= Duration::from_millis(500), "closed after {took:?}, before the timeout");
    s.shutdown().await.unwrap();
}

async fn open_ws(
    addr: SocketAddr,
    token: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/websocket")).await.unwrap();
    let _required = ws.next().await;
    ws.send(Message::text(serde_json::json!({"type": "auth", "access_token": token}).to_string())).await.unwrap();
    let Some(Ok(Message::Text(ok))) = ws.next().await else { panic!("no auth reply") };
    assert!(ok.contains("auth_ok"), "{ok}");
    ws
}

async fn ping(ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>, id: u64) {
    ws.send(Message::text(serde_json::json!({"id": id, "type": "ping"}).to_string())).await.unwrap();
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("no pong");
        if let Some(Ok(Message::Text(t))) = msg
            && t.contains("pong")
        {
            return;
        }
    }
}

/// An authenticated WebSocket is no longer HTTP: it stays open past the header timeout. It
/// keeps its connection slot while open, so WebSockets count against the cap, and closing one
/// lets the next connection in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn websockets_outlive_the_header_timeout_and_count_against_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path(), 3).await;
    let token = s.initial_token.clone().unwrap();
    let addr = s.local_addr;

    let mut sockets = Vec::new();
    for _ in 0..3 {
        sockets.push(open_ws(addr, &token).await);
    }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    for (i, ws) in sockets.iter_mut().enumerate() {
        ping(ws, i as u64 + 1).await;
    }
    // Every slot is taken: a fourth connection waits.
    assert!(get(addr, &token, Duration::from_millis(1500)).await.is_err(), "a fourth connection got in");
    let mut first = sockets.remove(0);
    first.close(None).await.unwrap();
    drop(first);
    assert_eq!(get(addr, &token, Duration::from_secs(10)).await.unwrap(), 200);
    for (i, ws) in sockets.iter_mut().enumerate() {
        ping(ws, i as u64 + 10).await;
    }
    s.shutdown().await.unwrap();
}

/// A WebSocket whose client stops answering, as one that left the network without closing
/// does, is closed after three heartbeats with nothing heard, and its slot is freed. One whose
/// client keeps reading answers the pings and stays open. Before, the silent one stayed open for
/// good: with no subscriptions nothing is ever written to it, so no write fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_websocket_whose_client_goes_silent_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let beat = Duration::from_millis(300);
    let s = start_with(dir.path(), 2, beat).await;
    let token = s.initial_token.clone().unwrap();
    let addr = s.local_addr;

    let mut silent = open_ws(addr, &token).await;
    let mut alive = open_ws(addr, &token).await;
    // Reading is what answers the server's pings; the silent client never reads.
    let started = Instant::now();
    let mut id = 0;
    while started.elapsed() < beat * 8 {
        id += 1;
        ping(&mut alive, id).await;
        tokio::time::sleep(beat / 3).await;
    }
    // Its slot is free again: with a cap of 2, this request gets in only once it's closed.
    assert_eq!(get(addr, &token, Duration::from_secs(10)).await.unwrap(), 200);
    let gone = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match silent.next().await {
                Some(Ok(Message::Ping(_))) => continue,
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(other)) => panic!("unexpected {other:?}"),
            }
        }
    })
    .await;
    assert!(gone.is_ok(), "the silent client's socket is still open");
    ping(&mut alive, id + 1).await;
    s.shutdown().await.unwrap();
}

/// A request body sent a byte at a time is cut off once it falls behind the minimum rate, and
/// its socket closed, while a body that keeps up arrives. Before, a client could hold a
/// connection slot for good by trickling a body.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trickled_request_body_is_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    let s = start_opts(
        dir.path(),
        ServeOptions {
            max_connections: Some(16),
            body_floor: Duration::from_secs(1),
            body_min_rate: 1000,
            ..Default::default()
        },
    )
    .await;
    let token = s.initial_token.clone().unwrap();
    let mut sock = TcpStream::connect(s.local_addr).await.unwrap();
    let head = format!(
        "POST /api/events/test_event HTTP/1.1\r\nHost: runewatt\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 100000\r\n\r\n{{"
    );
    sock.write_all(head.as_bytes()).await.unwrap();
    let trickle = async {
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if sock.write_all(b" ").await.is_err() {
                break;
            }
        }
    };
    // 1 s floor plus a few bytes' worth: well before 10 s.
    let _ = tokio::time::timeout(Duration::from_secs(10), trickle).await;
    closed_within(&mut sock, Duration::from_secs(5)).await;

    // A body that keeps up gets its answer.
    let resp = reqwest::Client::new()
        .post(format!("http://{}/api/events/test_event", s.local_addr))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success(), "{}", resp.status());
    s.shutdown().await.unwrap();
}

/// One address may hold only its share of the connections: past it, new ones from there are
/// closed at once, and another connection gets in once one closes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_address_holds_only_its_share_of_connections() {
    let dir = tempfile::tempdir().unwrap();
    let s = start_opts(
        dir.path(),
        ServeOptions { max_connections: Some(16), per_local_address: Some(2), ..Default::default() },
    )
    .await;
    let token = s.initial_token.clone().unwrap();
    let addr = s.local_addr;
    let mut a = open_ws(addr, &token).await;
    let b = open_ws(addr, &token).await;
    let mut third = TcpStream::connect(addr).await.unwrap();
    let took = closed_within(&mut third, Duration::from_secs(5)).await;
    assert!(took < Duration::from_secs(1), "closed after {took:?}");
    ping(&mut a, 1).await;
    drop(b);
    // The server notices the close and frees the count.
    let mut ok = false;
    for _ in 0..50 {
        if get(addr, &token, Duration::from_secs(2)).await.is_ok_and(|st| st == 200) {
            ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(ok, "no connection got in after one closed");
    s.shutdown().await.unwrap();
}
