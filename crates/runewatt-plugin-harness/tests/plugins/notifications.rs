use runewatt_harness::*;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "123456:secret_token";
const WEBHOOK: &str = "https://discord.com/api/webhooks/123456/secret_token";

fn config(name: &str) -> Value {
    match name {
        "telegram" => json!({"bot_token":TOKEN, "chat_id":"-12345"}),
        "discord" => json!({"webhook_url":WEBHOOK}),
        "slack" => json!({"bot_token":"xoxb-secret_token", "channel_id":"C12345"}),
        "matrix" => json!({"access_token":"secret_token", "room_id":"!notify:example.org"}),
        _ => unreachable!(),
    }
}

fn accepted(name: &str) -> Value {
    match name {
        "telegram" => json!({"ok":true,"result":{"message_id":123}}),
        "discord" => json!({"id":"123456"}),
        "slack" => json!({"ok":true,"ts":"123456.123"}),
        "matrix" => json!({"event_id":"$123456"}),
        _ => unreachable!(),
    }
}

fn harness(
    name: &str,
    cfg: Value,
    handler: impl FnMut(&Req) -> Resp + Send + 'static,
) -> (Harness, Arc<Mutex<Vec<Req>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let handler = Arc::new(Mutex::new(handler));
    let endpoint = || {
        let captured = requests.clone();
        let handler = handler.clone();
        move |r: &Req| {
            captured.lock().unwrap().push(r.clone());
            handler.lock().unwrap()(r)
        }
    };
    let host = match name {
        "telegram" => "api.telegram.org",
        "discord" => "discord.com",
        "slack" => "slack.com",
        "matrix" => "matrix.org",
        _ => unreachable!(),
    };
    let mut net = FakeNet::new().http(host, endpoint());
    if name == "slack" {
        net = net.http("hooks.slack.com", endpoint());
    }
    if name == "matrix" {
        net = net.http("chat.example.com", endpoint()).http("matrix.local", endpoint());
    }
    let h = Harness::new(name).config(cfg).net(net).build().unwrap();
    (h, requests)
}

#[test]
fn telegram_sends_plain_text_and_can_override_the_chat() {
    let (mut h, requests) = harness("telegram", config("telegram"), |_| Resp::json(200, &accepted("telegram")));
    h.init().unwrap();
    assert!(h.core_only());
    assert!(requests.lock().unwrap().is_empty(), "install must not send a message");
    assert_eq!(
        h.call("telegram.send", &[], json!({"title":"Garage", "message":"Door is open <3"})).unwrap(),
        Some(json!({"accepted":true}))
    );
    h.call("telegram.send", &[], json!({"message":"Hello", "destination":"@my_channel"})).unwrap();
    let requests = requests.lock().unwrap();
    assert!(requests[0].is("POST", "/bot123456:secret_token/sendMessage"));
    assert_eq!(requests[0].json()["chat_id"], "-12345");
    assert_eq!(requests[0].json()["text"], "Garage\n\nDoor is open <3");
    assert!(requests[0].json().get("parse_mode").is_none());
    assert_eq!(requests[1].json()["chat_id"], "@my_channel");
}

#[test]
fn discord_waits_for_confirmation_and_suppresses_mentions() {
    let (mut h, requests) = harness("discord", config("discord"), |r| {
        assert_eq!(r.q("wait"), Some("true"));
        Resp::json(200, &accepted("discord"))
    });
    h.init().unwrap();
    assert!(requests.lock().unwrap().is_empty());
    h.call("discord.send", &[], json!({"message":"@everyone <@1234>"})).unwrap();
    let requests = requests.lock().unwrap();
    assert!(requests[0].is("POST", "/api/webhooks/123456/secret_token"));
    assert_eq!(requests[0].json()["allowed_mentions"], json!({"parse":[]}));
    assert_eq!(requests[0].json()["content"], "@everyone <@1234>");
}

fn discord_bot() -> Value {
    json!({"delivery_method":"bot", "bot_token":"discord_secret_token", "channel_id":"123456"})
}

fn slack_webhook() -> Value {
    json!({"delivery_method":"webhook", "webhook_url":"https://hooks.slack.com/services/T123/B123/secret_token"})
}

