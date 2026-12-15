use runewatt_harness::fakes::apple_tv::AppleTv;
use runewatt_harness::*;
use std::time::Duration;

const IP: &str = "192.168.1.90";
const PORT: u16 = 49153;
const BEDROOM_IP: &str = "192.168.1.91";
/// Pause, previous, next, turn on, turn off, volume step, select source and play.
const FEATURES: u64 = 19889;
/// The same with volume set.
const FEATURES_VOLUME: u64 = 19893;

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("apple-tv").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn status(h: &Harness) -> (String, String) {
    let id = h.find("sensor", "connection");
    (h.state(&id).state.clone(), h.attr(&id, "error").as_str().unwrap_or("").to_string())
}

fn choices(h: &Harness) -> Vec<(String, String)> {
    let c = h.attr(&h.find("sensor", "connection"), "config_choices");
    c["pair_device"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["value"].as_str().unwrap().to_string(), c["description"].as_str().unwrap().to_string()))
        .collect()
}

/// The media player and remote of the only Apple TV.
fn ids(h: &Harness) -> (String, String) {
    let one = |domain: &str| {
        let found: Vec<String> = h.entity_ids().into_iter().filter(|e| e.starts_with(&format!("{domain}."))).collect();
        assert_eq!(found.len(), 1, "{found:?}");
        found[0].clone()
    };
    (one("media_player"), one("remote"))
}

/// Started with `tv` on the network, paired with the PIN it showed.
fn paired(tv: &AppleTv) -> Harness {
    let mut h = started(tv.register(FakeNet::new(), IP, PORT), json!({}));
    h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    h.reconfigure(json!({ "pin": tv.pin() })).unwrap();
    h
}

#[test]
fn pairs_with_the_pin_it_shows() {
    let tv = AppleTv::new("Living Room");
    let mut h = started(tv.register(FakeNet::new(), IP, PORT), json!({}));
    assert_eq!(
        status(&h),
        (
            "needs_setup".into(),
            "Found the Apple TV \"Living Room\". Choose Start pairing; it then shows a 4-digit PIN.".into()
        )
    );
    assert_eq!(
        choices(&h),
        vec![("Living Room".into(), "Apple TV 4K, announced on the network (unverified); not paired".into())]
    );
    assert!(h.entity_ids().iter().all(|e| e.starts_with("sensor.")), "nothing but the status before pairing");

    let r = h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "pairing": "Living Room" })));
    let id = h.find("sensor", "connection");
    assert_eq!(h.state(&id).state, "needs_pairing");
    let prompt = h.attr(&id, "prompt");
    assert!(prompt["text"].as_str().unwrap().contains("Enter the 4-digit PIN shown on Living Room"), "{prompt}");
    assert!(prompt["expires_at"].as_u64().is_some());
    let pin = tv.pin();

    // Saving the PIN finishes pairing by itself.
    h.reconfigure(json!({ "pin": pin })).unwrap();
    assert_eq!(status(&h), ("connected".into(), "Connected to 1 of 1 Apple TV.".into()));
    assert_eq!(choices(&h), vec![("Living Room".into(), "Apple TV 4K, paired; verified by pair-verify".into())]);
    {
        let s = tv.state();
        assert_eq!(s.pairings.len(), 1);
        assert_eq!(s.pairings.values().next().unwrap().1, "Runewatt", "the name shown in the Apple TV's settings");
        assert_eq!(s.verifies, 1);
        assert_eq!(s.shown_pin, None);
        let info = s.system_info.clone().unwrap();
        assert_eq!(info.get("name").and_then(|n| n.str()), Some("Runewatt"));
    }
    let (media, remote) = ids(&h);
    assert_eq!(media, "media_player.living_room");
    assert_eq!(h.state(&media).state, "idle");
    assert_eq!(h.host().entities[&media].device_class.as_deref(), Some("tv"));
    assert_eq!(h.attr(&media, "source_list"), json!(["Music", "Netflix", "YouTube"]));
    assert_eq!(h.attr(&media, "supported_features"), json!(FEATURES_VOLUME));
    assert_eq!(h.attr(&media, "volume_level"), json!(0.3));
    assert_eq!(h.state(&remote).state, "on");
    for name in ["_systemInfo", "_sessionStart", "TVRCSessionStart", "FetchLaunchableApplicationsEvent"] {
        assert_eq!(tv.asked(name), 1, "{name}");
    }

    // The keys stay in storage, not in the logs.
    let stored = String::from_utf8(h.host().storage["paired"].clone()).unwrap();
    assert!(stored.contains("ltsk"));
    let ltsk: Value = serde_json::from_str(&stored).unwrap();
    let secret = ltsk[0]["ltsk"].as_str().unwrap();
    assert_eq!(secret.len(), 64);
    assert!(h.host().logs.iter().all(|(_, l)| !l.contains(secret) && !l.contains(&pin)));

    // A restart connects with the stored pairing: no new PIN.
    h.restart().unwrap();
    let (media, _) = ids(&h);
    assert_eq!(h.state(&media).state, "idle");
    assert_eq!(tv.state().verifies, 2);
    assert_eq!(tv.state().pairings.len(), 1);
    assert_eq!(tv.state().shown_pin, None);
    assert_eq!(status(&h).0, "connected");

    // Shutting down closes the remote session.
    h.shutdown();
    assert_eq!(tv.asked("_sessionStop"), 1);
}

