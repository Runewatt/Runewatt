use runewatt_harness::*;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "azGDORePK8gMaC0QOYAMyEEuzJnyUi";
const USER: &str = "uQiRzpo4DXghDmr9QzzfQu27cmVRsG";

fn config() -> Value {
    json!({"app_token":TOKEN, "user_key":USER})
}

fn harness(config: Value, reply: impl FnMut(&Req) -> Resp + Send + 'static) -> (Harness, Arc<Mutex<Vec<Req>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    let reply = Mutex::new(reply);
    let net = FakeNet::new().http("api.pushover.net", move |req: &Req| {
        log.lock().unwrap().push(req.clone());
        reply.lock().unwrap()(req)
    });
    (Harness::new("pushover").config(config).net(net).build().unwrap(), requests)
}

fn accepted(req: &Req) -> Resp {
    if req.path == "/1/users/validate.json" {
        return Resp::json(200, &json!({"status":1, "group":0, "devices":["iphone"], "request":"v"}));
    }
    match req.form("priority").as_deref() {
        Some("2") => Resp::json(200, &json!({"status":1, "request":"r", "receipt":"rLqVuqTRh62UzxtmqiaLzQmVcPgiCy"})),
        _ => Resp::json(200, &json!({"status":1, "request":"5042853c-402d-4a18-abcb-168734a801de"})),
    }
}

#[test]
fn pushover_sends_form_fields_with_the_saved_keys_and_nothing_on_install() {
    let (mut h, requests) = harness(config(), accepted);
    h.init().unwrap();
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(
        h.call("pushover.send", &[], json!({"title":"Basement", "message":"Water detected 💧", "priority":1, "sound":"siren", "device":"iphone", "url":"https://example.com/cam", "url_title":"Camera"})).unwrap(),
        Some(json!({"accepted":true}))
    );
    assert_eq!(
        h.call("pushover.send", &[], json!({"message":"Smoke alarm", "priority":2})).unwrap(),
        Some(json!({"accepted":true, "receipt":"rLqVuqTRh62UzxtmqiaLzQmVcPgiCy"}))
    );
    let reqs = requests.lock().unwrap();
    assert!(reqs[0].is("POST", "/1/messages.json"));
    assert_eq!(reqs[0].header("Content-Type"), Some("application/x-www-form-urlencoded"));
    for (k, v) in [
        ("token", TOKEN),
        ("user", USER),
        ("title", "Basement"),
        ("message", "Water detected 💧"),
        ("priority", "1"),
        ("sound", "siren"),
        ("device", "iphone"),
        ("url", "https://example.com/cam"),
        ("url_title", "Camera"),
    ] {
        assert_eq!(reqs[0].form(k).as_deref(), Some(v), "{k}");
    }
    assert!(reqs[0].url.starts_with("https://api.pushover.net/") && !reqs[0].url.contains(TOKEN));
    assert_eq!(reqs[1].form("retry").as_deref(), Some("60"));
    assert_eq!(reqs[1].form("expire").as_deref(), Some("3600"));
}

