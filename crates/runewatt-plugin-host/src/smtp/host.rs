//! `runewatt:smtp` in the plugin host: who may reach which mail server, the per-plugin
//! budget, and the two transports a session runs on.
//!
//! * Internet servers: `network:http` with the host in `network.allow` (checked here as for an
//!   HTTPS request to it, then again by the bridge), a connection the bridge opened to a
//!   public address it resolved and pinned, and TLS verified by the bridge's platform verifier.
//!   Never plain.
//! * LAN servers ([`super::is_lan_host`]): a plain TCP connection through the plugin's LAN
//!   session, so its `lan:tcp` grant, LAN-only address rules, audit and connection limits
//!   apply (and the LAN agent, where there is one). TLS runs on top of it here, with the same
//!   verifier. Plain is allowed only here, and never with a login.
//!
//! Sessions are one at a time per plugin and draw on a token bucket in host policy; checks
//! count as sessions, so a plugin can't guess passwords quickly either.
use super::{Mail, Server, SmtpError, Stamp, client, prepare};
use crate::bridge::{BridgeError, SmtpStream};
use crate::runtime::{HostSide, TokenBucket, lock_lan};
use std::io::{ErrorKind, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The name this host gives in EHLO. Submission servers don't check it.
const HELO: &str = "localhost";

/// A plugin's SMTP budget: lives as long as the plugin is loaded, across restarts.
#[derive(Default)]
pub(crate) struct Budget {
    bucket: Mutex<Option<TokenBucket>>,
    /// One session at a time.
    turn: tokio::sync::Mutex<()>,
}

impl Budget {
    fn take(&self, policy: &crate::policy::HostPolicy) -> bool {
        let mut bucket = self.bucket.lock().unwrap();
        bucket
            .get_or_insert_with(|| TokenBucket::new(policy.smtp_sessions_per_hour / 3600.0, policy.smtp_session_burst))
            .take()
    }
}

fn from_bridge(e: BridgeError) -> SmtpError {
    match e {
        BridgeError::Denied(m) => SmtpError::Denied(m),
        BridgeError::Invalid(m) => SmtpError::Invalid(m),
        BridgeError::LimitExceeded(m) => SmtpError::LimitExceeded(m),
        BridgeError::Timeout(_) => SmtpError::Unavailable("the mail server did not answer in time".into()),
        e => SmtpError::Unavailable(e.to_string()),
    }
}

/// A stream whose reads and writes all end by one deadline, so a server that answers a byte
/// at a time can't stretch a session past its timeout.
pub(crate) struct Bounded<S: SmtpStream> {
    inner: S,
    deadline: Instant,
}

impl<S: SmtpStream> Bounded<S> {
    pub(crate) fn new(inner: S, timeout: Duration) -> Self {
        Bounded { inner, deadline: Instant::now() + timeout }
    }
    fn arm(&mut self) -> std::io::Result<()> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        self.inner.set_timeout(Some(left))
    }
}

impl<S: SmtpStream> Read for Bounded<S> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.arm()?;
        self.inner.read(buf)
    }
}

impl<S: SmtpStream> Write for Bounded<S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.arm()?;
        self.inner.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl SmtpStream for Box<dyn SmtpStream> {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> std::io::Result<()> {
        (**self).set_timeout(timeout)
    }
}

/// A connection held by the plugin's LAN session, as a blocking stream. The session is
/// locked per read or write only, so other LAN calls of the plugin carry on meanwhile.
/// Dropping it closes the connection.
pub(crate) struct LanStream {
    lan: Arc<Mutex<runewatt_lan::LanSession>>,
    handle: u32,
    timeout_ms: u32,
}

impl SmtpStream for LanStream {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> std::io::Result<()> {
        self.timeout_ms = timeout.map_or(u32::MAX, |t| t.as_millis().clamp(1, u128::from(u32::MAX)) as u32);
        Ok(())
    }
}

impl Read for LanStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let max = buf.len().min(16 * 1024) as u32;
        let data = lock_lan(&self.lan)
            .tcp_read(self.handle, max, self.timeout_ms)
            .map_err(|e| std::io::Error::new(ErrorKind::ConnectionAborted, e.to_string()))?;
        if data.is_empty() {
            return Err(ErrorKind::TimedOut.into());
        }
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        Ok(n)
    }
}

impl Write for LanStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        lock_lan(&self.lan)
            .tcp_write(self.handle, buf)
            .map_err(|e| std::io::Error::new(ErrorKind::ConnectionAborted, e.to_string()))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for LanStream {
    fn drop(&mut self) {
        lock_lan(&self.lan).tcp_close(self.handle);
    }
}

