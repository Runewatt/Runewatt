//! WebRTC viewers and talkers (with `str0m`).
//!
//! The browser sends an offer with a receive-only video track (and a receive-only audio track
//! for the camera's sound); the server answers with its host candidates (one UDP socket per
//! local address) and, once connected, sends the camera's frames as they come, starting from
//! the last key frame. Audio goes as the camera sent it when the browser takes that codec
//! (Opus, PCMU, PCMA); AAC is transcoded ([`super::audio::Transcoder`]). Both tracks share one
//! stream id, so the browser keeps them in step.
//!
//! Talking is a session of its own ([`talk_answer`]): one send-only audio track from the
//! browser, in the G.711 flavor the camera's backchannel takes, handed on packet by packet. The server is ICE-lite: the browser
//! does the connectivity checks, so it needs no STUN server and its own candidates don't
//! matter. This is the low-latency path on the local network; through a proxy or from outside
//! the house, the player falls back to the WebSocket stream.

use super::audio::{AudioCodec, AudioParams, Target, Transcoder};
use super::hub::{AudioFrame, Frame, Viewer};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use str0m::change::SdpOffer;
use str0m::format::Codec;
use str0m::media::{Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

/// A session that hasn't connected by then is dropped.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// At most this many local addresses are offered.
const MAX_CANDIDATES: usize = 4;
/// A talk session ends after this long, held or not.
pub const MAX_TALK: Duration = Duration::from_secs(300);
/// Talk audio larger than this per packet, or more packets a second than this, is dropped.
const MAX_TALK_PACKET: usize = 1280;
const MAX_TALK_RATE: u32 = 100;
/// The stream id both of a viewer's tracks share, so the browser plays them in sync.
const STREAM_ID: &str = "runewatt-camera";

static CRYPTO: Once = Once::new();

/// Local addresses to offer: `ip` if set, else this machine's (IPv4 first), then loopback.
pub fn candidate_ips(ip: Option<IpAddr>) -> Vec<IpAddr> {
    if let Some(ip) = ip {
        return vec![ip];
    }
    let mut ips: Vec<IpAddr> = runewatt_lan::sysnet::self_ips()
        .into_iter()
        .filter(|ip| match ip {
            IpAddr::V4(v) => !v.is_link_local() && !v.is_unspecified(),
            // Link-local IPv6 needs a scope id, which candidates can't carry.
            IpAddr::V6(v) => (v.segments()[0] & 0xffc0) != 0xfe80 && !v.is_unspecified(),
        })
        .collect();
    ips.sort_by_key(IpAddr::is_ipv6);
    ips.truncate(MAX_CANDIDATES - 1);
    ips.push(IpAddr::from([127, 0, 0, 1]));
    ips
}

/// Answer `offer` and start sending `viewer`'s frames. Returns the SDP answer; the session
/// runs until the browser goes away (or never connects).
pub async fn answer(offer: &str, viewer: Viewer, ips: Vec<IpAddr>) -> Result<(String, JoinHandle<()>), String> {
    CRYPTO.call_once(|| runewatt_webrtc_crypto::default_provider().install_process_default());
    let offer =
        SdpOffer::from_sdp_string(&with_stream_id(offer)).map_err(|e| format!("that isn't a WebRTC offer: {e}"))?;
    let mut rtc = RtcConfig::new()
        .clear_codecs()
        .enable_h264(true)
        .enable_h265(true)
        .enable_opus(true, false)
        .enable_pcmu(true, false)
        .enable_pcma(true, false)
        .set_ice_lite(true)
        .build(Instant::now());
    let sockets = bind(&mut rtc, ips).await?;
    let answer = rtc.sdp_api().accept_offer(offer).map_err(|e| format!("can't accept that offer: {e}"))?;
    let task = tokio::spawn(async move {
        if let Err(e) = run(rtc, sockets, viewer).await {
            tracing::debug!("WebRTC viewer ended: {e}");
        }
    });
    Ok((answer.to_sdp_string(), task))
}

type Sockets = Vec<(SocketAddr, Arc<UdpSocket>)>;

/// One UDP socket per address, each offered as a host candidate.
async fn bind(rtc: &mut Rtc, ips: Vec<IpAddr>) -> Result<Sockets, String> {
    let mut sockets = Vec::new();
    for ip in ips {
        let Ok(s) = UdpSocket::bind(SocketAddr::new(ip, 0)).await else { continue };
        let Ok(addr) = s.local_addr() else { continue };
        let Ok(c) = Candidate::host(addr, "udp") else { continue };
        if rtc.add_local_candidate(c).is_some() {
            sockets.push((addr, Arc::new(s)));
        }
    }
    if sockets.is_empty() {
        return Err("no local address to offer for WebRTC".into());
    }
    Ok(sockets)
}

/// Give the offer's audio and video sections one shared stream id. A browser's receive-only
/// tracks name none (or `-`, or one of their own per track), and str0m answers each with the
/// offer's or a random one, so the browser would put camera video and sound in separate
/// streams and not sync them. A viewer's offer only receives, so its own ids mean nothing.
pub fn with_stream_id(offer: &str) -> String {
    let mut out = String::with_capacity(offer.len() + 128);
    let mut section: Option<&str> = None;
    let close = |out: &mut String, section: Option<&str>| {
        if let Some(kind) = section {
            out.push_str(&format!("a=msid:{STREAM_ID} {kind}\r\n"));
        }
    };
    for line in offer.split_inclusive('\n') {
        let l = line.trim_end();
        if let Some(rest) = l.strip_prefix("m=") {
            close(&mut out, section.take());
            let kind = rest.split(' ').next().unwrap_or("");
            section = matches!(kind, "audio" | "video").then_some(kind);
        } else if section.is_some() && l.starts_with("a=msid:") {
            continue;
        }
        out.push_str(line);
        if !line.ends_with('\n') {
            out.push_str("\r\n");
        }
    }
    close(&mut out, section);
    out
}

/// Readers for each socket, feeding one channel; aborted when dropped.
struct Readers(Vec<JoinHandle<()>>);

impl Drop for Readers {
    fn drop(&mut self) {
        self.0.iter().for_each(JoinHandle::abort);
    }
}

fn read_sockets(sockets: &Sockets) -> (Readers, mpsc::Receiver<(SocketAddr, SocketAddr, Vec<u8>)>) {
    let (in_tx, in_rx) = mpsc::channel::<(SocketAddr, SocketAddr, Vec<u8>)>(256);
    let readers = sockets
        .iter()
        .map(|(addr, s)| {
            let (addr, s, tx) = (*addr, s.clone(), in_tx.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 2000];
                while let Ok((n, from)) = s.recv_from(&mut buf).await {
                    if tx.send((from, addr, buf[..n].to_vec())).await.is_err() {
                        break;
                    }
                }
            })
        })
        .collect();
    (Readers(readers), in_rx)
}