#[test]
fn discord_bot_uses_bot_auth_and_validates_destination_overrides() {
    let mut cfg = discord_bot();
    cfg["webhook_url"] = json!("unused-invalid-webhook");
    let (mut h, requests) = harness("discord", cfg, |r| {
        assert_eq!(r.header("authorization"), Some("Bot discord_secret_token"));
        assert_eq!(r.json()["allowed_mentions"], json!({"parse":[]}));
        Resp::json(200, &accepted("discord"))
    });
    h.init().unwrap();
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(
        h.call("discord.send", &[], json!({"title":"Garage","message":"@everyone Door open"})).unwrap(),
        Some(json!({"accepted":true}))
    );
    h.call("discord.send", &[], json!({"message":"Hi","destination":"987654"})).unwrap();
    for destination in ["0", "-1", "12/path", "18446744073709551616", "https://attacker.test"] {
        assert!(h.call("discord.send", &[], json!({"message":"Hi","destination":destination})).is_err());
    }
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].is("POST", "/api/v10/channels/123456/messages"));
    assert!(requests[1].is("POST", "/api/v10/channels/987654/messages"));
    assert_eq!(requests[0].json()["content"], "Garage\n\n@everyone Door open");
    assert!(requests[0].query.is_empty());
}

#[test]
fn slack_webhook_posts_to_its_fixed_channel_and_accepts_plain_ok() {
    let mut cfg = slack_webhook();
    cfg["bot_token"] = json!("unused-bot-secret");
    cfg["channel_id"] = json!("C-unused");
    let (mut h, requests) = harness("slack", cfg, |r| {
        assert_eq!(r.host, "hooks.slack.com");
        assert!(r.is("POST", "/services/T123/B123/secret_token"));
        assert_eq!(r.header("authorization"), None);
        assert!(r.json().get("channel").is_none());
        assert_eq!(r.json()["mrkdwn"], false);
        assert_eq!(r.json()["unfurl_links"], false);
        Resp::text(200, "ok\n")
    });
    h.init().unwrap();
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(h.call("slack.send", &[], json!({"message":"Door open"})).unwrap(), Some(json!({"accepted":true})));
    assert!(
        h.call("slack.send", &[], json!({"message":"Hi","destination":"C999"}))
            .unwrap_err()
            .contains("configured channel")
    );
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[test]
fn selected_delivery_method_requires_its_own_credentials_without_fallback() {
    for (name, cfg, missing) in [
        ("discord", json!({"delivery_method":"bot","webhook_url":WEBHOOK}), "bot_token"),
        ("discord", json!({"delivery_method":"bot","bot_token":"secret"}), "channel_id"),
        ("discord", json!({"delivery_method":"webhook","bot_token":"secret","channel_id":"123"}), "webhook_url"),
        ("slack", json!({"delivery_method":"webhook","bot_token":"secret","channel_id":"C123"}), "webhook_url"),
        (
            "slack",
            json!({"delivery_method":"bot","webhook_url":"https://hooks.slack.com/services/T/B/secret"}),
            "bot_token",
        ),
    ] {
        let (mut h, requests) = harness(name, cfg, |_| panic!("must not send"));
        assert!(setup_error(&mut h, name).contains(missing));
        assert!(requests.lock().unwrap().is_empty());
    }
}

#[test]
fn slack_webhook_urls_are_exact_and_do_not_echo_secrets() {
    for url in [
        "http://hooks.slack.com/services/T/B/secret",
        "https://hooks.slack.com.attacker.test/services/T/B/secret",
        "https://user:secret@hooks.slack.com/services/T/B/token",
        "https://hooks.slack.com/services/T/B/secret?query=1",
        "https://hooks.slack.com/services/T/B/secret/path",
        "https://hooks.slack.com/services/T//secret",
        "https://hooks.slack.com/services/T/B/secret#fragment",
    ] {
        let (mut h, _) =
            harness("slack", json!({"delivery_method":"webhook","webhook_url":url}), |_| panic!("must not send"));
        let error = setup_error(&mut h, "slack");
        assert!(!error.contains("secret"), "{error}");
    }
}

#[test]
fn new_delivery_methods_fail_safely_without_retries_or_false_acknowledgments() {
    for (name, cfg) in [("discord", discord_bot()), ("slack", slack_webhook())] {
        for (status, body) in [
            (401, "secret_token"),
            (403, "secret_token"),
            (429, "secret_token"),
            (500, "secret_token"),
            (200, "secret_token"),
            (200, "{}"),
            (204, "ok"),
        ] {
            let (mut h, requests) = harness(name, cfg.clone(), move |_| Resp::text(status, body));
            h.init().unwrap();
            let error = h.call(&format!("{name}.send"), &[], json!({"message":"private-message"})).unwrap_err();
            assert!(!error.contains("secret_token") && !error.contains("private-message"), "{error}");
            assert_eq!(requests.lock().unwrap().len(), 1);
        }
    }
}

#[test]
fn changing_delivery_method_reloads_the_selected_transport() {
    for name in ["discord", "slack"] {
        let (mut h, requests) = harness(name, config(name), move |r| {
            if r.host == "hooks.slack.com" { Resp::text(200, "ok") } else { Resp::json(200, &accepted(name)) }
        });
        h.init().unwrap();
        h.call(&format!("{name}.send"), &[], json!({"message":"Before"})).unwrap();
        h.reconfigure(if name == "discord" { discord_bot() } else { slack_webhook() }).unwrap();
        h.call(&format!("{name}.send"), &[], json!({"message":"After"})).unwrap();
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2, "config changes must not send test messages");
        if name == "discord" {
            assert_eq!(requests[1].header("authorization"), Some("Bot discord_secret_token"));
        } else {
            assert_eq!(requests[1].host, "hooks.slack.com");
        }
    }
}

