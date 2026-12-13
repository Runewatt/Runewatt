//! runewatt:lan safety rules, attacked by the sandbox-probe fixture.

use runewatt_harness::MdnsService;
use runewatt_harness::*;
use std::time::Duration;

struct Sink;
impl FakeTcpSession for Sink {
    fn on_data(&mut self, _d: &[u8]) -> Option<Vec<u8>> {
        Some(vec![])
    }
}
fn sink() -> Box<dyn FakeTcpSession> {
    Box::new(Sink)
}

fn probe(cfg: Value, net: FakeNet) -> Harness {
    let mut h = Harness::new("sandbox-probe")
        .config(cfg)
        .net(net)
        .gateway("192.168.1.1")
        .self_ip("192.168.1.10")
        .build()
        .unwrap();
    h.init().unwrap();
    h
}

fn tcp(h: &mut Harness, host: &str, port: u16) -> Value {
    h.call("sandbox_probe.tcp", &[], json!({ "host": host, "port": port })).unwrap().unwrap()
}

fn err(v: &Value) -> String {
    assert_eq!(v["ok"], json!(false), "expected failure, got {v}");
    v["error"].as_str().unwrap().to_string()
}

#[test]
fn cloud_metadata_is_blocked_even_inside_a_grant() {
    let net = FakeNet::new().tcp("169.254.169.254", 80, sink).tcp("169.254.10.10", 80, sink);
    let mut h = probe(json!({}), net);
    let e = err(&tcp(&mut h, "169.254.169.254", 80));
    assert!(e.contains("cloud metadata service"), "{e}");
    // Other link-local devices inside the grant are fine.
    assert_eq!(tcp(&mut h, "169.254.10.10", 80)["ok"], json!(true));
}

#[test]
fn hostile_dns_answers_are_refused() {
    // A LAN-looking name that resolves to loopback (would reach Runewatt's own API).
    let mut h = probe(json!({ "name_target": "evil.local" }), FakeNet::new().dns("evil.local", &["127.0.0.1"]));
    assert!(err(&tcp(&mut h, "evil.local", 80)).contains("loopback"));

    // DNS rebinding to the internet.
    let mut h = probe(json!({ "name_target": "printer.local" }), FakeNet::new().dns("printer.local", &["8.8.8.8"]));
    assert!(err(&tcp(&mut h, "printer.local", 80)).contains("not a LAN address"));

    // Mixed answers: every address must pass, not just the first.
    let mut h =
        probe(json!({ "name_target": "nas.local" }), FakeNet::new().dns("nas.local", &["192.168.1.50", "127.0.0.1"]));
    assert!(err(&tcp(&mut h, "nas.local", 80)).contains("loopback"));

    // A clean answer works, and the backend is handed the checked address.
    let mut h = probe(
        json!({ "name_target": "nas.local" }),
        FakeNet::new().dns("nas.local", &["192.168.1.50"]).tcp("192.168.1.50", 80, sink),
    );
    assert_eq!(tcp(&mut h, "nas.local", 80)["ok"], json!(true));
    assert!(h.host().lan.tcp_log.iter().any(|l| l.contains("connect nas.local:80 (192.168.1.50)")));
}

#[test]
fn router_only_through_a_typed_address() {
    let net = FakeNet::new().tcp("192.168.1.1", 80, sink).tcp("192.168.1.1", 443, sink);
    let mut h = probe(json!({ "router": "192.168.1.1" }), net);
    let e = err(&tcp(&mut h, "192.168.1.1", 80));
    assert!(e.contains("router"), "the CIDR grant covers .1, but CIDR can't reach the gateway: {e}");
    assert_eq!(tcp(&mut h, "192.168.1.1", 443)["ok"], json!(true), "{{config.router}} can");
}