fn receive(rtc: &mut Rtc, (source, destination, data): (SocketAddr, SocketAddr, Vec<u8>)) -> Result<(), String> {
    if let Ok(contents) = data.as_slice().try_into() {
        let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination, contents });
        rtc.handle_input(input).map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn transmit(sockets: &Sockets, t: str0m::net::Transmit) {
    if let Some((_, s)) = sockets.iter().find(|(a, _)| *a == t.source) {
        let _ = s.send_to(&t.contents, t.destination).await;
    }
}

/// The payload type to send `codec` frames with: H.264 in packetization mode 1, preferring
/// the camera's profile; or H.265.
fn pick_pt(rtc: &mut Rtc, mid: Mid, codec: &str) -> Option<Pt> {
    let w = rtc.writer(mid)?;
    if codec.starts_with("avc1.") {
        let profile = codec.get(5..7).and_then(|p| u32::from_str_radix(p, 16).ok());
        let mut best: Option<(Pt, bool)> = None;
        for p in w.payload_params() {
            let s = p.spec();
            if s.codec != Codec::H264 || s.format.packetization_mode != Some(1) {
                continue;
            }
            let same = profile.is_some() && s.format.profile_level_id.map(|v| v >> 16) == profile;
            if best.is_none_or(|(_, b)| same && !b) {
                best = Some((p.pt(), same));
            }
        }
        best.map(|(pt, _)| pt)
    } else {
        w.payload_params().find(|p| p.spec().codec == Codec::H265).map(str0m::format::PayloadParams::pt)
    }
}

