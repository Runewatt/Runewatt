//! A tiny RTSP camera for tests: serves `fixtures/camera.h264` (160x120 H.264, 10 fps, a key
//! frame every second) in a loop, over interleaved TCP, optionally behind Basic auth. It counts
//! how many sessions started playing and how many are connected now.

#![allow(dead_code, reason = "shared by several test binaries, each using part of it")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

pub const FIXTURE: &[u8] = include_bytes!("../fixtures/camera.h264");

#[derive(Default)]
pub struct Counters {
    /// Sessions that reached PLAY.
    pub plays: AtomicUsize,
    /// Connections open now.
    pub open: AtomicUsize,
}

pub struct TestCamera {
    pub addr: SocketAddr,
    pub counters: Arc<Counters>,
    conns: Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for TestCamera {
    fn drop(&mut self) {
        self.task.abort();
        self.kick();
    }
}

impl TestCamera {
    pub fn url(&self) -> String {
        format!("rtsp://{}/stream", self.addr)
    }
    pub fn plays(&self) -> usize {
        self.counters.plays.load(Ordering::SeqCst)
    }
    pub fn open(&self) -> usize {
        self.counters.open.load(Ordering::SeqCst)
    }
    /// Drop every connection (as a camera that reboots), but keep listening.
    pub fn kick(&self) {
        for c in self.conns.lock().unwrap().drain(..) {
            c.abort();
        }
    }
}

/// Split Annex B into NAL units (without start codes).
pub fn nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (k, &s) in starts.iter().enumerate() {
        let mut e = starts.get(k + 1).map(|n| n - 3).unwrap_or(data.len());
        while e > s && data[e - 1] == 0 {
            e -= 1;
        }
        out.push(&data[s..e]);
    }
    out
}

/// Access units: the NALs up to and including each picture's slice.
fn access_units(data: &[u8]) -> Vec<Vec<&[u8]>> {
    let mut aus = Vec::new();
    let mut cur = Vec::new();
    for n in nals(data) {
        let t = n[0] & 0x1f;
        cur.push(n);
        if t == 1 || t == 5 {
            aus.push(std::mem::take(&mut cur));
        }
    }
    aus
}

fn sdp(addr: SocketAddr) -> String {
    let all = nals(FIXTURE);
    let sps = all.iter().find(|n| n[0] & 0x1f == 7).unwrap();
    let pps = all.iter().find(|n| n[0] & 0x1f == 8).unwrap();
    format!(
        "v=0\r\no=- 0 0 IN IP4 {ip}\r\ns=Test camera\r\nc=IN IP4 {ip}\r\nt=0 0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n\
         a=fmtp:96 packetization-mode=1;profile-level-id={pl:02X}{pc:02X}{lv:02X};sprop-parameter-sets={s},{p}\r\na=control:trackID=0\r\n",
        ip = addr.ip(),
        pl = sps[1],
        pc = sps[2],
        lv = sps[3],
        s = B64.encode(sps),
        p = B64.encode(pps),
    )
}

pub async fn start(creds: Option<(&str, &str)>) -> TestCamera {
    start_at("127.0.0.1".parse().unwrap(), creds).await
}

/// A camera listening on `ip` (for tests that need a LAN address, not loopback).
pub async fn start_at(ip: std::net::IpAddr, creds: Option<(&str, &str)>) -> TestCamera {
    let listener = TcpListener::bind(SocketAddr::new(ip, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counters = Arc::new(Counters::default());
    let auth = creds.map(|(u, p)| format!("Basic {}", B64.encode(format!("{u}:{p}"))));
    let c = counters.clone();
    let conns: Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>> = Arc::default();
    let cs = conns.clone();
    let task = tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let (c, auth) = (c.clone(), auth.clone());
            struct Open(Arc<Counters>);
            impl Drop for Open {
                fn drop(&mut self) {
                    self.0.open.fetch_sub(1, Ordering::SeqCst);
                }
            }
            c.open.fetch_add(1, Ordering::SeqCst);
            let h = tokio::spawn(async move {
                let _open = Open(c.clone());
                let _ = serve(sock, addr, auth, c.clone()).await;
            });
            let mut g = cs.lock().unwrap();
            g.retain(|h| !h.is_finished());
            g.push(h);
        }
    });
    TestCamera { addr, counters, conns, task }
}

/// Aborts its tasks when dropped, so a kicked connection really closes.
struct Tasks(Vec<tokio::task::JoinHandle<()>>);
impl Drop for Tasks {
    fn drop(&mut self) {
        self.0.iter().for_each(tokio::task::JoinHandle::abort);
    }
}

