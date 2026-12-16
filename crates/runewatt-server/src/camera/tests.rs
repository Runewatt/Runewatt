//! Camera tests against a tiny RTSP camera (tests/support/rtsp_server.rs).

use super::hub::{SourceFn, Status, Stream};
use super::rtsp::StreamSource;
use super::webrtc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "../../tests/support/rtsp_server.rs"]
mod rtsp_server;

fn source(url: String, creds: Option<(&str, &str)>) -> SourceFn {
    let creds = creds.map(|(u, p)| (u.to_owned(), p.to_owned()));
    Arc::new(move || {
        let (url, creds) = (url.clone(), creds.clone());
        Box::pin(async move { Ok(StreamSource { url: url.parse().unwrap(), creds, audio: true }) })
    })
}

async fn eventually(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn one_camera_connection_is_shared_and_closed_when_idle() {
    let cam = rtsp_server::start(None).await;
    let stream = Stream::with_grace("camera.test", source(cam.url(), None), Duration::from_millis(300));
    assert_eq!(stream.status(), Status::Idle);

    let mut a = stream.join();
    let first = tokio::time::timeout(Duration::from_secs(10), a.rx.recv()).await.expect("a frame").unwrap();
    assert!(first.params.is_h264(), "{}", first.params.codec);
    assert_eq!(first.params.codec.to_ascii_lowercase(), "avc1.42c01e");
    assert_eq!((first.params.width, first.params.height), (160, 120));
    assert_eq!(stream.status(), Status::Live);

    // Wait for a key frame to be cached, then a second viewer starts from it.
    let mut saw_key = first.key;
    while !saw_key {
        saw_key = a.rx.recv().await.unwrap().key;
    }
    let b = stream.join();
    assert!(!b.backlog.is_empty(), "a late viewer gets the frames since the last key frame");
    assert!(b.backlog[0].key, "and they start with the key frame");
    assert!(b.backlog[0].data.starts_with(&[0, 0, 0, 1]), "Annex B");
    assert!(b.backlog.windows(2).all(|w| w[0].ts < w[1].ts), "timestamps rise");
    assert_eq!(cam.plays(), 1, "both viewers share one camera connection");
    assert_eq!(stream.viewers(), 2);

    drop(a);
    drop(b);
    // Within the grace period, a returning viewer reuses the connection.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let c = stream.join();
    assert_eq!(cam.plays(), 1);
    drop(c);
    eventually("the camera connection to close", || cam.open() == 0 && stream.status() == Status::Idle).await;
    assert_eq!(stream.viewers(), 0);
}

#[tokio::test]
async fn credentials_reach_the_camera_and_bad_ones_are_retried_with_the_reason() {
    let cam = rtsp_server::start(Some(("admin", "s3cret"))).await;
    let good = Stream::new("camera.good", source(cam.url(), Some(("admin", "s3cret"))));
    let mut v = good.join();
    tokio::time::timeout(Duration::from_secs(10), v.rx.recv()).await.expect("frames with the right password").unwrap();

    let bad = Stream::new("camera.bad", source(cam.url(), Some(("admin", "wrong"))));
    let _w = bad.join();
    eventually("a retry with the reason", || matches!(bad.status(), Status::Retrying(_))).await;
    let Status::Retrying(why) = bad.status() else { unreachable!() };
    assert!(why.contains("401") || why.to_lowercase().contains("auth"), "{why}");
}

#[tokio::test]
async fn reconnects_after_the_camera_drops_and_timestamps_keep_rising() {
    let cam = rtsp_server::start(None).await;
    let stream = Stream::new("camera.flaky", source(cam.url(), None));
    let mut v = stream.join();
    let mut last = 0;
    for _ in 0..5 {
        last = tokio::time::timeout(Duration::from_secs(10), v.rx.recv()).await.unwrap().unwrap().ts;
    }
    cam.kick();
    eventually("a reconnect", || cam.plays() == 2).await;
    let after = loop {
        let f = tokio::time::timeout(Duration::from_secs(10), v.rx.recv()).await.unwrap().unwrap();
        if f.ts > last + 9000 * 5 || stream.connects() >= 2 {
            break f;
        }
    };
    assert!(after.ts > last, "timestamps keep rising across a reconnect ({} after {last})", after.ts);
    assert_eq!(stream.connects(), 2);
}

#[tokio::test]
async fn webrtc_viewer_receives_h264_from_the_camera() {
    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, MediaKind};
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, RtcConfig};

    let cam = rtsp_server::start(None).await;
    let stream = Stream::new("camera.test", source(cam.url(), None));
    let viewer = stream.join();

    // The "browser": a str0m peer with one receive-only video track.
    runewatt_webrtc_crypto::default_provider().install_process_default();
    let mut rtc = RtcConfig::new().clear_codecs().enable_h264(true).build(Instant::now());
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let local = sock.local_addr().unwrap();
    rtc.add_local_candidate(Candidate::host(local, "udp").unwrap()).unwrap();
    let mut api = rtc.sdp_api();
    api.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
    let (offer, pending) = api.apply().unwrap();

    let (answer, _task) =
        webrtc::answer(&offer.to_sdp_string(), viewer, vec!["127.0.0.1".parse().unwrap()]).await.expect("answer");
    assert!(answer.contains("H264"), "{answer}");
    assert!(answer.contains("a=ice-lite"), "the server is ICE-lite");
    rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap()).unwrap();

    let start = Instant::now();
    let mut buf = vec![0u8; 2000];
    let mut connected = false;
    let mut keyframes = 0;
    let mut bytes = 0usize;
    while keyframes < 2 {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "no video over WebRTC (connected: {connected}, bytes: {bytes})"
        );
        let deadline = loop {
            match rtc.poll_output().unwrap() {
                Output::Timeout(t) => break t,
                Output::Transmit(t) => {
                    sock.send_to(&t.contents, t.destination).await.unwrap();
                }
                Output::Event(Event::Connected) => connected = true,
                Output::Event(Event::MediaData(d)) => {
                    bytes += d.data.len();
                    if d.is_keyframe() {
                        keyframes += 1;
                    }
                }
                Output::Event(_) => {}
            }
        };
        let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(100));
        match tokio::time::timeout(wait, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, from))) => {
                let contents = buf[..n].try_into().unwrap();
                rtc.handle_input(Input::Receive(
                    Instant::now(),
                    Receive { proto: Protocol::Udp, source: from, destination: local, contents },
                ))
                .unwrap();
            }
            _ => rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
        }
    }
    assert!(connected);
    assert!(bytes > 1000, "{bytes}");
    assert_eq!(cam.plays(), 1);
}

