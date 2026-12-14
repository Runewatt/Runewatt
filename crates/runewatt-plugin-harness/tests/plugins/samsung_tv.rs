use runewatt_harness::fakes::samsung::{MAC, Prompt, Tv};
use runewatt_harness::*;
use std::time::Duration;

const HOST: &str = "192.168.1.70";

fn net(tv: &Tv) -> FakeNet {
    FakeNet::new().http(HOST, tv.clone()).tcp_with(HOST, 8002, tv.remote()).on_wol(MAC, tv.waker())
}

fn harness(tv: &Tv, cfg: Value) -> Harness {
    let mut h = Harness::new("samsung-tv").config(cfg).net(net(tv)).build().unwrap();
    h.init().unwrap();
    h
}

/// The token kept for the TV at `host`, from the plugin's saved TVs.
fn token(h: &Harness, host: &str) -> Option<String> {
    let tvs: Value = serde_json::from_slice(h.host().storage.get("tvs")?).unwrap();
    tvs[host]["token"].as_str().map(String::from)
}

fn paired(tv: &Tv, cfg: Value) -> Harness {
    let mut h = harness(tv, cfg);
    h.call("samsung_tv.pair", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(token(&h, HOST).is_some(), "{:?}", h.host().logs);
    h
}

/// Named after the TV ("[TV] Living Room" on its API).
const TV: &str = "media_player.living_room";

#[test]
fn pairing_waits_for_the_viewer() {
    let tv = Tv::new("on", Prompt::Pending);
    let mut h = harness(&tv, json!({ "host": HOST, "mac": MAC }));
    assert_eq!(h.attr(TV, "connection"), json!("not_paired"));
    assert_eq!(h.attr(TV, "paired"), json!(false));
    assert_eq!(h.attr(TV, "tv_name"), json!("Living Room"));
    let e = h.call("media_player.volume_up", &[TV], json!({})).unwrap_err();
    assert!(e.contains("Living Room isn't paired yet") && e.contains("Allow"), "{e}");
    let r = h.call("samsung_tv.pair", &[], json!({})).unwrap().unwrap();
    assert!(r["status"].as_str().unwrap().contains("press Allow on Living Room's screen"), "{r}");
    assert_eq!(r["tvs"][0]["entity_id"], json!(TV));
    assert_eq!(h.attr(TV, "connection"), json!("waiting"));
    h.advance(Duration::from_secs(5)).unwrap();
    assert!(token(&h, HOST).is_none());
    assert_eq!(h.attr(TV, "connection"), json!("waiting"));
    tv.accept_prompt();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(token(&h, HOST), Some("11110001".into()));
    assert_eq!(h.attr(TV, "connection"), json!("paired"));
    assert_eq!(h.attr(TV, "paired"), json!(true));
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("paired with the Samsung TV Living Room")));
    // The 1 s pairing timer is gone again: only polling and the network search remain.
    assert_eq!(h.host().timers.keys().collect::<Vec<_>>(), ["discover", "poll"]);
    // Pairing with no target now asks nobody.
    let r = h.call("samsung_tv.pair", &[], json!({})).unwrap().unwrap();
    assert!(r["status"].as_str().unwrap().contains("paired already"), "{r}");
    assert_eq!(tv.state().prompts_shown, 1);
}

#[test]
fn denied_or_ignored_prompt() {
    let tv = Tv::new("on", Prompt::Deny);
    let mut h = harness(&tv, json!({ "host": HOST }));
    h.call("samsung_tv.pair", &[TV], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("denied Runewatt")));
    assert_eq!(h.attr(TV, "connection"), json!("refused"));
    let why = h.attr(TV, "connection_error");
    assert!(why.as_str().unwrap().contains("Device Connection Manager"), "{why}");

    let tv = Tv::new("on", Prompt::Pending);
    let mut h = harness(&tv, json!({ "host": HOST }));
    h.call("samsung_tv.pair", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(61)).unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("pairing timed out")));
    assert_eq!(h.host().timers.keys().collect::<Vec<_>>(), ["discover", "poll"]);
    assert_eq!(h.attr(TV, "connection"), json!("not_paired"));
    assert!(h.attr(TV, "connection_error").as_str().unwrap().contains("Nobody pressed Allow on Living Room"));
}