async fn serve(
    sock: TcpStream,
    addr: SocketAddr,
    auth: Option<String>,
    counters: Arc<Counters>,
) -> std::io::Result<()> {
    let mut tasks = Tasks(Vec::new());
    let (rd, mut wr) = sock.into_split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(64);
    tasks.0.push(tokio::spawn(async move {
        while let Some(b) = rx.recv().await {
            if wr.write_all(&b).await.is_err() {
                break;
            }
        }
    }));
    let mut rd = BufReader::new(rd);
    let mut playing = false;
    let result = async {
        loop {
            // Interleaved data from the client ('$' channel len data): RTCP; skip it.
            let first = rd.fill_buf().await?;
            if first.is_empty() {
                return Ok(());
            }
            if first[0] == b'$' {
                let mut h = [0u8; 4];
                rd.read_exact(&mut h).await?;
                let mut skip = vec![0u8; u16::from_be_bytes([h[2], h[3]]) as usize];
                rd.read_exact(&mut skip).await?;
                continue;
            }
            let mut head = Vec::new();
            loop {
                let mut line = String::new();
                if rd.read_line(&mut line).await? == 0 {
                    return Ok(());
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
                head.push(line.trim_end().to_owned());
            }
            let Some(request) = head.first().cloned() else { continue };
            let method = request.split(' ').next().unwrap_or("").to_owned();
            let header = |name: &str| {
                head.iter().skip(1).find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
                })
            };
            if let Some(len) = header("Content-Length").and_then(|l| l.parse::<usize>().ok()) {
                let mut body = vec![0u8; len];
                rd.read_exact(&mut body).await?;
            }
            let cseq = header("CSeq").unwrap_or_default();
            let base = format!("rtsp://{addr}/stream");
            if method != "OPTIONS"
                && let Some(want) = &auth
                && header("Authorization").as_deref() != Some(want.as_str())
            {
                let r = format!("RTSP/1.0 401 Unauthorized\r\nCSeq: {cseq}\r\nWWW-Authenticate: Basic realm=\"camera\"\r\n\r\n");
                let _ = tx.send(r.into_bytes()).await;
                continue;
            }
            let reply = match method.as_str() {
                "OPTIONS" => format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nPublic: OPTIONS, DESCRIBE, SETUP, PLAY, TEARDOWN, GET_PARAMETER\r\n\r\n"),
                "DESCRIBE" => {
                    let body = sdp(addr);
                    format!(
                        "RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nContent-Base: {base}/\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                }
                "SETUP" => format!(
                    "RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nTransport: RTP/AVP/TCP;unicast;interleaved=0-1;ssrc=12345678\r\nSession: 4242;timeout=60\r\n\r\n"
                ),
                "PLAY" => {
                    counters.plays.fetch_add(1, Ordering::SeqCst);
                    if !playing {
                        playing = true;
                        tasks.0.push(tokio::spawn(stream(tx.clone())));
                    }
                    format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nSession: 4242\r\nRTP-Info: url={base}/trackID=0;seq=1000;rtptime=0\r\n\r\n")
                }
                "TEARDOWN" => {
                    let r = format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nSession: 4242\r\n\r\n");
                    let _ = tx.send(r.into_bytes()).await;
                    return Ok(());
                }
                _ => format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nSession: 4242\r\n\r\n"),
            };
            if tx.send(reply.into_bytes()).await.is_err() {
                return Ok(());
            }
        }
    }
    .await;
    drop(tasks);
    result
}

/// Send the fixture forever at 10 frames a second.
async fn stream(tx: mpsc::Sender<Vec<u8>>) {
    let aus = access_units(FIXTURE);
    let mut seq: u16 = 1000;
    let mut ts: u32 = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    loop {
        for au in &aus {
            tick.tick().await;
            for (i, nal) in au.iter().enumerate() {
                let last_nal = i + 1 == au.len();
                for (payload, last) in packetize(nal) {
                    let mut p = Vec::with_capacity(12 + payload.len());
                    p.push(0x80);
                    p.push(96 | if last_nal && last { 0x80 } else { 0 });
                    p.extend_from_slice(&seq.to_be_bytes());
                    p.extend_from_slice(&ts.to_be_bytes());
                    p.extend_from_slice(&0x1234_5678u32.to_be_bytes());
                    p.extend_from_slice(&payload);
                    seq = seq.wrapping_add(1);
                    let mut framed = vec![b'$', 0];
                    framed.extend_from_slice(&(p.len() as u16).to_be_bytes());
                    framed.extend_from_slice(&p);
                    if tx.send(framed).await.is_err() {
                        return;
                    }
                }
            }
            ts = ts.wrapping_add(9000);
        }
    }
}

/// One NAL as RTP payloads (single NAL unit, or FU-A fragments), with "is last".
fn packetize(nal: &[u8]) -> Vec<(Vec<u8>, bool)> {
    const MAX: usize = 1200;
    if nal.len() <= MAX {
        return vec![(nal.to_vec(), true)];
    }
    let indicator = (nal[0] & 0xe0) | 28;
    let kind = nal[0] & 0x1f;
    let chunks: Vec<&[u8]> = nal[1..].chunks(MAX - 2).collect();
    let n = chunks.len();
    chunks
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let mut h = kind;
            if i == 0 {
                h |= 0x80;
            }
            if i + 1 == n {
                h |= 0x40;
            }
            let mut p = vec![indicator, h];
            p.extend_from_slice(c);
            (p, i + 1 == n)
        })
        .collect()
}
