//! A real Wasm component exercises `runewatt:websocket` through the SDK against the harness's
//! fake WebSocket server.
use runewatt_harness::websocket::{Accept, FakeWebSockets, Link, WsMsg, WsRequest};
use runewatt_harness::*;
use std::sync::{Arc, Mutex};

fn echo(seen: Arc<Mutex<Vec<WsRequest>>>) -> FakeWebSockets {
    FakeWebSockets::new(move |req| {
        seen.lock().unwrap().push(req.clone());
        Ok(Accept {
            protocol: req.protocols.first().cloned(),
            server: Box::new(|link: &Link, message| link.push(message)),
        })
    })
}
fn probe() -> (Harness, Arc<Mutex<Vec<WsRequest>>>) {
    let mut h = Harness::new("websocket-probe").config(json!({"account":"a"})).build().unwrap();
    let seen = Arc::new(Mutex::new(vec![]));
    h.host_mut().websockets = echo(seen.clone());
    h.init().unwrap();
    (h, seen)
}
fn call(h: &mut Harness, op: &str, args: Value) -> Value {
    h.call(&format!("websocket_probe.{op}"), &[], args).unwrap().unwrap()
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
const URL: &str = "wss://push.example.com/mqtt?X-Amz-Signature=abc";

#[test]
fn messages_flow_both_ways_with_subprotocol_and_headers() {
    let (mut h, seen) = probe();
    let opened = ok(&mut h, "connect", json!({"url": URL, "protocols": ["mqtt"], "headers": {"x-client": "probe"}}));
    assert_eq!(opened["protocol"], "mqtt");
    let req = seen.lock().unwrap()[0].clone();
    assert_eq!(req.url, URL, "path and query reach the server as given");
    assert_eq!(req.headers, vec![("x-client".to_string(), "probe".to_string())]);
    ok(&mut h, "send", json!({"id": 0, "text": "hello"}));
    ok(&mut h, "send", json!({"id": 0, "size": 3}));
    let got = ok(&mut h, "drain", json!({"id": 0}));
    assert_eq!(got, json!([{"text":"hello"}, {"binary":[0xa5, 0xa5, 0xa5]}]));
    assert_eq!(ok(&mut h, "receive", json!({"id": 0}))["event"], Value::Null);
    let link = h.host().websockets.links[0].clone();
    assert_eq!(link.received(), vec![WsMsg::Text("hello".into()), WsMsg::Binary(vec![0xa5; 3])]);
    ok(&mut h, "close", json!({"id": 0, "code": 4000, "reason": "bye"}));
    assert_eq!(link.close_code(), Some(4000));
    assert!(!link.is_open());
}

#[test]
fn destinations_and_headers_are_checked_before_the_server_sees_them() {
    let (mut h, seen) = probe();
    for args in [
        json!({"url": "wss://evil.example.net/"}),
        json!({"url": "ws://push.example.com/"}),
        json!({"url": "https://push.example.com/"}),
        json!({"url": "wss://user:pw@push.example.com/"}),
        json!({"url": URL, "headers": {"Sec-WebSocket-Key": "x"}}),
        json!({"url": URL, "headers": {"Host": "evil.example.net"}}),
        json!({"url": URL, "headers": {"x-bad": "a\r\nb"}}),
        json!({"url": URL, "protocols": ["two words"]}),
    ] {
        fail(&mut h, "connect", args);
    }
    assert!(seen.lock().unwrap().is_empty());
    assert!(h.host().websockets.links.is_empty());
}

#[test]
fn needs_the_network_grant() {
    let mut h = Harness::new("websocket-probe").revoke("network:http").build().unwrap();
    h.host_mut().websockets = echo(Arc::default());
    h.init().unwrap();
    assert!(fail(&mut h, "connect", json!({"url": URL})).contains("network:http"));
}

#[test]
fn limits_sockets_messages_and_the_receive_queue() {
    let (mut h, _) = probe();
    for _ in 0..4 {
        ok(&mut h, "connect", json!({"url": URL}));
    }
    assert!(fail(&mut h, "connect", json!({"url": URL})).contains("at most 4"));
    ok(&mut h, "drop", json!({"id": 3}));
    ok(&mut h, "connect", json!({"url": URL}));
    assert!(fail(&mut h, "send", json!({"id": 0, "size": (1 << 20) + 1})).contains("at most"));
    ok(&mut h, "send", json!({"id": 0, "size": 1 << 20}));
    // A plugin that stops reading loses the connection, not host memory.
    let link = h.host().websockets.links[1].clone();
    for _ in 0..300 {
        link.push(WsMsg::Text("x".into()));
    }
    assert_eq!(link.close_code(), Some(1008));
    let events = ok(&mut h, "drain", json!({"id": 1}));
    let events = events.as_array().unwrap();
    assert_eq!(events.len(), 64, "drain stops at its maximum");
    let mut all = events.clone();
    while all.last().is_some_and(|e| e.get("closed").is_none()) {
        all.extend(ok(&mut h, "drain", json!({"id": 1})).as_array().unwrap().clone());
    }
    assert_eq!(all.last().unwrap()["closed"], 1008);
    assert!(fail(&mut h, "receive", json!({"id": 1})).contains("closed"));
}

#[test]
fn server_close_is_the_last_event() {
    let (mut h, _) = probe();
    ok(&mut h, "connect", json!({"url": URL}));
    let link = h.host().websockets.links[0].clone();
    link.push(WsMsg::Text("last".into()));
    link.close(1001, "going away");
    let events = ok(&mut h, "drain", json!({"id": 0}));
    assert_eq!(events, json!([{"text":"last"}, {"closed":1001, "reason":"going away"}]));
    fail(&mut h, "send", json!({"id": 0, "text": "late"}));
}

#[test]
fn restart_reconfigure_and_shutdown_close_every_socket() {
    let (mut h, _) = probe();
    ok(&mut h, "connect", json!({"url": URL}));
    ok(&mut h, "connect", json!({"url": URL}));
    h.reconfigure(json!({"account":"b"})).unwrap();
    assert_eq!(h.host().websockets.open_count(), 0);
    ok(&mut h, "connect", json!({"url": URL}));
    h.restart().unwrap();
    assert_eq!(h.host().websockets.open_count(), 0);
    assert_eq!(h.host().websockets.links.len(), 3, "the fake server survives a restart");
    ok(&mut h, "connect", json!({"url": URL}));
    assert_eq!(h.host().websockets.open_count(), 1);
    h.shutdown();
    assert_eq!(h.host().websockets.open_count(), 0);
}