#[test]
fn an_unreachable_tv_says_so() {
    let tv = Tv::new("off", Prompt::Accept);
    let mut h = harness(&tv, json!({ "host": HOST, "frame_art": true }));
    // Not answering yet: no name or MAC address to go by.
    let id = h.find("media_player", HOST);
    assert_eq!(h.attr(&id, "connection"), json!("unreachable"));
    let e = h.call("samsung_tv.pair", &[&id], json!({})).unwrap_err();
    assert!(e.contains("couldn't reach") && e.contains(HOST), "{e}");
    assert!(h.attr(&id, "connection_error").as_str().unwrap().contains("is it on?"));
    // Turned on, it says who it is: the entity takes its name and keeps its id.
    tv.0.lock().unwrap().power = "on".into();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.attr(&id, "connection"), json!("not_paired"));
    assert_eq!(h.attr(&id, "tv_name"), json!("Living Room"));
    assert_eq!(h.find("media_player", HOST), id);
}

#[test]
fn the_gallery_explains_pairing_and_frame_support() {
    let tv = Tv::new("on", Prompt::Accept).named("Living Room", MAC, Some(true));
    let mut h = harness(&tv, json!({ "host": HOST, "frame_art": true }));
    assert_eq!(h.attr(TV, "frame_art"), json!(true));
    assert_eq!(h.attr(TV, "art_supported"), json!(true));
    assert_eq!(
        h.attr(TV, "tvs"),
        json!([{ "entity_id": TV, "name": "Living Room", "connection": "not_paired", "art_supported": true, "frame_art": true }])
    );
    let e = h.call("samsung_tv.art_request", &[TV], json!({ "action": "list" })).unwrap_err();
    assert!(e.contains("isn't paired yet"), "{e}");
    assert_eq!(tv.state().prompts_shown, 0, "art requests never prompt by themselves");

    // A TV that says it isn't a Frame has no gallery.
    let plain = Tv::new("on", Prompt::Accept).named("Den", MAC, Some(false));
    let mut h = harness(&plain, json!({ "host": HOST, "frame_art": true }));
    let den = "media_player.den";
    assert_eq!(h.attr(den, "frame_art"), json!(false));
    let e = h.call("samsung_tv.art_request", &[den], json!({ "action": "list" })).unwrap_err();
    assert!(e.contains("Den isn't a Frame TV"), "{e}");
}

#[test]
fn a_token_from_before_multi_tv_support_still_works() {
    let tv = Tv::new("on", Prompt::Accept);
    // A TV that allowed Runewatt earlier: it knows token 11110001.
    tv.0.lock().unwrap().tokens.push("11110001".into());
    let mut h = Harness::new("samsung-tv").config(json!({ "host": HOST, "mac": MAC })).net(net(&tv)).build().unwrap();
    h.host_mut().storage.insert("token".into(), b"11110001".to_vec());
    h.init().unwrap();
    // The entity keeps the id the MAC address gave it before.
    assert_eq!(h.find("media_player", MAC), TV);
    assert_eq!(h.attr(TV, "connection"), json!("paired"));
    assert_eq!(token(&h, HOST), Some("11110001".into()));
    assert!(!h.host().storage.contains_key("token"));
    h.call("media_player.volume_up", &[TV], json!({})).unwrap();
    assert_eq!(tv.state().prompts_shown, 0);
    assert_eq!(tv.state().keys, vec!["KEY_VOLUP"]);
    // And it survives a restart.
    h.restart().unwrap();
    assert_eq!(h.attr(TV, "connection"), json!("paired"));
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
    assert_eq!(h.attr(TV, "connection"), json!("unreachable"));
}

