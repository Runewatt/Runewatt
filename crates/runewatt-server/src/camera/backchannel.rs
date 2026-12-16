//! The ONVIF RTSP backchannel: sound from the house to a camera's speaker.
//!
//! ONVIF Streaming Specification (section 5.3, "Back channel connection"): the client asks
//! for the backchannel with `Require: www.onvif.org/ver20/backchannel` on DESCRIBE, SETUP and
//! PLAY. A camera that has one answers with an extra `m=audio` section marked `a=sendonly`
//! (sending from the camera's point of view is receiving; the spec keeps the direction as
//! seen by the server: "sendonly" means the client sends). After SETUP and PLAY of that track
//! alone, the client sends RTP on the interleaved channel the camera gave it.
//!
//! `retina` only receives, so this is a small RTSP client of its own: one TCP connection,
//! interleaved RTP, Basic or Digest login, G.711 (PCMU or PCMA at 8 kHz) only, which is what
//! the backchannels the spec and cameras describe use. Every reply is bounded in size and
//! time.

use super::rtsp::StreamSource;
use super::webrtc::TalkCodec;
use http_auth::PasswordClient;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use url::Url;

/// The header that asks for the backchannel.
pub const REQUIRE: &str = "www.onvif.org/ver20/backchannel";
/// Each RTSP step (and connecting) must finish within this.
const STEP: Duration = Duration::from_secs(10);
/// A reply's head (status line and headers) may be this large, and its body this large.
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 64 * 1024;
/// At most this many headers in a reply.
const MAX_HEADERS: usize = 64;
/// One RTP packet of sound may carry this much.
const MAX_PAYLOAD: usize = 1280;
/// Keep the session alive this often when the camera named no timeout.
const DEFAULT_KEEPALIVE: Duration = Duration::from_secs(25);

/// A camera's backchannel, set up and playing.
pub struct Backchannel {
    pub codec: TalkCodec,
    wr: OwnedWriteHalf,
    reader: Option<tokio::task::JoinHandle<()>>,
    url: Url,
    session: String,
    channel: u8,
    pt: u8,
    seq: u16,
    ts: u32,
    ssrc: u32,
    cseq: u32,
    auth: Auth,
    keepalive: Duration,
}

impl Drop for Backchannel {
    fn drop(&mut self) {
        if let Some(r) = &self.reader {
            r.abort();
        }
    }
}

/// The camera's login: none, or Basic/Digest worked out from its challenge.
struct Auth {
    creds: Option<(String, String)>,
    client: Option<PasswordClient>,
}

impl Auth {
    fn header(&mut self, method: &str, url: &Url) -> Result<Option<String>, String> {
        let (Some((user, pass)), Some(client)) = (&self.creds, self.client.as_mut()) else { return Ok(None) };
        client
            .respond(&http_auth::PasswordParams {
                username: user,
                password: pass,
                uri: url.as_str(),
                method,
                body: Some(&[]),
            })
            .map(Some)
            .map_err(|e| format!("can't answer the camera's login: {e}"))
    }
}

/// An RTSP reply.
#[derive(Debug)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn all(&self, name: &str) -> impl Iterator<Item = &str> {
        self.headers.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// The backchannel track a DESCRIBE answer offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub control: String,
    pub pt: u8,
    pub codec: TalkCodec,
}

/// Find the send-only G.711 audio section in `sdp`. Other codecs (AAC, G.726) aren't taken.
pub fn backchannel_track(sdp: &str) -> Result<Track, String> {
    let mut found_other = None;
    for section in sdp.split("\nm=").skip(1) {
        let mut lines = section.lines().map(str::trim);
        let m = lines.next().unwrap_or("");
        if !m.starts_with("audio") {
            continue;
        }
        let rest: Vec<&str> = lines.collect();
        if !rest.contains(&"a=sendonly") {
            continue;
        }
        let pts: Vec<u8> = m.split_whitespace().skip(3).filter_map(|p| p.parse().ok()).collect();
        let control = rest
            .iter()
            .find_map(|l| l.strip_prefix("a=control:"))
            .map(str::to_owned)
            .ok_or("the camera's backchannel has no control address")?;
        for &pt in &pts {
            let rtpmap = rest.iter().find_map(|l| {
                let v = l.strip_prefix("a=rtpmap:")?;
                let (p, name) = v.split_once(' ')?;
                (p.trim().parse::<u8>().ok()? == pt).then(|| name.trim().to_ascii_uppercase())
            });
            let codec = match (pt, rtpmap.as_deref()) {
                (_, Some("PCMU/8000" | "PCMU/8000/1")) | (0, None) => TalkCodec::Pcmu,
                (_, Some("PCMA/8000" | "PCMA/8000/1")) | (8, None) => TalkCodec::Pcma,
                (_, other) => {
                    found_other = Some(other.unwrap_or("an unknown codec").to_owned());
                    continue;
                }
            };
            return Ok(Track { control, pt, codec });
        }
    }
    Err(match found_other {
        Some(c) => format!("the camera's speaker takes {c}; only G.711 (PCMU, PCMA) is supported"),
        None => "the camera offers no backchannel for sound".into(),
    })
}

