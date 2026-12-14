use runewatt_harness::fakes::frigate::Frigate;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.20";

fn started(f: &Frigate, config: Value) -> Harness {
    let mut h = Harness::new("frigate").config(config).net(FakeNet::new().http(IP, f.clone())).build().unwrap();
    h.init().unwrap();
    h
}

fn state(h: &Harness, domain: &str, uid: &str) -> String {
    h.state(&h.find(domain, uid)).state.clone()
}

#[test]
fn shows_each_camera_with_its_video() {
    let f = Frigate::new();
    let mut h = started(&f, json!({ "host": IP }));
    assert_eq!(state(&h, "camera", "frigate_front_door"), "recording");
    assert_eq!(state(&h, "camera", "frigate_garage"), "idle");
    assert!(!h.host().entities.values().any(|e| e.unique_id.starts_with("frigate_attic")), "disabled cameras stay out");
    let front = h.find("camera", "frigate_front_door");
    assert_eq!(h.attr(&front, "supported_features"), json!(2));

    let a = h.call("camera.stream_source", &[&front], json!({})).unwrap().unwrap();
    assert_eq!(a["stream_url"], "rtsp://192.168.1.20:8554/front_door");
    assert_eq!(a["snapshot_url"], "http://192.168.1.20:5000/api/front_door/latest.jpg?h=720");
    assert!(a.get("snapshot_headers").is_none());

    // The garage has no restream: pictures only.
    let garage = h.find("camera", "frigate_garage");
    let a = h.call("camera.stream_source", &[&garage], json!({})).unwrap().unwrap();
    assert!(a.get("stream_url").is_none());
    assert_eq!(h.attr(&garage, "supported_features"), json!(0));

    // Health.
    assert_eq!(state(&h, "sensor", "frigate_front_door_camera_fps"), "5");
    assert_eq!(state(&h, "sensor", "frigate_coral_inference_speed"), "8.4");
    assert_eq!(state(&h, "sensor", "frigate_storage_used"), "25");
}

#[test]
fn says_what_is_in_view() {
    let f = Frigate::new();
    let mut h = started(&f, json!({ "host": IP }));
    let person = "frigate_front_door_person_occupancy";
    assert_eq!(state(&h, "binary_sensor", person), "off");
    assert_eq!(state(&h, "sensor", "frigate_front_door_person_count"), "0");

    f.state().events = vec![
        Frigate::event("front_door", "person", &["porch"]),
        Frigate::event("front_door", "person", &[]),
        Frigate::event("garage", "person", &[]),
    ];
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(state(&h, "binary_sensor", person), "on");
    assert_eq!(state(&h, "sensor", "frigate_front_door_person_count"), "2");
    assert_eq!(h.attr(&h.find("binary_sensor", person), "count"), json!(2));
    assert_eq!(state(&h, "binary_sensor", "frigate_front_door_porch_person_occupancy"), "on");
    assert_eq!(state(&h, "sensor", "frigate_front_door_porch_person_count"), "1");
    assert_eq!(state(&h, "binary_sensor", "frigate_front_door_car_occupancy"), "off");
    assert_eq!(state(&h, "binary_sensor", "frigate_garage_person_occupancy"), "on");

    // They leave; one was a false alarm all along.
    {
        let mut s = f.state();
        s.events[0]["end_time"] = json!(1700000100.0);
        s.events[1]["end_time"] = json!(1700000100.0);
        s.events[2]["false_positive"] = json!(true);
    }
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(state(&h, "binary_sensor", person), "off");
    assert_eq!(state(&h, "binary_sensor", "frigate_front_door_porch_person_occupancy"), "off");
    assert_eq!(state(&h, "binary_sensor", "frigate_garage_person_occupancy"), "off");
}

#[test]
fn signs_in_on_the_authenticated_port() {
    let f = Frigate::new().with_login("admin", "s3cret!");
    let cfg = json!({ "host": "https://192.168.1.20:8971", "username": "admin", "password": "s3cret!" });
    let mut h = started(&f, cfg);
    assert_eq!(f.state().logins, 1);
    let front = h.find("camera", "frigate_front_door");
    let a = h.call("camera.stream_source", &[&front], json!({})).unwrap().unwrap();
    let token = f.state().token.clone().unwrap();
    assert_eq!(a["snapshot_url"], "https://192.168.1.20:8971/api/front_door/latest.jpg?h=720");
    assert_eq!(a["snapshot_headers"]["Cookie"], format!("frigate_token={token}"));

    // Frigate forgets the session (it restarted): the plugin signs in again.
    f.state().token = Some("old".into());
    f.state().events = vec![Frigate::event("front_door", "car", &[])];
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(f.state().logins, 2);
    assert_eq!(state(&h, "binary_sensor", "frigate_front_door_car_occupancy"), "on");

    // Neither the password nor the token is in any entity or log.
    let token = f.state().token.clone().unwrap();
    for e in h.host().entities.values() {
        let text = e.attributes.to_string();
        assert!(!text.contains("s3cret") && !text.contains(&token), "{}: {text}", e.entity_id);
    }
    for (_, line) in &h.host().logs {
        assert!(!line.contains("s3cret") && !line.contains(&token), "{line}");
    }
}

#[test]
fn refuses_a_wrong_password_or_a_missing_one() {
    let f = Frigate::new().with_login("admin", "s3cret!");
    let bad = json!({ "host": "https://192.168.1.20:8971", "username": "admin", "password": "nope" });
    let mut h = Harness::new("frigate").config(bad).net(FakeNet::new().http(IP, f.clone())).build().unwrap();
    let e = h.init().unwrap_err();
    assert!(e.contains("not set up yet: ") && e.contains("refused the user name or password"), "{e}");

    let none = json!({ "host": "https://192.168.1.20:8971" });
    let mut h = Harness::new("frigate").config(none).net(FakeNet::new().http(IP, f.clone())).build().unwrap();
    let e = h.init().unwrap_err();
    assert!(e.contains("wants a user name and password"), "{e}");

    let half = json!({ "host": IP, "username": "admin" });
    let mut h = Harness::new("frigate").config(half).net(FakeNet::new().http(IP, f)).build().unwrap();
    assert!(h.init().is_err());
}

#[test]
fn goes_unavailable_and_comes_back() {
    let f = Frigate::new();
    let mut h = started(&f, json!({ "host": IP }));
    f.state().offline = true;
    for _ in 0..3 {
        h.advance(Duration::from_secs(2)).unwrap();
    }
    assert_eq!(state(&h, "camera", "frigate_front_door"), "unavailable");
    assert_eq!(state(&h, "binary_sensor", "frigate_front_door_person_occupancy"), "unavailable");
    assert!(h.host().logs.iter().any(|(_, l)| l.contains("isn't answering")));
    f.state().offline = false;
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(state(&h, "camera", "frigate_front_door"), "recording");
    assert_eq!(state(&h, "binary_sensor", "frigate_front_door_person_occupancy"), "off");

    // Frigate loses the garage camera.
    f.state().dropped = vec!["garage".into()];
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(state(&h, "camera", "frigate_garage"), "unavailable");
}
