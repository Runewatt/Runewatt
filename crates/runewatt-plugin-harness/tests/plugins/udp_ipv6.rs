//! A real Wasm component exercises the additive scoped UDP contract.
use runewatt_harness::runewatt_lan::{ScopedMdnsService, Udp6Endpoint};
use runewatt_harness::*;
use std::time::Duration;

const GRANT: &str = "lan:udp:{config.hosts}:5540";
const DISCOVERED: &str = "lan:udp:{discovered}:{discovered}";
fn builder(net: FakeNet) -> Builder {
    Harness::new("udp-ipv6-probe").config(json!({"hosts":["fe80::1234%12", "fd12::1234"]})).net(net)
}
fn probe(net: FakeNet) -> Harness {
    let mut h = builder(net).build().unwrap();
    h.init().unwrap();
    h
}
fn call(h: &mut Harness, op: &str, args: Value) -> Value {
    h.call(&format!("udp_ipv6_probe.{op}"), &[], args).unwrap().unwrap()
}
fn ok(h: &mut Harness, op: &str, args: Value) -> Value {
    let v = call(h, op, args);
    assert_eq!(v["ok"], true, "{op}: {v}");
    v["value"].clone()
}
fn fail(h: &mut Harness, op: &str, args: Value) -> String {
    let v = call(h, op, args);
    assert_eq!(v["ok"], false, "{op}: {v}");
    v["error"].as_str().unwrap().into()
}
fn endpoint(address: &str, port: u16, scope_id: u32) -> Udp6Endpoint {
    Udp6Endpoint { address: address.into(), port, scope_id }
}

#[test]
fn scoped_roundtrip_preserves_full_receive_datagram_and_send_ceiling() {
    let net = FakeNet::new().udp6("fe80::1234", 5540, 12, |bytes| {
        assert_eq!(bytes, vec![0xa5; 1232]);
        vec![vec![0x5a; 2048]]
    });
    let fake = net.udp6_handle();
    let mut h = probe(net);
    let socket = ok(&mut h, "open", json!({}));
    assert!(socket["port"].as_u64().unwrap() >= 1024);
    ok(&mut h, "send", json!({"size":1232}));
    let got = ok(&mut h, "receive", json!({}));
    assert_eq!(got["datagram"]["address"], "fe80::1234");
    assert_eq!(got["datagram"]["scope"], 12);
    assert_eq!(got["datagram"]["port"], 5540);
    assert_eq!(got["datagram"]["data"], json!(vec![0x5a; 2048]));
    fail(&mut h, "send", json!({"size":1233}));
    assert_eq!(fake.sent().len(), 1, "oversized request never reached backend");
    assert_eq!(fake.sent()[0].source, endpoint("fe80::1234", 5540, 12));
}

#[test]
fn send_requires_exact_scope_address_and_port_and_rejects_non_unicast() {
    let net = FakeNet::new().udp6("fe80::1234", 5540, 12, |_| vec![]).udp6("fd12::1234", 5540, 0, |_| vec![]);
    let fake = net.udp6_handle();
    let mut h = probe(net);
    ok(&mut h, "open", json!({}));
    for args in [
        json!({"scope":13}),
        json!({"scope":0}),
        json!({"port":5541}),
        json!({"address":"fe80::5678"}),
        json!({"address":"::1"}),
        json!({"address":"::"}),
        json!({"address":"ff02::1"}),
        json!({"address":"::ffff:192.168.1.8"}),
        json!({"address":"192.168.1.8"}),
        json!({"address":"fe80::1234%12"}),
    ] {
        fail(&mut h, "send", args);
    }
    assert!(fake.sent().is_empty());
    ok(&mut h, "send", json!({}));
    ok(&mut h, "send", json!({"address":"fd12::1234","scope":0}));
    assert_eq!(fake.sent().len(), 2);
}

#[test]
fn receive_only_admits_contacted_scoped_peer_and_port() {
    let net = FakeNet::new().udp6("fe80::1234", 5540, 12, |_| vec![]);
    let fake = net.udp6_handle();
    let mut h = probe(net);
    let port = ok(&mut h, "open", json!({}))["port"].as_u64().unwrap() as u16;
    fake.inject(port, endpoint("fe80::1234", 5540, 12), b"unsolicited");
    assert!(ok(&mut h, "receive", json!({}))["datagram"].is_null());
    ok(&mut h, "send", json!({}));
    for source in [endpoint("fe80::1234", 5540, 13), endpoint("fe80::1234", 5541, 12), endpoint("fe80::5678", 5540, 12)]
    {
        fake.inject(port, source, b"spoof");
    }
    fake.inject(port, endpoint("fe80::1234", 5540, 12), b"valid");
    let mut received = None;
    for _ in 0..4 {
        let got = ok(&mut h, "receive", json!({}));
        if !got["datagram"].is_null() {
            received = Some(got["datagram"].clone());
            break;
        }
    }
    assert_eq!(received.unwrap()["data"], json!(b"valid".to_vec()));
}