#[test]
fn slack_uses_the_bot_and_reports_api_errors_even_with_http_200() {
    let (mut h, requests) = harness("slack", config("slack"), |r| {
        assert!(r.is("POST", "/api/chat.postMessage"));
        assert_eq!(r.header("authorization"), Some("Bearer xoxb-secret_token"));
        if r.json()["channel"] == "D12345" {
            Resp::json(200, &accepted("slack"))
        } else {
            Resp::json(200, &json!({"ok":false,"error":"not_in_channel"}))
        }
    });
    h.init().unwrap();
    let error = h.call("slack.send", &[], json!({"message":"Hi"})).unwrap_err();
    assert!(error.contains("invite the bot"), "{error}");
    h.call("slack.send", &[], json!({"message":"<@U12345>","destination":"D12345"})).unwrap();
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2, "no automatic retries");
    assert_eq!(requests[1].json()["mrkdwn"], false);
    assert_eq!(requests[1].json()["parse"], "none");
    assert_eq!(requests[1].json()["unfurl_links"], false);
}

#[test]
fn matrix_checks_encryption_and_uses_unique_transactions_across_restarts() {
    let (mut h, requests) = harness("matrix", config("matrix"), |r| {
        assert_eq!(r.header("authorization"), Some("Bearer secret_token"));
        if r.method == "GET" {
            Resp::json(404, &json!({"errcode":"M_NOT_FOUND"}))
        } else {
            Resp::json(200, &accepted("matrix"))
        }
    });
    h.init().unwrap();
    assert!(requests.lock().unwrap().is_empty());
    h.call("matrix.send", &[], json!({"message":"Door open"})).unwrap();
    h.restart().unwrap();
    h.call("matrix.send", &[], json!({"message":"Door closed"})).unwrap();
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(requests[0].path.ends_with("/state/m.room.encryption"));
    assert!(requests[1].path.contains("/%21notify%3Aexample.org/send/m.room.message/"));
    assert_eq!(requests[1].method, "PUT");
    assert_eq!(requests[1].json(), json!({"msgtype":"m.text","body":"Door open"}));
    assert_ne!(requests[1].path, requests[3].path);
}

#[test]
fn matrix_never_sends_to_encrypted_or_uncheckable_rooms() {
    for (status, body) in [
        (200, json!({"algorithm":"m.megolm.v1.aes-sha2"})),
        (403, json!({"errcode":"M_FORBIDDEN"})),
        (404, json!({"errcode":"M_UNKNOWN"})),
        (500, json!({})),
    ] {
        let (mut h, requests) = harness("matrix", config("matrix"), move |_| Resp::json(status, &body));
        h.init().unwrap();
        let error = h.call("matrix.send", &[], json!({"message":"private"})).unwrap_err();
        assert!(error.contains("no message was sent"), "{error}");
        assert!(requests.lock().unwrap().iter().all(|r| r.method == "GET"));
    }
}