#[tokio::test]
async fn webrtc_refuses_garbage_offers() {
    let cam = rtsp_server::start(None).await;
    let stream = Stream::new("camera.test", source(cam.url(), None));
    let err = webrtc::answer("not sdp", stream.join(), vec!["127.0.0.1".parse().unwrap()]).await.err().unwrap();
    assert!(err.contains("offer"), "{err}");
}

#[test]
fn credentials_come_out_of_urls() {
    let mut u: url::Url = "rtsp://ad%40min:p%3Ass@cam.local:8554/live".parse().unwrap();
    let c = super::take_creds(&mut u, None, None);
    assert_eq!(c, Some(("ad@min".to_owned(), "p:ss".to_owned())));
    assert_eq!(u.as_str(), "rtsp://cam.local:8554/live");
    let mut u: url::Url = "rtsp://x:y@cam.local/live".parse().unwrap();
    assert_eq!(
        super::take_creds(&mut u, Some("admin"), Some("pw")),
        Some(("admin".to_owned(), "pw".to_owned())),
        "given ones win"
    );
    assert_eq!(u.username(), "");
    let mut u: url::Url = "rtsp://cam.local/live".parse().unwrap();
    assert_eq!(super::take_creds(&mut u, None, None), None);
}

#[test]
fn candidate_addresses() {
    let ips = webrtc::candidate_ips(Some("192.168.1.5".parse().unwrap()));
    assert_eq!(ips, vec!["192.168.1.5".parse::<std::net::IpAddr>().unwrap()]);
    let auto = webrtc::candidate_ips(None);
    assert!(!auto.is_empty() && auto.len() <= 4);
    assert_eq!(auto.last(), Some(&"127.0.0.1".parse().unwrap()));
}

