use runewatt_harness::*;
use std::sync::{Arc, Mutex};

fn accepted(topic: &str) -> Value {
    json!({"id":"message-id", "event":"message", "topic":topic})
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
    let net = FakeNet::new()
        .http("ntfy.sh", endpoint())
        .http("notify.example.com", endpoint())
        .http("ntfy.local", endpoint());
    (Harness::new("ntfy").config(config).net(net).build().unwrap(), requests)
}

#[test]
fn hosted_ntfy_uses_the_default_server_and_confirms_topic_without_sending_on_install() {
    let (mut h, requests) = harness(json!({"topic":"home_secret", "access_token":"tk_test"}), |r| {
        Resp::json(200, &accepted(r.json()["topic"].as_str().unwrap()))
    });
    h.init().unwrap();
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(
        h.call("ntfy.send", &[], json!({"title":"Kitchen 🔔", "message":"  Door open\nPlease check  ", "priority":4}))
            .unwrap(),
        Some(json!({"accepted":true}))
    );
    h.call("ntfy.send", &[], json!({"message":"Another", "topic":"other_secret"})).unwrap();
    let reqs = requests.lock().unwrap();
    assert!(reqs[0].is("POST", "/"));
    assert_eq!(reqs[0].header("Authorization"), Some("Bearer tk_test"));
    assert_eq!(
        reqs[0].json(),
        json!({"topic":"home_secret","title":"Kitchen 🔔","message":"  Door open\nPlease check  ","priority":4})
    );
    assert_eq!(reqs[1].json()["topic"], "other_secret");
}

#[test]
fn custom_internet_and_local_servers_work_and_reconfiguration_replaces_the_destination() {
    let (mut h, requests) =
        harness(json!({"topic":"home", "server":"https://notify.example.com"}), |_| Resp::json(200, &accepted("home")));
    h.init().unwrap();
    h.call("ntfy.send", &[], json!({"message":"Internet"})).unwrap();
    h.reconfigure(json!({"topic":"home", "server":"http://ntfy.local:8080", "local":true})).unwrap();
    h.call("ntfy.send", &[], json!({"message":"Local"})).unwrap();
    let reqs = requests.lock().unwrap();
    assert!(reqs[0].url.starts_with("https://notify.example.com/"));
    assert!(reqs[1].url.starts_with("http://ntfy.local:8080/"));
    assert!(reqs.iter().all(|r| r.header("Authorization").is_none()));
}

#[test]
fn ntfy_rejects_invalid_config_and_message_data_before_network_access() {
    for config in [
        json!({"topic":"home", "server":"http://ntfy.sh"}),
        json!({"topic":"home", "server":"https://user:pass@ntfy.sh"}),
        json!({"topic":"home", "server":"https://ntfy.sh/?auth=secret"}),
        json!({"topic":"home", "access_token":"bad\nheader"}),
    ] {
        let (mut h, requests) = harness(config, |_| panic!("invalid config sent a request"));
        h.init().unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
        assert!(h.call("ntfy.test_connection", &[], json!({})).is_err());
        assert!(requests.lock().unwrap().is_empty());
    }
    let (mut h, requests) = harness(json!({"topic":"home"}), |_| panic!("invalid message sent a request"));
    h.init().unwrap();
    for data in [
        json!({"message":""}),
        json!({"message":"💡".repeat(1025)}),
        json!({"message":"x","topic":"bad/topic"}),
        json!({"message":"x","priority":6}),
        json!({"message":"x","priority":1.5}),
        json!({"message":"x","attach":"https://example.com/file"}),
    ] {
        assert!(h.call("ntfy.send", &[], data).is_err());
    }
    assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn ntfy_errors_do_not_leak_remote_bodies_or_retry_and_unconfirmed_delivery_fails() {
    for status in [301, 401, 403, 404, 413, 429, 500] {
        let (mut h, requests) = harness(json!({"topic":"home", "access_token":"secret-token"}), move |_| {
            Resp::json(status, &json!({"error":"secret-token private-message"}))
        });
        h.init().unwrap();
        let error = h.call("ntfy.send", &[], json!({"message":"private-message"})).unwrap_err();
        assert!(error.contains(&status.to_string()), "{error}");
        assert!(!error.contains("secret-token") && !error.contains("private-message"));
        assert_eq!(requests.lock().unwrap().len(), 1);
    }
    for response in [
        json!({}),
        json!({"id":"x","event":"message","topic":"wrong"}),
        json!({"id":"x","event":"keepalive","topic":"home"}),
    ] {
        let (mut h, _) = harness(json!({"topic":"home"}), move |_| Resp::json(200, &response));
        h.init().unwrap();
        assert!(h.call("ntfy.send", &[], json!({"message":"x"})).unwrap_err().contains("unconfirmed"));
    }
}

#[test]
fn ntfy_respects_independent_internet_and_lan_permissions() {
    for (config, revoked) in [
        (json!({"topic":"home"}), "network:http"),
        (json!({"topic":"home","server":"http://ntfy.local:8080","local":true}), "lan:http:{config.server}"),
    ] {
        let mut h = Harness::new("ntfy").config(config).revoke(revoked).build().unwrap();
        h.init().unwrap();
        assert!(h.call("ntfy.send", &[], json!({"message":"x"})).unwrap_err().contains("permissions"));
    }
}

#[test]
fn production_host_resolves_default_and_changed_internet_servers() {
    let h = Hosted::new("ntfy").config(json!({"topic":"home"})).build().unwrap();
    // Hosted's HTTP stub answers plain text. Reaching it must fail as unconfirmed,
    // not as a permission failure; no external network is used.
    let error = h.call("ntfy.send", &[], json!({"message":"test"})).unwrap_err();
    assert!(error.contains("unreadable"), "default server: {error}; plugin status: {:?}", h.status());
    h.reconfigure(json!({"topic":"home", "server":"https://notify.example.com"})).unwrap();
    let error = h.call("ntfy.send", &[], json!({"message":"test"})).unwrap_err();
    assert!(error.contains("unreadable"), "changed server: {error}; plugin status: {:?}", h.status());
    let reqs = h.bridge().http_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].1.url, "https://ntfy.sh/");
    assert_eq!(reqs[1].1.url, "https://notify.example.com/");
}