#[test]
fn oversized_receive_fails_without_truncation_and_queue_recovers() {
    let net = FakeNet::new().udp6("fe80::1234", 5540, 12, |_| vec![]);
    let fake = net.udp6_handle();
    let mut h = probe(net);
    let port = ok(&mut h, "open", json!({}))["port"].as_u64().unwrap() as u16;
    ok(&mut h, "send", json!({}));
    for (size, max) in [(2049, 2048), (100, 99)] {
        fake.inject(port, endpoint("fe80::1234", 5540, 12), &vec![7; size]);
        fail(&mut h, "receive", json!({"max":max}));
    }
    for args in [json!({"max":0}), json!({"max":2049}), json!({"timeout":101})] {
        fail(&mut h, "receive", args);
    }
    fake.inject(port, endpoint("fe80::1234", 5540, 12), b"next");
    assert_eq!(ok(&mut h, "receive", json!({"max":4,"timeout":100}))["datagram"]["data"], json!(b"next".to_vec()));
}

#[test]
fn socket_budget_is_shared_with_both_previous_versions_and_drop_releases_it() {
    let mut h = probe(FakeNet::new());
    ok(&mut h, "open", json!({}));
    ok(&mut h, "ipv4", json!({}));
    ok(&mut h, "receiver", json!({}));
    ok(&mut h, "open", json!({}));
    fail(&mut h, "open", json!({}));
    fail(&mut h, "ipv4", json!({}));
    ok(&mut h, "drop", json!({"id":0}));
    fail(&mut h, "port", json!({"id":0}));
    ok(&mut h, "open", json!({}));
    h.restart().unwrap();
    ok(&mut h, "open", json!({}));
    ok(&mut h, "open", json!({}));
    ok(&mut h, "open", json!({}));
    ok(&mut h, "open", json!({}));
    fail(&mut h, "open", json!({}));
}

#[test]
fn fixed_port_requires_bind_grant_and_reserved_ports_stay_blocked() {
    let mut h = probe(FakeNet::new());
    assert_eq!(ok(&mut h, "open", json!({"port":5541}))["port"], 5541);
    fail(&mut h, "open", json!({"port":5541}));
    for port in [80, 1900, 5353, 5542] {
        fail(&mut h, "open", json!({"port":port}));
    }
    let mut denied = builder(FakeNet::new()).revoke("lan:udp-bind:5541").build().unwrap();
    denied.init().unwrap();
    fail(&mut denied, "open", json!({"port":5541}));
    ok(&mut denied, "open", json!({}));
}

#[test]
fn denied_grant_cannot_send_and_revoked_live_grant_cannot_receive() {
    let net = FakeNet::new().udp6("fe80::1234", 5540, 12, |_| vec![]);
    let fake = net.udp6_handle();
    let denied_net = FakeNet::new().udp6("fe80::1234", 5540, 12, |_| vec![]);
    let denied_fake = denied_net.udp6_handle();
    let mut denied = builder(denied_net).revoke(GRANT).revoke(DISCOVERED).build().unwrap();
    denied.init().unwrap();
    // Multicast permission does not permit opening an IPv6 unicast socket.
    fail(&mut denied, "open", json!({}));
    assert!(denied_fake.sent().is_empty());
    let mut h = probe(net);
    let port = ok(&mut h, "open", json!({}))["port"].as_u64().unwrap() as u16;
    ok(&mut h, "send", json!({}));
    let saved_caps = h.host().lan.cfg.caps.clone();
    h.host_mut().lan.cfg.caps.clear();
    fake.inject(port, endpoint("fe80::1234", 5540, 12), b"old permission");
    fail(&mut h, "receive", json!({}));
    fail(&mut h, "port", json!({}));
    fail(&mut h, "send", json!({}));
    h.host_mut().lan.cfg.caps = saved_caps;
    fail(&mut h, "receive", json!({}));
    fail(&mut h, "send", json!({}));
    ok(&mut h, "open", json!({}));
    ok(&mut h, "send", json!({"id":1}));
}

#[test]
fn restart_does_not_inherit_previous_sockets_peer_authorization_or_datagrams() {
    let net = FakeNet::new().udp6("fe80::1234", 5540, 12, |_| vec![]);
    let fake = net.udp6_handle();
    let mut h = probe(net);
    let old = ok(&mut h, "open", json!({"port":5541}))["port"].as_u64().unwrap() as u16;
    ok(&mut h, "send", json!({}));
    fake.inject(old, endpoint("fe80::1234", 5540, 12), b"stale");
    h.restart().unwrap();
    fail(&mut h, "port", json!({}));
    ok(&mut h, "open", json!({"port":5541}));
    assert!(ok(&mut h, "receive", json!({}))["datagram"].is_null());
}

