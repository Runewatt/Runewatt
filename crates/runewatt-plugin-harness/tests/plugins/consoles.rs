use runewatt_harness::fakes::consoles::Console;
use runewatt_harness::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const PS: &str = "192.168.1.60";
const XBOX: &str = "192.168.1.61";
const DECK: &str = "192.168.1.62";
const PC: &str = "192.168.1.63";
const LIVE_ID: &str = "FD00112233445566";

struct Home {
    ps: Console,
    xbox: Console,
    deck: Console,
    pc: Console,
}

fn home() -> (Home, FakeNet) {
    let h = Home {
        ps: Console::playstation("Living Room PS5", "A1B2C3D4E5F6"),
        xbox: Console::xbox("Den Xbox", LIVE_ID),
        deck: Console::steam_deck("steamdeck"),
        pc: Console::steam_pc("GAMING-PC"),
    };
    let mut net = FakeNet::new();
    for (ip, c) in [(PS, &h.ps), (XBOX, &h.xbox), (DECK, &h.deck), (PC, &h.pc)] {
        for port in c.ports() {
            net = net.udp(ip, port, c.device());
        }
    }
    (h, net)
}

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("consoles").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn finds_consoles_and_steam_by_broadcast() {
    let (home, net) = home();
    home.ps.play(Some("Astro Bot"));
    let udp = net.udp_handle();
    let h = started(net, json!({}));
    assert_eq!(h.entity_ids().len(), 4, "{:?}", h.entity_ids());
    let ports: Vec<u16> =
        udp.sent().iter().filter(|(ip, ..)| ip.to_string() == "255.255.255.255").map(|(_, port, _)| *port).collect();
    for p in [987, 9302, 5050, 27036] {
        assert!(ports.contains(&p), "asked on {p}: {ports:?}");
    }

    let ps = h.find("media_player", "playstation_a1b2c3d4e5f6");
    assert_eq!(h.state(&ps).state, "playing");
    assert_eq!(h.attr(&ps, "media_title"), json!("Astro Bot"));
    assert_eq!(h.attr(&ps, "model"), json!("PS5"));
    assert_eq!(h.attr(&ps, "version"), json!("9.40"));

    let xbox = h.find("media_player", "xbox_fd00112233445566");
    assert_eq!(h.state(&xbox).state, "on");
    assert_eq!(h.state(&xbox).supported_features, 128, "an Xbox can be turned on");

    let deck = h.find("media_player", "steam_steamdeck");
    assert_eq!(h.attr(&deck, "model"), json!("Steam Deck"));
    let pc = h.find("media_player", "steam_gaming_pc");
    assert_eq!(h.attr(&pc, "model"), json!("Steam on Windows"));
}

#[test]
fn rest_mode_games_and_going_off() {
    let (home, net) = home();
    let udp = net.udp_handle();
    let mut h = started(net, json!({}));
    let ps = h.find("media_player", "playstation_a1b2c3d4e5f6");
    let pc = h.find("media_player", "steam_gaming_pc");
    assert_eq!(h.state(&ps).state, "on");

    home.ps.set_power("standby");
    home.pc.play(Some("anything"));
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&ps).state, "standby");
    assert_eq!(h.state(&pc).state, "playing");

    // Off: after a few polls without an answer.
    home.ps.set_power("off");
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&ps).state, "standby", "one missed answer isn't off yet");
    for _ in 0..2 {
        h.advance(Duration::from_secs(30)).unwrap();
    }
    assert_eq!(h.state(&ps).state, "off");
    home.ps.set_power("on");
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(h.state(&ps).state, "on");

    // Broadcasts are rationed: one round at start, then known consoles are asked directly
    // until the next round, five minutes in.
    let broadcasts = || udp.sent().iter().filter(|(ip, ..)| ip.to_string() == "255.255.255.255").count();
    assert_eq!(broadcasts(), 4);
    h.advance(Duration::from_secs(150)).unwrap();
    assert_eq!(broadcasts(), 8);
    assert_eq!(h.state(&ps).state, "on");
}

