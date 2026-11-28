//! The RTSP camera example plugin: availability checks and the hidden `camera.stream_source`.

use runewatt_harness::*;
use runewatt_lan::FakeTcpSession;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HOST: &str = "192.168.1.60";

/// Answers RTSP OPTIONS; records what it was asked.
struct FakeCam(Arc<Mutex<Vec<String>>>);

impl FakeTcpSession for FakeCam {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let req = String::from_utf8_lossy(data).to_string();
        self.0.lock().unwrap().push(req.lines().next().unwrap_or("").to_owned());
        Some(
            b"RTSP/1.0 200 OK\r\nCSeq: 1\r\nServer: FakeCam/1.0\r\nPublic: OPTIONS, DESCRIBE, SETUP, PLAY\r\n\r\n"
                .to_vec(),
        )
    }
}

fn harness(cfg: Value, port: u16, seen: &Arc<Mutex<Vec<String>>>) -> Harness {
    let s = seen.clone();
    Harness::new("rtsp-camera")
        .config(cfg)
        .net(FakeNet::new().tcp(HOST, port, move || Box::new(FakeCam(s.clone())) as Box<dyn FakeTcpSession>))
        .build()
        .unwrap()
}

#[test]
fn describes_the_camera_to_the_core() {
    let seen = Arc::default();
    let mut h = harness(
        json!({"host": HOST, "name": "Front door", "path": "Streaming/Channels/101", "username": "admin", "password": "s3cret",
               "snapshot_path": "/ISAPI/Streaming/channels/101/picture"}),
        554,
        &seen,
    );
    h.init().unwrap();
    let cam = h.find("camera", "192.168.1.60-554");
    assert_eq!(h.state(&cam).state, "idle");
    assert_eq!(h.attr(&cam, "brand"), json!("FakeCam/1.0"));
    assert_eq!(h.attr(&cam, "supported_features"), json!(2));
    assert_eq!(seen.lock().unwrap()[0], "OPTIONS rtsp://192.168.1.60:554/Streaming/Channels/101 RTSP/1.0");

    let answer = h.call("camera.stream_source", &[&cam], json!({})).unwrap().unwrap();
    assert_eq!(
        answer,
        json!({
            "stream_url": "rtsp://192.168.1.60:554/Streaming/Channels/101",
            "snapshot_url": "http://192.168.1.60/ISAPI/Streaming/channels/101/picture",
            "username": "admin",
            "password": "s3cret",
        })
    );
    // Anything else isn't a camera service this plugin has.
    assert!(h.call("camera.turn_on", &[&cam], json!({})).is_err());
}

#[test]
fn other_ports_no_login_and_no_snapshot() {
    let seen = Arc::default();
    let mut h = harness(json!({"host": HOST, "rtsp_port": 8554, "path": "/live", "http_port": 8080}), 8554, &seen);
    h.init().unwrap();
    let cam = h.find("camera", "192.168.1.60-8554");
    let answer = h.call("camera.stream_source", &[&cam], json!({})).unwrap().unwrap();
    assert_eq!(answer, json!({"stream_url": "rtsp://192.168.1.60:8554/live"}));
}

#[test]
fn a_camera_off_the_network_is_unavailable_until_it_answers() {
    let seen = Arc::default();
    // The fake listens on 554, the config says 555: nothing answers.
    let mut h = harness(json!({"host": HOST, "rtsp_port": 555}), 554, &seen);
    h.init().unwrap();
    let cam = h.find("camera", "192.168.1.60-555");
    assert_eq!(h.state(&cam).state, "unavailable");
    h.advance(Duration::from_secs(61)).unwrap();
    assert_eq!(h.state(&cam).state, "unavailable");
    // It still says where the video is; the core's own connection will report why it fails.
    assert!(h.call("camera.stream_source", &[&cam], json!({})).unwrap().is_some());
}
