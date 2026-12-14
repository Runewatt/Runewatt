//! One SMTP session over any byte stream: greeting, EHLO, TLS (implicit or STARTTLS), AUTH,
//! then at most one message. Blocking; the caller bounds it with the stream's timeouts.
//! No PIPELINING, no CHUNKING, no SMTPUTF8 and no 8BITMIME: [`super::message`] produces
//! 7-bit messages with ASCII addresses, which every server takes.
use super::message::{base64, valid_address};
use super::{Login, Prepared, Security, SmtpError};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use std::io::{ErrorKind, Read, Write};
use std::sync::Arc;

/// Longest reply line taken from a server, and most lines in one reply.
const MAX_LINE: usize = 2048;
const MAX_LINES: usize = 64;

/// Who to talk to and how.
pub struct Session<'a> {
    /// The host name the server's certificate must match: the configured host, not an address.
    pub server_name: &'a str,
    pub security: Security,
    pub login: Option<&'a Login>,
    /// Trust for the server certificate (the platform verifier for internet servers).
    pub tls: Arc<ClientConfig>,
    /// The name this end gives in EHLO.
    pub helo: &'a str,
}

/// Run one session on `stream`. With `mail`, send it; without, only connect, secure, sign
/// in and quit (a connection test that sends nothing).
pub fn run<S: Read + Write>(stream: S, s: &Session<'_>, mail: Option<&Prepared>) -> Result<(), SmtpError> {
    if let Some(login) = s.login {
        login.check()?;
        if s.security == Security::Plain {
            return Err(SmtpError::Insecure(
                "a password is never sent without TLS; use implicit TLS or STARTTLS".into(),
            ));
        }
    }
    if !helo_ok(s.helo) {
        return Err(SmtpError::Invalid("the EHLO name must be a host name".into()));
    }
    let name = ServerName::try_from(s.server_name.to_owned())
        .map_err(|_| SmtpError::Invalid("the mail server name is not a valid host name".into()))?;
    if let Some(mail) = mail {
        // `prepare` already did this; a hand-built `Prepared` must not reach the wire either.
        let ends_data = mail.data.starts_with(b".\r\n") || mail.data.windows(5).any(|w| w == b"\r\n.\r\n");
        if !valid_address(&mail.from)
            || mail.to.is_empty()
            || !mail.to.iter().all(|a| valid_address(a))
            || ends_data
            || !mail.data.ends_with(b"\r\n")
        {
            return Err(SmtpError::Invalid("the message was not prepared by the host".into()));
        }
    }

    let mut smtp = Smtp { conn: Conn::Plain(stream), buf: Vec::new() };
    if s.security == Security::ImplicitTls {
        smtp.start_tls(&s.tls, name.clone())?;
    }
    let greeting = smtp.reply()?;
    if greeting.code != 220 {
        return Err(SmtpError::Unavailable(format!(
            "the mail server is not accepting connections (SMTP {})",
            greeting.code
        )));
    }
    let mut ext = smtp.ehlo(s.helo)?;
    if s.security == Security::StartTls {
        if !ext.starttls {
            smtp.quit();
            return Err(SmtpError::Insecure(
                "the mail server doesn't offer STARTTLS, so nothing was sent; check the port and security settings"
                    .into(),
            ));
        }
        let r = smtp.command("STARTTLS")?;
        if r.code != 220 {
            smtp.quit();
            return Err(SmtpError::Insecure(format!("the mail server refused STARTTLS (SMTP {})", r.code)));
        }
        if !smtp.buf.is_empty() {
            // Anything sent before the handshake could be read as a reply after it.
            return Err(SmtpError::Insecure(
                "the mail server sent data before the TLS handshake; refusing to continue".into(),
            ));
        }
        smtp.start_tls(&s.tls, name)?;
        ext = smtp.ehlo(s.helo)?;
    }
    if let Some(login) = s.login
        && let Err(e) = smtp.auth(login, &ext)
    {
        smtp.quit();
        return Err(e);
    }
    let Some(mail) = mail else {
        smtp.quit();
        return Ok(());
    };
    if let Some(max) = ext.size.filter(|m| *m > 0)
        && mail.data.len() + 3 > max
    {
        smtp.quit();
        return Err(SmtpError::Rejected(format!(
            "the message is larger than the mail server accepts ({} KiB)",
            max / 1024
        )));
    }
    let r = smtp.command(&format!("MAIL FROM:<{}>", mail.from))?;
    if r.code != 250 {
        smtp.quit();
        return Err(refused("the sender", r.code));
    }
    for to in &mail.to {
        let r = smtp.command(&format!("RCPT TO:<{to}>"))?;
        if r.code != 250 && r.code != 251 {
            // All or nothing: one refused recipient cancels the message for everyone.
            let _ = smtp.command("RSET");
            smtp.quit();
            return Err(refused(&format!("recipient {to}"), r.code));
        }
    }
    let r = smtp.command("DATA")?;
    if r.code != 354 {
        let _ = smtp.command("RSET");
        smtp.quit();
        return Err(refused("the message", r.code));
    }
    smtp.send(&mail.data)?;
    smtp.send(b".\r\n")?;
    let r = smtp.reply().map_err(|_| {
        SmtpError::Unavailable("the mail server did not confirm the message; delivery is unconfirmed".into())
    })?;
    smtp.quit();
    if r.code != 250 {
        return Err(refused("the message", r.code));
    }
    Ok(())
}

