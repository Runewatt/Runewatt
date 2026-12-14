//! `runewatt:smtp` through a [`HostSide`]: grants, allowlist, routing, budget and both
//! transports, against the scripted server of [`super::tests`].
use super::tests::{End, Fake, PASSWORD, ServerSide, pipe, tls_configs};
use super::*;
use crate::bridge::{BridgeResult, SmtpStream};
use crate::policy::{Grants, HostPolicy};
use crate::runtime::{HostSide, Shared, TokenBucket};
use crate::testing::MemoryBridge;
use runewatt_lan::{FakeNet, FakeTcpSession, LanConfig, LanSession};
use rustls::ServerConfig;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

type Script = Box<dyn FnOnce(&mut Fake) + Send>;
/// What one fake server heard: each line, and whether it came over TLS.
type Heard = Vec<(bool, String)>;
/// A request, and what its refusal must look like.
type Case = (Arc<HostSide>, Server, Option<Mail>, fn(&SmtpError) -> bool);

/// Fake mail servers, one per connection, each playing the next script.
#[derive(Clone)]
struct Servers {
    scripts: Arc<Mutex<VecDeque<Script>>>,
    threads: Arc<Mutex<Vec<JoinHandle<Heard>>>>,
    tls: Arc<ServerConfig>,
}

impl Servers {
    fn new(tls: Arc<ServerConfig>, scripts: Vec<Script>) -> Self {
        Servers { scripts: Arc::new(Mutex::new(scripts.into())), threads: Arc::default(), tls }
    }

    /// Start the next server; returns the client's end.
    fn accept(&self) -> End {
        let (client, server) = pipe();
        let script = self.scripts.lock().unwrap().pop_front().expect("a script for every connection");
        let tls = self.tls.clone();
        self.threads.lock().unwrap().push(std::thread::spawn(move || {
            let mut fake = Fake { side: ServerSide::Plain(server), buf: vec![], heard: vec![], tls };
            script(&mut fake);
            while fake.hear().is_some() {
                fake.say("221 bye");
            }
            fake.heard
        }));
        client
    }

    /// What every server heard, once each client hung up.
    fn heard(&self) -> Vec<Heard> {
        let threads = std::mem::take(&mut *self.threads.lock().unwrap());
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    }
}

/// A LAN device that relays to a scripted server thread.
struct Relay(End);

impl FakeTcpSession for Relay {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.0.write_all(data).ok().map(|()| vec![])
    }
    fn poll(&mut self) -> Vec<u8> {
        let mut buf = vec![0u8; 16 * 1024];
        match self.0.read(&mut buf) {
            Ok(n) => buf[..n].to_vec(),
            Err(_) => vec![],
        }
    }
}

struct Setup {
    approved: Vec<&'static str>,
    allow: Vec<&'static str>,
    lan_caps: Option<Vec<&'static str>>,
    config: Value,
    policy: HostPolicy,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            approved: vec!["network:http"],
            allow: vec!["{config.host}"],
            lan_caps: None,
            config: json!({"host": "mail.example.com", "port": 587}),
            policy: HostPolicy::default(),
        }
    }
}

fn host(setup: Setup, bridge: Arc<MemoryBridge>, servers: &Servers) -> Arc<HostSide> {
    let mut extensions = vec!["runewatt:smtp@0.1.0"];
    let mut capabilities = vec![json!({"capability": "network:http", "reason": "Mail"})];
    if let Some(caps) = &setup.lan_caps {
        extensions.push(runewatt_lan::EXTENSION);
        capabilities.extend(caps.iter().map(|c| json!({"capability": format!("lan:{c}"), "reason": "Mail"})));
    }
    let manifest = serde_json::from_value(json!({
        "manifest_version": 1, "id": "test.mail", "name": "Mail", "version": "1.0.0", "api": "0.2.0",
        "domains": ["mail"], "extensions": extensions, "capabilities": capabilities,
        "network": {"allow": setup.allow}
    }))
    .unwrap();
    let policy = Arc::new(setup.policy);
    let mut approved: Vec<String> = setup.approved.iter().map(|c| (*c).to_owned()).collect();
    approved.extend(setup.lan_caps.iter().flatten().map(|c| format!("lan:{c}")));
    let grants = Grants::from_manifest(&manifest, &approved, &policy);
    let lan = setup.lan_caps.as_ref().map(|caps| {
        let caps = caps.iter().map(|c| runewatt_pkg::lan::LanCapability::parse(c).unwrap()).collect();
        let relay = servers.clone();
        let net = FakeNet::new().tcp("192.168.1.20", 25, move || Box::new(Relay(relay.accept())));
        let relay = servers.clone();
        let net = net.tcp("mail.lan", 587, move || Box::new(Relay(relay.accept())));
        let session = LanSession::new(LanConfig::new("test.mail", caps, setup.config.clone()), Box::new(net));
        Arc::new(Mutex::new(session))
    });
    let shared = Shared {
        id: "test.mail".into(),
        grants,
        policy,
        bridge,
        config_json: Mutex::new(setup.config.to_string()),
        owned: Mutex::default(),
        mailbox: tokio::sync::mpsc::channel(8).0,
        next_timer: 1.into(),
        stats: Default::default(),
        state_bytes: Mutex::default(),
        global_state_bytes: Default::default(),
        write_bucket: Mutex::new(TokenBucket::new(10., 10.)),
        event_bucket: Mutex::new(TokenBucket::new(10., 10.)),
        log_bucket: Mutex::new(TokenBucket::new(10., 10.)),
        logs_dropped: Default::default(),
        inflight: Default::default(),
        consecutive_timeouts: Default::default(),
        latency_ewma_ms: Default::default(),
        abort: Default::default(),
        lan,
        udp6_owner: Default::default(),
        catalog: Default::default(),
        smtp: Default::default(),
    };
    Arc::new(HostSide::new(Arc::new(shared)))
}

