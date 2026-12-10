use runewatt_harness::fakes::ipp::Printer;
use runewatt_harness::*;
use std::time::Duration;

const INKJET: &str = "192.168.1.40";
const LASER: &str = "192.168.1.41";
const SERVER: &str = "192.168.1.50";
const HP: &str = "1c852a4d_b800_1f08_abcd_a0b1c2d3e4f5";
const BROTHER: &str = "e3248000_80ce_11db_8000_30055c773bcf";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("ipp").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

#[test]
fn finds_printers_and_reads_supplies() {
    let (ink, laser) = (Printer::inkjet(), Printer::laser());
    // The inkjet announces itself; the laser is typed in.
    let net = FakeNet::new().http(INKJET, ink.clone()).http(LASER, laser.clone()).mdns(ink.mdns(INKJET));
    let h = started(net, json!({ "hosts": [LASER] }));

    let status = h.find("sensor", &format!("{HP}_status"));
    assert_eq!(h.state(&status).state, "idle");
    assert_eq!(h.attr(&status, "options"), json!(["idle", "printing", "stopped", "unknown"]));
    assert_eq!(h.state(&h.find("binary_sensor", &format!("{HP}_problem"))).state, "off");
    // It asked over IPv4, at the path the announcement named.
    assert_eq!(ink.state().last_uri, "ipp://192.168.1.40:631/ipp/print");

    let black = h.find("sensor", &format!("{HP}_black_ink"));
    assert_eq!(h.state(&black).state, "62");
    assert_eq!(h.attr(&black, "unit_of_measurement"), json!("%"));
    assert_eq!(h.attr(&black, "color"), json!("#000000"));
    assert_eq!(h.attr(&black, "type"), json!("ink-cartridge"));
    assert_eq!(h.attr(&black, "low"), json!(false));
    let cyan = h.find("sensor", &format!("{HP}_cyan_ink"));
    assert_eq!(h.state(&cyan).state, "8");
    assert_eq!(h.attr(&cyan, "low"), json!(true));
    // "Some left", with no number.
    let magenta = h.find("sensor", &format!("{HP}_magenta_ink"));
    assert_eq!(h.state(&magenta).state, "unknown");
    assert_eq!(h.attr(&magenta, "remaining"), json!("some"));

    assert_eq!(h.state(&h.find("sensor", &format!("{BROTHER}_black_toner"))).state, "70");
    assert_eq!(h.state(&h.find("sensor", &format!("{BROTHER}_drum_unit"))).state, "88");
    assert_eq!(h.state(&h.find("sensor", &format!("{BROTHER}_pages"))).state, "4821");
    assert!(h.entity_ids().iter().all(|e| !e.contains(&format!("{HP}_pages"))));
    assert_eq!(laser.state().last_uri, "ipp://192.168.1.41:631/ipp/print");
}

#[test]
fn follows_state_and_problems() {
    let ink = Printer::inkjet();
    let mut h = started(FakeNet::new().http(INKJET, ink.clone()).mdns(ink.mdns(INKJET)), json!({}));
    let status = h.find("sensor", &format!("{HP}_status"));
    let problem = h.find("binary_sensor", &format!("{HP}_problem"));

    {
        let mut s = ink.state();
        s.state = 4;
        s.supplies[0].1 = 61;
    }
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&status).state, "printing");
    assert_eq!(h.state(&h.find("sensor", &format!("{HP}_black_ink"))).state, "61");

    {
        let mut s = ink.state();
        s.state = 5;
        s.reasons = vec!["media-empty-error".into(), "marker-supply-low-warning".into()];
        s.message = "Load paper in tray 1".into();
    }
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&status).state, "stopped");
    assert_eq!(h.attr(&status, "message"), json!("Load paper in tray 1"));
    assert_eq!(h.attr(&status, "reasons"), json!(["media-empty-error", "marker-supply-low-warning"]));
    assert_eq!(h.state(&problem).state, "on");
    assert_eq!(h.attr(&problem, "errors"), json!(["media empty"]));
    assert_eq!(h.attr(&problem, "warnings"), json!(["marker supply low"]));

    // A warning alone isn't a problem.
    {
        let mut s = ink.state();
        s.state = 3;
        s.reasons = vec!["marker-supply-low-warning".into()];
    }
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&problem).state, "off");
    assert_eq!(h.state(&status).state, "idle");
}

#[test]
fn asleep_printers_go_unavailable_and_come_back() {
    let laser = Printer::laser();
    let mut h = started(FakeNet::new().http(LASER, laser.clone()), json!({ "hosts": [LASER], "discover": false }));
    let toner = h.find("sensor", &format!("{BROTHER}_black_toner"));
    laser.state().offline = true;
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(h.state(&toner).state, "70", "a couple of missed polls changes nothing");
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&toner).state, "unavailable");
    assert_eq!(h.state(&h.find("sensor", &format!("{BROTHER}_status"))).state, "unavailable");
    assert!(logged(&h, "isn't answering"));

    {
        let mut s = laser.state();
        s.offline = false;
        s.supplies[0].1 = 69;
        s.pages = Some(4830);
    }
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&toner).state, "69");
    assert_eq!(h.state(&h.find("sensor", &format!("{BROTHER}_pages"))).state, "4830");
}

#[test]
fn print_server_queues_and_wrong_paths() {
    let shared = Printer::laser().shared_as("office");
    let net = FakeNet::new().http(SERVER, shared.clone());
    let h = started(net, json!({ "hosts": ["ipp://192.168.1.50:631/printers/office"], "discover": false }));
    assert_eq!(h.state(&h.find("sensor", &format!("{BROTHER}_black_toner"))).state, "70");
    assert_eq!(shared.state().last_uri, "ipp://192.168.1.50:631/printers/office");

    // Just the address: it tries /ipp/print, which the server doesn't have, and says so.
    let shared = Printer::laser().shared_as("office");
    let h = started(FakeNet::new().http(SERVER, shared.clone()), json!({ "hosts": [SERVER], "discover": false }));
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "no printer at /ipp/print"), "{:?}", h.host().logs);
}

#[test]
fn one_device_when_announced_and_typed() {
    let ink = Printer::inkjet();
    let net = FakeNet::new().http(INKJET, ink.clone()).mdns(ink.mdns(INKJET));
    let mut h = started(net, json!({ "hosts": ["192.168.1.40:631"] }));
    let statuses = h.entity_ids().into_iter().filter(|e| e.ends_with("_status")).count();
    assert_eq!(statuses, 1);
    assert_eq!(ink.state().requests, 1, "the second address is the same printer");
    let out = h.call("ipp.discover", &[], json!({})).unwrap().unwrap();
    assert_eq!(out, json!({ "found": 0, "printers": 1 }));
}

#[test]
fn needs_somewhere_to_look() {
    let mut h = Harness::new("ipp").config(json!({ "discover": false })).net(FakeNet::new()).build().unwrap();
    assert!(h.init().unwrap_err().contains("no printer addresses"));
}