/// The URL of a track: `control` as given when absolute, else under `base`.
fn track_url(base: &Url, control: &str) -> Result<Url, String> {
    if control == "*" {
        return Ok(base.clone());
    }
    if control.to_ascii_lowercase().starts_with("rtsp://") {
        return Url::parse(control).map_err(|e| format!("the camera's backchannel address is bad: {e}"));
    }
    let mut s = base.as_str().trim_end_matches('/').to_owned();
    s.push('/');
    s.push_str(control.trim_start_matches('/'));
    Url::parse(&s).map_err(|e| format!("the camera's backchannel address is bad: {e}"))
}

/// The interleaved RTP channel from a SETUP reply's `Transport`.
fn interleaved(transport: &str) -> Option<u8> {
    transport.split(';').find_map(|p| p.trim().strip_prefix("interleaved=")?.split('-').next()?.trim().parse().ok())
}

async fn step<T>(what: &str, f: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(STEP, f).await.map_err(|_| format!("the camera didn't answer {what} in time"))?
}

/// Read one RTSP reply, skipping interleaved data the camera sends meanwhile.
async fn read_reply(rd: &mut BufReader<OwnedReadHalf>) -> Result<Reply, String> {
    let io = |e: std::io::Error| format!("lost the camera: {e}");
    loop {
        let first = rd.fill_buf().await.map_err(io)?;
        if first.is_empty() {
            return Err("the camera closed the connection".into());
        }
        if first[0] == b'$' {
            let mut h = [0u8; 4];
            rd.read_exact(&mut h).await.map_err(io)?;
            let len = u16::from_be_bytes([h[2], h[3]]) as u64;
            tokio::io::copy(&mut (&mut *rd).take(len), &mut tokio::io::sink()).await.map_err(io)?;
            continue;
        }
        break;
    }
    let mut head = Vec::new();
    let mut total = 0;
    loop {
        let mut line = Vec::new();
        let n = (&mut *rd).take((MAX_HEAD - total) as u64 + 1).read_until(b'\n', &mut line).await.map_err(io)?;
        if n == 0 {
            return Err("the camera closed the connection".into());
        }
        total += n;
        if total > MAX_HEAD {
            return Err("the camera's reply is too big".into());
        }
        let line = String::from_utf8_lossy(&line).trim_end().to_owned();
        if line.is_empty() {
            if head.is_empty() {
                continue;
            }
            break;
        }
        if head.len() > MAX_HEADERS {
            return Err("the camera's reply has too many headers".into());
        }
        head.push(line);
    }
    let status = head[0]
        .strip_prefix("RTSP/1.0 ")
        .and_then(|s| s.get(..3))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("the camera answered something that isn't RTSP: {:.60}", head[0]))?;
    let headers: Vec<(String, String)> = head[1..]
        .iter()
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())))
        .collect();
    let len = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    if len > MAX_BODY {
        return Err("the camera's description is too big".into());
    }
    let mut body = vec![0; len];
    rd.read_exact(&mut body).await.map_err(io)?;
    Ok(Reply { status, headers, body })
}