#[tokio::test]
async fn snapshots_ask_the_owner_once_per_while_and_again_after_a_failure_or_a_new_owner() {
    use crate::entity_services::EntityServiceRouter;
    use runewatt_core::{EntityId, Runewatt};
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let rw = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(rw.clone());
    let id: EntityId = "camera.porch".parse().unwrap();
    rw.states.set(id.clone(), "idle", Default::default(), Default::default()).unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let owner = |name: &'static str| -> runewatt_core::ServiceHandler {
        let asked = asked.clone();
        Arc::new(move |c| {
            assert_eq!(c.service, super::STREAM_SOURCE);
            asked.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                Ok(Some(json!({ "snapshot_url": format!("http://192.0.2.7/{name}.jpg") })))
            })
        })
    };
    router.claim(id.clone(), "one", owner("one"));
    let cams = super::Cameras::new(rw.clone(), router.clone(), None, None, Default::default());
    let url = |s: super::Source| s.snapshot.unwrap().url.to_string();
    // Pictures asked for at once wait for one answer.
    let (a, b, c) = tokio::join!(cams.snapshot_source(&id), cams.snapshot_source(&id), cams.snapshot_source(&id));
    assert_eq!(url(a.unwrap()), "http://192.0.2.7/one.jpg");
    assert!(b.is_ok() && c.is_ok());
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    cams.snapshot_source(&id).await.unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 1, "a fresh answer is reused");
    cams.forget_source(&id);
    cams.snapshot_source(&id).await.unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 2, "a picture that failed asks again");
    router.claim(id.clone(), "two", owner("two"));
    assert_eq!(url(cams.snapshot_source(&id).await.unwrap()), "http://192.0.2.7/two.jpg", "a new owner is asked");
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

// ------------------------------------------------------------------------------------ sound

use super::audio::{self, AudioCodec, AudioParams, Target, Transcoder};
use super::backchannel::Backchannel;
use rtsp_server::{Options, Sound};

fn source_with(url: String, audio: bool) -> SourceFn {
    Arc::new(move || {
        let url = url.clone();
        Box::pin(async move { Ok(StreamSource { url: url.parse().unwrap(), creds: None, audio }) })
    })
}

async fn camera_with(opts: Options) -> rtsp_server::TestCamera {
    rtsp_server::start_with("127.0.0.1".parse().unwrap(), None, opts).await
}

/// The first few audio frames a viewer gets.
async fn audio_frames(viewer: &mut super::hub::Viewer, n: usize) -> Vec<Arc<super::hub::AudioFrame>> {
    let mut out = Vec::new();
    while out.len() < n {
        let f = tokio::time::timeout(Duration::from_secs(10), viewer.audio_rx.recv())
            .await
            .expect("no audio from the camera")
            .unwrap();
        out.push(f);
    }
    out
}

#[tokio::test]
async fn aac_from_the_camera_is_depacketized_with_its_config() {
    let cam = camera_with(Options { sound: Sound::Aac, ..Default::default() }).await;
    let stream = Stream::new("camera.test", source_with(cam.url(), true));
    let mut viewer = stream.join();
    let frames = audio_frames(&mut viewer, 8).await;
    let p = &frames[0].params;
    assert_eq!(**p, AudioParams { codec: AudioCodec::Aac, sample_rate: 16_000, channels: 1, config: vec![0x14, 0x08] });
    assert_eq!(p.webcodecs(), "mp4a.40.2");
    // The frames are the fixture's, in order, without their ADTS headers.
    let (fixture, _) = rtsp_server::adts_frames(rtsp_server::TONE_AAC);
    let at = fixture.iter().position(|f| *f == &frames[0].data[..]).expect("a fixture frame");
    for (i, f) in frames.iter().enumerate() {
        assert_eq!(&f.data[..], fixture[(at + i) % fixture.len()]);
    }
    // 1024 samples at 16 kHz is 5760 ticks at 90 kHz.
    let steps: Vec<u64> = frames.windows(2).map(|w| w[1].ts - w[0].ts).collect();
    assert!(steps.iter().all(|&s| s == 5760), "{steps:?}");
}

