//! WebRTC viewers (with `str0m`).
//!
//! The browser sends an offer with one receive-only video track; the server answers with its
//! host candidates (one UDP socket per local address) and, once connected, sends the camera's
//! frames as they come, starting from the last key frame. The server is ICE-lite: the browser
//! does the connectivity checks, so it needs no STUN server and its own candidates don't
//! matter. This is the low-latency path on the local network; through a proxy or from outside
//! the house, the player falls back to the WebSocket stream.

use super::hub::{Frame, Viewer};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use str0m::change::SdpOffer;
use str0m::format::Codec;
use str0m::media::{MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

/// A session that hasn't connected by then is dropped.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// At most this many local addresses are offered.
const MAX_CANDIDATES: usize = 4;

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
    let offer = SdpOffer::from_sdp_string(offer).map_err(|e| format!("that isn't a WebRTC offer: {e}"))?;
    let mut rtc =
        RtcConfig::new().clear_codecs().enable_h264(true).enable_h265(true).set_ice_lite(true).build(Instant::now());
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
    let answer = rtc.sdp_api().accept_offer(offer).map_err(|e| format!("can't accept that offer: {e}"))?;
    let task = tokio::spawn(async move {
        if let Err(e) = run(rtc, sockets, viewer).await {
            tracing::debug!("WebRTC viewer ended: {e}");
        }
    });
    Ok((answer.to_sdp_string(), task))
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

async fn run(mut rtc: Rtc, sockets: Vec<(SocketAddr, Arc<UdpSocket>)>, mut viewer: Viewer) -> Result<(), String> {
    let (in_tx, mut in_rx) = mpsc::channel::<(SocketAddr, SocketAddr, Vec<u8>)>(256);
    let readers: Vec<JoinHandle<()>> = sockets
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
    struct Abort(Vec<JoinHandle<()>>);
    impl Drop for Abort {
        fn drop(&mut self) {
            self.0.iter().for_each(JoinHandle::abort);
        }
    }
    let _readers = Abort(readers);

    let started = Instant::now();
    let mut mid: Option<Mid> = None;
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
                Output::Transmit(t) => {
                    if let Some((_, s)) = sockets.iter().find(|(a, _)| *a == t.source) {
                        let _ = s.send_to(&t.contents, t.destination).await;
                    }
                }
                Output::Event(e) => match e {
                    Event::MediaAdded(m) if m.kind == MediaKind::Video => mid = Some(m.mid),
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
            Some((source, destination, data)) = in_rx.recv() => {
                if let Ok(contents) = data.as_slice().try_into() {
                    let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination, contents });
                    rtc.handle_input(input).map_err(|e| e.to_string())?;
                }
            }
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
