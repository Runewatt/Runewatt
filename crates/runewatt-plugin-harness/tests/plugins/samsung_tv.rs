use runewatt_harness::fakes::samsung::{MAC, Prompt, Tv};
use runewatt_harness::*;
use std::time::Duration;

const HOST: &str = "192.168.1.70";

fn harness(tv: &Tv, cfg: Value) -> Harness {
    let net = FakeNet::new().http(HOST, tv.clone()).tcp_with(HOST, 8002, tv.remote()).on_wol(MAC, tv.waker());
    let mut h = Harness::new("samsung-tv").config(cfg).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn paired(tv: &Tv, cfg: Value) -> Harness {
    let mut h = harness(tv, cfg);
    h.call("samsung_tv.pair", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(h.host().storage.contains_key("token"), "{:?}", h.host().logs);
    h
}

const TV: &str = "media_player.samsung_tv";

#[test]
fn pairing_waits_for_the_viewer() {
    let tv = Tv::new("on", Prompt::Pending);
    let mut h = harness(&tv, json!({ "host": HOST, "mac": MAC }));
    assert!(h.call("media_player.volume_up", &[TV], json!({})).unwrap_err().contains("not paired"));
    let r = h.call("samsung_tv.pair", &[], json!({})).unwrap().unwrap();
    assert!(r["status"].as_str().unwrap().contains("accept"));
    h.advance(Duration::from_secs(5)).unwrap();
    assert!(!h.host().storage.contains_key("token"));
    tv.accept_prompt();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.host().storage.get("token").map(|v| String::from_utf8_lossy(v).into_owned()), Some("11110001".into()));
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("paired with the Samsung TV")));
    // The 1 s pairing timer is gone again: only the poll timer remains.
    assert_eq!(h.host().timers.keys().collect::<Vec<_>>(), ["poll"]);
}

#[test]
fn denied_or_ignored_prompt() {
    let tv = Tv::new("on", Prompt::Deny);
    let mut h = harness(&tv, json!({ "host": HOST }));
    h.call("samsung_tv.pair", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("denied Runewatt")));

    let tv = Tv::new("on", Prompt::Pending);
    let mut h = harness(&tv, json!({ "host": HOST }));
    h.call("samsung_tv.pair", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(61)).unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("pairing timed out")));
    assert_eq!(h.host().timers.keys().collect::<Vec<_>>(), ["poll"]);
}

#[test]
fn keys_reuse_the_token_and_frames_are_masked() {
    let tv = Tv::new("on", Prompt::Accept);
    let mut h = paired(&tv, json!({ "host": HOST, "mac": MAC }));
    h.call("media_player.volume_up", &[TV], json!({})).unwrap();
    h.call("media_player.volume_mute", &[TV], json!({})).unwrap();
    h.call("samsung_tv.send_key", &[], json!({ "key": "KEY_HOME" })).unwrap();
    let s = tv.state();
    assert_eq!(s.keys, vec!["KEY_VOLUP", "KEY_MUTE", "KEY_HOME"]);
    assert_eq!(s.prompts_shown, 1, "stored token means no new prompt");
    assert_eq!(s.unmasked_frames, 0, "client frames must be masked (RFC 6455)");
}

#[test]
fn sources_from_installed_apps() {
    let tv = Tv::new("on", Prompt::Accept);
    let mut h = paired(&tv, json!({ "host": HOST, "mac": MAC }));
    assert_eq!(
        h.attr(TV, "source_list"),
        json!(["TV", "HDMI1", "HDMI2", "HDMI3", "HDMI4", "Netflix", "YouTube", "Prime Video"])
    );
    h.call("media_player.select_source", &[TV], json!({ "source": "hdmi2" })).unwrap();
    h.call("media_player.select_source", &[TV], json!({ "source": "Netflix" })).unwrap();
    assert_eq!(tv.state().keys, vec!["KEY_HDMI2"]);
    assert_eq!(tv.state().launched, vec!["3201907018807"]);
    assert!(
        h.call("media_player.select_source", &[TV], json!({ "source": "VCR" })).unwrap_err().contains("unknown source")
    );
}

#[test]
fn power_off_standby_and_wake_on_lan() {
    let tv = Tv::new("on", Prompt::Accept);
    let mut h = paired(&tv, json!({ "host": HOST, "mac": MAC }));
    assert_eq!(h.state(TV).state, "on");
    assert_eq!(h.state(TV).supported_features & 128, 128, "TURN_ON advertised with a MAC");
    h.call("media_player.turn_off", &[TV], json!({})).unwrap();
    assert_eq!(h.state(TV).state, "off");
    assert_eq!(h.attr(TV, "power_state"), json!("standby"));

    h.call("media_player.turn_on", &[TV], json!({})).unwrap();
    assert_eq!(h.host().lan.wol_log, vec![MAC.to_string()]);
    assert_eq!(h.state(TV).state, "on");

    // Deep standby: the TV stops answering entirely.
    tv.0.lock().unwrap().power = "off".into();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(TV).state, "off");
}

#[test]
fn turn_on_without_mac_explains_how() {
    let tv = Tv::new("standby", Prompt::Accept);
    let mut h = harness(&tv, json!({ "host": HOST }));
    assert_eq!(h.state(TV).supported_features & 128, 0);
    let e = h.call("media_player.turn_on", &[TV], json!({})).unwrap_err();
    assert!(e.contains("add the TV's MAC") && e.contains("64:1c:ae:12:34:56"), "{e}");
    assert!(h.host().lan.wol_log.is_empty());
}

#[test]
fn certificate_is_pinned_on_first_use() {
    let tv = Tv::new("on", Prompt::Accept);
    let mut h = paired(&tv, json!({ "host": HOST }));
    assert!(h.host().lan.pins.contains_key("192.168.1.70:8002"));
    let impostor = Tv::new("on", Prompt::Accept);
    h.host_mut().lan.net = Box::new(
        FakeNet::new()
            .http(HOST, impostor.clone())
            .tcp_with(HOST, 8002, impostor.remote())
            .cert("192.168.1.70:8002", "abad1dea"),
    );
    let e = h.call("media_player.volume_up", &[TV], json!({})).unwrap_err();
    assert!(e.contains("certificate changed"), "{e}");
    assert!(impostor.state().keys.is_empty());
}