#[tokio::test]
async fn pcmu_from_the_camera_comes_as_sent_and_sound_can_be_left_out() {
    let cam = camera_with(Options { sound: Sound::Pcmu, ..Default::default() }).await;
    let stream = Stream::new("camera.test", source_with(cam.url(), true));
    let mut viewer = stream.join();
    let frames = audio_frames(&mut viewer, 4).await;
    assert_eq!(frames[0].params.codec, AudioCodec::Pcmu);
    assert_eq!((frames[0].params.sample_rate, frames[0].params.channels), (8000, 1));
    assert!(frames.iter().all(|f| f.data.len() == 160));
    assert_eq!(frames[1].ts - frames[0].ts, 1800, "20 ms at 90 kHz");
    drop(viewer);

    // With sound off, only video comes.
    let cam = camera_with(Options { sound: Sound::Pcmu, ..Default::default() }).await;
    let stream = Stream::new("camera.test2", source_with(cam.url(), false));
    let mut viewer = stream.join();
    tokio::time::timeout(Duration::from_secs(10), viewer.rx.recv()).await.expect("video").unwrap();
    assert!(tokio::time::timeout(Duration::from_millis(500), viewer.audio_rx.recv()).await.is_err());
}

fn tone_params() -> AudioParams {
    let (_, config) = rtsp_server::adts_frames(rtsp_server::TONE_AAC);
    AudioParams { codec: AudioCodec::Aac, sample_rate: 16_000, channels: 1, config: config.to_vec() }
}

/// Zero crossings a second of `pcm` at `rate`: twice the frequency of a tone.
fn crossings(pcm: &[f32], rate: usize) -> f32 {
    let n = pcm.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
    n as f32 * rate as f32 / pcm.len() as f32
}

#[test]
fn aac_is_transcoded_to_g711() {
    let (frames, _) = rtsp_server::adts_frames(rtsp_server::TONE_AAC);
    for target in [Target::Pcmu, Target::Pcma] {
        let mut t = Transcoder::new(&tone_params(), target).unwrap();
        let mut packets = Vec::new();
        for (i, f) in frames.iter().enumerate() {
            packets.extend(t.push(i as u64 * 5760, f).unwrap());
        }
        assert!(packets.len() >= 40, "{}", packets.len());
        assert!(packets.iter().all(|(_, p)| p.len() == 160));
        assert!(packets.windows(2).all(|w| w[1].0 - w[0].0 == 160), "8 kHz timestamps, 20 ms apart");
        let pcm: Vec<f32> = packets[5..packets.len() - 5]
            .iter()
            .flat_map(|(_, p)| p.iter().copied())
            .map(|b| f32::from(if target == Target::Pcmu { audio::ulaw_decode(b) } else { audio::alaw_decode(b) }))
            .collect();
        let peak = pcm.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak > 2000.0, "a tone, not silence: {peak}");
        let hz = crossings(&pcm, 8000) / 2.0;
        assert!((400.0..480.0).contains(&hz), "a 440 Hz tone came out at {hz} Hz");
    }
}