#[test]
fn matrix_custom_homeservers_preserve_base_paths_and_change_only_with_settings() {
    let mut cfg = config("matrix");
    cfg["homeserver"] = json!("https://chat.example.com:8448/client/");
    let (mut h, requests) = harness("matrix", cfg.clone(), |r| {
        if r.method == "GET" {
            Resp::json(404, &json!({"errcode":"M_NOT_FOUND"}))
        } else {
            Resp::json(200, &accepted("matrix"))
        }
    });
    h.init().unwrap();
    assert!(requests.lock().unwrap().is_empty());
    h.call("matrix.send", &[], json!({"message":"Custom server"})).unwrap();
    h.call("matrix.send", &[], json!({"message":"Federated room", "destination":"!another:elsewhere.org"})).unwrap();
    cfg["homeserver"] = json!("http://matrix.local:8008/proxy/");
    cfg["local"] = json!(true);
    cfg["access_token"] = json!("replacement_token");
    h.reconfigure(cfg).unwrap();
    h.call("matrix.send", &[], json!({"message":"Local server"})).unwrap();
    let reqs = requests.lock().unwrap();
    assert_eq!(reqs.len(), 6);
    for req in &reqs[..4] {
        assert!(req.url.starts_with("https://chat.example.com:8448/client/_matrix/client/v3/rooms/"));
        assert_eq!(req.header("authorization"), Some("Bearer secret_token"));
    }
    assert!(reqs[2].path.contains("/%21another%3Aelsewhere.org/state/"));
    assert_eq!(reqs[3].json(), json!({"msgtype":"m.text","body":"Federated room"}));
    for req in &reqs[4..] {
        assert!(req.url.starts_with("http://matrix.local:8008/proxy/_matrix/client/v3/rooms/"));
        assert_eq!(req.header("authorization"), Some("Bearer replacement_token"));
    }
}

#[test]
fn matrix_invalid_homeserver_urls_fail_without_requests_or_credential_echoes() {
    for server in [
        "http://chat.example.com",
        "chat.example.com",
        "https://secret-user:secret-password@chat.example.com",
        "https://chat.example.com?access_token=secret-query",
        "https://chat.example.com#secret-fragment",
        "file:///private",
        "https://*.example.com",
        "https://chat.ex\nample.com",
        "",
    ] {
        let mut cfg = config("matrix");
        cfg["homeserver"] = json!(server);
        let (mut h, requests) = harness("matrix", cfg, |_| panic!("Invalid settings sent a request"));
        let error = h.init().unwrap_err();
        assert!(!error.contains("secret"), "{error}");
        assert!(requests.lock().unwrap().is_empty());
    }
}

#[test]
fn matrix_local_and_internet_permissions_are_independent_without_fallback() {
    for local in [false, true] {
        for deny_selected in [false, true] {
            let mut cfg = config("matrix");
            cfg["homeserver"] = json!(if local { "http://matrix.local:8008" } else { "https://chat.example.com" });
            cfg["local"] = json!(local);
            let requests = Arc::new(Mutex::new(Vec::new()));
            let captured = requests.clone();
            let net = FakeNet::new().http(if local { "matrix.local" } else { "chat.example.com" }, move |r: &Req| {
                captured.lock().unwrap().push(r.clone());
                if r.method == "GET" {
                    Resp::json(404, &json!({"errcode":"M_NOT_FOUND"}))
                } else {
                    Resp::json(200, &accepted("matrix"))
                }
            });
            let revoked = if local == deny_selected { "lan:http:{config.homeserver}" } else { "network:http" };
            let mut h = Harness::new("matrix").config(cfg).net(net).revoke(revoked).build().unwrap();
            h.init().unwrap();
            let result = h.call("matrix.send", &[], json!({"message":"private-message"}));
            if deny_selected {
                let error = result.unwrap_err();
                assert!(error.contains("plugin permissions"), "{error}");
                assert!(!error.contains("private-message") && !error.contains("secret_token"));
                assert!(requests.lock().unwrap().is_empty());
            } else {
                assert_eq!(result.unwrap(), Some(json!({"accepted":true})));
                assert_eq!(requests.lock().unwrap().len(), 2);
            }
        }
    }
}

