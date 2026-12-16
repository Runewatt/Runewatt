//! The native Matter controller as a real Wasm component: its fabric
//! survives a restart, setup codes are checked before anything is sent, and
//! commissioning starts only toward the device the code names, at that
//! device's scope and port. Protocol interoperability is tested natively
//! against rs-matter's light (`plugins/matter-native`); this checks the
//! component, its grants and its timer-driven task in the host.
use runewatt_harness::runewatt_lan::{ScopedMdnsService, Udp6Endpoint};
use runewatt_harness::*;
use std::time::Duration;

const DOMAIN: &str = "dev_runewatt_matter_native";
/// rs-matter-pairing's vector: passcode 20202021, discriminator 3840.
const QR: &str = "MT:-24J0AFN00KA064IJ3P0IXZB0DK5N1K8SQ1RYCU1-A40";

fn plugin(net: FakeNet) -> Harness {
    let mut h = Harness::new("matter-native").config(json!({})).net(net).build().unwrap();
    h.init().unwrap();
    h
}
fn status(h: &mut Harness) -> Value {
    h.call(&format!("{DOMAIN}.status"), &[], json!({})).unwrap().unwrap()
}
fn commission(h: &mut Harness, code: &str) -> Result<Option<Value>, String> {
    h.call(&format!("{DOMAIN}.commission"), &[], json!({ "code": code }))
}
fn commissionable(discriminator: &str, window: &str) -> ScopedMdnsService {
    ScopedMdnsService {
        instance_name: "0D7C1E9A2B3F4C5D._matterc._udp.local.".into(),
        service_type: "_matterc._udp.local.".into(),
        hostname: "light.local.".into(),
        endpoints: vec![Udp6Endpoint { address: "fe80::abcd".into(), port: 5550, scope_id: 7 }],
        txt: vec![("D".into(), discriminator.into()), ("CM".into(), window.into())],
    }
}

#[test]
fn the_fabric_is_created_once_and_kept_across_restarts() {
    let mut h = plugin(FakeNet::new());
    let first = status(&mut h);
    let fabric = first["fabric_id"].as_str().unwrap().to_owned();
    assert_eq!(fabric.len(), 16, "{first}");
    assert_eq!(first["nodes"], json!([]));
    h.restart().unwrap();
    assert_eq!(status(&mut h)["fabric_id"], fabric.as_str(), "a restart reuses the stored fabric");
}

#[test]
fn setup_codes_are_checked_before_anything_is_sent() {
    let net = FakeNet::new().mdns6(commissionable("3840", "0"));
    let fake = net.udp6_handle();
    let mut h = plugin(net);
    assert!(commission(&mut h, "12345").unwrap_err().contains("not a Matter"));
    assert!(commission(&mut h, "34970112333").unwrap_err().contains("not a Matter"), "bad check digit");
    // The only device with this discriminator has its window closed.
    assert!(commission(&mut h, QR).unwrap_err().contains("no device"));
    h.advance(Duration::from_secs(2)).unwrap();
    assert!(fake.sent().is_empty());
}

#[test]
fn commissioning_starts_toward_the_named_device_and_reports_its_failure() {
    let net = FakeNet::new().mdns6(commissionable("3840", "1")).udp6("fe80::abcd", 5550, 7, |_| vec![]);
    let fake = net.udp6_handle();
    let mut h = plugin(net);
    assert_eq!(commission(&mut h, QR).unwrap().unwrap()["started"], true);
    h.advance(Duration::from_millis(500)).unwrap();
    let sent = fake.sent();
    assert!(!sent.is_empty(), "the PASE request went out");
    assert!(sent.iter().all(|d| d.source == Udp6Endpoint { address: "fe80::abcd".into(), port: 5550, scope_id: 7 }));
    // The silent device never answers; retransmissions end and the failure is reported.
    h.advance(Duration::from_secs(120)).unwrap();
    let s = status(&mut h);
    assert!(s["last_commission"].as_str().is_some_and(|e| e.contains("Pase")), "{s}");
    assert_eq!(s["nodes"], json!([]));
}
