//! The email plugin against the harness's fake mail server, which applies the host's
//! `runewatt:smtp` checks (grants, allowlist, LAN routing, TLS rules, message checks).
use runewatt_harness::smtp::FakeSmtp;
use runewatt_harness::*;
use runewatt_plugin_host::smtp::{Security, SmtpError};

const PASSWORD: &str = "app-pass word";

fn internet() -> Value {
    json!({"host":"smtp.example.com", "port":587, "security":"starttls", "username":"me@example.com",
        "password":PASSWORD, "from":"me@example.com", "from_name":"Runewatt", "to":["you@example.org"]})
}

fn relay() -> Value {
    json!({"host":"192.168.1.20", "port":25, "security":"none", "from":"house@home.example", "to":["me@example.org"]})
}

fn harness(config: Value, smtp: FakeSmtp) -> Harness {
    let mut h = Harness::new("email").config(config).build().unwrap();
    h.host_mut().smtp = smtp;
    h.init().unwrap();
    h
}

#[test]
fn email_sends_to_given_or_default_recipients_through_the_configured_server() {
    let mut h = harness(internet(), FakeSmtp::default());
    assert!(h.host().smtp.sessions.is_empty(), "installing sends nothing");
    assert_eq!(
        h.call("email.send", &[], json!({"subject":"Garage 🚪", "message":"Door open\nPlease check"})).unwrap(),
        Some(json!({"accepted":true, "recipients":1}))
    );
    h.call("email.send", &[], json!({"message":"Two", "to":["a@example.net", "b@example.net"]})).unwrap();
    let smtp = &h.host().smtp;
    let server = &smtp.sessions[0].server;
    assert_eq!((server.host.as_str(), server.port, server.security), ("smtp.example.com", 587, Security::StartTls));
    assert_eq!(server.login.as_ref().map(|l| l.password.as_str()), Some(PASSWORD));
    let sent = smtp.sent();
    assert_eq!(sent[0].to, ["you@example.org"]);
    assert_eq!((sent[0].from.as_str(), sent[0].from_name.as_deref()), ("me@example.com", Some("Runewatt")));
    assert_eq!((sent[0].subject.as_str(), sent[0].body.as_str()), ("Garage 🚪", "Door open\nPlease check"));
    assert_eq!(sent[1].to, ["a@example.net", "b@example.net"]);
    assert_eq!(sent[1].subject, "Runewatt notification");
}

#[test]
fn a_lan_relay_works_without_a_login_and_reconfiguring_replaces_the_server() {
    let mut h = harness(relay(), FakeSmtp::default());
    h.call("email.send", &[], json!({"message":"Local"})).unwrap();
    h.reconfigure(internet()).unwrap();
    h.call("email.send", &[], json!({"message":"Internet"})).unwrap();
    let sessions = &h.host().smtp.sessions;
    assert_eq!(sessions.len(), 2);
    assert_eq!((sessions[0].server.host.as_str(), sessions[0].server.security), ("192.168.1.20", Security::Plain));
    assert!(sessions[0].server.login.is_none());
    assert_eq!(sessions[1].server.host, "smtp.example.com");
}

#[test]
fn email_refuses_unsafe_settings_and_messages_before_any_session() {
    for patch in [
        json!({"host":""}),
        json!({"from":"not an address"}),
        json!({"password":""}),
        json!({"security":"none"}),
        json!({"host":"192.168.1.20", "security":"none"}),
        json!({"from_name":"Run\r\nBcc: x@example.net"}),
        json!({"to":["you@example.org\r\nRCPT TO:<x@example.net>"]}),
    ] {
        let mut config = internet();
        for (k, v) in patch.as_object().unwrap() {
            config[k] = v.clone();
        }
        let mut h = harness(config, FakeSmtp::default());
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup", "{patch}");
        assert!(h.call("email.test_connection", &[], json!({})).is_err());
        assert!(h.call("email.send", &[], json!({"message":"x"})).is_err());
        assert!(h.host().smtp.sessions.is_empty(), "{patch}");
    }
    let mut h = harness(internet(), FakeSmtp::default());
    for data in [
        json!({"message":""}),
        json!({"message":"x", "subject":"a\nBcc: x@example.net"}),
        json!({"message":"x", "to":["nobody"]}),
        json!({"message":"x", "to":(0..11).map(|i| format!("p{i}@example.org")).collect::<Vec<_>>()}),
        json!({"message":"x", "from":"boss@example.com"}),
    ] {
        assert!(h.call("email.send", &[], data.clone()).is_err(), "{data}");
    }
    assert!(h.host().smtp.sessions.is_empty());
}

#[test]
fn setup_checks_the_login_without_sending_and_test_delivery_sends_one_email() {
    let mut h = harness(internet(), FakeSmtp::default());
    let status = h.find("sensor", "connection");
    assert_eq!(h.state(&status).state, "installed");
    h.call("email.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&status).state, "connected");
    assert!(h.host().smtp.sessions[0].mail.is_none(), "a connection test sends no mail");
    assert!(h.call("email.test_delivery", &[], json!({"message":"other"})).is_err());
    h.call("email.test_delivery", &[], json!({})).unwrap();
    let sent = h.host().smtp.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].subject.as_str(), sent[0].to.as_slice()),
        ("Runewatt test email", &["you@example.org".to_string()][..])
    );

    let mut no_defaults = internet();
    no_defaults["to"] = json!([]);
    let mut h = harness(no_defaults, FakeSmtp::default());
    assert!(h.call("email.test_delivery", &[], json!({})).unwrap_err().contains("default recipients"));
    assert!(h.host().smtp.sessions.is_empty());
}

#[test]
fn server_refusals_set_the_status_without_echoing_secrets() {
    for (error, state) in [
        (SmtpError::Auth(535), "needs_setup"),
        (SmtpError::Insecure("the server did not offer STARTTLS".into()), "needs_setup"),
        (SmtpError::Rejected("the server refused a recipient (550)".into()), "needs_setup"),
        (SmtpError::Unavailable("could not reach the mail server".into()), "unavailable"),
        (SmtpError::LimitExceeded("too many sessions this hour".into()), "unavailable"),
    ] {
        let reply = error.clone();
        let mut h = harness(internet(), FakeSmtp::new(move |_, _| Err(reply.clone())));
        let message = h.call("email.test_delivery", &[], json!({})).unwrap_err();
        assert!(!message.contains(PASSWORD), "{message}");
        let status = h.find("sensor", "connection");
        assert_eq!(h.state(&status).state, state, "{error:?}");
        let detail = h.attr(&status, "error");
        assert!(!detail.as_str().unwrap().contains(PASSWORD));
        if let SmtpError::Auth(_) = error {
            assert!(message.contains("username or password") && message.contains("535"), "{message}");
        }
    }
}

#[test]
fn email_respects_independent_internet_and_lan_permissions() {
    for (config, revoked) in [(internet(), "network:http"), (relay(), "lan:tcp:{config.host}:{config.port}")] {
        let mut h = Harness::new("email").config(config).revoke(revoked).build().unwrap();
        h.init().unwrap();
        let error = h.call("email.send", &[], json!({"message":"x"})).unwrap_err();
        assert!(error.contains("lan:tcp") || error.contains("not an allowed"), "{revoked}: {error}");
        assert!(h.host().smtp.sessions.is_empty());
    }
}