#[test]
fn ntfy_setup_separates_health_from_explicit_delivery_and_honors_server_paths() {
    for config in [
        json!({"topic":"home","access_token":"tk_private"}),
        json!({"topic":"home","server":"https://notify.example.com/base","access_token":"tk_private"}),
        json!({"topic":"home","server":"http://ntfy.local:8080/base","local":true,"access_token":"tk_private"}),
    ] {
        let base = if config.get("server").is_some() { "/base/" } else { "/" };
        let (mut h, requests) = harness(config, |r| {
            if r.method == "GET" {
                Resp::json(200, &json!({"healthy":true}))
            } else {
                Resp::json(200, &accepted("home"))
            }
        });
        h.init().unwrap();
        let status = h.find("sensor", "connection");
        assert_eq!(h.state(&status).state, "installed");
        assert!(requests.lock().unwrap().is_empty());
        h.call("ntfy.test_connection", &[], json!({})).unwrap();
        assert_eq!(h.state(&status).state, "connected");
        assert!(
            h.attr(&status, "error").as_str().unwrap().contains("Publishing permission and delivery are unchecked")
        );
        assert!(h.call("ntfy.test_delivery", &[], json!({"topic":"elsewhere"})).is_err());
        h.call("ntfy.test_delivery", &[], json!({})).unwrap();
        assert_eq!(h.state(&status).state, "connected");
        let r = requests.lock().unwrap();
        assert_eq!(r.len(), 2);
        assert!(r[0].is("GET", &format!("{base}v1/health")));
        assert!(r[0].header("Authorization").is_none());
        assert!(r[1].is("POST", base));
        assert_eq!(r[1].header("Authorization"), Some("Bearer tk_private"));
        assert_eq!(r[1].json()["message"], "Runewatt test notification.");
        assert_eq!(r[1].json()["topic"], "home");
    }
}

#[test]
fn ntfy_setup_failure_is_sanitized_not_retried_and_recovers() {
    for (status, body) in
        [(301, json!({})), (500, json!({"error":"tk_private"})), (200, json!({"healthy":false})), (200, json!({}))]
    {
        let fail = Arc::new(Mutex::new(true));
        let switch = fail.clone();
        let (mut h, requests) = harness(json!({"topic":"home","access_token":"tk_private"}), move |_| {
            if *switch.lock().unwrap() { Resp::json(status, &body) } else { Resp::json(200, &json!({"healthy":true})) }
        });
        h.init().unwrap();
        let error = h.call("ntfy.test_connection", &[], json!({})).unwrap_err();
        assert!(!error.contains("tk_private"));
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
        assert_eq!(requests.lock().unwrap().len(), 1);
        *fail.lock().unwrap() = false;
        h.call("ntfy.test_connection", &[], json!({})).unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    }
    let (mut h, requests) = harness(json!({"topic":"home","server":"http://ntfy.sh"}), |r| {
        assert!(r.is("GET", "/v1/health"));
        Resp::json(200, &json!({"healthy":true}))
    });
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    assert!(h.call("ntfy.test_delivery", &[], json!({})).is_err());
    assert!(requests.lock().unwrap().is_empty());
    h.reconfigure(json!({"topic":"home"})).unwrap();
    h.call("ntfy.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

#[test]
fn ntfy_setup_tests_preserve_independent_permissions() {
    for (config, revoked) in [
        (json!({"topic":"home"}), "network:http"),
        (json!({"topic":"home","server":"http://ntfy.local:8080","local":true}), "lan:http:{config.server}"),
    ] {
        let mut h = Harness::new("ntfy").config(config).revoke(revoked).build().unwrap();
        h.init().unwrap();
        assert!(h.call("ntfy.test_connection", &[], json!({})).unwrap_err().contains("permissions"));
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
        assert!(h.call("ntfy.test_delivery", &[], json!({})).unwrap_err().contains("permissions"));
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
    }
}