#[test]
fn a_wrong_pin_asks_to_start_again() {
    let tv = AppleTv::new("Living Room");
    let mut h = started(tv.register(FakeNet::new(), IP, PORT), json!({}));
    h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    let wrong = if tv.pin() == "0000" { "1111" } else { "0000" };
    h.reconfigure(json!({ "pin": wrong })).unwrap();
    assert_eq!(tv.state().failed_setups, 1);
    let (state, msg) = status(&h);
    assert_eq!(state, "needs_setup");
    assert!(msg.starts_with("Pairing with Living Room failed: the PIN was wrong. Choose Start pairing"), "{msg}");
    let err = h.call("apple_tv.finish_pairing", &[], json!({})).unwrap_err();
    assert!(err.contains("choose Start pairing first"), "{err}");

    // A malformed PIN doesn't finish anything.
    tv.state().next_pin = Some("5307".into());
    h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    assert!(h.reconfigure(json!({ "pin": "12a4" })).is_err(), "the schema takes digits only");
    h.reconfigure(json!({ "pin": "12" })).unwrap();
    assert_eq!(status(&h).0, "needs_pairing");
    let err = h.call("apple_tv.finish_pairing", &[], json!({})).unwrap_err();
    assert!(err.contains("enter the 4-digit PIN"), "{err}");

    // Then the right one.
    h.reconfigure(json!({ "pin": tv.pin() })).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(tv.state().pairings.len(), 1);
}

#[test]
fn finish_pairing_uses_the_saved_pin() {
    let tv = AppleTv::new("Living Room");
    let mut h = started(tv.register(FakeNet::new(), IP, PORT), json!({ "pin": "4821" }));
    // The Apple TV happens to show the PIN already saved: saving it again changes nothing.
    tv.state().next_pin = Some("4821".into());
    h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    h.reconfigure(json!({ "pin": "4821" })).unwrap();
    assert_eq!(status(&h).0, "needs_pairing");
    assert_eq!(h.call("apple_tv.finish_pairing", &[], json!({})).unwrap(), Some(json!({ "paired": "Living Room" })));
    assert_eq!(status(&h).0, "connected");
}

#[test]
fn pairing_times_out() {
    let tv = AppleTv::new("Living Room");
    let mut h = started(tv.register(FakeNet::new(), IP, PORT), json!({}));
    h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(301)).unwrap();
    let (state, msg) = status(&h);
    assert_eq!(state, "needs_setup");
    assert!(msg.starts_with("Pairing with Living Room timed out."), "{msg}");
}