#[test]
fn turn_on_without_mac_explains_how() {
    let tv = Tv::new("standby", Prompt::Accept);
    let mut h = harness(&tv, json!({ "host": HOST }));
    assert_eq!(h.state(TV).supported_features & 128, 0);
    let e = h.call("media_player.turn_on", &[TV], json!({})).unwrap_err();
    assert!(e.contains("add the TV's MAC") && e.contains("64:1c:ae:12:34:56") && e.contains("TV MAC addresses"), "{e}");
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

const FIREPLACE: &str = "192.168.1.71";
const FIREPLACE_MAC: &str = "5C:C1:D7:9B:22:66";
const FIRE: &str = "media_player.fireplace";
/// A Samsung device on the network that is not a TV (a phone, say).
const PHONE: &str = "192.168.1.90";

#[test]
fn finds_every_tv_and_pairs_each_on_its_own() {
    let living = Tv::new("on", Prompt::Accept).named("Living Room", MAC, Some(true));
    let fireplace = Tv::new("on", Prompt::Pending).named("Fireplace", FIREPLACE_MAC, Some(true));
    let net = net(&living)
        .http(FIREPLACE, fireplace.clone())
        .tcp_with(FIREPLACE, 8002, fireplace.remote())
        .on_wol(FIREPLACE_MAC, fireplace.waker())
        .ssdp(living.ssdp(HOST))
        .ssdp(fireplace.ssdp(FIREPLACE));
    let cfg = json!({ "host": HOST, "mac": MAC, "frame_art": true, "macs": [FIREPLACE_MAC] });
    let mut h = Harness::new("samsung-tv").config(cfg).net(net).build().unwrap();
    h.init().unwrap();
    // The TV entered in the settings answers the search too, and isn't added twice.
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "media_player").count(), 2);
    assert_eq!(h.find("media_player", &FIREPLACE_MAC.to_ascii_lowercase()), FIRE);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("found the Samsung TV Fireplace at 192.168.1.71")));
    let names: Vec<Value> = h.attr(FIRE, "tvs").as_array().unwrap().iter().map(|t| t["name"].clone()).collect();
    assert_eq!(names, [json!("Living Room"), json!("Fireplace")]);
    assert_eq!(h.attr(FIRE, "mac_address"), json!("5c:c1:d7:9b:22:66"));

    // Pairing with no target asks every TV; each answers on its own.
    let r = h.call("samsung_tv.pair", &[], json!({})).unwrap().unwrap();
    assert_eq!(r["tvs"].as_array().unwrap().len(), 2);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(TV, "connection"), json!("paired"));
    assert_eq!(h.attr(FIRE, "connection"), json!("waiting"));
    assert_eq!(h.attr(TV, "tvs")[1]["connection"], json!("waiting"));
    fireplace.accept_prompt();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(FIRE, "connection"), json!("paired"));
    assert!(token(&h, HOST).is_some() && token(&h, FIREPLACE).is_some());
    assert_eq!(h.host().timers.keys().collect::<Vec<_>>(), ["discover", "poll"]);

    // Commands go to the TV named, and each TV wakes with its own MAC address.
    h.call("media_player.volume_up", &[FIRE], json!({})).unwrap();
    assert_eq!(fireplace.state().keys, vec!["KEY_VOLUP"]);
    assert!(living.state().keys.is_empty());
    let e = h.call("samsung_tv.send_key", &[], json!({ "key": "KEY_HOME" })).unwrap_err();
    assert!(e.contains("choose which TV"), "{e}");
    let e = h.call("samsung_tv.art_request", &[TV, FIRE], json!({ "action": "list" })).unwrap_err();
    assert!(e.contains("exactly one"), "{e}");
    assert_eq!(h.state(FIRE).supported_features & 128, 128);
    fireplace.0.lock().unwrap().power = "standby".into();
    h.call("media_player.turn_on", &[FIRE], json!({})).unwrap();
    assert_eq!(h.host().lan.wol_log, vec![FIREPLACE_MAC.to_string()]);

    // After a restart the found TV is found again, still paired.
    h.restart().unwrap();
    assert_eq!(h.attr(FIRE, "connection"), json!("paired"));
    assert_eq!(h.attr(TV, "connection"), json!("paired"));
    assert_eq!(fireplace.state().prompts_shown, 1);
}

#[test]
fn finds_newer_tvs_that_answer_only_the_root_device_search() {
    let living = Tv::new("on", Prompt::Accept).named("Living Room", MAC, Some(true));
    let fireplace = Tv::new("on", Prompt::Accept).named("Fireplace", FIREPLACE_MAC, Some(true));
    // Another UPnP device answers the root-device search too, and is never asked if it's a TV.
    let other = SsdpResponse {
        address: "192.168.1.80".into(),
        location: "http://192.168.1.80:1400/xml/device_description.xml".into(),
        search_target: "upnp:rootdevice".into(),
        usn: "uuid:RINCON_1::upnp:rootdevice".into(),
        server: Some("Linux UPnP/1.0 Sonos/80.1".into()),
        headers: vec![],
    };
    let net = net(&living)
        .http(FIREPLACE, fireplace.clone())
        .tcp_with(FIREPLACE, 8002, fireplace.remote())
        .ssdp(living.ssdp_root(HOST))
        .ssdp(fireplace.ssdp_root(FIREPLACE))
        .ssdp(other);
    let mut h = Harness::new("samsung-tv").config(json!({ "frame_art": true })).net(net).build().unwrap();
    h.init().unwrap();
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "media_player").count(), 2);
    assert_eq!(h.find("media_player", &FIREPLACE_MAC.to_ascii_lowercase()), FIRE);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("found the Samsung TV Fireplace at 192.168.1.71")));
    assert!(!h.host().logs.iter().any(|(_, m)| m.contains("192.168.1.80")));
}