#[test]
fn matrix_custom_servers_refuse_redirects_encryption_and_uncertain_state_without_sending() {
    for local in [false, true] {
        for status in [200, 301, 401, 403, 404, 429, 500] {
            let mut cfg = config("matrix");
            cfg["homeserver"] = json!(if local { "http://matrix.local:8008" } else { "https://chat.example.com" });
            cfg["local"] = json!(local);
            let (mut h, requests) = harness("matrix", cfg, move |_| {
                Resp::json(
                    status,
                    &json!({
                        "algorithm":"m.megolm.v1.aes-sha2", "errcode":"M_UNKNOWN", "error":"secret_token private-message"
                    }),
                )
            });
            h.init().unwrap();
            let error = h.call("matrix.send", &[], json!({"message":"private-message"})).unwrap_err();
            assert!(error.contains("no message was sent"), "{error}");
            assert!(!error.contains("private-message") && !error.contains("secret_token"));
            let reqs = requests.lock().unwrap();
            assert_eq!(reqs.len(), 1, "No redirects or retries");
            assert_eq!(reqs[0].method, "GET");
        }
    }
}

#[test]
fn invalid_inputs_fail_before_network_requests() {
    for name in ["telegram", "discord", "slack", "matrix"] {
        let (mut h, requests) = harness(name, config(name), |_| panic!("must not send"));
        h.init().unwrap();
        if name != "matrix" {
            assert!(h.core_only(), "{name} must not acquire LAN imports");
        }
        for data in [
            json!({"message":"   "}),
            json!({"message":"x".repeat(5000)}),
            json!({"message":"ok","title":4}),
            json!({"message":"ok","destination":"https://attacker.test"}),
            json!({"message":"ok","extra":true}),
        ] {
            assert!(h.call(&format!("{name}.send"), &[], data).is_err(), "{name}");
        }
        assert!(requests.lock().unwrap().is_empty());
    }
    for url in [
        "http://discord.com/api/webhooks/1/secret",
        "https://discord.com.attacker.test/api/webhooks/1/secret",
        "https://discord.com/api/webhooks/1/secret?other=1",
        "https://discord.com/api/webhooks/1/secret/path",
        "https://user:pass@discord.com/api/webhooks/1/secret",
    ] {
        let (mut h, requests) = harness("discord", json!({"webhook_url":url}), |_| panic!("must not send"));
        let error = setup_error(&mut h, "discord");
        assert!(!error.contains("secret"));
        assert!(requests.lock().unwrap().is_empty());
    }
}

#[test]
fn delivery_errors_do_not_echo_secrets_and_are_not_retried() {
    for name in ["telegram", "discord", "slack", "matrix"] {
        for status in [401, 403, 404, 429, 500] {
            let (mut h, requests) = harness(name, config(name), move |r| {
                if r.method == "GET" {
                    Resp::json(404, &json!({"errcode":"M_NOT_FOUND"}))
                } else {
                    Resp::text(status, "secret_token private-message")
                }
            });
            h.init().unwrap();
            let error = h.call(&format!("{name}.send"), &[], json!({"message":"private-message"})).unwrap_err();
            assert!(error.contains(&status.to_string()), "{name}: {error}");
            assert!(!error.contains("secret_token") && !error.contains("private-message"), "{error}");
            assert_eq!(requests.lock().unwrap().iter().filter(|r| r.method != "GET").count(), 1);
        }
    }
}

#[test]
fn revoked_network_access_fails_without_exposing_credential_urls() {
    for name in ["telegram", "discord", "slack", "matrix"] {
        let mut h = Harness::new(name).config(config(name)).revoke("network:http").build().unwrap();
        h.init().unwrap();
        let error = h.call(&format!("{name}.send"), &[], json!({"message":"private-message"})).unwrap_err();
        assert!(error.contains("plugin permissions"), "{error}");
        assert!(!error.contains("secret_token") && !error.contains("private-message"), "{error}");
    }
}

#[test]
fn missing_or_malformed_acknowledgments_are_not_success() {
    for name in ["telegram", "discord", "slack", "matrix"] {
        for body in ["not JSON secret_token", "{}", r#"{"ok":true}"#, r#"{"ok":false,"error":"secret_token"}"#] {
            let (mut h, _) = harness(name, config(name), move |r| {
                if r.method == "GET" {
                    Resp::json(404, &json!({"errcode":"M_NOT_FOUND"}))
                } else {
                    Resp::text(200, body)
                }
            });
            h.init().unwrap();
            let error = h.call(&format!("{name}.send"), &[], json!({"message":"Hi"})).unwrap_err();
            assert!(!error.contains("secret_token"), "{error}");
        }
    }
}

fn setup_error(h: &mut Harness, domain: &str) -> String {
    if let Err(error) = h.init() {
        return error;
    }
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    h.call(&format!("{domain}.test_connection"), &[], json!({})).unwrap_err()
}

