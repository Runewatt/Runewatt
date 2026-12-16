//! A tiny RTSP camera for tests: serves `fixtures/camera.h264` (160x120 H.264, 10 fps, a key
//! frame every second) in a loop, over interleaved TCP, optionally behind Basic auth. It counts
//! how many sessions started playing and how many are connected now.
//!
//! [`start_with`] adds sound (`fixtures/tone.aac`, AAC-LC 16 kHz mono as RTP `MPEG4-GENERIC`
//! AAC-hbr, or a G.711 μ-law tone) and an ONVIF backchannel that keeps what it's sent.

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
/// A 440 Hz tone, one second, AAC-LC 16 kHz mono, ADTS framed (made with ffmpeg's encoder).
pub const TONE_AAC: &[u8] = include_bytes!("../fixtures/tone.aac");

/// The camera's sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sound {
    #[default]
    None,
    /// `fixtures/tone.aac` as `MPEG4-GENERIC/16000/1`.
    Aac,
    /// A 440 Hz μ-law tone, 8 kHz, 20 ms packets.
    Pcmu,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub sound: Sound,
    /// Offer an ONVIF backchannel in this codec (`PCMU` or `PCMA`) when asked for one.
    pub backchannel: Option<&'static str>,
}

#[derive(Default)]
pub struct Counters {
    /// Sessions that reached PLAY.
    pub plays: AtomicUsize,
    /// Connections open now.
    pub open: AtomicUsize,
    /// DESCRIBEs that asked for the backchannel.
    pub backchannel_asks: AtomicUsize,
    /// TEARDOWNs.
    pub teardowns: AtomicUsize,
    /// Sound sent to the backchannel: the RTP payloads, in order.
    pub talk: std::sync::Mutex<Vec<u8>>,
    /// The payload type of the last backchannel packet.
    pub talk_pt: std::sync::Mutex<Option<u8>>,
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
    /// What the backchannel got so far.
    pub fn talk(&self) -> Vec<u8> {
        self.counters.talk.lock().unwrap().clone()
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

/// ADTS frames: (header-less frame, AudioSpecificConfig).
pub fn adts_frames(data: &[u8]) -> (Vec<&[u8]>, [u8; 2]) {
    let mut out = Vec::new();
    let mut i = 0;
    let mut config = [0u8; 2];
    while i + 7 <= data.len() && data[i] == 0xff && data[i + 1] & 0xf0 == 0xf0 {
        let h = &data[i..];
        let header = if h[1] & 1 == 1 { 7 } else { 9 };
        let len = (usize::from(h[3] & 3) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
        let object = (h[2] >> 6) + 1;
        let freq = (h[2] >> 2) & 0xf;
        let chans = ((h[2] & 1) << 2) | (h[3] >> 6);
        config = [(object << 3) | (freq >> 1), ((freq & 1) << 7) | (chans << 3)];
        out.push(&data[i + header..i + len]);
        i += len;
    }
    (out, config)
}

fn ulaw(pcm: i16) -> u8 {
    let mut x = i32::from(pcm);
    let sign = if x < 0 { 0x80 } else { 0 };
    if x < 0 {
        x = -x;
    }
    x = x.min(32635) + 0x84;
    let mut exp = 7;
    while exp > 0 && x & (0x4000 >> (7 - exp)) == 0 {
        exp -= 1;
    }
    let mant = (x >> (exp + 3)) & 0x0f;
    !(sign | (exp << 4) as u8 | mant as u8)
}

fn sdp(addr: SocketAddr, opts: &Options, backchannel: bool) -> String {
    let mut s = video_sdp(addr);
    match opts.sound {
        Sound::None => {}
        Sound::Aac => {
            let (_, c) = adts_frames(TONE_AAC);
            s.push_str(&format!(
                "m=audio 0 RTP/AVP 97\r\na=rtpmap:97 MPEG4-GENERIC/16000/1\r\n\
                 a=fmtp:97 streamtype=5;profile-level-id=15;mode=AAC-hbr;config={:02x}{:02x};sizelength=13;indexlength=3;indexdeltalength=3\r\n\
                 a=control:trackID=1\r\na=recvonly\r\n",
                c[0], c[1]
            ));
        }
        Sound::Pcmu => {
            s.push_str("m=audio 0 RTP/AVP 0\r\na=rtpmap:0 PCMU/8000\r\na=control:trackID=1\r\na=recvonly\r\n");
        }
    }
    if backchannel && let Some(codec) = opts.backchannel {
        let pt = if codec == "PCMA" { 8 } else { 0 };
        s.push_str(&format!(
            "m=audio 0 RTP/AVP {pt}\r\na=rtpmap:{pt} {codec}/8000\r\na=control:trackID=2\r\na=sendonly\r\n"
        ));
    }
    s
}

fn video_sdp(addr: SocketAddr) -> String {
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
    start_with(ip, creds, Options::default()).await
}

/// A camera with sound or a backchannel.
pub async fn start_with(ip: std::net::IpAddr, creds: Option<(&str, &str)>, opts: Options) -> TestCamera {
    let opts = Arc::new(opts);
    let listener = TcpListener::bind(SocketAddr::new(ip, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counters = Arc::new(Counters::default());
    let auth = creds.map(|(u, p)| format!("Basic {}", B64.encode(format!("{u}:{p}"))));
    let c = counters.clone();
    let conns: Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>> = Arc::default();
    let cs = conns.clone();
    let task = tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let (c, auth, opts) = (c.clone(), auth.clone(), opts.clone());
            struct Open(Arc<Counters>);
            impl Drop for Open {
                fn drop(&mut self) {
                    self.0.open.fetch_sub(1, Ordering::SeqCst);
                }
            }
            c.open.fetch_add(1, Ordering::SeqCst);
            let h = tokio::spawn(async move {
                let _open = Open(c.clone());
                let _ = serve(sock, addr, auth, c.clone(), opts).await;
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
    opts: Arc<Options>,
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
    // Track number to the interleaved channel the client asked for.
    let mut tracks: Vec<(u8, u8)> = Vec::new();
    let result = async {
        loop {
            // Interleaved data from the client ('$' channel len data): RTCP, skipped, or sound
            // for the backchannel, kept.
            let first = rd.fill_buf().await?;
            if first.is_empty() {
                return Ok(());
            }
            if first[0] == b'$' {
                let mut h = [0u8; 4];
                rd.read_exact(&mut h).await?;
                let mut data = vec![0u8; u16::from_be_bytes([h[2], h[3]]) as usize];
                rd.read_exact(&mut data).await?;
                if tracks.iter().any(|&(t, ch)| t == 2 && ch == h[1]) && data.len() > 12 {
                    *counters.talk_pt.lock().unwrap() = Some(data[1] & 0x7f);
                    counters.talk.lock().unwrap().extend_from_slice(&data[12..]);
                }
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
            let wants_backchannel = header("Require").is_some_and(|r| r.contains("www.onvif.org/ver20/backchannel"));
            let track: u8 = request
                .split(' ')
                .nth(1)
                .and_then(|u| u.rsplit_once("trackID="))
                .and_then(|(_, t)| t.parse().ok())
                .unwrap_or(0);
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
                "DESCRIBE" if wants_backchannel && opts.backchannel.is_none() => {
                    format!("RTSP/1.0 551 Option not supported\r\nCSeq: {cseq}\r\nUnsupported: www.onvif.org/ver20/backchannel\r\n\r\n")
                }
                "DESCRIBE" => {
                    if wants_backchannel {
                        counters.backchannel_asks.fetch_add(1, Ordering::SeqCst);
                    }
                    let body = sdp(addr, &opts, wants_backchannel);
                    format!(
                        "RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nContent-Base: {base}/\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                }
                "SETUP" => {
                    let ch: u8 = header("Transport")
                        .and_then(|t| t.split(';').find_map(|p| p.trim().strip_prefix("interleaved=")?.split('-').next()?.parse().ok()))
                        .unwrap_or(0);
                    tracks.push((track, ch));
                    let ssrc = if track == 1 { SOUND_SSRC } else { 0x1234_5678 };
                    format!(
                        "RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nTransport: RTP/AVP/TCP;unicast;interleaved={ch}-{};ssrc={ssrc:08X}\r\nSession: 4242;timeout=60\r\n\r\n",
                        ch + 1
                    )
                }
                "PLAY" => {
                    counters.plays.fetch_add(1, Ordering::SeqCst);
                    let mut info = Vec::new();
                    if !playing {
                        playing = true;
                        // Before any SETUP (older tests): the video on channel 0.
                        let video = if tracks.is_empty() { Some(0) } else { tracks.iter().find(|t| t.0 == 0).map(|t| t.1) };
                        if let Some(ch) = video {
                            tasks.0.push(tokio::spawn(stream(tx.clone(), ch)));
                            info.push(format!("url={base}/trackID=0;seq=1000;rtptime=0"));
                        }
                        if let Some(&(_, ch)) = tracks.iter().find(|t| t.0 == 1) {
                            tasks.0.push(tokio::spawn(sound(tx.clone(), ch, opts.sound)));
                            info.push(format!("url={base}/trackID=1;seq=500;rtptime=0"));
                        }
                    }
                    let info = if info.is_empty() { String::new() } else { format!("RTP-Info: {}\r\n", info.join(",")) };
                    format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nSession: 4242\r\n{info}\r\n")
                }
                "TEARDOWN" => {
                    counters.teardowns.fetch_add(1, Ordering::SeqCst);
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

const SOUND_SSRC: u32 = 0x0a0d_10a0;

/// One RTP packet, interleaved on channel `ch`.
fn rtp(ch: u8, pt: u8, marker: bool, seq: u16, ts: u32, ssrc: u32, payload: &[u8]) -> Vec<u8> {
    let mut framed = vec![b'$', ch];
    framed.extend_from_slice(&((12 + payload.len()) as u16).to_be_bytes());
    framed.push(0x80);
    framed.push(pt | if marker { 0x80 } else { 0 });
    framed.extend_from_slice(&seq.to_be_bytes());
    framed.extend_from_slice(&ts.to_be_bytes());
    framed.extend_from_slice(&ssrc.to_be_bytes());
    framed.extend_from_slice(payload);
    framed
}

/// Send the camera's sound forever, in real time.
async fn sound(tx: mpsc::Sender<Vec<u8>>, ch: u8, kind: Sound) {
    let mut seq: u16 = 500;
    let mut ts: u32 = 0;
    match kind {
        Sound::None => {}
        Sound::Aac => {
            let (frames, _) = adts_frames(TONE_AAC);
            // 1024 samples at 16 kHz: 64 ms each.
            let mut tick = tokio::time::interval(Duration::from_millis(64));
            loop {
                for f in &frames {
                    tick.tick().await;
                    let size = f.len() as u16;
                    let mut p = vec![0x00, 0x10, (size >> 5) as u8, ((size & 0x1f) << 3) as u8];
                    p.extend_from_slice(f);
                    if tx.send(rtp(ch, 97, true, seq, ts, SOUND_SSRC, &p)).await.is_err() {
                        return;
                    }
                    seq = seq.wrapping_add(1);
                    ts = ts.wrapping_add(1024);
                }
            }
        }
        Sound::Pcmu => {
            let mut tick = tokio::time::interval(Duration::from_millis(20));
            let mut n: u64 = 0;
            loop {
                tick.tick().await;
                let p: Vec<u8> = (0..160)
                    .map(|i| {
                        let t = (n + i) as f64 / 8000.0;
                        ulaw((f64::sin(t * 440.0 * std::f64::consts::TAU) * 8000.0) as i16)
                    })
                    .collect();
                n += 160;
                if tx.send(rtp(ch, 0, false, seq, ts, SOUND_SSRC, &p)).await.is_err() {
                    return;
                }
                seq = seq.wrapping_add(1);
                ts = ts.wrapping_add(160);
            }
        }
    }
}

/// Send the fixture forever at 10 frames a second, on interleaved channel `ch`.
async fn stream(tx: mpsc::Sender<Vec<u8>>, ch: u8) {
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
                    let mut framed = vec![b'$', ch];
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