/// A TV that answers neither search is still found when Runewatt's own network scan matched it
/// to the plugin; a Samsung device there that isn't a TV is reported once, not every scan.
#[test]
fn finds_tvs_that_only_runewatts_scan_knows() {
    let living = Tv::new("on", Prompt::Accept).named("Living Room", MAC, Some(true));
    let fireplace = Tv::new("on", Prompt::Accept).named("Fireplace", FIREPLACE_MAC, Some(true));
    // The Fireplace TV answers no SSDP at all.
    let net = net(&living)
        .http(FIREPLACE, fireplace.clone())
        .tcp_with(FIREPLACE, 8002, fireplace.remote())
        .ssdp(living.ssdp_root(HOST));
    let mut h = Harness::new("samsung-tv").config(json!({ "frame_art": true })).net(net).build().unwrap();
    // Matched by the scan: the Fireplace TV, the Living Room TV again (found once), a Samsung
    // device that isn't a TV, and a public address the host never hands over.
    h.host_mut().scan_matches =
        vec![Tv::scan_match(FIREPLACE), Tv::scan_match(HOST), Tv::scan_match(PHONE), Tv::scan_match("8.8.8.8")];
    h.init().unwrap();
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "media_player").count(), 2);
    assert_eq!(h.find("media_player", &FIREPLACE_MAC.to_ascii_lowercase()), FIRE);
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("found the Samsung TV Fireplace at 192.168.1.71")));
    assert!(!h.host().logs.iter().any(|(_, m)| m.contains("8.8.8.8")));
    let missed = |h: &Harness| {
        h.host()
            .logs
            .iter()
            .filter(|(l, m)| {
                format!("{l:?}").ends_with("Info") && m.contains(PHONE) && m.contains("couldn't add it as a TV")
            })
            .count()
    };
    assert_eq!(missed(&h), 1, "{:?}", h.host().logs);
    // The next scans ask again, but say so only in debug logs.
    h.advance(Duration::from_secs(11 * 60)).unwrap();
    h.advance(Duration::from_secs(11 * 60)).unwrap();
    assert_eq!(missed(&h), 1, "{:?}", h.host().logs);
    assert!(h.host().logs.iter().any(|(l, m)| format!("{l:?}").ends_with("Debug") && m.contains(PHONE)));
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "media_player").count(), 2);
}

#[test]
fn a_found_tv_that_moves_keeps_its_pairing() {
    let tv = Tv::new("on", Prompt::Accept).named("Fireplace", FIREPLACE_MAC, Some(true));
    let at = |ip: &str| FakeNet::new().http(ip, tv.clone()).tcp_with(ip, 8002, tv.remote()).ssdp(tv.ssdp(ip));
    let mut h = Harness::new("samsung-tv").config(json!({ "frame_art": true })).net(at(FIREPLACE)).build().unwrap();
    h.init().unwrap();
    h.call("samsung_tv.pair", &[FIRE], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(FIRE, "connection"), json!("paired"));

    // A new DHCP lease: the TV answers somewhere else.
    h.host_mut().lan.net = Box::new(at("192.168.1.99"));
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.attr(FIRE, "connection"), json!("unreachable"));
    h.advance(Duration::from_secs(120)).unwrap();
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("Fireplace moved from 192.168.1.71 to 192.168.1.99")));
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.attr(FIRE, "address"), json!("192.168.1.99"));
    assert_eq!(h.attr(FIRE, "connection"), json!("paired"));
    assert_eq!(token(&h, "192.168.1.99"), Some("11110001".into()));
    assert_eq!(token(&h, FIREPLACE), None);
    h.call("media_player.volume_up", &[FIRE], json!({})).unwrap();
    assert_eq!(tv.state().prompts_shown, 1, "no new prompt at the new address");
}

#[test]
fn settings_that_cant_work_say_why() {
    let start = |cfg: Value| {
        let mut h = Harness::new("samsung-tv").config(cfg).net(FakeNet::new()).build().unwrap();
        h.init().map(|_| h)
    };
    let e = start(json!({ "discover": false })).err().unwrap();
    assert!(e.contains("enter a TV address"), "{e}");
    let e = start(json!({ "host": HOST, "macs": ["5C:C1:D7:9B:22"] })).err().unwrap();
    assert!(e.contains("isn't a MAC address"), "{e}");
    // Nothing entered and nothing found yet: running, waiting for TVs to turn up.
    let h = start(json!({})).unwrap();
    assert_eq!(h.host().entities.values().filter(|e| e.domain == "media_player").count(), 0);
}