impl HostSide {
    /// One `runewatt:smtp` call: send `mail`, or with `None` only check the server.
    pub(crate) async fn smtp(&self, server: Server, mail: Option<Mail>) -> Result<(), SmtpError> {
        server.check()?;
        // Everything about the message is checked before anything is connected.
        let prepared = mail.as_ref().map(|m| prepare(m, Stamp::now())).transpose()?;
        let shared = &self.shared;
        let policy = shared.policy.clone();
        let max = policy.smtp_max_timeout;
        let timeout = match server.timeout_ms {
            0 => max,
            ms => Duration::from_millis(u64::from(ms)).min(max),
        };
        let lan = super::is_lan_host(&server.host);
        // Refuse what can't be allowed before spending budget on it.
        if lan {
            if shared.lan.is_none() {
                return Err(SmtpError::Denied(format!(
                    "{} is a LAN mail server: the plugin needs \"extensions\": [\"{}\"] and a lan:tcp grant",
                    server.host,
                    runewatt_lan::EXTENSION
                )));
            }
        } else {
            if server.security == super::Security::Plain {
                return Err(SmtpError::Insecure(
                    "mail to an internet server always uses TLS; plain is only for LAN servers".into(),
                ));
            }
            // The same grant and allowlist check as an HTTPS request to the server.
            let host = server.bare_host();
            let authority = if host.contains(':') { format!("[{host}]") } else { host.to_owned() };
            shared
                .http_request("GET".into(), format!("https://{authority}:{}/", server.port), vec![], None, Some(1))
                .map_err(from_bridge)?;
        }
        let _turn = tokio::time::timeout(timeout, shared.smtp.turn.lock())
            .await
            .map_err(|_| SmtpError::LimitExceeded("another message from this plugin is still being sent".into()))?;
        if !shared.smtp.take(&policy) {
            return Err(SmtpError::LimitExceeded(format!(
                "this plugin has sent too much mail; at most {} sessions an hour",
                policy.smtp_sessions_per_hour
            )));
        }
        let tls = shared.bridge.smtp_tls().map_err(from_bridge)?;
        let deadline = Instant::now() + timeout;
        let stream: Box<dyn SmtpStream> = if lan {
            Box::new(self.smtp_lan_connect(&server, timeout).await?)
        } else {
            let connect = shared.bridge.smtp_connect(&shared.id, server.bare_host(), server.port, timeout);
            tokio::time::timeout(timeout, connect)
                .await
                .map_err(|_| SmtpError::Unavailable("the mail server did not answer in time".into()))?
                .map_err(from_bridge)?
        };
        let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
        let result = tokio::task::spawn_blocking(move || {
            let session = client::Session {
                server_name: server.bare_host(),
                security: server.security,
                login: server.login.as_ref(),
                tls,
                helo: HELO,
            };
            client::run(Bounded::new(stream, left), &session, prepared.as_ref())
        })
        .await
        .unwrap_or_else(|_| Err(SmtpError::Unavailable("the mail session failed".into())));
        if lan {
            self.smtp_flush_lan().await;
        }
        result
    }

    /// Connect through the plugin's LAN session (its grant, rules, audit and limits).
    async fn smtp_lan_connect(&self, server: &Server, timeout: Duration) -> Result<LanStream, SmtpError> {
        let lan = self.shared.lan.clone().ok_or_else(|| SmtpError::Denied("no LAN session".into()))?;
        let host = server.bare_host().to_owned();
        let port = server.port;
        let connect_ms = timeout.as_millis().min(u128::from(u32::MAX)) as u32;
        let connected = tokio::task::spawn_blocking(move || {
            let handle = lock_lan(&lan).tcp_connect(&host, port, None, connect_ms);
            handle.map(|handle| LanStream { lan, handle, timeout_ms: connect_ms })
        })
        .await
        .map_err(|_| SmtpError::Unavailable("the LAN connection failed".into()))?;
        match connected {
            Ok(stream) => Ok(stream),
            Err(e) => {
                self.smtp_flush_lan().await;
                Err(from_bridge(crate::runtime::lan_err(e)))
            }
        }
    }

    /// Publish what the LAN session logged (new targets) and persist its state.
    async fn smtp_flush_lan(&self) {
        let Some(lan) = self.shared.lan.clone() else { return };
        let (logs, state) = {
            let mut s = lock_lan(&lan);
            let logs = s.take_logs();
            (logs, s.take_dirty().then(|| s.export_state()))
        };
        crate::runtime::flush_lan(&self.shared, logs, state).await;
    }
}
