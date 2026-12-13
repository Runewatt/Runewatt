use runewatt_harness::fakes::twinkly::Twinkly;
use runewatt_harness::*;
use std::time::Duration;

const A: &str = "192.168.1.60";
const B: &str = "192.168.1.61";
const LIGHT: &str = "twinkly-f008d1eb52b1";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("twinkly").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn tree() -> Twinkly {
    Twinkly::new("Twinkly_EB52B1", "f0:08:d1:eb:52:b1")
}

fn found(t: &Twinkly) -> Harness {
    started(FakeNet::new().http(A, t.clone()).udp(A, 5555, t.discovery(A)), json!({}))
}

#[test]
fn finds_a_light_by_its_broadcast_and_reads_it() {
    let t = tree();
    let h = found(&t);
    let l = h.find("light", LIGHT);
    assert_eq!(h.state(&l).state, "on");
    assert_eq!(h.attr(&l, "supported_color_modes"), json!(["rgb"]));
    assert_eq!(h.attr(&l, "brightness"), json!(255));
    assert_eq!(
        h.attr(&l, "effect_list"),
        json!(["Rainbow", "Effect 1", "Effect 2", "Effect 3", "Effect 4", "Effect 5"])
    );
    assert_eq!(h.attr(&l, "effect"), json!("Effect 1"));
    assert_eq!(h.state(&h.find("sensor", "twinkly-f008d1eb52b1-leds")).state, "600");
    assert_eq!(h.state(&h.find("sensor", "twinkly-f008d1eb52b1-firmware")).state, "2.9.1");
    let signal = h.find("sensor", "twinkly-f008d1eb52b1-signal");
    assert_eq!(h.state(&signal).state, "-41");
    assert_eq!(h.attr(&signal, "unit_of_measurement"), json!("dBm"));
    assert_eq!(t.state().logins, 1);
    assert_eq!(t.state().refused, 0);
}

#[test]
fn plays_effects_and_colors_and_turns_off_and_back() {
    let t = tree();
    let mut h = found(&t);
    let l = h.find("light", LIGHT);

    h.call("light.turn_on", &[&l], json!({ "effect": "Rainbow" })).unwrap();
    // One guard per check: the fake's state is a plain mutex, so locking it twice in one statement deadlocks.
    {
        let s = t.state();
        assert_eq!((s.mode.as_str(), s.movie), ("movie", 0));
    }
    assert_eq!(h.attr(&l, "effect"), json!("Rainbow"));

    h.call("light.turn_on", &[&l], json!({ "effect": "Effect 3", "brightness_pct": 50 })).unwrap();
    {
        let s = t.state();
        assert_eq!((s.mode.as_str(), s.effect), ("effect", 2));
        assert_eq!((s.brightness, s.brightness_enabled), (50, true));
    }
    assert_eq!(h.attr(&l, "brightness"), json!(128));
    assert_eq!(h.attr(&l, "effect"), json!("Effect 3"));

    h.call("light.turn_on", &[&l], json!({ "rgb_color": [255, 80, 0] })).unwrap();
    assert_eq!(t.state().mode, "color");
    assert_eq!(t.state().color[..3], [255, 80, 0]);
    assert_eq!(h.attr(&l, "rgb_color"), json!([255, 80, 0]));
    assert_eq!(h.attr(&l, "effect"), Value::Null);

    h.call("light.turn_off", &[&l], json!({})).unwrap();
    assert_eq!(t.state().mode, "off");
    assert_eq!(h.state(&l).state, "off");
    // Back to what it showed.
    h.call("light.toggle", &[&l], json!({})).unwrap();
    assert_eq!(t.state().mode, "color");
    assert_eq!(h.state(&l).state, "on");
    h.call("light.turn_on", &[&l], json!({ "brightness": 0 })).unwrap();
    assert_eq!(t.state().mode, "off");
    h.call("light.turn_on", &[&l], json!({})).unwrap();
    assert_eq!(t.state().mode, "color");

    assert!(h.call("light.turn_on", &[&l], json!({ "effect": "Sparkles" })).is_err());
    // Changed from the app: seen on the next poll.
    t.state().mode = "movie".into();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.attr(&l, "effect"), json!("Rainbow"));
}

#[test]
fn signs_in_again_when_the_light_forgets_the_token_or_it_runs_out() {
    let t = tree();
    let mut h = found(&t);
    let l = h.find("light", LIGHT);
    t.forget_token();
    t.state().mode = "movie".into();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&l).state, "on");
    assert_eq!(h.attr(&l, "effect"), json!("Rainbow"));
    assert_eq!(t.state().logins, 2);
    assert_eq!(t.state().refused, 1, "one refused call, then signed in again");
    // The token lasts four hours: signed in again before it runs out, with no call refused.
    h.advance(Duration::from_secs(4 * 3600)).unwrap();
    assert_eq!(t.state().logins, 3);
    assert_eq!(t.state().refused, 1);
    h.call("light.turn_off", &[&l], json!({})).unwrap();
    assert_eq!(t.state().mode, "off");
}

#[test]
fn uses_typed_addresses_and_lights_without_one_color() {
    let t = tree();
    t.state().has_color = false;
    t.state().movies.clear();
    let mut h = started(FakeNet::new().http(B, t.clone()), json!({ "hosts": [B], "discover": false }));
    let l = h.find("light", LIGHT);
    assert_eq!(h.attr(&l, "supported_color_modes"), json!(["brightness"]));
    assert_eq!(h.attr(&l, "effect_list"), json!(["Effect 1", "Effect 2", "Effect 3", "Effect 4", "Effect 5"]));
    assert!(h.call("light.turn_on", &[&l], json!({ "rgb_color": [255, 0, 0] })).is_err());
    h.call("light.turn_off", &[&l], json!({})).unwrap();
    // With no movies, on is the built-in effects.
    let mut fresh = started(FakeNet::new().http(B, t.clone()), json!({ "hosts": [B], "discover": false }));
    let l = fresh.find("light", LIGHT);
    fresh.call("light.turn_on", &[&l], json!({})).unwrap();
    assert_eq!(t.state().mode, "effect");
    assert!(
        Harness::new("twinkly")
            .config(json!({ "discover": false }))
            .net(FakeNet::new())
            .build()
            .unwrap()
            .init()
            .is_err()
    );
}

#[test]
fn keeps_several_lights_apart_and_marks_one_that_stops_answering() {
    let a = tree();
    let b = Twinkly::new("Twinkly_0A1B2C", "f0:08:d1:0a:1b:2c");
    b.state().mode = "off".into();
    let net =
        FakeNet::new().http(A, a.clone()).udp(A, 5555, a.discovery(A)).http(B, b.clone()).udp(B, 5555, b.discovery(B));
    let mut h = started(net, json!({}));
    let la = h.find("light", LIGHT);
    let lb = h.find("light", "twinkly-f008d10a1b2c");
    assert_eq!((h.state(&la).state.as_str(), h.state(&lb).state.as_str()), ("on", "off"));
    h.call("light.turn_on", &[&lb], json!({ "effect": "Effect 2" })).unwrap();
    {
        let s = b.state();
        assert_eq!((s.mode.as_str(), s.effect), ("effect", 1));
    }
    assert_eq!(a.state().posts.len(), 0);

    b.state().offline = true;
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&lb).state, "unavailable");
    assert_eq!(h.state(&la).state, "on");
    b.state().offline = false;
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&lb).state, "on");
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("answers again")));

    let r = h.call("twinkly.discover", &[], json!({})).unwrap();
    assert_eq!(r, Some(json!({ "found": 0, "lights": 2 })));
}
