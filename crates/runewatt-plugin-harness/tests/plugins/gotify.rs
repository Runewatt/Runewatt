use runewatt_harness::*;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "AqT.secret-tok_1";

fn stored() -> Value {
    json!({"id":42, "appid":3, "message":"m", "title":"t", "priority":5, "date":"2026-12-14T10:00:00Z"})
}

fn harness(config: Value, reply: impl FnMut(&Req) -> Resp + Send + 'static) -> (Harness, Arc<Mutex<Vec<Req>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let reply = Arc::new(Mutex::new(reply));
    let endpoint = || {
        let requests = requests.clone();
        let reply = reply.clone();
        move |req: &Req| {
            requests.lock().unwrap().push(req.clone());
            reply.lock().unwrap()(req)
        }
    };
    let net = FakeNet::new().http("push.example.com", endpoint()).http("gotify.local", endpoint());
    (Harness::new("gotify").config(config).net(net).build().unwrap(), requests)
}

fn internet() -> Value {
    json!({"server":"https://push.example.com", "app_token":TOKEN})
}

#[test]
fn gotify_sends_with_the_token_in_a_header_and_confirms_the_stored_message() {
    let (mut h, requests) = harness(internet(), |_| Resp::json(200, &stored()));
    h.init().unwrap();
    assert!(requests.lock().unwrap().is_empty(), "installing sends nothing");
    assert_eq!(
        h.call("gotify.send", &[], json!({"title":"Kitchen 🔔", "message":"Door open\nPlease check", "priority":8}))
            .unwrap(),
        Some(json!({"accepted":true}))
    );
    h.call("gotify.send", &[], json!({"message":"Plain"})).unwrap();
    let reqs = requests.lock().unwrap();
    assert!(reqs[0].is("POST", "/message"));
    assert_eq!(reqs[0].header("X-Gotify-Key"), Some(TOKEN));
    assert!(!reqs[0].url.contains(TOKEN), "the token never goes in the URL");
    assert_eq!(reqs[0].json(), json!({"title":"Kitchen 🔔","message":"Door open\nPlease check","priority":8}));
    // Without a priority the server's application default applies.
    assert_eq!(reqs[1].json(), json!({"message":"Plain"}));
}

#[test]
fn local_servers_and_base_paths_work_and_reconfiguration_replaces_the_destination() {
    let (mut h, requests) = harness(json!({"server":"https://push.example.com/gotify/", "app_token":TOKEN}), |_| {
        Resp::json(200, &stored())
    });
    h.init().unwrap();
    h.call("gotify.send", &[], json!({"message":"Internet"})).unwrap();
    h.reconfigure(json!({"server":"http://gotify.local:8080", "local":true, "app_token":TOKEN})).unwrap();
    h.call("gotify.send", &[], json!({"message":"Local"})).unwrap();
    let reqs = requests.lock().unwrap();
    assert_eq!(reqs[0].url, "https://push.example.com/gotify/message");
    assert_eq!(reqs[1].url, "http://gotify.local:8080/message");
}