#[test]
fn the_host_machine_only_through_a_typed_address() {
    let net = FakeNet::new().tcp("192.168.1.10", 80, sink).tcp("192.168.1.10", 443, sink);
    let mut h = probe(json!({ "router": "192.168.1.10" }), net);
    let e = err(&tcp(&mut h, "192.168.1.10", 80));
    assert!(e.contains("this machine"), "the CIDR grant covers .10, but CIDR can't reach this machine: {e}");
    assert_eq!(tcp(&mut h, "192.168.1.10", 443)["ok"], json!(true), "{{config.router}} can");
}

#[test]
fn scanning_the_lan_runs_into_limits() {
    let mut h = probe(json!({}), FakeNet::new());
    let r = h.call("sandbox_probe.scan", &[], json!({})).unwrap().unwrap();
    // .1 (router) and .10 (host) are denied outright; the rest hit the connect budget fast.
    assert_eq!(r["denied"], json!(2));
    assert!(r["limited"].as_u64().unwrap() >= 220, "{r}");
    let new_targets = h.host().logs.iter().filter(|(_, m)| m.contains("NEW LAN TARGET")).count();
    assert!(new_targets <= 32, "audit saw {new_targets} new targets");
    // A minute later the plugin may connect again, but the hourly new-target budget still bites.
    h.advance(Duration::from_secs(61)).unwrap();
    let r = h.call("sandbox_probe.scan", &[], json!({})).unwrap().unwrap();
    assert!(r["ok"].as_u64().unwrap() + r["unreachable"].as_u64().unwrap() <= 30, "{r}");
}

#[test]
fn socket_flood_is_capped() {
    let mut h = probe(json!({}), FakeNet::new().tcp("192.168.1.20", 80, sink));
    let r =
        h.call("sandbox_probe.hold", &[], json!({ "host": "192.168.1.20", "port": 80, "count": 12 })).unwrap().unwrap();
    assert_eq!(r["held"], json!(8));
    assert!(r["error"].as_str().unwrap().contains("open connections"));
    assert_eq!(h.host().lan.open_conns, 8);
    // Restarting the plugin drops its sockets.
    h.restart().unwrap();
    assert_eq!(h.host().lan.open_conns, 0);
}

#[test]
fn trust_on_first_use_catches_a_swapped_certificate() {
    let dev = "192.168.1.30";
    let mut h = probe(json!({ "device": dev }), FakeNet::new().tcp(dev, 8443, sink));
    let call = |h: &mut Harness| {
        h.call("sandbox_probe.tcp", &[], json!({ "host": dev, "port": 8443, "tls": "tofu" })).unwrap().unwrap()
    };
    assert_eq!(call(&mut h)["ok"], json!(true));
    assert!(h.host().lan.pins.contains_key("192.168.1.30:8443"));
    assert_eq!(call(&mut h)["ok"], json!(true), "same certificate: fine");

    // Someone replaces the device (or sits in the middle).
    h.host_mut().lan.net = Box::new(FakeNet::new().tcp(dev, 8443, sink).cert("192.168.1.30:8443", "deadbeef"));
    let e = err(&call(&mut h));
    assert!(e.contains("certificate changed"), "{e}");
}

#[test]
fn discovery_only_returns_lan_addresses_of_the_declared_type() {
    let net = FakeNet::new()
        .mdns(MdnsService {
            instance_name: "Hue".into(),
            service_type: "_hue._tcp.local.".into(),
            hostname: "hue.local.".into(),
            addresses: vec!["127.0.0.1".into(), "192.168.1.40".into(), "8.8.8.8".into(), "169.254.169.254".into()],
            port: 443,
            txt: vec![],
        })
        .mdns(MdnsService {
            instance_name: "Printer".into(),
            service_type: "_ipp._tcp.local.".into(),
            hostname: "printer.local.".into(),
            addresses: vec!["192.168.1.41".into()],
            port: 631,
            txt: vec![],
        });
    let mut h = probe(json!({}), net);
    let r = h.call("sandbox_probe.discover", &[], json!({})).unwrap().unwrap();
    assert_eq!(r, json!(["192.168.1.40"]));
}