async fn run(mut rtc: Rtc, sockets: Sockets, mut viewer: Viewer) -> Result<(), String> {
    let (_readers, mut in_rx) = read_sockets(&sockets);
    let started = Instant::now();
    let mut mid: Option<Mid> = None;
    let mut audio_mid: Option<Mid> = None;
    let mut audio: Option<AudioOut> = None;
    let mut connected = false;
    let mut pt: Option<(Pt, Arc<super::rtsp::Params>)> = None;
    // Frames to send first (the last group of pictures), and whether we wait for a key frame.
    let mut backlog = std::mem::take(&mut viewer.backlog).into_iter();
    let mut need_key = true;

    loop {
        // Drain everything str0m wants to do now.
        let deadline = loop {
            match rtc.poll_output().map_err(|e| e.to_string())? {
                Output::Timeout(t) => break t,
                Output::Transmit(t) => transmit(&sockets, t).await,
                Output::Event(e) => match e {
                    Event::MediaAdded(m) if m.kind == MediaKind::Video => mid = Some(m.mid),
                    Event::MediaAdded(m) if m.kind == MediaKind::Audio && m.direction.is_sending() => {
                        audio_mid = Some(m.mid);
                    }
                    Event::Connected => connected = true,
                    Event::IceConnectionStateChange(IceConnectionState::Disconnected) => return Ok(()),
                    _ => {}
                },
            }
        };
        if !rtc.is_alive() {
            return Ok(());
        }
        if !connected && started.elapsed() > CONNECT_TIMEOUT {
            return Err("the browser didn't connect".into());
        }
        let ready = connected && mid.is_some();
        // Send the backlog as soon as we can, before waiting on anything else.
        if ready && let Some(f) = backlog.next() {
            send(&mut rtc, mid.unwrap(), &mut pt, &mut need_key, &f)?;
            continue;
        }
        let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(1));
        tokio::select! {
            Some(packet) = in_rx.recv() => receive(&mut rtc, packet)?,
            r = viewer.audio_rx.recv(), if ready && audio_mid.is_some() => match r {
                Ok(f) => send_audio(&mut rtc, audio_mid.unwrap(), &mut audio, &f),
                // Live audio only: a listener that fell behind carries on from now.
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => audio_mid = None,
            },
            r = viewer.rx.recv(), if ready => match r {
                Ok(f) => send(&mut rtc, mid.unwrap(), &mut pt, &mut need_key, &f)?,
                // Too slow: skip ahead to the next key frame.
                Err(broadcast::error::RecvError::Lagged(_)) => need_key = true,
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            },
            _ = tokio::time::sleep(wait) => {
                rtc.handle_input(Input::Timeout(Instant::now())).map_err(|e| e.to_string())?;
            }
        }
    }
}

fn send(
    rtc: &mut Rtc,
    mid: Mid,
    pt: &mut Option<(Pt, Arc<super::rtsp::Params>)>,
    need_key: &mut bool,
    f: &Frame,
) -> Result<(), String> {
    if *need_key && !f.key {
        return Ok(());
    }
    *need_key = false;
    if pt.as_ref().is_none_or(|(_, p)| !Arc::ptr_eq(p, &f.params)) {
        let Some(t) = pick_pt(rtc, mid, &f.params.codec) else {
            return Err(format!("the browser can't play {} over WebRTC", f.params.codec));
        };
        *pt = Some((t, f.params.clone()));
    }
    let (t, _) = pt.as_ref().unwrap();
    let Some(w) = rtc.writer(mid) else { return Ok(()) };
    w.write(*t, Instant::now(), MediaTime::from_90khz(f.ts), f.data.to_vec()).map_err(|e| e.to_string())
}

