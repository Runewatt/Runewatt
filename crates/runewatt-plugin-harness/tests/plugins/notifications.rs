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
    mut handler: impl FnMut(&Req) -> Resp + Send + 'static,
) -> (Harness, Arc<Mutex<Vec<Req>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = requests.clone();
    let host = match name {
        "telegram" => "api.telegram.org",
        "discord" => "discord.com",
        "slack" => "slack.com",
        "matrix" => "matrix.org",
        _ => unreachable!(),
    };
    let h = Harness::new(name)
        .config(cfg)
        .net(FakeNet::new().http(host, move |r: &Req| {
            captured.lock().unwrap().push(r.clone());
            handler(r)
        }))
        .build()
        .unwrap();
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
fn invalid_inputs_fail_before_network_requests() {
    for name in ["telegram", "discord", "slack", "matrix"] {
        let (mut h, requests) = harness(name, config(name), |_| panic!("must not send"));
        h.init().unwrap();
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
        let error = h.init().unwrap_err();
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
