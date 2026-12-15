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
        Box::pin(async move { Ok(StreamSource { url: url.parse().unwrap(), creds }) })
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