#[test]
fn aac_is_transcoded_to_opus() {
    let (frames, _) = rtsp_server::adts_frames(rtsp_server::TONE_AAC);
    let mut t = Transcoder::new(&tone_params(), Target::Opus).unwrap();
    let mut packets = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        packets.extend(t.push(90_000 + i as u64 * 5760, f).unwrap());
    }
    assert!(packets.len() >= 40, "{}", packets.len());
    assert_eq!(packets[0].0, 48_000, "the camera's time, at Opus' 48 kHz clock");
    assert!(packets.windows(2).all(|w| w[1].0 - w[0].0 == 960));
    let mut dec = opus_pure::OpusDecoder::new(48_000, 1).unwrap();
    let mut pcm = Vec::new();
    for (_, p) in &packets {
        assert!(!p.is_empty() && p.len() <= 1275);
        let mut out = vec![0f32; 960];
        let n = dec.decode(p, 960, &mut out).unwrap();
        assert_eq!(n, 960);
        pcm.extend_from_slice(&out);
    }
    let pcm = &pcm[48_000 / 10..pcm.len() - 48_000 / 10];
    let peak = pcm.iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.05, "a tone, not silence: {peak}");
    let hz = crossings(pcm, 48_000) / 2.0;
    assert!((400.0..480.0).contains(&hz), "a 440 Hz tone came out at {hz} Hz");
}

#[test]
fn a_jump_in_the_cameras_time_restarts_the_timestamps() {
    let (frames, _) = rtsp_server::adts_frames(rtsp_server::TONE_AAC);
    let mut t = Transcoder::new(&tone_params(), Target::Pcmu).unwrap();
    let mut last = 0;
    for (i, f) in frames.iter().take(6).enumerate() {
        if let Some((ts, _)) = t.push(i as u64 * 5760, f).unwrap().last() {
            last = *ts;
        }
    }
    // Ten seconds on (a reconnect): the next packets follow the camera again.
    let out = t.push(900_000, frames[6]).unwrap();
    let first = out.first().map(|p| p.0).unwrap_or(last);
    assert!(first >= 80_000, "{first}");
}

// -------------------------------------------------------------------------------- backchannel

#[tokio::test]
async fn backchannel_is_negotiated_and_gets_the_sound() {
    let cam = rtsp_server::start_with(
        "127.0.0.1".parse().unwrap(),
        Some(("admin", "pw")),
        Options { sound: Sound::Pcmu, backchannel: Some("PCMA") },
    )
    .await;
    let src = StreamSource { url: cam.url().parse().unwrap(), creds: Some(("admin".into(), "pw".into())), audio: true };
    let b = Backchannel::open(&src).await.expect("backchannel");
    assert_eq!(b.codec, webrtc::TalkCodec::Pcma);
    assert_eq!(cam.counters.backchannel_asks.load(std::sync::atomic::Ordering::SeqCst), 1);
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let task = tokio::spawn(b.run(rx));
    let said: Vec<u8> = (0..480).map(|i| (i % 251) as u8).collect();
    for chunk in said.chunks(160) {
        tx.send(chunk.to_vec()).await.unwrap();
    }
    eventually("the camera hears it", || cam.talk().len() == said.len()).await;
    assert_eq!(cam.talk(), said);
    assert_eq!(*cam.counters.talk_pt.lock().unwrap(), Some(8));
    drop(tx);
    task.await.unwrap().unwrap();
    eventually("a teardown", || cam.counters.teardowns.load(std::sync::atomic::Ordering::SeqCst) == 1).await;
}

#[tokio::test]
async fn backchannel_refusals_are_explained() {
    // No backchannel: the camera answers 551.
    let cam = camera_with(Options::default()).await;
    let src = StreamSource { url: cam.url().parse().unwrap(), creds: None, audio: true };
    let e = Backchannel::open(&src).await.err().unwrap();
    assert!(e.contains("no backchannel"), "{e}");
    // A wrong password.
    let cam = rtsp_server::start_with(
        "127.0.0.1".parse().unwrap(),
        Some(("admin", "pw")),
        Options { backchannel: Some("PCMU"), ..Default::default() },
    )
    .await;
    let src =
        StreamSource { url: cam.url().parse().unwrap(), creds: Some(("admin".into(), "nope".into())), audio: true };
    let e = Backchannel::open(&src).await.err().unwrap();
    assert!(e.contains("refused"), "{e}");
    // Nothing listening.
    let src = StreamSource { url: "rtsp://127.0.0.1:1/x".parse().unwrap(), creds: None, audio: true };
    assert!(Backchannel::open(&src).await.is_err());
}

// ---------------------------------------------------------------------------- WebRTC sound