/// How a viewer's audio goes out: as the camera sent it, transcoded, or (a codec the browser
/// didn't offer) not at all.
enum AudioMode {
    Pass { pt: Pt, clock: u32 },
    Transcode { pt: Pt, tr: Box<Transcoder> },
    Mute,
}

struct AudioOut {
    params: Arc<AudioParams>,
    mode: AudioMode,
}

fn audio_mode(rtc: &mut Rtc, mid: Mid, p: &AudioParams) -> AudioMode {
    let Some(w) = rtc.writer(mid) else { return AudioMode::Mute };
    let find =
        |codec: Codec| w.payload_params().find(|x| x.spec().codec == codec).map(str0m::format::PayloadParams::pt);
    let g711 = p.sample_rate == 8000 && p.channels == 1;
    match p.codec {
        AudioCodec::Pcmu if g711 => find(Codec::PCMU).map(|pt| AudioMode::Pass { pt, clock: 8000 }),
        AudioCodec::Pcma if g711 => find(Codec::PCMA).map(|pt| AudioMode::Pass { pt, clock: 8000 }),
        AudioCodec::Opus => find(Codec::Opus).map(|pt| AudioMode::Pass { pt, clock: 48_000 }),
        AudioCodec::Aac => [(Codec::Opus, Target::Opus), (Codec::PCMU, Target::Pcmu), (Codec::PCMA, Target::Pcma)]
            .into_iter()
            .find_map(|(c, t)| Some((find(c)?, t)))
            .and_then(|(pt, t)| match Transcoder::new(p, t) {
                Ok(tr) => Some(AudioMode::Transcode { pt, tr: Box::new(tr) }),
                Err(e) => {
                    tracing::debug!("can't transcode the camera's audio: {e}");
                    None
                }
            }),
        _ => None,
    }
    .unwrap_or(AudioMode::Mute)
}

/// Send one audio frame. Audio problems never end the session: video carries on without it.
fn send_audio(rtc: &mut Rtc, mid: Mid, out: &mut Option<AudioOut>, f: &AudioFrame) {
    if out.as_ref().is_none_or(|o| !Arc::ptr_eq(&o.params, &f.params)) {
        let mode = audio_mode(rtc, mid, &f.params);
        if matches!(mode, AudioMode::Mute) {
            tracing::debug!("the browser can't take the camera's {:?} audio", f.params.codec);
        }
        *out = Some(AudioOut { params: f.params.clone(), mode });
    }
    let Some(o) = out.as_mut() else { return };
    let now = Instant::now();
    let packets = match &mut o.mode {
        AudioMode::Mute => return,
        AudioMode::Pass { pt, clock } => {
            let ts = (u128::from(f.ts) * u128::from(*clock) / 90_000) as u64;
            vec![(*pt, *clock, ts, f.data.to_vec())]
        }
        AudioMode::Transcode { pt, tr } => {
            let clock = tr.target().clock_rate();
            match tr.push(f.ts, &f.data) {
                Ok(v) => v.into_iter().map(|(ts, d)| (*pt, clock, ts, d)).collect(),
                Err(e) => {
                    tracing::trace!("dropped an audio frame: {e}");
                    return;
                }
            }
        }
    };
    for (pt, clock, ts, data) in packets {
        let Some(freq) = Frequency::new(clock) else { return };
        let Some(w) = rtc.writer(mid) else { return };
        if let Err(e) = w.write(pt, now, MediaTime::new(ts, freq), data) {
            tracing::debug!("couldn't send audio: {e}");
            return;
        }
    }
}

