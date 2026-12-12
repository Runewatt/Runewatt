use runewatt_harness::fakes::mqtt::Broker;
use runewatt_harness::fakes::sofabaton::Hub;
use runewatt_harness::*;
use std::time::Duration;

const BROKER: &str = "192.168.1.5";
const MAC: &str = "a1b2c3d4e5f6";

fn setup(config: Value) -> (Broker, Hub, Harness) {
    let b = Broker::new();
    let hub = Hub::new(MAC);
    hub.attach(&b);
    let mut h =
        Harness::new("sofabaton").config(config).net(FakeNet::new().tcp(BROKER, 1883, b.session())).build().unwrap();
    h.init().unwrap();
    // The hub's answers come one request at a time.
    h.advance(Duration::from_secs(5)).unwrap();
    (b, hub, h)
}

fn sent(hub: &Hub) -> Vec<(String, Value)> {
    hub.state().sent.clone()
}

#[test]
fn reads_activities_macros_and_favorites() {
    let (_b, _hub, h) = setup(json!({ "broker": BROKER, "hubs": ["A1:B2:C3:D4:E5:F6"] }));
    let sel = h.find("select", &format!("sofabaton-{MAC}-activity"));
    assert_eq!(sel, "select.sofabaton_x2_activity");
    assert_eq!(h.state(&sel).state, "Off");
    assert_eq!(h.attr(&sel, "options"), json!(["Off", "Watch TV", "Play Switch", "Listen to Music"]));
    let tv = h.find("switch", &format!("sofabaton-{MAC}-101"));
    assert_eq!(tv, "switch.sofabaton_x2_watch_tv");
    assert_eq!(h.state(&tv).state, "off");
    // The macro answer left its activity id out; it still lands on Watch TV.
    assert_eq!(h.find("button", &format!("sofabaton-{MAC}-101-macro-1")), "button.sofabaton_x2_watch_tv_input_hdmi_2");
    assert_eq!(h.find("button", &format!("sofabaton-{MAC}-101-favorite-3")), "button.sofabaton_x2_watch_tv_espn");
}

#[test]
fn activities_keys_and_the_remote() {
    let (b, hub, mut h) = setup(json!({ "broker": BROKER, "hubs": [MAC] }));
    let sel = h.find("select", &format!("sofabaton-{MAC}-activity"));
    let tv = h.find("switch", &format!("sofabaton-{MAC}-101"));
    let music = h.find("switch", &format!("sofabaton-{MAC}-103"));

    h.call("switch.turn_on", &[&tv], json!({})).unwrap();
    assert_eq!(
        sent(&hub).last().unwrap(),
        &("activity_control_down".to_string(), json!({ "activity_id": 101, "state": "on" }))
    );
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&tv).state, "on");
    assert_eq!(h.state(&sel).state, "Watch TV");

    // Keys go to the activity that's on.
    h.call("sofabaton.send_key", &[&sel], json!({ "key": "volume up" })).unwrap();
    assert_eq!(sent(&hub).last().unwrap(), &("keys_control".to_string(), json!({ "activity_id": 101, "key_id": 182 })));
    h.call("sofabaton.send_key", &[&sel], json!({ "key": "mute", "activity": "Listen to Music" })).unwrap();
    assert_eq!(sent(&hub).last().unwrap().1, json!({ "activity_id": 103, "key_id": 184 }));
    assert!(h.call("sofabaton.send_key", &[&sel], json!({ "key": "launch" })).is_err());

    // Macros carry their activity; favorites carry their device.
    h.call("button.press", &[&h.find("button", &format!("sofabaton-{MAC}-101-macro-1"))], json!({})).unwrap();
    assert_eq!(
        sent(&hub).last().unwrap(),
        &("macro_keys_control".to_string(), json!({ "activity_id": 101, "key_id": 1 }))
    );
    h.call("button.press", &[&h.find("button", &format!("sofabaton-{MAC}-101-favorite-4"))], json!({})).unwrap();
    assert_eq!(
        sent(&hub).last().unwrap(),
        &("favorites_keys_control".to_string(), json!({ "activity_id": 2, "key_id": 4 }))
    );

    // Switching from the select, and changes made on the remote.
    h.call("select.select_option", &[&sel], json!({ "option": "listen to music" })).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!((h.state(&tv).state.as_str(), h.state(&music).state.as_str()), ("off", "on"));
    hub.use_remote(&b, 255, false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&sel).state, "Off");
    assert_eq!(h.state(&music).state, "off");
    assert!(hub.on().is_empty());
    hub.use_remote(&b, 102, true);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&sel).state, "Play Switch");

    h.call("select.select_option", &[&sel], json!({ "option": "Off" })).unwrap();
    assert_eq!(sent(&hub).last().unwrap().1, json!({ "activity_id": 255, "state": "off" }));
}

#[test]
fn hub_found_on_the_broker_and_going_quiet() {
    // No MAC set: the hub is added when it says something.
    let (b, hub, mut h) = setup(json!({ "broker": BROKER }));
    assert!(h.entity_ids().is_empty());
    hub.use_remote(&b, 101, true);
    h.advance(Duration::from_secs(5)).unwrap();
    let sel = h.find("select", &format!("sofabaton-{MAC}-activity"));
    assert_eq!(h.state(&sel).state, "Watch TV");

    // Its link goes off: two unanswered checks and it's unavailable.
    hub.state().silent = true;
    h.advance(Duration::from_secs(300 + 20)).unwrap();
    h.advance(Duration::from_secs(300 + 20)).unwrap();
    assert_eq!(h.state(&sel).state, "unavailable");
    assert!(h.call("switch.turn_off", &[&h.find("switch", &format!("sofabaton-{MAC}-101"))], json!({})).is_err());
    hub.state().silent = false;
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(h.state(&sel).state, "Watch TV");
}

#[test]
fn bad_config() {
    let b = Broker::new();
    let mut h = Harness::new("sofabaton")
        .config(json!({ "broker": BROKER, "hubs": ["kitchen"] }))
        .net(FakeNet::new().tcp(BROKER, 1883, b.session()))
        .build()
        .unwrap();
    assert!(h.init().unwrap_err().contains("isn't a MAC address"));
}

#[test]
fn shared_codec_keeps_zero_level_subscriptions_and_acknowledges_qos_one_updates() {
    let (b, _hub, mut h) = setup(json!({"broker":BROKER,"hubs":[MAC]}));
    assert!(b.0.lock().unwrap().subscription_requests.iter().all(|(_, qos)| *qos == 0));
    let topic = format!("activity/{MAC}/activity_control_up");
    let payload = br#"{"activity_id":101,"state":"on"}"#;
    let mut body = (topic.len() as u16).to_be_bytes().to_vec();
    body.extend(topic.as_bytes());
    body.extend(7u16.to_be_bytes());
    body.extend(payload);
    assert!(body.len() < 128);
    let mut packet = vec![0x32, body.len() as u8];
    packet.extend(body);
    b.send_raw(&packet);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("select", &format!("sofabaton-{MAC}-activity"))).state, "Watch TV");
    assert!(b.0.lock().unwrap().packets.contains(&(0x40, vec![0, 7])));
    // Invalid grants must not make the integration pretend it has a working subscription.
    b.send_raw(&[0x90, 3, 0, 1, 2]);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&h.find("select", &format!("sofabaton-{MAC}-activity"))).state, "unavailable");
}