/// Fake servers, and a bridge whose internet mail servers they are, trusting their certificate.
fn world(scripts: Vec<Script>) -> (Servers, Arc<MemoryBridge>) {
    let (client_tls, server_tls) = tls_configs();
    let servers = Servers::new(server_tls, scripts);
    let bridge = MemoryBridge::new();
    let connect = servers.clone();
    bridge.set_smtp(
        Arc::new(move |_: &str, _: u16| -> BridgeResult<Box<dyn SmtpStream>> { Ok(Box::new(connect.accept())) }),
        client_tls,
    );
    (servers, bridge)
}

fn server(host: &str, port: u16, security: Security, login: bool) -> Server {
    Server {
        host: host.into(),
        port,
        security,
        login: login.then(|| Login { username: "home@example.com".into(), password: PASSWORD.into() }),
        timeout_ms: 5000,
    }
}

fn mail() -> Mail {
    Mail {
        from: "home@example.com".into(),
        from_name: Some("Home".into()),
        to: vec!["me@example.org".into()],
        subject: "Leak".into(),
        body: "Water under the sink.".into(),
    }
}

/// A submission server: STARTTLS, then sign-in, then one message.
fn submission() -> Script {
    Box::new(|f: &mut Fake| {
        f.say("220 mail.example.com ESMTP");
        f.ehlo(&["STARTTLS"]);
        f.answer(&["220 go ahead"]);
        f.start_tls();
        f.ehlo(&["AUTH PLAIN"]);
        f.answer(&["235 ok", "250 sender ok", "250 rcpt ok", "354 go"]);
        f.data();
        f.say("250 queued");
    })
}

/// Implicit TLS without sign-in, then QUIT: a connection check.
fn check_only() -> Script {
    Box::new(|f: &mut Fake| {
        f.start_tls();
        f.say("220 mail.example.com ESMTP");
        f.ehlo(&[]);
    })
}