#[test]
fn controls_media_volume_and_apps() {
    let tv = AppleTv::new("Living Room");
    let mut h = paired(&tv);
    let (media, _) = ids(&h);

    // Nothing is loaded, so play is refused.
    let err = h.call("media_player.media_play", &[&media], json!({})).unwrap_err();
    assert!(err.contains("refused _mcc"), "{err}");

    // Playing elsewhere shows up by itself.
    tv.change(|s| s.playing = Some(true));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&media).state, "playing");
    h.call("media_player.media_pause", &[&media], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&media).state, "paused");
    h.call("media_player.media_play", &[&media], json!({})).unwrap();
    h.call("media_player.media_next_track", &[&media], json!({})).unwrap();
    h.call("media_player.media_previous_track", &[&media], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&media).state, "playing");
    // 5 reads the volume, at every change of what the media controls can do.
    let mcc: Vec<i64> = tv.state().mcc.iter().map(|(n, _)| *n).filter(|n| *n != 5).collect();
    assert_eq!(mcc, [1, 2, 1, 3, 4]);
    h.call("media_player.media_play_pause", &[&media], json!({})).unwrap();
    assert_eq!(tv.state().hid.last(), Some(&(14, 2)));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&media).state, "paused");

    // Volume: a level while the Apple TV takes one, steps always.
    h.call("media_player.volume_set", &[&media], json!({ "volume_level": 0.5 })).unwrap();
    assert_eq!(tv.state().volume, 0.5);
    assert_eq!(h.attr(&media, "volume_level"), json!(0.5));
    h.call("media_player.volume_up", &[&media], json!({})).unwrap();
    {
        let s = tv.state();
        assert_eq!(s.hid[s.hid.len() - 2..], [(8, 1), (8, 2)]);
    }
    h.advance(Duration::from_secs(1)).unwrap();
    let level = h.attr(&media, "volume_level").as_f64().unwrap();
    assert!((level - 0.55).abs() < 1e-9, "{level}");
    h.call("media_player.volume_down", &[&media], json!({})).unwrap();
    assert_eq!(tv.state().hid.last(), Some(&(9, 2)));
    tv.change(|s| s.volume_control = false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.attr(&media, "supported_features"), json!(FEATURES));
    assert_eq!(h.attr(&media, "volume_level"), Value::Null);
    let err = h.call("media_player.volume_set", &[&media], json!({ "volume_level": 0.2 })).unwrap_err();
    assert!(err.contains("doesn't take a volume level"), "{err}");

    // Apps by name, any case, or bundle id; a new app is found by reading the list again.
    h.call("media_player.select_source", &[&media], json!({ "source": "netflix" })).unwrap();
    h.call("media_player.select_source", &[&media], json!({ "source": "com.apple.TVMusic" })).unwrap();
    assert_eq!(tv.state().launched, vec!["com.netflix.Netflix", "com.apple.TVMusic"]);
    let fetched = tv.asked("FetchLaunchableApplicationsEvent");
    let err = h.call("media_player.select_source", &[&media], json!({ "source": "Hulu" })).unwrap_err();
    assert!(err.contains("Living Room has no app called Hulu"), "{err}");
    assert_eq!(tv.asked("FetchLaunchableApplicationsEvent"), fetched + 1);
    tv.state().apps.push(("com.hulu.plus".into(), "Hulu".into()));
    h.call("media_player.select_source", &[&media], json!({ "source": "Hulu" })).unwrap();
    assert_eq!(tv.state().launched.last().map(String::as_str), Some("com.hulu.plus"));
    assert_eq!(h.attr(&media, "source_list"), json!(["Hulu", "Music", "Netflix", "YouTube"]));

    // Power is the sleep and wake buttons, sent as a release only.
    let before = tv.state().hid.len();
    h.call("media_player.turn_off", &[&media], json!({})).unwrap();
    assert_eq!(tv.state().hid[before..], [(12, 2)]);
    assert!(!tv.state().awake);
    assert_eq!(h.state(&media).state, "off");
    h.call("media_player.turn_on", &[&media], json!({})).unwrap();
    assert_eq!(tv.state().hid.last(), Some(&(13, 2)));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&media).state, "paused");
}

#[test]
fn power_follows_the_apple_tv() {
    let tv = AppleTv::new("Living Room");
    let mut h = paired(&tv);
    let (media, remote) = ids(&h);
    // One for pairing, one since.
    let connections = tv.state().connections;
    assert_eq!(connections, 2);
    tv.change(|s| s.awake = false);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&media).state, "off");
    assert_eq!(h.state(&remote).state, "off");
    tv.change(|s| s.awake = true);
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&remote).state, "on");
    assert_eq!(h.state(&media).state, "idle");

    // Newer Apple TVs refuse FetchAttentionState: the connection still counts as working.
    tv.state().attention = false;
    h.advance(Duration::from_secs(65)).unwrap();
    assert!(tv.asked("FetchAttentionState") >= 3);
    assert_eq!(h.state(&media).state, "idle");
    assert_eq!(status(&h).0, "connected");
    assert_eq!(tv.state().connections, connections, "one connection the whole time");
}