#[test]
fn gotify_rejects_invalid_config_and_message_data_before_network_access() {
    for config in [
        json!({"server":"http://push.example.com", "app_token":TOKEN}),
        json!({"server":"https://user:pass@push.example.com", "app_token":TOKEN}),
        json!({"server":"https://push.example.com/?token=x", "app_token":TOKEN}),
        json!({"server":"https://push.example.com", "app_token":"bad\nheader"}),
    ] {
        let (mut h, requests) = harness(config, |_| panic!("invalid config sent a request"));
        h.init().unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
        assert!(h.call("gotify.test_connection", &[], json!({})).is_err());
        assert!(h.call("gotify.send", &[], json!({"message":"x"})).is_err());
        assert!(requests.lock().unwrap().is_empty());
    }
    // A missing setting never reaches the plugin: the host turns the settings down first.
    for (config, field) in
        [(json!({"app_token":TOKEN}), "server"), (json!({"server":"https://push.example.com"}), "app_token")]
    {
        let missing = Harness::new("gotify").config(config).net(FakeNet::new()).build();
        assert!(missing.is_err_and(|e| e.to_string().contains(&format!("\"{field}\" is a required property"))));
    }
    let (mut h, requests) = harness(internet(), |_| panic!("invalid message sent a request"));
    h.init().unwrap();
    for data in [
        json!({"message":""}),
        json!({"message":"💡".repeat(1025)}),
        json!({"message":"x","priority":11}),
        json!({"message":"x","priority":-1}),
        json!({"message":"x","priority":1.5}),
        json!({"message":"x","extras":{"client::notification":{"click":{"url":"https://example.com"}}}}),
        json!({"message":"x","app_token":"other"}),
    ] {
        assert!(h.call("gotify.send", &[], data).is_err());
    }
    assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn gotify_errors_do_not_leak_remote_bodies_or_retry_and_unconfirmed_delivery_fails() {
    for status in [301, 400, 401, 403, 404, 429, 500] {
        let (mut h, requests) = harness(internet(), move |_| {
            Resp::json(status, &json!({"error":"x","errorDescription":"AqT.secret-tok_1 private-message"}))
        });
        h.init().unwrap();
        let error = h.call("gotify.send", &[], json!({"message":"private-message"})).unwrap_err();
        assert!(error.contains(&status.to_string()), "{error}");
        assert!(!error.contains(TOKEN) && !error.contains("private-message"), "{error}");
        assert_eq!(requests.lock().unwrap().len(), 1);
    }
    for response in [json!({}), json!({"id":0}), json!({"id":"42"})] {
        let (mut h, _) = harness(internet(), move |_| Resp::json(200, &response));
        h.init().unwrap();
        assert!(h.call("gotify.send", &[], json!({"message":"x"})).unwrap_err().contains("unconfirmed"));
    }
}

#[test]
fn gotify_setup_separates_health_from_explicit_delivery() {
    let (mut h, requests) = harness(internet(), |r| {
        if r.method == "GET" {
            Resp::json(200, &json!({"health":"green","database":"green"}))
        } else {
            Resp::json(200, &stored())
        }
    });
    h.init().unwrap();
    let status = h.find("sensor", "connection");
    assert_eq!(h.state(&status).state, "installed");
    h.call("gotify.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&status).state, "connected");
    assert!(h.attr(&status, "error").as_str().unwrap().contains("token is unchecked"));
    assert!(h.call("gotify.test_delivery", &[], json!({"message":"other"})).is_err());
    h.call("gotify.test_delivery", &[], json!({})).unwrap();
    assert_eq!(h.state(&status).state, "connected");
    let r = requests.lock().unwrap();
    assert_eq!(r.len(), 2);
    assert!(r[0].is("GET", "/health"));
    assert!(r[0].header("X-Gotify-Key").is_none(), "the health check is public; no token is sent");
    assert!(r[1].is("POST", "/message"));
    assert_eq!(r[1].json()["message"], "Runewatt test notification.");
}

#[test]
fn gotify_setup_reports_unhealthy_servers_and_refused_tokens() {
    let (mut h, _) = harness(internet(), |_| Resp::json(500, &json!({"health":"green","database":"red"})));
    h.init().unwrap();
    let error = h.call("gotify.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("database red"), "{error}");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");

    let (mut h, _) = harness(internet(), |_| Resp::json(401, &json!({"error":"Unauthorized"})));
    h.init().unwrap();
    let error = h.call("gotify.test_delivery", &[], json!({})).unwrap_err();
    assert!(error.contains("client") && !error.contains(TOKEN), "{error}");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
}

#[test]
fn gotify_respects_independent_internet_and_lan_permissions() {
    for (config, revoked) in [
        (internet(), "network:http"),
        (json!({"server":"http://gotify.local:8080","local":true,"app_token":TOKEN}), "lan:http:{config.server}"),
    ] {
        let mut h = Harness::new("gotify").config(config).revoke(revoked).build().unwrap();
        h.init().unwrap();
        assert!(h.call("gotify.send", &[], json!({"message":"x"})).unwrap_err().contains("permissions"));
    }
}