fn helo_ok(name: &str) -> bool {
    (1..=253).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b))
}

/// A refusal by reply code: 4xx is "try later", 5xx is final.
fn refused(what: &str, code: u16) -> SmtpError {
    if (400..500).contains(&code) {
        SmtpError::Unavailable(format!("the mail server deferred {what} (SMTP {code}); try again later"))
    } else {
        SmtpError::Rejected(format!("the mail server refused {what} (SMTP {code})"))
    }
}

fn io_error(e: std::io::Error) -> SmtpError {
    if let Some(tls) = e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
        return SmtpError::Insecure(match tls {
            rustls::Error::InvalidCertificate(_) => {
                "the mail server's certificate isn't trusted for its host name; nothing more was sent".into()
            }
            _ => "the TLS connection to the mail server failed".into(),
        });
    }
    SmtpError::Unavailable(match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => "the mail server did not answer in time".into(),
        _ => "the connection to the mail server failed".into(),
    })
}

enum Conn<S: Read + Write> {
    Plain(S),
    Tls(Box<StreamOwned<ClientConnection, S>>),
    Closed,
}

impl<S: Read + Write> Read for Conn<S> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
            Conn::Closed => Ok(0),
        }
    }
}

impl<S: Read + Write> Write for Conn<S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
            Conn::Closed => Err(ErrorKind::NotConnected.into()),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
            Conn::Closed => Ok(()),
        }
    }
}

struct Reply {
    code: u16,
    lines: Vec<String>,
}

/// What EHLO offered.
#[derive(Default)]
struct Ext {
    starttls: bool,
    plain: bool,
    login: bool,
    size: Option<usize>,
}

struct Smtp<S: Read + Write> {
    conn: Conn<S>,
    buf: Vec<u8>,
}

impl<S: Read + Write> Smtp<S> {
    fn start_tls(&mut self, config: &Arc<ClientConfig>, name: ServerName<'static>) -> Result<(), SmtpError> {
        let Conn::Plain(sock) = std::mem::replace(&mut self.conn, Conn::Closed) else {
            return Err(SmtpError::Unavailable("TLS was already started".into()));
        };
        let conn = ClientConnection::new(config.clone(), name)
            .map_err(|_| SmtpError::Unavailable("could not start TLS".into()))?;
        let mut tls = StreamOwned::new(conn, sock);
        // Finish the handshake (and so the certificate check) before sending anything.
        while tls.conn.is_handshaking() {
            tls.conn.complete_io(&mut tls.sock).map_err(io_error)?;
        }
        self.conn = Conn::Tls(Box::new(tls));
        Ok(())
    }

    fn send(&mut self, data: &[u8]) -> Result<(), SmtpError> {
        self.conn.write_all(data).and_then(|()| self.conn.flush()).map_err(io_error)
    }