fn lines(heard: &[(bool, String)]) -> Vec<&str> {
    heard.iter().map(|(_, l)| l.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_internet_server_gets_mail_over_starttls_at_an_allowlisted_host() {
    let (servers, bridge) = world(vec![submission()]);
    let h = host(Setup::default(), bridge.clone(), &servers);
    h.smtp(server("mail.example.com", 587, Security::StartTls, true), Some(mail())).await.unwrap();
    assert_eq!(bridge.smtp_connects(), [("test.mail".to_owned(), "mail.example.com".to_owned(), 587)]);
    let heard = servers.heard();
    let heard = lines(&heard[0]);
    assert_eq!(heard[0], "EHLO localhost");
    assert!(heard.contains(&"MAIL FROM:<home@example.com>") && heard.contains(&"RCPT TO:<me@example.org>"));
}

#[tokio::test(flavor = "multi_thread")]
async fn refusals_happen_before_anything_connects() {
    let (servers, bridge) = world(vec![]);
    let no_grant = host(Setup { approved: vec![], ..Setup::default() }, bridge.clone(), &servers);
    let h = host(Setup::default(), bridge.clone(), &servers);
    let tls = Security::ImplicitTls;
    let cases: Vec<Case> = vec![
        // No network:http grant, or a host outside network.allow.
        (no_grant, server("mail.example.com", 465, tls, true), None, |e| matches!(e, SmtpError::Denied(_))),
        (h.clone(), server("evil.example.net", 465, tls, true), None, |e| matches!(e, SmtpError::Denied(_))),
        // Never plain to the internet, with or without a login.
        (h.clone(), server("mail.example.com", 25, Security::Plain, false), None, |e| {
            matches!(e, SmtpError::Insecure(_))
        }),
        (h.clone(), server("mail.example.com", 25, Security::Plain, true), None, |e| {
            matches!(e, SmtpError::Insecure(_))
        }),
        // A LAN server without runewatt:lan.
        (h.clone(), server("192.168.1.20", 465, tls, true), None, |e| matches!(e, SmtpError::Denied(_))),
        (h.clone(), server("mailpi.local", 465, tls, true), None, |e| matches!(e, SmtpError::Denied(_))),
        // Bad requests.
        (h.clone(), server("mail.example.com\r\nRCPT", 465, tls, true), None, |e| matches!(e, SmtpError::Invalid(_))),
        (h.clone(), server("mail.example.com", 0, tls, true), None, |e| matches!(e, SmtpError::Invalid(_))),
        (
            h.clone(),
            server("mail.example.com", 465, tls, true),
            Some(Mail { subject: "Hi\r\nBcc: victim@example.com".into(), ..mail() }),
            |e| matches!(e, SmtpError::Invalid(_)),
        ),
        (
            h.clone(),
            server("mail.example.com", 465, tls, true),
            Some(Mail { to: (0..11).map(|i| format!("u{i}@example.org")).collect(), ..mail() }),
            |e| matches!(e, SmtpError::Invalid(_)),
        ),
    ];
    for (h, server, mail, expected) in cases {
        let host = server.host.clone();
        let e = h.smtp(server, mail).await.unwrap_err();
        assert!(expected(&e), "{host}: {e:?}");
    }
    assert!(bridge.smtp_connects().is_empty(), "nothing refused reached the bridge");
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_draw_on_an_hourly_budget() {
    let (servers, bridge) = world(vec![check_only(), check_only()]);
    let policy = HostPolicy { smtp_session_burst: 2.0, smtp_sessions_per_hour: 1.0, ..HostPolicy::default() };
    let h = host(Setup { policy, ..Setup::default() }, bridge.clone(), &servers);
    for _ in 0..2 {
        h.smtp(server("mail.example.com", 465, Security::ImplicitTls, false), None).await.unwrap();
    }
    let e = h.smtp(server("mail.example.com", 465, Security::ImplicitTls, false), None).await.unwrap_err();
    assert!(matches!(e, SmtpError::LimitExceeded(_)), "{e:?}");
    assert_eq!(bridge.smtp_connects().len(), 2);
    servers.heard();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lan_server_is_reached_through_the_lan_grant_with_tls_on_top() {
    let (servers, bridge) = world(vec![submission()]);
    let setup = Setup {
        lan_caps: Some(vec!["tcp:{config.host}:{config.port}"]),
        config: json!({"host": "mail.lan", "port": 587}),
        ..Setup::default()
    };
    let h = host(setup, bridge.clone(), &servers);
    // Only the granted port.
    let e = h.smtp(server("mail.lan", 465, Security::ImplicitTls, true), None).await.unwrap_err();
    assert!(matches!(e, SmtpError::Denied(_)), "{e:?}");
    h.smtp(server("mail.lan", 587, Security::StartTls, true), Some(mail())).await.unwrap();
    assert!(bridge.smtp_connects().is_empty(), "LAN servers never go through the internet connector");
    let heard = servers.heard();
    let auth = heard[0].iter().find(|(_, l)| l.starts_with("AUTH PLAIN")).expect("signed in");
    assert!(auth.0, "the password went over TLS on the LAN connection too");
    assert!(heard[0].iter().any(|(tls, l)| *tls && l == "RCPT TO:<me@example.org>"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lan_relay_takes_plain_mail_without_a_login_but_never_a_password() {
    let relay: Script = Box::new(|f: &mut Fake| {
        f.say("220 relay ESMTP");
        f.ehlo(&[]);
        f.answer(&["250 sender ok", "250 rcpt ok", "354 go"]);
        f.data();
        f.say("250 queued");
    });
    let (servers, bridge) = world(vec![relay]);
    let setup = Setup {
        lan_caps: Some(vec!["tcp:{config.host}:{config.port}"]),
        config: json!({"host": "192.168.1.20", "port": 25}),
        ..Setup::default()
    };
    let h = host(setup, bridge.clone(), &servers);
    let e = h.smtp(server("192.168.1.20", 25, Security::Plain, true), Some(mail())).await.unwrap_err();
    assert!(matches!(e, SmtpError::Insecure(_)), "{e:?}");
    // Only the configured LAN target and port.
    let e = h.smtp(server("192.168.1.21", 25, Security::Plain, false), Some(mail())).await.unwrap_err();
    assert!(matches!(e, SmtpError::Denied(_)), "{e:?}");
    h.smtp(server("192.168.1.20", 25, Security::Plain, false), Some(mail())).await.unwrap();
    let heard = servers.heard();
    assert!(lines(&heard[0]).contains(&"RCPT TO:<me@example.org>"));
    assert!(bridge.smtp_connects().is_empty());
}