#[test]
fn configuration_change_invalidates_old_socket_and_new_socket_requires_new_scope() {
    let net = FakeNet::new().udp6("fe80::1234", 5540, 12, |_| vec![]).udp6("fe80::1234", 5540, 13, |_| vec![]);
    let fake = net.udp6_handle();
    let mut h = probe(net);
    let port = ok(&mut h, "open", json!({}))["port"].as_u64().unwrap() as u16;
    ok(&mut h, "send", json!({}));
    h.host_mut().lan.cfg.config = json!({"hosts":["fe80::1234%13"]});
    fake.inject(port, endpoint("fe80::1234", 5540, 12), b"before change");
    fail(&mut h, "receive", json!({}));
    fail(&mut h, "send", json!({}));
    fail(&mut h, "port", json!({}));
    ok(&mut h, "open", json!({}));
    fail(&mut h, "send", json!({"id":1,"scope":12}));
    ok(&mut h, "send", json!({"id":1,"scope":13}));
    assert_eq!(fake.sent().len(), 2);
    assert_eq!(fake.sent()[1].source.scope_id, 13);
}

#[test]
fn scoped_discovery_returns_scopes_and_authorizes_only_that_interface_and_port() {
    let answer = ScopedMdnsService {
        instance_name: "A1B2._matterc._udp.local.".into(),
        service_type: "_matterc._udp.local.".into(),
        hostname: "device.local.".into(),
        endpoints: vec![endpoint("fe80::abcd", 5550, 7), endpoint("2001:4860::1", 5550, 0)],
        txt: vec![("D".into(), "3840".into())],
    };
    let net = FakeNet::new().mdns6(answer).udp6("fe80::abcd", 5550, 7, |b| vec![b.to_vec()]).udp6(
        "fe80::abcd",
        5550,
        8,
        |b| vec![b.to_vec()],
    );
    let fake = net.udp6_handle();
    let mut h = probe(net);
    ok(&mut h, "open", json!({}));
    fail(&mut h, "send", json!({"address":"fe80::abcd","port":5550,"scope":7}));
    let found = ok(&mut h, "browse", json!({}));
    assert_eq!(found[0]["endpoints"], json!([{"address":"fe80::abcd","port":5550,"scope":7}]), "{found}");
    assert_eq!(found[0]["txt"], json!([["D", "3840"]]));
    ok(&mut h, "send", json!({"address":"fe80::abcd","port":5550,"scope":7}));
    assert_eq!(ok(&mut h, "receive", json!({}))["datagram"]["scope"], 7);
    fail(&mut h, "send", json!({"address":"fe80::abcd","port":5550,"scope":8}));
    fail(&mut h, "send", json!({"address":"fe80::abcd","port":5551,"scope":7}));
    fail(&mut h, "browse", json!({"type":"_matter._tcp.local."}));
    assert_eq!(fake.sent().len(), 1);

    let mut denied = builder(FakeNet::new().mdns6(Default::default()))
        .revoke("lan:discover:mdns:_matterc._udp.local.")
        .build()
        .unwrap();
    denied.init().unwrap();
    assert!(fail(&mut denied, "browse", json!({})).contains("lan:discover:mdns"));
}

#[test]
fn an_inbox_task_echoes_across_timer_callbacks_within_its_budget() {
    let net = FakeNet::new().udp6("fe80::1234", 5540, 12, |_| vec![]);
    let fake = net.udp6_handle();
    let mut h = probe(net);
    let port = ok(&mut h, "open", json!({}))["port"].as_u64().unwrap() as u16;
    ok(&mut h, "send", json!({}));
    ok(&mut h, "serve", json!({"id":0,"packets":16,"per_pump":3}));
    let peer = endpoint("fe80::1234", 5540, 12);
    let served = |h: &mut Harness| ok(h, "served", json!({}));
    h.fire_timer("drive").unwrap();
    assert_eq!(served(&mut h)["echoed"], 0, "an idle task yields");
    for i in 0..5u8 {
        fake.inject(port, peer.clone(), &[i]);
    }
    h.fire_timer("drive").unwrap();
    let s = served(&mut h);
    assert_eq!((s["echoed"].as_u64(), s["queued"].as_u64()), (Some(3), Some(2)), "{s}");
    h.advance(Duration::from_millis(100)).unwrap();
    let s = served(&mut h);
    assert_eq!((s["echoed"].as_u64(), s["errors"].as_u64(), s["queued"].as_u64()), (Some(5), Some(0), Some(0)));
    let sent = fake.sent();
    let echoes: Vec<_> = sent[1..].iter().map(|d| (d.source.clone(), d.data.clone())).collect();
    assert_eq!(echoes, (0..5u8).map(|i| (peer.clone(), [b"ack:".as_slice(), &[i]].concat())).collect::<Vec<_>>());
}