#[test]
fn turns_an_xbox_on_and_explains_the_rest() {
    let (home, net) = home();
    let mut h = started(net, json!({}));
    let xbox = h.find("media_player", "xbox_fd00112233445566");
    home.xbox.set_power("standby");
    for _ in 0..3 {
        h.advance(Duration::from_secs(30)).unwrap();
    }
    assert_eq!(h.state(&xbox).state, "off");

    h.call("media_player.turn_on", &[&xbox], json!({})).unwrap();
    assert!(home.xbox.state().power_ons.iter().all(|id| id == LIVE_ID));
    assert!(!home.xbox.state().power_ons.is_empty());
    h.advance(Duration::from_secs(8)).unwrap();
    assert_eq!(h.state(&xbox).state, "on");

    let ps = h.find("media_player", "playstation_a1b2c3d4e5f6");
    let err = h.call("media_player.turn_on", &[&ps], json!({})).unwrap_err();
    assert!(err.contains("remote play"), "{err}");
}

#[test]
fn wakes_a_steam_pc_by_a_mac_the_user_typed() {
    let (home, net) = home();
    let (pc_power, woken) = (home.pc.clone(), Arc::new(AtomicUsize::new(0)));
    let w = woken.clone();
    let net = net.on_wol("d8:bb:c1:0a:0b:0c", move || {
        w.fetch_add(1, Ordering::SeqCst);
        pc_power.set_power("on");
    });
    let mut h = started(net, json!({}));
    let pc = h.find("media_player", "steam_gaming_pc");
    assert_eq!(h.state(&pc).attributes["mac_addresses"], json!(["d8:bb:c1:0a:0b:0c"]), "no all-zeros MAC");

    home.pc.set_power("off");
    for _ in 0..3 {
        h.advance(Duration::from_secs(30)).unwrap();
    }
    assert_eq!(h.state(&pc).state, "off");
    assert_eq!(h.state(&pc).attributes["mac_addresses"], json!(["d8:bb:c1:0a:0b:0c"]), "shown while off");
    let err = h.call("media_player.turn_on", &[&pc], json!({})).unwrap_err();
    assert!(err.contains("d8:bb:c1:0a:0b:0c") && err.contains("Wake-on-LAN"), "{err}");
    assert_eq!(woken.load(Ordering::SeqCst), 0);

    // The user types it in their own spelling; it's kept across the restart.
    h.reconfigure(json!({ "wake_macs": ["D8BBC10A0B0C"] })).unwrap();
    let pc = h.find("media_player", "steam_gaming_pc");
    assert_eq!(h.state(&pc).state, "off");
    h.call("media_player.turn_on", &[&pc], json!({})).unwrap();
    assert!(woken.load(Ordering::SeqCst) >= 1);
    h.advance(Duration::from_secs(8)).unwrap();
    assert_eq!(h.state(&pc).state, "on");

    // A Steam machine that never said its MAC gets told why.
    let deck = h.find("media_player", "steam_steamdeck");
    let err = h.call("media_player.turn_on", &[&deck], json!({})).unwrap_err();
    assert!(err.contains("hasn't said its MAC"), "{err}");
}

#[test]
fn kept_across_restarts_and_steam_pcs_optional() {
    let (home, net) = home();
    let mut h = started(net, json!({ "steam_pcs": false }));
    assert_eq!(h.entity_ids().len(), 3, "no PC: {:?}", h.entity_ids());
    home.deck.set_power("off");
    h.restart().unwrap();
    h.init().unwrap();
    let deck = h.find("media_player", "steam_steamdeck");
    assert_eq!(h.state(&deck).state, "off", "kept, though it didn't answer");

    let r = h.call("consoles.scan", &[], json!({})).unwrap().unwrap();
    assert_eq!(r["known"], 3);
    assert_eq!(r["answering"], 2);
}

#[test]
fn typed_addresses_without_discovery() {
    let (_home, net) = home();
    let udp = net.udp_handle();
    let h = started(net, json!({ "hosts": [PS], "discover": false }));
    assert_eq!(h.entity_ids(), vec!["media_player.living_room_ps5".to_string()]);
    assert!(udp.sent().iter().all(|(ip, ..)| ip.to_string() == PS), "no broadcast");
}