fn probe_reply(name: &str, r: &Req) -> Resp {
    let body = match name {
        "telegram" if r.path.ends_with("/getMe") => json!({"ok":true,"result":{"id":123456,"is_bot":true}}),
        "telegram" => json!({"ok":true,"result":{"id":-12345,"type":"group"}}),
        "discord" if r.path.ends_with("/@me") => json!({"id":"999","bot":true}),
        "discord" if r.path.contains("/channels/") => json!({"id":"123456","type":0}),
        "discord" => json!({"id":"123456","type":1,"channel_id":"777","token":"must-not-leak"}),
        "slack" => json!({"ok":true,"bot_id":"B123","team_id":"T123","user_id":"U123"}),
        "matrix" if r.path.ends_with("/whoami") => json!({"user_id":"@notify:example.org"}),
        "matrix" if r.path.contains("/m.room.member/") => json!({"membership":"join"}),
        "matrix" => return Resp::json(404, &json!({"errcode":"M_NOT_FOUND"})),
        _ => unreachable!(),
    };
    Resp::json(200, &body)
}

#[test]
fn setup_probes_credentials_and_destinations_without_sending() {
    for (name, cfg) in [
        ("telegram", config("telegram")),
        ("discord", config("discord")),
        ("discord", discord_bot()),
        ("slack", config("slack")),
        ("matrix", config("matrix")),
    ] {
        let (mut h, requests) = harness(name, cfg, move |r| probe_reply(name, r));
        h.init().unwrap();
        let status = h.find("sensor", "connection");
        assert_eq!(h.state(&status).state, "installed");
        assert!(requests.lock().unwrap().is_empty());
        h.call(&format!("{name}.test_connection"), &[], json!({})).unwrap();
        assert_eq!(h.state(&status).state, "connected");
        assert!(!h.attr(&status, "error").to_string().contains("must-not-leak"));
        for r in requests.lock().unwrap().iter() {
            assert!(
                r.method == "GET" || (name == "slack" && r.is("POST", "/api/auth.test")),
                "{} {}",
                r.method,
                r.path
            );
            assert!(!r.path.contains("sendMessage") && !r.path.contains("postMessage") && !r.path.contains("/send/"));
        }
    }
}

#[test]
fn slack_webhook_stays_unverified_until_explicit_delivery() {
    let (mut h, requests) = harness("slack", slack_webhook(), |_| Resp::text(200, "ok"));
    h.init().unwrap();
    h.call("slack.test_connection", &[], json!({})).unwrap();
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "installed");
    h.call("slack.test_delivery", &[], json!({})).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    let r = requests.lock().unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].json()["text"], "Runewatt test notification.");
}

#[test]
fn explicit_delivery_uses_the_configured_destination_and_existing_safety_checks() {
    for name in ["telegram", "discord", "slack", "matrix"] {
        let (mut h, requests) = harness(name, config(name), move |r| {
            if r.path.ends_with("/m.room.encryption") {
                Resp::json(404, &json!({"errcode":"M_NOT_FOUND"}))
            } else {
                Resp::json(200, &accepted(name))
            }
        });
        h.init().unwrap();
        let service = format!("{name}.test_delivery");
        assert!(h.call(&service, &[], json!({"destination":"different"})).is_err());
        assert!(requests.lock().unwrap().is_empty());
        h.call(&service, &[], json!({})).unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
        let r = requests.lock().unwrap();
        let delivery = r.last().unwrap().json();
        let field = match name {
            "discord" => "content",
            "matrix" => "body",
            _ => "text",
        };
        assert_eq!(delivery[field], "Runewatt test notification.");
        if name == "discord" {
            assert_eq!(delivery["allowed_mentions"]["parse"], json!([]));
        }
    }
}

#[test]
fn failed_probes_are_sanitized_not_retried_and_recover_after_configuration() {
    for name in ["telegram", "discord", "slack", "matrix"] {
        let fail = Arc::new(Mutex::new(true));
        let switch = fail.clone();
        let (mut h, requests) = harness(name, config(name), move |r| {
            if *switch.lock().unwrap() {
                Resp::json(401, &json!({"error":"secret-token-private-message"}))
            } else {
                probe_reply(name, r)
            }
        });
        h.init().unwrap();
        let service = format!("{name}.test_connection");
        let error = h.call(&service, &[], json!({})).unwrap_err();
        assert!(!error.contains("secret-token-private-message"));
        assert_eq!(requests.lock().unwrap().len(), 1);
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
        *fail.lock().unwrap() = false;
        h.reconfigure(config(name)).unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "installed");
        h.call(&service, &[], json!({})).unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    }
}

