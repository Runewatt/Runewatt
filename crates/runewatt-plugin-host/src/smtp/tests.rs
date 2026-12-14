//! Whole sessions against a scripted server over an in-memory pipe, with real TLS
//! (a throwaway certificate) for implicit TLS and STARTTLS.
use super::*;
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::{ClientConfig, RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use std::io::{ErrorKind, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

pub(super) const PASSWORD: &str = "pa55-w0rd!";

/// One end of an in-memory byte pipe. Dropping an end is EOF for the other.
pub(super) struct End {
    tx: Sender<Vec<u8>>,
    rx: Receiver<Vec<u8>>,
    pending: Vec<u8>,
}

pub(super) fn pipe() -> (End, End) {
    let (a_tx, a_rx) = channel();
    let (b_tx, b_rx) = channel();
    (End { tx: a_tx, rx: b_rx, pending: vec![] }, End { tx: b_tx, rx: a_rx, pending: vec![] })
}

impl Read for End {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pending.is_empty() {
            match self.rx.recv_timeout(Duration::from_secs(5)) {
                Ok(bytes) => self.pending = bytes,
                Err(RecvTimeoutError::Disconnected) => return Ok(0),
                Err(RecvTimeoutError::Timeout) => return Err(ErrorKind::TimedOut.into()),
            }
        }
        let n = out.len().min(self.pending.len());
        out[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }
}

impl crate::bridge::SmtpStream for End {
    fn set_timeout(&mut self, _: Option<Duration>) -> std::io::Result<()> {
        Ok(())
    }
}

impl Write for End {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.tx.send(buf.to_vec()).map_err(|_| std::io::Error::from(ErrorKind::BrokenPipe))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) enum ServerSide {
    Plain(End),
    Tls(Box<StreamOwned<ServerConnection, End>>),
    Gone,
}

/// The scripted server. `heard` records each line it read, marked with whether TLS was on.
pub(super) struct Fake {
    pub(super) side: ServerSide,
    pub(super) buf: Vec<u8>,
    pub(super) heard: Vec<(bool, String)>,
    pub(super) tls: Arc<ServerConfig>,
}

impl Fake {
    /// None once the server hung up.
    fn io(&mut self) -> Option<&mut dyn ReadWrite> {
        match &mut self.side {
            ServerSide::Plain(e) => Some(e),
            ServerSide::Tls(t) => Some(t.as_mut()),
            ServerSide::Gone => None,
        }
    }

    pub(super) fn say(&mut self, text: &str) {
        if let Some(io) = self.io() {
            let _ = io.write_all(format!("{text}\r\n").as_bytes());
            let _ = io.flush();
        }
    }

    /// The next line, or None once the client hung up or TLS failed.
    pub(super) fn hear(&mut self) -> Option<String> {
        loop {
            if let Some(end) = self.buf.windows(2).position(|w| w == b"\r\n") {
                let line: Vec<u8> = self.buf.drain(..end + 2).collect();
                let line = String::from_utf8(line[..end].to_vec()).unwrap();
                let tls = matches!(self.side, ServerSide::Tls(_));
                self.heard.push((tls, line.clone()));
                return Some(line);
            }
            let mut chunk = [0u8; 4096];
            match self.io()?.read(&mut chunk) {
                Ok(0) | Err(_) => return None,
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            }
        }
    }

    pub(super) fn start_tls(&mut self) {
        let ServerSide::Plain(end) = std::mem::replace(&mut self.side, ServerSide::Gone) else { panic!() };
        self.side = ServerSide::Tls(Box::new(StreamOwned::new(ServerConnection::new(self.tls.clone()).unwrap(), end)));
    }

    /// The EHLO exchange with the given extension lines.
    pub(super) fn ehlo(&mut self, ext: &[&str]) {
        let line = self.hear().unwrap_or_default();
        assert!(line.starts_with("EHLO "), "{line}");
        let mut lines = vec!["mail.example.com".to_owned()];
        lines.extend(ext.iter().map(|e| (*e).to_owned()));
        let n = lines.len();
        for (i, l) in lines.iter().enumerate() {
            self.say(&format!("250{}{l}", if i + 1 == n { ' ' } else { '-' }));
        }
    }

    /// Answer each command with the next reply, in order.
    pub(super) fn answer(&mut self, replies: &[&str]) {
        for reply in replies {
            self.hear();
            self.say(reply);
        }
    }

    /// Read a DATA phase to its final "." and return what came before it.
    pub(super) fn data(&mut self) -> Vec<String> {
        let mut lines = vec![];
        while let Some(line) = self.hear() {
            if line == "." {
                break;
            }
            lines.push(line);
        }
        lines
    }
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

pub(super) fn tls_configs() -> (Arc<ClientConfig>, Arc<ServerConfig>) {
    let cert = rcgen::generate_simple_self_signed(vec!["mail.example.com".into(), "mail.lan".into()]).unwrap();
    let der = cert.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![der.clone()], key)
        .unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(der).unwrap();
    let client = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    (Arc::new(client), Arc::new(server))
}

/// Run `script` as the server and a session as the client; returns the client's result and
/// every line the server heard.
fn session(
    security: Security,
    login: Option<&Login>,
    mail: Option<&Prepared>,
    script: impl FnOnce(&mut Fake) + Send + 'static,
) -> (Result<(), SmtpError>, Vec<(bool, String)>) {
    session_with(security, login, mail, "mail.example.com", script)
}

fn session_with(
    security: Security,
    login: Option<&Login>,
    mail: Option<&Prepared>,
    server_name: &str,
    script: impl FnOnce(&mut Fake) + Send + 'static,
) -> (Result<(), SmtpError>, Vec<(bool, String)>) {
    let (client_tls, server_tls) = tls_configs();
    let (client, server) = pipe();
    let fake: JoinHandle<Vec<(bool, String)>> = std::thread::spawn(move || {
        let mut fake = Fake { side: ServerSide::Plain(server), buf: vec![], heard: vec![], tls: server_tls };
        script(&mut fake);
        // Drain whatever else the client says (QUIT) until it hangs up.
        while fake.hear().is_some() {
            fake.say("221 bye");
        }
        fake.heard
    });
    let s = Session { server_name, security, login, tls: client_tls, helo: "runewatt.test" };
    let result = run(client, &s, mail);
    (result, fake.join().unwrap())
}

fn login() -> Login {
    Login { username: "home@example.com".into(), password: PASSWORD.into() }
}

fn mail(to: &[&str]) -> Prepared {
    prepare(
        &Mail {
            from: "home@example.com".into(),
            from_name: Some("Home".into()),
            to: to.iter().map(|t| (*t).to_owned()).collect(),
            subject: "Garage".into(),
            body: "The garage door is open.\n.\nStill open.".into(),
        },
        Stamp { unix: 1_797_242_400, id: 1 },
    )
    .unwrap()
}

fn said(heard: &[(bool, String)], prefix: &str) -> bool {
    heard.iter().any(|(_, l)| l.starts_with(prefix))
}

#[test]
fn starttls_then_auth_plain_then_one_message_to_every_recipient() {
    let m = mail(&["a@example.org", "b@example.org"]);
    let expected = String::from_utf8(m.data.clone()).unwrap();
    let (result, heard) = session(Security::StartTls, Some(&login()), Some(&m), move |f| {
        f.say("220 mail.example.com ESMTP");
        f.ehlo(&["PIPELINING", "SIZE 10240000", "STARTTLS"]);
        f.answer(&["220 go ahead"]);
        f.start_tls();
        f.ehlo(&["AUTH LOGIN PLAIN", "SIZE 10240000"]);
        f.answer(&["235 ok", "250 sender ok", "250 a ok", "251 b forwarded", "354 go"]);
        let data = f.data();
        assert_eq!(format!("{}\r\n", data.join("\r\n")), expected);
        f.say("250 queued");
    });
    result.unwrap();
    let lines: Vec<&str> = heard.iter().map(|(_, l)| l.as_str()).collect();
    let auth = format!("AUTH PLAIN {}", message::base64(format!("\0home@example.com\0{PASSWORD}").as_bytes()));
    assert_eq!(
        lines[..5],
        ["EHLO runewatt.test", "STARTTLS", "EHLO runewatt.test", auth.as_str(), "MAIL FROM:<home@example.com>"]
    );
    assert_eq!(lines[5..8], ["RCPT TO:<a@example.org>", "RCPT TO:<b@example.org>", "DATA"]);
    assert!(lines.contains(&"QUIT"));
    // Only the greeting exchange and STARTTLS itself happen in the clear.
    assert!(heard.iter().skip(2).all(|(tls, _)| *tls), "{heard:?}");
}

#[test]
fn implicit_tls_with_auth_login_and_a_connection_check_sends_no_mail() {
    let (result, heard) = session(Security::ImplicitTls, Some(&login()), None, |f| {
        f.start_tls();
        f.say("220 mail.example.com ESMTP");
        f.ehlo(&["AUTH=LOGIN"]);
        f.answer(&["334 VXNlcm5hbWU6", "334 UGFzc3dvcmQ6", "235 ok"]);
    });
    result.unwrap();
    assert!(heard.iter().all(|(tls, _)| *tls));
    let lines: Vec<&str> = heard.iter().map(|(_, l)| l.as_str()).collect();
    let user = message::base64(b"home@example.com");
    let pass = message::base64(PASSWORD.as_bytes());
    assert_eq!(lines[1..4], ["AUTH LOGIN", user.as_str(), pass.as_str()]);
    assert!(!said(&heard, "MAIL"));
    assert_eq!(lines.last(), Some(&"QUIT"));
}

#[test]
fn a_server_without_starttls_gets_no_password_and_no_mail() {
    let m = mail(&["a@example.org"]);
    let (result, heard) = session(Security::StartTls, Some(&login()), Some(&m), |f| {
        f.say("220 mail.example.com ESMTP");
        f.ehlo(&["AUTH PLAIN LOGIN"]);
    });
    assert!(matches!(result, Err(SmtpError::Insecure(ref e)) if e.contains("STARTTLS")), "{result:?}");
    assert!(!said(&heard, "AUTH") && !said(&heard, "MAIL"));
    assert!(said(&heard, "QUIT"));
}

#[test]
fn bytes_injected_before_the_tls_handshake_stop_the_session() {
    let (result, heard) = session(Security::StartTls, Some(&login()), None, |f| {
        f.say("220 mail.example.com ESMTP");
        f.ehlo(&["STARTTLS"]);
        f.hear();
        f.say("220 go ahead\r\n250-mail.example.com\r\n250 AUTH PLAIN");
    });
    assert!(matches!(result, Err(SmtpError::Insecure(ref e)) if e.contains("before the TLS handshake")), "{result:?}");
    assert!(!said(&heard, "AUTH"));
}

#[test]
fn an_untrusted_certificate_stops_before_credentials() {
    for security in [Security::ImplicitTls, Security::StartTls] {
        // The certificate is for mail.example.com; the configured host is another name.
        let (result, heard) = session_with(security, Some(&login()), None, "smtp.example.net", move |f| {
            if security == Security::StartTls {
                f.say("220 mail.example.com ESMTP");
                f.ehlo(&["STARTTLS"]);
                f.answer(&["220 go ahead"]);
            }
            f.start_tls();
            f.hear();
        });
        let Err(SmtpError::Insecure(e)) = result else { panic!("{security:?}: {result:?}") };
        assert!(e.contains("certificate"), "{e}");
        assert!(!said(&heard, "AUTH") && !said(&heard, "MAIL"));
    }
}

#[test]
fn plain_sessions_never_carry_a_password_but_can_relay_on_a_trusted_lan() {
    let (result, heard) = session(Security::Plain, Some(&login()), None, |_| {});
    assert!(matches!(result, Err(SmtpError::Insecure(_))), "{result:?}");
    assert!(heard.is_empty(), "refused before a byte was read");

    let m = mail(&["a@example.org"]);
    let (result, heard) = session(Security::Plain, None, Some(&m), |f| {
        f.say("220 relay.lan ESMTP");
        f.ehlo(&["AUTH PLAIN"]);
        f.answer(&["250 ok", "250 ok", "354 go"]);
        f.data();
        f.say("250 queued");
    });
    result.unwrap();
    assert!(!said(&heard, "AUTH"));
    assert!(said(&heard, "DATA"));
}

#[test]
fn one_refused_recipient_cancels_the_message_for_everyone() {
    let m = mail(&["a@example.org", "nobody@example.org", "c@example.org"]);
    let (result, heard) = session(Security::ImplicitTls, Some(&login()), Some(&m), |f| {
        f.start_tls();
        f.say("220 ready");
        f.ehlo(&["AUTH PLAIN"]);
        f.answer(&["235 ok", "250 ok", "250 ok", "550 5.1.1 no such user nobody@example.org", "250 reset"]);
    });
    let Err(SmtpError::Rejected(e)) = result else { panic!("{result:?}") };
    assert!(e.contains("nobody@example.org") && e.contains("550") && !e.contains("no such user"), "{e}");
    assert!(said(&heard, "RSET") && !said(&heard, "DATA") && !said(&heard, "RCPT TO:<c@"));
}

#[test]
fn refused_credentials_and_deferrals_are_told_apart_without_server_text() {
    let (result, _) = session(Security::ImplicitTls, Some(&login()), None, |f| {
        f.start_tls();
        f.say("220 ready");
        f.ehlo(&["AUTH PLAIN"]);
        f.answer(&["535 5.7.8 bad credentials for home@example.com"]);
    });
    assert_eq!(result, Err(SmtpError::Auth(535)));
    assert!(!result.unwrap_err().to_string().contains(PASSWORD));

    let m = mail(&["a@example.org"]);
    let (result, _) = session(Security::ImplicitTls, None, Some(&m), |f| {
        f.start_tls();
        f.say("220 ready");
        f.ehlo(&[]);
        f.answer(&["451 4.7.1 greylisted, come back later"]);
    });
    let Err(SmtpError::Unavailable(e)) = result else { panic!("{result:?}") };
    assert!(e.contains("451") && e.contains("try again") && !e.contains("greylisted"), "{e}");

    let (result, _) = session(Security::ImplicitTls, Some(&login()), None, |f| {
        f.start_tls();
        f.say("220 ready");
        f.ehlo(&["AUTH CRAM-MD5 XOAUTH2"]);
    });
    assert!(matches!(result, Err(SmtpError::Rejected(ref e)) if e.contains("PLAIN or LOGIN")), "{result:?}");
}

#[test]
fn size_limits_unconfirmed_delivery_and_garbage_replies_fail_safely() {
    let m = mail(&["a@example.org"]);
    let (result, heard) = session(Security::ImplicitTls, None, Some(&m), |f| {
        f.start_tls();
        f.say("220 ready");
        f.ehlo(&["SIZE 100"]);
    });
    assert!(matches!(result, Err(SmtpError::Rejected(ref e)) if e.contains("larger")), "{result:?}");
    assert!(!said(&heard, "MAIL"));

    // The server hangs up after the final dot: nobody knows whether it was queued.
    let m2 = m.clone();
    let (result, _) = session(Security::ImplicitTls, None, Some(&m2), |f| {
        f.start_tls();
        f.say("220 ready");
        f.ehlo(&[]);
        f.answer(&["250 ok", "250 ok", "354 go"]);
        f.data();
        f.side = ServerSide::Gone;
    });
    assert!(matches!(result, Err(SmtpError::Unavailable(ref e)) if e.contains("unconfirmed")), "{result:?}");

    for greeting in ["HTTP/1.1 400 Bad Request", "554 no service for you", "220-a\r\n250 b", &"2".repeat(5000)] {
        let greeting = greeting.to_owned();
        let (result, heard) = session(Security::ImplicitTls, Some(&login()), None, move |f| {
            f.start_tls();
            f.say(&greeting);
        });
        assert!(matches!(result, Err(SmtpError::Unavailable(_))), "{result:?}");
        assert!(!said(&heard, "AUTH"));
    }
}

#[test]
fn requests_are_checked_before_connecting() {
    let bad_login = Login { username: "me\r\nMAIL FROM:<x@example.com>".into(), password: "p".into() };
    let (result, heard) = session(Security::ImplicitTls, Some(&bad_login), None, |_| {});
    assert!(matches!(result, Err(SmtpError::Invalid(_))));
    assert!(heard.is_empty());

    let mut forged = mail(&["a@example.org"]);
    forged.to.push("b@example.org>\r\nDATA".into());
    let (result, heard) = session(Security::ImplicitTls, None, Some(&forged), |_| {});
    assert!(matches!(result, Err(SmtpError::Invalid(_))));
    assert!(heard.is_empty());

    let mut forged = mail(&["a@example.org"]);
    forged.data.extend_from_slice(b".\r\nMAIL FROM:<x@example.com>\r\n");
    let (result, _) = session(Security::ImplicitTls, None, Some(&forged), |_| {});
    assert!(matches!(result, Err(SmtpError::Invalid(_))));

    assert!(format!("{:?}", login()).contains("<redacted>") && !format!("{:?}", login()).contains(PASSWORD));
}

#[test]
fn the_wit_parses_and_offers_send_and_check() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../wit/smtp/v0.1.0");
    let mut resolve = wit_parser::Resolve::default();
    resolve.push_path(&dir).expect("the smtp WIT parses");
    let (_, iface) =
        resolve.interfaces.iter().find(|(_, i)| i.name.as_deref() == Some("smtp")).expect("an smtp interface");
    let mut names: Vec<_> = iface.functions.keys().cloned().collect();
    names.sort();
    assert_eq!(names, ["check", "send"]);
    let package = &resolve.packages[iface.package.expect("a package")].name;
    assert_eq!(package.to_string(), "runewatt:smtp@0.1.0");
}