#[test]
fn pushover_refuses_bad_settings_and_fields_before_any_request() {
    for config in [
        json!({"app_token":"short", "user_key":USER}),
        json!({"app_token":TOKEN, "user_key":"uQiRzpo4DXghDmr9QzzfQu27cmV\nsG"}),
    ] {
        let (mut h, requests) = harness(config, |_| panic!("invalid settings sent a request"));
        h.init().unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
        assert!(h.call("pushover.test_connection", &[], json!({})).is_err());
        assert!(h.call("pushover.send", &[], json!({"message":"x"})).is_err());
        assert!(requests.lock().unwrap().is_empty());
    }
    // A missing key never reaches the plugin: the host turns the settings down first.
    let missing = Harness::new("pushover").config(json!({"app_token":TOKEN})).net(FakeNet::new()).build();
    assert!(missing.is_err_and(|e| e.to_string().contains("\"user_key\" is a required property")));
    let (mut h, requests) = harness(config(), |_| panic!("invalid message sent a request"));
    h.init().unwrap();
    for data in [
        json!({"message":""}),
        json!({"message":"x".repeat(1025)}),
        json!({"message":"x", "priority":3}),
        json!({"message":"x", "priority":2, "retry":10}),
        json!({"message":"x", "priority":2, "expire":20000}),
        json!({"message":"x", "retry":60}),
        json!({"message":"x", "sound":"a b"}),
        json!({"message":"x", "url":"file:///etc/passwd"}),
        json!({"message":"x", "token":"other"}),
    ] {
        assert!(h.call("pushover.send", &[], data.clone()).is_err(), "{data}");
    }
    // Entity targets are refused; the harness only passes on targets the plugin owns.
    let status = h.find("sensor", "connection");
    assert!(h.call("pushover.send", &[status.as_str()], json!({"message":"x"})).is_err());
    assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn pushover_errors_name_the_setting_without_echoing_secrets_or_retrying() {
    for (status, body, hint) in [
        (
            400,
            json!({"status":0, "token":"invalid", "errors":[format!("application token is invalid: {TOKEN}")]}),
            "API token",
        ),
        (
            400,
            json!({"status":0, "user":"invalid", "errors":[format!("user key {USER} is invalid")]}),
            "user or group key",
        ),
        (429, json!({"status":0, "errors":["over limit"]}), "monthly"),
        (500, json!({"errors":[TOKEN]}), "HTTP 500"),
    ] {
        let (mut h, requests) = harness(config(), move |_| Resp::json(status, &body));
        h.init().unwrap();
        let error = h.call("pushover.send", &[], json!({"message":"private-message"})).unwrap_err();
        assert!(error.contains(hint), "{error}");
        assert!(!error.contains(TOKEN) && !error.contains(USER) && !error.contains("private-message"), "{error}");
        assert_eq!(requests.lock().unwrap().len(), 1);
    }
    let (mut h, _) = harness(config(), |_| Resp::json(200, &json!({"status":0})));
    h.init().unwrap();
    assert!(h.call("pushover.send", &[], json!({"message":"x"})).unwrap_err().contains("unconfirmed"));
}

#[test]
fn pushover_setup_checks_keys_without_sending_and_reports_states() {
    let fail = Arc::new(Mutex::new(true));
    let switch = fail.clone();
    let (mut h, requests) = harness(config(), move |r| {
        if *switch.lock().unwrap() { Resp::json(400, &json!({"status":0, "user":"invalid"})) } else { accepted(r) }
    });
    h.init().unwrap();
    let status = h.find("sensor", "connection");
    assert_eq!(h.state(&status).state, "installed");
    assert!(h.call("pushover.test_connection", &[], json!({})).is_err());
    assert_eq!(h.state(&status).state, "needs_setup");
    *fail.lock().unwrap() = false;
    h.call("pushover.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&status).state, "connected");
    assert!(h.attr(&status, "error").as_str().unwrap().contains("1 active device"));
    assert!(h.call("pushover.test_delivery", &[], json!({"message":"other"})).is_err());
    h.call("pushover.test_delivery", &[], json!({})).unwrap();
    let reqs = requests.lock().unwrap();
    assert_eq!(reqs.len(), 3);
    assert!(reqs[1].is("POST", "/1/users/validate.json"));
    assert_eq!(reqs[1].form("message"), None);
    assert!(reqs[2].is("POST", "/1/messages.json"));
    assert_eq!(reqs[2].form("message").as_deref(), Some("Runewatt test notification."));
}

#[test]
fn pushover_without_internet_permission_fails_with_a_hint() {
    let mut h = Harness::new("pushover").config(config()).revoke("network:http").build().unwrap();
    h.init().unwrap();
    assert!(h.call("pushover.send", &[], json!({"message":"x"})).unwrap_err().contains("permissions"));
}