#[test]
fn malformed_or_wrong_identity_probe_responses_never_mark_connected() {
    for name in ["telegram", "discord", "slack", "matrix"] {
        let (mut h, _) = harness(name, config(name), |_| {
            Resp::json(200, &json!({"ok":true,"result":{},"id":"999","type":1,"channel_id":"777"}))
        });
        h.init().unwrap();
        assert!(h.call(&format!("{name}.test_connection"), &[], json!({})).is_err());
        assert_ne!(h.state(&h.find("sensor", "connection")).state, "connected");
    }
}

#[test]
fn missing_configuration_stays_recoverable_without_network_requests() {
    let (mut h, requests) = harness("discord", json!({"delivery_method":"bot"}), |r| probe_reply("discord", r));
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    assert!(h.call("discord.test_delivery", &[], json!({})).is_err());
    assert!(requests.lock().unwrap().is_empty());
    h.reconfigure(discord_bot()).unwrap();
    h.call("discord.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

#[test]
fn matrix_setup_refuses_encrypted_rooms_or_missing_membership() {
    for joined in [false, true] {
        let (mut h, requests) = harness("matrix", config("matrix"), move |r| {
            if r.path.ends_with("/whoami") {
                probe_reply("matrix", r)
            } else if r.path.contains("/m.room.member/") {
                Resp::json(200, &json!({"membership":if joined {"join"} else {"invite"}}))
            } else {
                Resp::json(200, &json!({"algorithm":"m.megolm.v1.aes-sha2"}))
            }
        });
        h.init().unwrap();
        assert!(h.call("matrix.test_connection", &[], json!({})).is_err());
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
        assert!(requests.lock().unwrap().iter().all(|r| r.method == "GET"));
    }
}

#[test]
fn probe_outages_and_unreadable_responses_are_unavailable_without_retries() {
    for status in [200, 301, 429, 500] {
        let (mut h, requests) = harness("slack", config("slack"), move |_| {
            if status == 200 {
                Resp::json(200, &json!({"ok":false,"error":"ratelimited","secret":"private"}))
            } else {
                Resp::text(status, "private-secret-token")
            }
        });
        h.init().unwrap();
        let error = h.call("slack.test_connection", &[], json!({})).unwrap_err();
        assert!(!error.contains("private"));
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
        assert_eq!(requests.lock().unwrap().len(), 1);
    }
    let (mut h, _) = harness("discord", config("discord"), |_| Resp::text(200, "secret invalid JSON"));
    h.init().unwrap();
    let error = h.call("discord.test_connection", &[], json!({})).unwrap_err();
    assert!(!error.contains("secret"));
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
}

#[test]
fn setup_uses_matrix_local_transport_and_preserves_independent_grants() {
    for local in [false, true] {
        let host = if local { "matrix.local" } else { "chat.example.com" };
        let mut cfg = config("matrix");
        cfg["homeserver"] = json!(format!("{}://{host}/base", if local { "http" } else { "https" }));
        cfg["local"] = json!(local);
        let mut h = Harness::new("matrix")
            .config(cfg)
            .revoke(if local { "network:http" } else { "lan:http:{config.homeserver}" })
            .net(FakeNet::new().http(host, |r: &Req| {
                assert!(r.path.starts_with("/base/_matrix/"));
                assert_eq!(r.header("authorization"), Some("Bearer secret_token"));
                probe_reply("matrix", r)
            }))
            .build()
            .unwrap();
        h.init().unwrap();
        h.call("matrix.test_connection", &[], json!({})).unwrap();
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
    }
}

#[test]
fn failed_test_delivery_is_not_retried_or_marked_connected() {
    let (mut h, requests) = harness("slack", slack_webhook(), |_| Resp::text(500, "private webhook token"));
    h.init().unwrap();
    let error = h.call("slack.test_delivery", &[], json!({})).unwrap_err();
    assert!(!error.contains("private"));
    h.advance(std::time::Duration::from_secs(60)).unwrap();
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
}

#[path = "matrix_e2ee.rs"]
mod matrix_e2ee;