/// A str0m "browser" on loopback, driven until `step` says it's done.
struct Browser {
    rtc: str0m::Rtc,
    sock: tokio::net::UdpSocket,
    local: std::net::SocketAddr,
}

impl Browser {
    /// The crypto provider has to be in place before an `Rtc` is built.
    async fn new(config: str0m::RtcConfig) -> Self {
        runewatt_webrtc_crypto::default_provider().install_process_default();
        let rtc = config.build(Instant::now());
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = sock.local_addr().unwrap();
        let mut b = Self { rtc, sock, local };
        b.rtc.add_local_candidate(str0m::Candidate::host(local, "udp").unwrap()).unwrap();
        b
    }

    async fn drive(&mut self, what: &str, mut step: impl FnMut(&mut str0m::Rtc, Option<str0m::Event>) -> bool) {
        use str0m::net::{Protocol, Receive};
        use str0m::{Input, Output};
        let start = Instant::now();
        let mut buf = vec![0u8; 2000];
        loop {
            assert!(start.elapsed() < Duration::from_secs(15), "timed out: {what}");
            let deadline = loop {
                match self.rtc.poll_output().unwrap() {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        self.sock.send_to(&t.contents, t.destination).await.unwrap();
                    }
                    Output::Event(e) => {
                        if step(&mut self.rtc, Some(e)) {
                            return;
                        }
                    }
                }
            };
            if step(&mut self.rtc, None) {
                return;
            }
            let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(10));
            match tokio::time::timeout(wait, self.sock.recv_from(&mut buf)).await {
                Ok(Ok((n, from))) => {
                    let contents = buf[..n].try_into().unwrap();
                    self.rtc
                        .handle_input(Input::Receive(
                            Instant::now(),
                            Receive { proto: Protocol::Udp, source: from, destination: self.local, contents },
                        ))
                        .unwrap();
                }
                _ => self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            }
        }
    }
}

#[tokio::test]
async fn webrtc_viewer_hears_aac_as_opus_in_the_same_stream_as_the_video() {
    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, MediaKind};
    use str0m::{Event, RtcConfig};

    let cam = camera_with(Options { sound: Sound::Aac, ..Default::default() }).await;
    let stream = Stream::new("camera.test", source_with(cam.url(), true));
    let mut b = Browser::new(
        RtcConfig::new().clear_codecs().enable_h264(true).enable_opus(true, false).enable_pcmu(true, false),
    )
    .await;
    let mut api = b.rtc.sdp_api();
    api.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
    let audio_mid = api.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
    let (offer, pending) = api.apply().unwrap();
    let (answer, _task) = webrtc::answer(&offer.to_sdp_string(), stream.join(), vec!["127.0.0.1".parse().unwrap()])
        .await
        .expect("answer");
    assert!(answer.contains("opus/48000"), "{answer}");
    // Both tracks name the same stream, so a browser syncs them.
    let msids: Vec<&str> = answer.lines().filter_map(|l| l.strip_prefix("a=msid:")).collect();
    assert_eq!(msids.len(), 2, "{answer}");
    assert_eq!(msids[0].split(' ').next(), msids[1].split(' ').next(), "{answer}");
    b.rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap()).unwrap();

    let mut dec = opus_pure::OpusDecoder::new(48_000, 1).unwrap();
    let (mut packets, mut peak) = (0, 0f32);
    b.drive("Opus audio over WebRTC", |_, e| {
        if let Some(Event::MediaData(d)) = e
            && d.mid == audio_mid
        {
            let mut out = vec![0f32; 960];
            if dec.decode(&d.data, 960, &mut out).is_ok() {
                packets += 1;
                if packets > 10 {
                    peak = out.iter().fold(peak, |m, s| m.max(s.abs()));
                }
            }
        }
        packets >= 25
    })
    .await;
    assert!(peak > 0.05, "a tone, not silence: {peak}");
}