    fn line(&mut self) -> Result<String, SmtpError> {
        loop {
            if let Some(end) = self.buf.iter().position(|b| *b == b'\n') {
                let raw: Vec<u8> = self.buf.drain(..=end).collect();
                let raw = raw.strip_suffix(b"\n").unwrap_or(&raw);
                let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
                return Ok(String::from_utf8_lossy(raw).into_owned());
            }
            if self.buf.len() > MAX_LINE {
                return Err(SmtpError::Unavailable("the mail server sent an overlong reply".into()));
            }
            let mut chunk = [0u8; 4096];
            let n = self.conn.read(&mut chunk).map_err(io_error)?;
            if n == 0 {
                return Err(SmtpError::Unavailable("the mail server closed the connection".into()));
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    fn reply(&mut self) -> Result<Reply, SmtpError> {
        let garbled = || SmtpError::Unavailable("the mail server sent a reply that isn't SMTP".into());
        let mut lines = Vec::new();
        let mut code = None;
        loop {
            let line = self.line()?;
            let b = line.as_bytes();
            if b.len() < 3 || !b[..3].iter().all(u8::is_ascii_digit) || !matches!(b.get(3), None | Some(b' ' | b'-')) {
                return Err(garbled());
            }
            let this: u16 = line[..3].parse().map_err(|_| garbled())?;
            if code.is_some_and(|c| c != this) || !(200..600).contains(&this) {
                return Err(garbled());
            }
            code = Some(this);
            let last = b.get(3) != Some(&b'-');
            lines.push(line.get(4..).unwrap_or("").to_owned());
            if last {
                return Ok(Reply { code: this, lines });
            }
            if lines.len() >= MAX_LINES {
                return Err(SmtpError::Unavailable("the mail server sent an overlong reply".into()));
            }
        }
    }

    fn command(&mut self, cmd: &str) -> Result<Reply, SmtpError> {
        self.send(format!("{cmd}\r\n").as_bytes())?;
        self.reply()
    }

    fn ehlo(&mut self, helo: &str) -> Result<Ext, SmtpError> {
        let r = self.command(&format!("EHLO {helo}"))?;
        if r.code != 250 {
            return Err(SmtpError::Unavailable(format!("the mail server refused EHLO (SMTP {})", r.code)));
        }
        let mut ext = Ext::default();
        for line in r.lines.iter().skip(1) {
            let upper = line.to_ascii_uppercase();
            let mut words = upper.split([' ', '=']);
            match words.next() {
                Some("STARTTLS") => ext.starttls = true,
                Some("AUTH") => {
                    for mechanism in words {
                        ext.plain |= mechanism == "PLAIN";
                        ext.login |= mechanism == "LOGIN";
                    }
                }
                Some("SIZE") => ext.size = words.next().and_then(|n| n.parse().ok()),
                _ => {}
            }
        }
        Ok(ext)
    }

    fn auth(&mut self, login: &Login, ext: &Ext) -> Result<(), SmtpError> {
        if !matches!(self.conn, Conn::Tls(_)) {
            return Err(SmtpError::Insecure("a password is never sent without TLS".into()));
        }
        let r = if ext.plain {
            let token = base64(format!("\0{}\0{}", login.username, login.password).as_bytes());
            self.command(&format!("AUTH PLAIN {token}"))?
        } else if ext.login {
            let r = self.command("AUTH LOGIN")?;
            if r.code != 334 {
                return Err(SmtpError::Auth(r.code));
            }
            let r = self.command(&base64(login.username.as_bytes()))?;
            if r.code != 334 {
                return Err(SmtpError::Auth(r.code));
            }
            self.command(&base64(login.password.as_bytes()))?
        } else {
            return Err(SmtpError::Rejected(
                "the mail server offers no sign-in method Runewatt supports (PLAIN or LOGIN) over this connection"
                    .into(),
            ));
        };
        match r.code {
            235 => Ok(()),
            400..=499 => Err(SmtpError::Unavailable(format!(
                "the mail server couldn't check the sign-in right now (SMTP {}); try again later",
                r.code
            ))),
            code => Err(SmtpError::Auth(code)),
        }
    }

    /// Best effort: say goodbye and close TLS cleanly; errors don't matter any more.
    fn quit(&mut self) {
        if self.send(b"QUIT\r\n").is_ok() {
            let _ = self.reply();
        }
        if let Conn::Tls(tls) = &mut self.conn {
            tls.conn.send_close_notify();
            let _ = tls.conn.complete_io(&mut tls.sock);
        }
    }
}
