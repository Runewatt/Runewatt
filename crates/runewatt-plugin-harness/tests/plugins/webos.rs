use runewatt_harness::fakes::webos::{Prompt, Tv};
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.75";
const MAC: &str = "a8:23:fe:12:34:56";
const UID: &str = "webos-a823fe123456";

fn tv(prompt: Prompt) -> Tv {
    Tv::new(IP, "OLED65C1PUB", MAC, prompt)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("webos").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

/// Started against a TV whose viewer allows it, and past the prompt.
fn paired(tv: &Tv, config: Value) -> (Harness, String) {
    let mut h = started(tv.register(FakeNet::new()), config);
    h.advance(Duration::from_secs(1)).unwrap();
    let e = h.find("media_player", UID);
    (h, e)
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

#[test]
fn pairs_on_the_prompt_and_follows_the_tv() {
    let tv = tv(Prompt::Pending);
    let mut h = started(tv.register(FakeNet::new()), json!({}));
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "asking whether to allow Runewatt"), "{:?}", h.host().logs);
    h.advance(Duration::from_secs(5)).unwrap();
    assert!(h.entity_ids().is_empty());

    tv.accept_prompt();
    h.advance(Duration::from_secs(1)).unwrap();
    let e = h.find("media_player", UID);
    assert_eq!(e, "media_player.lg_oled65c1pub");
    assert_eq!(h.state(&e).state, "on");
    assert_eq!(h.state(&e).supported_features, 23869);
    assert_eq!(h.attr(&e, "device_class"), json!("tv"));
    assert_eq!(h.attr(&e, "source_list"), json!(["HDMI 1", "PlayStation 5", "Netflix", "YouTube", "Live TV"]));
    assert_eq!(h.attr(&e, "source"), json!("Netflix"));
    assert_eq!(h.attr(&e, "volume_level"), json!(0.12));
    assert_eq!(h.attr(&e, "is_volume_muted"), json!(false));
    assert_eq!(tv.state().keys, vec!["key-1"]);

    // Changes on the TV arrive through the subscriptions.
    let asked = tv.state().requests.len();
    tv.set(|s| {
        s.volume = 30;
        s.app = "com.webos.app.hdmi2".into();
    });
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&e, "volume_level"), json!(0.3));
    assert_eq!(h.attr(&e, "source"), json!("PlayStation 5"));
    tv.set(|s| s.power = "Active Standby".into());
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&e).state, "off");
    tv.set(|s| s.power = "Active".into());
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&e).state, "on");
    assert_eq!(tv.state().requests.len(), asked);

    // The key is kept: after a restart it connects without asking again.
    h.restart().unwrap();
    let e = h.find("media_player", UID);
    assert_eq!(h.state(&e).state, "on");
    assert_eq!(tv.state().prompts_shown, 1);
    assert_eq!(tv.state().keys.len(), 1);
}

#[test]
fn volume_sources_playback_buttons_and_messages() {
    let tv = tv(Prompt::Accept);
    let (mut h, e) = paired(&tv, json!({}));

    h.call("media_player.volume_set", &[&e], json!({ "volume_level": 0.25 })).unwrap();
    assert_eq!(tv.state().volume, 25);
    assert_eq!(h.attr(&e, "volume_level"), json!(0.25));
    h.call("media_player.volume_up", &[&e], json!({})).unwrap();
    assert_eq!(tv.state().volume, 26);
    h.call("media_player.volume_mute", &[&e], json!({ "is_volume_muted": true })).unwrap();
    assert!(tv.state().muted);
    assert_eq!(h.attr(&e, "is_volume_muted"), json!(true));

    h.call("media_player.select_source", &[&e], json!({ "source": "playstation 5" })).unwrap();
    assert_eq!(tv.state().app, "com.webos.app.hdmi2");
    assert_eq!(h.attr(&e, "source"), json!("PlayStation 5"));
    h.call("media_player.select_source", &[&e], json!({ "source": "YouTube" })).unwrap();
    assert_eq!(tv.state().app, "youtube.leanback.v4");
    assert_eq!(h.attr(&e, "source"), json!("YouTube"));
    let err = h.call("media_player.select_source", &[&e], json!({ "source": "Laserdisc" })).unwrap_err();
    assert!(err.contains("no input or app \"Laserdisc\""), "{err}");

    h.call("media_player.media_pause", &[&e], json!({})).unwrap();
    h.call("media_player.media_next_track", &[&e], json!({})).unwrap();
    let r = tv.state().requests;
    assert!(r.contains(&"media.controls/pause".to_string()) && r.contains(&"tv/channelUp".to_string()), "{r:?}");

    h.call("webos.button", &[&e], json!({ "button": "home" })).unwrap();
    h.call("webos.button", &[&e], json!({ "button": "BACK" })).unwrap();
    assert_eq!(tv.state().buttons, vec!["HOME", "BACK"]);
    h.call("webos.notify", &[&e], json!({ "message": "Dinner is ready" })).unwrap();
    assert_eq!(tv.state().toasts, vec!["Dinner is ready"]);
    let r = h
        .call("webos.command", &[&e], json!({ "command": "ssap://com.webos.applicationManager/getForegroundAppInfo" }))
        .unwrap()
        .unwrap();
    assert_eq!(r["appId"], "youtube.leanback.v4");
    let err = h.call("webos.command", &[&e], json!({ "command": "no/such" })).unwrap_err();
    assert!(err.contains("404"), "{err}");
}