#[test]
fn sends_remote_buttons() {
    let tv = AppleTv::new("Living Room");
    let mut h = paired(&tv);
    let (_, remote) = ids(&h);
    let start = tv.state().hid.len();
    h.call("remote.send_command", &[&remote], json!({ "command": "menu" })).unwrap();
    h.call("remote.send_command", &[&remote], json!({ "command": ["Up", "select"], "num_repeats": 2 })).unwrap();
    let pressed: Vec<(i64, i64)> = tv.state().hid[start..].to_vec();
    assert_eq!(pressed, [(5, 1), (5, 2), (1, 1), (1, 2), (1, 1), (1, 2), (6, 1), (6, 2), (6, 1), (6, 2)]);

    // Held: pressed, and released after hold_secs.
    let start = tv.state().hid.len();
    h.call("remote.send_command", &[&remote], json!({ "command": "home", "hold_secs": 0.2 })).unwrap();
    assert_eq!(tv.state().hid[start..], [(7, 1), (7, 2)]);

    // Media commands and skips go as media control.
    h.call("remote.send_command", &[&remote], json!({ "command": ["skip_forward", "skip-backward", "next"] })).unwrap();
    let last: Vec<(i64, Option<f64>)> = tv.state().mcc.iter().rev().take(3).rev().copied().collect();
    assert_eq!(last, [(7, Some(10.0)), (7, Some(-10.0)), (3, None)]);

    let err = h.call("remote.send_command", &[&remote], json!({ "command": "eject" })).unwrap_err();
    assert!(err.contains("unknown command eject"), "{err}");
    let err = h
        .call("remote.send_command", &[&remote], json!({ "command": "up", "num_repeats": 20, "delay_secs": 1 }))
        .unwrap_err();
    assert!(err.contains("more than 6 seconds"), "{err}");
    let err = h.call("remote.send_command", &[&remote], json!({})).unwrap_err();
    assert!(err.contains("send_command needs `command`"), "{err}");

    h.call("remote.turn_off", &[&remote], json!({})).unwrap();
    assert_eq!(tv.state().hid.last(), Some(&(12, 2)));
    assert_eq!(h.state(&remote).state, "off");
}

#[test]
fn goes_unavailable_and_comes_back() {
    let tv = AppleTv::new("Living Room");
    let mut h = paired(&tv);
    let (media, remote) = ids(&h);
    tv.state().offline = true;
    h.advance(Duration::from_secs(2)).unwrap();
    assert_eq!(h.state(&media).state, "unavailable");
    assert_eq!(h.state(&remote).state, "unavailable");
    let (state, msg) = status(&h);
    assert_eq!(state, "unavailable");
    assert!(msg.starts_with("The Apple TV isn't answering. Living Room: "), "{msg}");
    let err = h.call("media_player.media_pause", &[&media], json!({})).unwrap_err();
    assert!(err.contains("can't reach Living Room"), "{err}");

    // Tries again after 5, 10, 20 seconds, not every tick.
    let tries = tv.state().attempts;
    h.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(tv.state().attempts, tries, "waits before trying again");
    h.advance(Duration::from_secs(60)).unwrap();
    let more = tv.state().attempts - tries;
    assert!((2..=5).contains(&more), "{more} tries in a minute");

    tv.state().offline = false;
    h.advance(Duration::from_secs(300)).unwrap();
    assert_eq!(h.state(&media).state, "idle");
    assert_eq!(h.state(&remote).state, "on");
    assert_eq!(status(&h), ("connected".into(), "Connected to 1 of 1 Apple TV.".into()));
}

#[test]
fn a_pairing_removed_on_the_apple_tv_asks_to_pair_again() {
    let tv = AppleTv::new("Living Room");
    let mut h = paired(&tv);
    tv.state().pairings.clear();
    h.restart().unwrap();
    let (state, msg) = status(&h);
    assert_eq!(state, "unavailable");
    assert!(msg.contains("no longer accepts Runewatt's pairing; pair it again"), "{msg}");

    // Pairing again replaces the keys and keeps the entities.
    let before = h.entity_ids();
    h.reconfigure(json!({ "pair_device": "Living Room" })).unwrap();
    h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    h.reconfigure(json!({ "pair_device": "Living Room", "pin": tv.pin() })).unwrap();
    assert_eq!(status(&h).0, "connected");
    assert_eq!(h.entity_ids(), before);
}