#[tokio::test]
async fn webrtc_viewer_without_opus_hears_pcmu_as_the_camera_sent_it() {
    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, MediaKind};
    use str0m::{Event, RtcConfig};

    let cam = camera_with(Options { sound: Sound::Pcmu, ..Default::default() }).await;
    let stream = Stream::new("camera.test", source_with(cam.url(), true));
    let mut b = Browser::new(RtcConfig::new().clear_codecs().enable_h264(true).enable_pcmu(true, false)).await;
    let mut api = b.rtc.sdp_api();
    api.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
    let audio_mid = api.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
    let (offer, pending) = api.apply().unwrap();
    let (answer, _task) = webrtc::answer(&offer.to_sdp_string(), stream.join(), vec!["127.0.0.1".parse().unwrap()])
        .await
        .expect("answer");
    b.rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap()).unwrap();
    let mut got = Vec::new();
    b.drive("PCMU audio over WebRTC", |_, e| {
        if let Some(Event::MediaData(d)) = e
            && d.mid == audio_mid
        {
            got.push(d.data.to_vec());
        }
        got.len() >= 5
    })
    .await;
    assert!(got.iter().all(|p| p.len() == 160));
}

#[tokio::test]
async fn talk_session_hands_the_browsers_g711_on() {
    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, Frequency, MediaKind, MediaTime};
    use str0m::{Event, RtcConfig};

    let mut b = Browser::new(
        RtcConfig::new().clear_codecs().enable_opus(true, false).enable_pcmu(true, false).enable_pcma(true, false),
    )
    .await;
    let mut api = b.rtc.sdp_api();
    let mid = api.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let (offer, pending) = api.apply().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let (answer, _task) =
        webrtc::talk_answer(&offer.to_sdp_string(), webrtc::TalkCodec::Pcma, vec!["127.0.0.1".parse().unwrap()], tx)
            .await
            .expect("answer");
    assert!(answer.contains("PCMA/8000") && !answer.contains("opus"), "{answer}");
    b.rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap()).unwrap();

    let (mut connected, mut sent, mut last) = (false, 0u64, Instant::now());
    b.drive("talk packets sent", |rtc, e| {
        if let Some(Event::Connected) = e {
            connected = true;
        }
        if connected && sent < 10 && last.elapsed() >= Duration::from_millis(20) {
            last = Instant::now();
            let w = rtc.writer(mid).unwrap();
            let pt = w.payload_params().find(|p| p.spec().codec == str0m::format::Codec::PCMA).unwrap().pt();
            w.write(pt, Instant::now(), MediaTime::new(sent * 160, Frequency::new(8000).unwrap()), vec![0x55u8; 160])
                .unwrap();
            sent += 1;
        }
        sent >= 10
    })
    .await;
    let mut bytes = 0;
    while bytes < 160 * 5 {
        let p = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("talk audio").unwrap();
        assert_eq!(p, vec![0x55u8; 160]);
        bytes += p.len();
    }
}

#[tokio::test]
async fn talk_refuses_an_offer_without_the_cameras_codec() {
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    let offer = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\n";
    let e = webrtc::talk_answer(offer, webrtc::TalkCodec::Pcmu, vec!["127.0.0.1".parse().unwrap()], tx)
        .await
        .err()
        .unwrap();
    assert!(e.contains("PCMU"), "{e}");
}

#[test]
fn offers_get_one_stream_id_for_audio_and_video() {
    let offer = "v=0\r\nm=video 9 UDP 96\r\na=mid:0\r\na=recvonly\r\nm=audio 9 UDP 111\r\na=mid:1\r\na=recvonly\r\nm=application 9 x\r\na=mid:2\r\n";
    let out = webrtc::with_stream_id(offer);
    assert_eq!(out.matches("a=msid:runewatt-camera").count(), 2, "{out}");
    // One that names streams of its own gets ours instead.
    let named = "v=0\r\nm=audio 9 UDP 111\r\na=msid:abc def\r\nm=video 9 UDP 96\r\na=msid:- xyz\r\n";
    let out = webrtc::with_stream_id(named);
    assert_eq!(out.matches("a=msid").count(), 2, "{out}");
    assert_eq!(out.matches("a=msid:runewatt-camera").count(), 2, "{out}");
}