// ------------------------------------------------------------------------------------ talk

/// The G.711 flavor a talk session takes from the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TalkCodec {
    Pcmu,
    Pcma,
}

/// Answer a talk offer: one send-only audio track from the browser. What it says goes to
/// `out`, one G.711 packet (8 kHz) at a time; the session ends when `out` closes, the browser
/// leaves, or after [`MAX_TALK`].
pub async fn talk_answer(
    offer: &str,
    codec: TalkCodec,
    ips: Vec<IpAddr>,
    out: mpsc::Sender<Vec<u8>>,
) -> Result<(String, JoinHandle<()>), String> {
    CRYPTO.call_once(|| runewatt_webrtc_crypto::default_provider().install_process_default());
    let name = match codec {
        TalkCodec::Pcmu => "PCMU/8000",
        TalkCodec::Pcma => "PCMA/8000",
    };
    if !offer.to_ascii_uppercase().contains(name) {
        return Err(format!("the browser didn't offer {name}, which the camera takes"));
    }
    let offer = SdpOffer::from_sdp_string(offer).map_err(|e| format!("that isn't a WebRTC offer: {e}"))?;
    let mut rtc = RtcConfig::new()
        .clear_codecs()
        .enable_pcmu(codec == TalkCodec::Pcmu, false)
        .enable_pcma(codec == TalkCodec::Pcma, false)
        .set_ice_lite(true)
        .build(Instant::now());
    let sockets = bind(&mut rtc, ips).await?;
    let answer = rtc.sdp_api().accept_offer(offer).map_err(|e| format!("can't accept that offer: {e}"))?;
    let task = tokio::spawn(async move {
        if let Err(e) = run_talk(rtc, sockets, out).await {
            tracing::debug!("WebRTC talk ended: {e}");
        }
    });
    Ok((answer.to_sdp_string(), task))
}

async fn run_talk(mut rtc: Rtc, sockets: Sockets, out: mpsc::Sender<Vec<u8>>) -> Result<(), String> {
    let (_readers, mut in_rx) = read_sockets(&sockets);
    let started = Instant::now();
    let mut connected = false;
    // At most MAX_TALK_RATE packets in each second.
    let (mut window, mut in_window) = (Instant::now(), 0u32);
    loop {
        let deadline = loop {
            match rtc.poll_output().map_err(|e| e.to_string())? {
                Output::Timeout(t) => break t,
                Output::Transmit(t) => transmit(&sockets, t).await,
                Output::Event(e) => match e {
                    Event::Connected => connected = true,
                    Event::IceConnectionStateChange(IceConnectionState::Disconnected) => return Ok(()),
                    Event::MediaData(d) => {
                        if window.elapsed() >= Duration::from_secs(1) {
                            (window, in_window) = (Instant::now(), 0);
                        }
                        in_window += 1;
                        if in_window <= MAX_TALK_RATE && !d.data.is_empty() && d.data.len() <= MAX_TALK_PACKET {
                            match out.try_send(d.data.to_vec()) {
                                Err(mpsc::error::TrySendError::Closed(_)) => return Ok(()),
                                // The camera is slower than the browser: this bit is lost.
                                Err(mpsc::error::TrySendError::Full(_)) | Ok(()) => {}
                            }
                        }
                    }
                    _ => {}
                },
            }
        };
        if !rtc.is_alive() || out.is_closed() {
            return Ok(());
        }
        if !connected && started.elapsed() > CONNECT_TIMEOUT {
            return Err("the browser didn't connect".into());
        }
        if started.elapsed() > MAX_TALK {
            return Ok(());
        }
        let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(1));
        tokio::select! {
            Some(packet) = in_rx.recv() => receive(&mut rtc, packet)?,
            _ = out.closed() => return Ok(()),
            _ = tokio::time::sleep(wait) => {
                rtc.handle_input(Input::Timeout(Instant::now())).map_err(|e| e.to_string())?;
            }
        }
    }
}