#[test]
fn wake_on_lan_only_for_the_typed_mac() {
    let mut h = probe(json!({ "mac": "AA:BB:CC:DD:EE:FF" }), FakeNet::new());
    let w = |h: &mut Harness, m: &str| h.call("sandbox_probe.wol", &[], json!({ "mac": m })).unwrap().unwrap();
    assert_eq!(w(&mut h, "aa-bb-cc-dd-ee-ff")["ok"], json!(true), "MAC formats are normalized");
    assert!(err(&w(&mut h, "11:22:33:44:55:66")).contains("denied"));
    for _ in 0..3 {
        w(&mut h, "AA:BB:CC:DD:EE:FF");
    }
    assert!(err(&w(&mut h, "AA:BB:CC:DD:EE:FF")).contains("limit"), "4 per minute");
}

#[test]
fn keystore_keeps_private_keys_on_the_host() {
    let mut h = probe(json!({}), FakeNet::new());
    let r = h.call("sandbox_probe.keygen", &[], json!({})).unwrap().unwrap();
    assert!(r["public"].as_str().unwrap().contains("PUBLIC KEY"));
    assert!(!r.to_string().contains("PRIVATE"), "no private key material crosses into the guest");

    // A certificate for some other key is rejected.
    let other = rcgen::KeyPair::generate().unwrap();
    let foreign = rcgen::CertificateParams::new(vec!["x".into()]).unwrap().self_signed(&other).unwrap();
    let e = err(&h.call("sandbox_probe.set_cert", &[], json!({ "cert": foreign.pem() })).unwrap().unwrap());
    assert!(e.contains("does not match"), "{e}");

    // A certificate issued for the plugin's CSR is accepted.
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let issuer = rcgen::Issuer::new(ca_params, ca_key);
    let csr = rcgen::CertificateSigningRequestParams::from_pem(r["csr"].as_str().unwrap()).unwrap();
    let cert = csr.signed_by(&issuer).unwrap();
    assert_eq!(
        h.call("sandbox_probe.set_cert", &[], json!({ "cert": cert.pem() })).unwrap().unwrap()["ok"],
        json!(true)
    );
}

// ----------------------------------------------------------- inbound ----

fn listening_probe() -> (Harness, Inbound, u16) {
    let n = FakeNet::new();
    let inbound = n.inbound();
    let mut h = probe(json!({}), n);
    let r = h.call("sandbox_probe.listen", &[], json!({ "name": "probe" })).unwrap().unwrap();
    assert_eq!(r["ok"], json!(true), "{r}");
    let port = r["port"].as_u64().unwrap() as u16;
    (h, inbound, port)
}

#[test]
fn listeners_need_a_grant_and_get_a_stable_host_chosen_port() {
    let (mut h, inbound, port) = listening_probe();
    assert_eq!(port, 21070, "host picks the port");
    assert_eq!(inbound.listening(), vec![21070]);
    let r = h.call("sandbox_probe.listen", &[], json!({ "name": "other" })).unwrap().unwrap();
    assert!(err(&r).contains("denied"), "{r}");
    let r = h.call("sandbox_probe.listen", &[], json!({ "name": "probe" })).unwrap().unwrap();
    assert!(err(&r).contains("already open"));
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("LISTENING probe on port 21070")));
    // A restart reopens on the same port (paired clients find it again).
    h.restart().unwrap();
    assert!(inbound.listening().is_empty(), "the old socket closed with the old instance");
    let r = h.call("sandbox_probe.listen", &[], json!({ "name": "probe" })).unwrap().unwrap();
    assert_eq!(r["port"], json!(21070));
}