#[test]
fn several_apple_tvs() {
    let (lr, bedroom) = (AppleTv::new("Living Room"), AppleTv::new("Bedroom"));
    bedroom.state().model = "AppleTV14,1".into();
    let net = bedroom.register(lr.register(FakeNet::new(), IP, PORT), BEDROOM_IP, PORT);
    let mut h = started(net, json!({}));
    let (state, msg) = status(&h);
    assert_eq!(state, "needs_setup");
    assert!(msg.starts_with("Found Apple TVs: Living Room, Bedroom. Pick one"), "{msg}");
    let err = h.call("apple_tv.start_pairing", &[], json!({})).unwrap_err();
    assert!(err.contains("several Apple TVs aren't paired"), "{err}");
    assert!(status(&h).1.starts_with("Pairing didn't start: several Apple TVs"), "{}", status(&h).1);

    h.reconfigure(json!({ "pair_device": "Bedroom" })).unwrap();
    h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    assert!(lr.state().shown_pin.is_none());
    h.reconfigure(json!({ "pair_device": "Bedroom", "pin": bedroom.pin() })).unwrap();
    let (state, msg) = status(&h);
    assert_eq!(state, "connected");
    assert!(msg.starts_with("Connected to 1 of 1 Apple TV. Not paired yet: Living Room."), "{msg}");
    let c = choices(&h);
    assert!(c.contains(&("Bedroom".into(), "Apple TV 4K (3rd generation), paired; verified by pair-verify".into())));

    // With the setting cleared, the only one left is paired.
    h.reconfigure(json!({})).unwrap();
    h.call("apple_tv.start_pairing", &[], json!({})).unwrap();
    h.reconfigure(json!({ "pin": lr.pin() })).unwrap();
    assert_eq!(status(&h), ("connected".into(), "Connected to 2 of 2 Apple TVs.".into()));
    let err = h.call("apple_tv.start_pairing", &[], json!({})).unwrap_err();
    assert!(err.contains("every Apple TV found is paired already"), "{err}");

    let r = h.call("apple_tv.test_connection", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "found": 2, "paired": 2, "reachable": 2 })));
    assert!(h.entity_ids().contains(&"media_player.bedroom".to_string()));
    assert!(h.entity_ids().contains(&"remote.living_room".to_string()));
}

#[test]
fn follows_a_renamed_apple_tv() {
    let tv = AppleTv::new("Living Room");
    let mut h = paired(&tv);
    let (media, _) = ids(&h);
    let other = AppleTv::new("Bedroom");
    tv.state().name = "Family Room".into();
    h.host_mut().lan.net = Box::new(tv.register(other.register(FakeNet::new(), BEDROOM_IP, PORT), IP, PORT));
    h.call("apple_tv.test_connection", &[], json!({})).unwrap();
    // Pair-verify tells the renamed one from a stranger.
    let (state, msg) = status(&h);
    assert_eq!(state, "connected");
    assert!(msg.starts_with("Connected to 1 of 1 Apple TV. Not paired yet: Bedroom."), "{msg}");
    let c = choices(&h);
    assert!(c.contains(&("Family Room".into(), "Apple TV 4K, paired; verified by pair-verify".into())), "{c:?}");
    {
        let s = other.state();
        assert_eq!((s.attempts, s.verifies), (1, 0), "asked who it is, no key used");
    }
    assert_eq!(ids(&h).0, media, "the same entities");

    // The stranger is asked once, and the new name is kept.
    h.call("apple_tv.test_connection", &[], json!({})).unwrap();
    assert_eq!(other.state().attempts, 1);
    h.restart().unwrap();
    assert!(status(&h).1.starts_with("Connected to 1 of 1 Apple TV. Not paired yet: Bedroom."));
    assert_eq!(h.state(&media).state, "idle");
}

#[test]
fn ignores_what_isnt_an_apple_tv() {
    let tv = AppleTv::new("Living Room");
    let mut phone = tv.mdns("192.168.1.95", 49200);
    phone.instance_name = "Kitchen iPhone".into();
    for (k, v) in &mut phone.txt {
        if k == "rpMd" {
            *v = "iPhone15,2".into();
        }
    }
    let h = started(FakeNet::new().mdns(phone), json!({}));
    let (state, msg) = status(&h);
    assert_eq!(state, "needs_setup");
    assert!(msg.starts_with("No Apple TV found yet."), "{msg}");
    assert!(choices(&h).is_empty());
}