#[test]
fn turns_off_and_wakes_with_the_mac_address() {
    let tv = tv(Prompt::Accept);
    let (mut h, e) = paired(&tv, json!({ "mac": "A8-23-FE-12-34-56" }));
    assert_eq!(h.state(&e).supported_features, 23997);

    h.call("media_player.turn_off", &[&e], json!({})).unwrap();
    assert_eq!(tv.state().power, "off");
    assert_eq!(h.state(&e).state, "off");
    h.advance(Duration::from_secs(20)).unwrap();
    assert_eq!(h.state(&e).state, "off");
    assert_eq!(h.attr(&e, "volume_level"), Value::Null);

    h.call("media_player.turn_on", &[&e], json!({})).unwrap();
    assert_eq!(tv.state().power, "Active");
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&e).state, "on");
    assert_eq!(tv.state().prompts_shown, 1);

    // Without a MAC address it says what's missing.
    let tv2 = Tv::new("192.168.1.76", "50UP7000PUA", "a8:23:fe:65:43:21", Prompt::Accept);
    let mut h2 = started(tv2.register(FakeNet::new()), json!({ "hosts": ["192.168.1.76"], "discover": false }));
    h2.advance(Duration::from_secs(1)).unwrap();
    let e2 = h2.find("media_player", "webos-a823fe654321");
    h2.call("media_player.turn_off", &[&e2], json!({})).unwrap();
    let err = h2.call("media_player.turn_on", &[&e2], json!({})).unwrap_err();
    assert!(err.contains("MAC address"), "{err}");
}

#[test]
fn a_refusal_waits_for_pair() {
    let tv = tv(Prompt::Deny);
    let mut h = started(tv.register(FakeNet::new()), json!({}));
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(logged(&h, "refused Runewatt"), "{:?}", h.host().logs);
    h.advance(Duration::from_secs(700)).unwrap();
    assert!(h.entity_ids().is_empty());
    assert_eq!(tv.state().prompts_shown, 1);

    tv.set(|s| s.prompt = Prompt::Accept);
    h.call("webos.pair", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    let e = h.find("media_player", UID);
    assert_eq!(h.state(&e).state, "on");
    assert_eq!(tv.state().prompts_shown, 2);
}

#[test]
fn newer_and_older_firmware() {
    // Newer firmware turns the signed manifest down; the unsigned one gets the prompt.
    let tv = tv(Prompt::Accept);
    tv.set(|s| s.rejects_signed = true);
    let (h, e) = paired(&tv, json!({}));
    assert_eq!(h.state(&e).state, "on");

    // Older TVs: plain WebSocket on 3000, no power state, volume at the top level.
    let old = Tv::new("192.168.1.77", "55UH6150-UB", "a8:23:fe:77:77:77", Prompt::Accept);
    old.set(|s| {
        s.secure = false;
        s.old = true;
    });
    let mut h = started(old.register(FakeNet::new()), json!({ "hosts": ["192.168.1.77"], "discover": false }));
    h.advance(Duration::from_secs(1)).unwrap();
    let e = h.find("media_player", "webos-a823fe777777");
    assert_eq!(h.state(&e).state, "on");
    assert_eq!(h.attr(&e, "volume_level"), json!(0.12));
    h.call("webos.button", &[&e], json!({ "button": "MENU" })).unwrap();
    assert_eq!(old.state().buttons, vec!["MENU"]);

    let mut bad = Harness::new("webos").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("discovery is off"));
    let mut bad = Harness::new("webos").config(json!({ "mac": "nope" })).net(FakeNet::new()).build().unwrap();
    assert!(bad.init().unwrap_err().contains("isn't a MAC address"));
}