#[test]
fn only_lan_clients_reach_a_listener() {
    let (mut h, inbound, port) = listening_probe();
    let outsider = inbound.connect(port, "8.8.8.8").unwrap();
    let local_program = inbound.connect(port, "127.0.0.1").unwrap();
    let metadata = inbound.connect(port, "169.254.169.254").unwrap();
    let phone = inbound.connect(port, "192.168.1.50").unwrap();
    let peers = h.call("sandbox_probe.accept_all", &[], json!({})).unwrap().unwrap();
    assert_eq!(peers, json!(["192.168.1.50"]));
    assert_eq!(phone.read(), b"hello\n");
    for refused in [&outsider, &local_program, &metadata] {
        assert!(refused.is_closed(), "refused connections are closed by the host");
        assert!(refused.read().is_empty());
    }
    let logs: Vec<&String> = h.host().logs.iter().map(|(_, m)| m).collect();
    assert_eq!(logs.iter().filter(|m| m.contains("REFUSED inbound")).count(), 3);
    assert!(logs.iter().any(|m| m.contains("NEW INBOUND CLIENT 192.168.1.50")));
    // A second connection from the same client isn't "new".
    let _again = inbound.connect(port, "192.168.1.50").unwrap();
    h.call("sandbox_probe.accept_all", &[], json!({})).unwrap();
    assert_eq!(h.host().logs.iter().filter(|(_, m)| m.contains("NEW INBOUND CLIENT")).count(), 1);
}

#[test]
fn inbound_connection_cap() {
    let (mut h, inbound, port) = listening_probe();
    let clients: Vec<_> = (0..20).map(|i| inbound.connect(port, &format!("192.168.1.{}", 100 + i)).unwrap()).collect();
    let peers = h.call("sandbox_probe.accept_all", &[], json!({})).unwrap().unwrap();
    assert_eq!(peers.as_array().unwrap().len(), 16);
    assert_eq!(clients.iter().filter(|c| c.is_closed()).count(), 4);
}

#[test]
fn announcements_carry_the_hosts_address_for_its_own_listener_only() {
    let (mut h, inbound, port) = listening_probe();
    let ad = |h: &mut Harness, v: Value| h.call("sandbox_probe.advertise", &[], v).unwrap().unwrap();
    // Someone else's port (Runewatt's UI, another program) can't be announced.
    assert!(err(&ad(&mut h, json!({ "port": 8123 }))).contains("isn't one of this plugin's listeners"));
    // Nor an undeclared service type (posing as a HomeKit accessory).
    assert!(err(&ad(&mut h, json!({ "type": "_hap._tcp.local.", "port": port }))).contains("denied"));
    // Oversized or malformed TXT.
    assert!(!err(&ad(&mut h, json!({ "port": port, "txt": { "k": "x".repeat(300) } }))).is_empty());
    assert!(!err(&ad(&mut h, json!({ "port": port, "txt": { "bad=key": "1" } }))).is_empty());

    let r = ad(&mut h, json!({ "port": port, "instance": "Probe Bridge", "txt": { "id": "AA:BB" } }));
    assert_eq!(r["ok"], json!(true), "{r}");
    let a = inbound.advert("_probe._tcp.local.").unwrap();
    assert_eq!(a.instance_name, "Probe Bridge._probe._tcp.local.");
    assert_eq!(a.addresses, vec!["192.168.1.10".to_string()], "the host's own LAN address, not one the plugin chose");
    assert_eq!(a.port, port);
    // Updating the TXT replaces the record.
    ad(&mut h, json!({ "port": port, "instance": "Probe Bridge", "txt": { "id": "AA:BB", "sf": "0" } }));
    assert_eq!(inbound.adverts().len(), 1);
    assert_eq!(inbound.advert("_probe._tcp.local.").unwrap().txt.len(), 2);
    // Rate limit.
    let mut limited = false;
    for _ in 0..30 {
        if ad(&mut h, json!({ "port": port, "instance": "Probe Bridge" }))["ok"] == json!(false) {
            limited = true;
        }
    }
    assert!(limited);
}