/// One request and its reply, logging in again once if the camera asks.
async fn request(
    wr: &mut OwnedWriteHalf,
    rd: &mut BufReader<OwnedReadHalf>,
    cseq: &mut u32,
    auth: &mut Auth,
    method: &str,
    url: &Url,
    extra: &[(&str, &str)],
) -> Result<Reply, String> {
    for attempt in 0..2 {
        *cseq += 1;
        let mut req = format!("{method} {url} RTSP/1.0\r\nCSeq: {cseq}\r\nUser-Agent: Runewatt\r\n");
        for (k, v) in extra {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        if let Some(a) = auth.header(method, url)? {
            req.push_str(&format!("Authorization: {a}\r\n"));
        }
        req.push_str("\r\n");
        let reply = step(method, async {
            wr.write_all(req.as_bytes()).await.map_err(|e| format!("lost the camera: {e}"))?;
            read_reply(rd).await
        })
        .await?;
        if reply.status == 401 && attempt == 0 && auth.creds.is_some() {
            let mut b = PasswordClient::builder();
            for c in reply.all("WWW-Authenticate") {
                b = b.challenges(c);
            }
            auth.client = Some(b.build().map_err(|e| format!("can't answer the camera's login: {e}"))?);
            continue;
        }
        return match reply.status {
            200..=299 => Ok(reply),
            401 | 403 => Err("the camera refused the user name or password".into()),
            551 => Err("the camera has no backchannel for sound".into()),
            s => Err(format!("the camera answered {method} with {s}")),
        };
    }
    Err("the camera refused the user name or password".into())
}

impl Backchannel {
    /// Connect to the camera at `src` and set its backchannel up.
    pub async fn open(src: &StreamSource) -> Result<Self, String> {
        let host = src.url.host_str().ok_or("the stream address has no host")?.trim_matches(['[', ']']).to_owned();
        let port = src.url.port().unwrap_or(554);
        let sock = tokio::time::timeout(STEP, TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| "the camera didn't answer in time".to_owned())?
            .map_err(|e| format!("can't reach the camera: {e}"))?;
        let _ = sock.set_nodelay(true);
        let (rd, mut wr) = sock.into_split();
        let mut rd = BufReader::new(rd);
        let mut auth = Auth { creds: src.creds.clone(), client: None };
        let mut cseq = 0;
        let url = src.url.clone();

        let describe = [("Require", REQUIRE), ("Accept", "application/sdp")];
        let d = request(&mut wr, &mut rd, &mut cseq, &mut auth, "DESCRIBE", &url, &describe).await?;
        let sdp = String::from_utf8_lossy(&d.body).replace("\r\n", "\n");
        let track = backchannel_track(&format!("\n{sdp}"))?;
        let base = d
            .header("Content-Base")
            .or_else(|| d.header("Content-Location"))
            .and_then(|b| Url::parse(b).ok())
            .unwrap_or_else(|| url.clone());
        let turl = track_url(&base, &track.control)?;

        let setup = [("Require", REQUIRE), ("Transport", "RTP/AVP/TCP;unicast;interleaved=0-1")];
        let s = request(&mut wr, &mut rd, &mut cseq, &mut auth, "SETUP", &turl, &setup).await?;
        let session_header = s.header("Session").ok_or("the camera gave no session")?.to_owned();
        let mut parts = session_header.split(';');
        let session = parts.next().unwrap_or("").trim().to_owned();
        if session.is_empty() || session.len() > 256 {
            return Err("the camera gave a bad session".into());
        }
        let keepalive = parts
            .find_map(|p| p.trim().strip_prefix("timeout=")?.parse::<u64>().ok())
            .map(|t| Duration::from_secs((t / 2).clamp(5, 60)))
            .unwrap_or(DEFAULT_KEEPALIVE);
        let channel = s.header("Transport").and_then(interleaved).unwrap_or(0);

        let play = [("Require", REQUIRE), ("Session", session.as_str()), ("Range", "npt=0.000-")];
        request(&mut wr, &mut rd, &mut cseq, &mut auth, "PLAY", &url, &play).await?;

        // From here on, whatever the camera says (keep-alive replies, RTCP) is read and dropped.
        let reader = tokio::spawn(async move {
            let _ = tokio::io::copy(&mut rd, &mut tokio::io::sink()).await;
        });
        Ok(Self {
            codec: track.codec,
            wr,
            reader: Some(reader),
            url,
            session,
            channel,
            pt: track.pt,
            seq: rand::random(),
            ts: rand::random(),
            ssrc: rand::random(),
            cseq,
            auth,
            keepalive,
        })
    }

    /// Send one packet of G.711 sound (8000 samples a second, one byte each).
    pub async fn send(&mut self, payload: &[u8]) -> Result<(), String> {
        if payload.is_empty() {
            return Ok(());
        }
        for chunk in payload.chunks(MAX_PAYLOAD) {
            let mut p = Vec::with_capacity(16 + chunk.len());
            let len = (12 + chunk.len()) as u16;
            p.extend_from_slice(&[b'$', self.channel]);
            p.extend_from_slice(&len.to_be_bytes());
            p.push(0x80);
            p.push(self.pt & 0x7f);
            p.extend_from_slice(&self.seq.to_be_bytes());
            p.extend_from_slice(&self.ts.to_be_bytes());
            p.extend_from_slice(&self.ssrc.to_be_bytes());
            p.extend_from_slice(chunk);
            self.seq = self.seq.wrapping_add(1);
            self.ts = self.ts.wrapping_add(chunk.len() as u32);
            step("in time", async { self.wr.write_all(&p).await.map_err(|e| format!("lost the camera: {e}")) }).await?;
        }
        Ok(())
    }

    /// Tell the camera the session is still wanted.
    async fn keep_alive(&mut self) -> Result<(), String> {
        self.request_no_reply("GET_PARAMETER").await
    }

    /// Send a request whose reply the reader drops.
    async fn request_no_reply(&mut self, method: &str) -> Result<(), String> {
        self.cseq += 1;
        let url = self.url.clone();
        let mut req = format!(
            "{method} {url} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: Runewatt\r\nRequire: {REQUIRE}\r\nSession: {}\r\n",
            self.cseq, self.session
        );
        if let Some(a) = self.auth.header(method, &url)? {
            req.push_str(&format!("Authorization: {a}\r\n"));
        }
        req.push_str("\r\n");
        step(method, async { self.wr.write_all(req.as_bytes()).await.map_err(|e| format!("lost the camera: {e}")) })
            .await
    }

    /// Send what comes on `rx` until it closes, keeping the session alive, then tear it down.
    pub async fn run(mut self, mut rx: mpsc::Receiver<Vec<u8>>) -> Result<(), String> {
        let mut keepalive = tokio::time::interval(self.keepalive);
        keepalive.tick().await;
        let Some(mut reader) = self.reader.take() else { return Ok(()) };
        let result = loop {
            tokio::select! {
                packet = rx.recv() => match packet {
                    Some(p) => if let Err(e) = self.send(&p).await { break Err(e) },
                    None => break Ok(()),
                },
                _ = keepalive.tick() => if let Err(e) = self.keep_alive().await { break Err(e) },
                _ = &mut reader => break Err("the camera closed the connection".into()),
            }
        };
        reader.abort();
        let _ = self.request_no_reply("TEARDOWN").await;
        let _ = self.wr.shutdown().await;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SDP: &str = "v=0\no=- 0 0 IN IP4 1.2.3.4\ns=x\nt=0 0\nm=video 0 RTP/AVP 96\na=rtpmap:96 H264/90000\na=control:trackID=0\na=recvonly\n\
                       m=audio 0 RTP/AVP 0\na=rtpmap:0 PCMU/8000\na=control:trackID=1\na=recvonly\n\
                       m=audio 0 RTP/AVP 8\na=control:trackID=2\na=sendonly\n";

    #[test]
    fn finds_the_send_only_track() {
        let t = backchannel_track(&format!("\n{SDP}")).unwrap();
        assert_eq!(t, Track { control: "trackID=2".into(), pt: 8, codec: TalkCodec::Pcma });
    }

    #[test]
    fn dynamic_pcmu_by_rtpmap() {
        let sdp = "\nv=0\nm=audio 0 RTP/AVP 97\na=rtpmap:97 PCMU/8000\na=control:rtsp://cam/back\na=sendonly\n";
        let t = backchannel_track(sdp).unwrap();
        assert_eq!((t.pt, t.codec, t.control.as_str()), (97, TalkCodec::Pcmu, "rtsp://cam/back"));
    }

    #[test]
    fn other_codecs_and_none_are_refused() {
        let aac = "\nv=0\nm=audio 0 RTP/AVP 96\na=rtpmap:96 MPEG4-GENERIC/16000/1\na=control:t\na=sendonly\n";
        assert!(backchannel_track(aac).unwrap_err().contains("MPEG4-GENERIC"));
        let none = "\nv=0\nm=audio 0 RTP/AVP 0\na=control:t\na=recvonly\n";
        assert!(backchannel_track(none).unwrap_err().contains("no backchannel"));
    }

    #[test]
    fn track_urls() {
        let base = Url::parse("rtsp://cam:554/stream/").unwrap();
        assert_eq!(track_url(&base, "trackID=2").unwrap().as_str(), "rtsp://cam:554/stream/trackID=2");
        assert_eq!(track_url(&base, "rtsp://cam/x").unwrap().as_str(), "rtsp://cam/x");
        assert_eq!(track_url(&base, "*").unwrap(), base);
        let bare = Url::parse("rtsp://cam/stream").unwrap();
        assert_eq!(track_url(&bare, "track2").unwrap().as_str(), "rtsp://cam/stream/track2");
    }

    #[test]
    fn interleaved_channels() {
        assert_eq!(interleaved("RTP/AVP/TCP;unicast;interleaved=4-5;ssrc=1"), Some(4));
        assert_eq!(interleaved("RTP/AVP/TCP;unicast"), None);
    }
}
