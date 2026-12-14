//! Sending email for plugins (`runewatt:smtp@0.1.0`, `wit/smtp/v0.1.0`).
//!
//! The host, not the plugin, speaks SMTP: a plugin hands over the server settings and the
//! parts of one message, and gets back whether the server took it. That keeps every
//! guarantee here independent of plugin code:
//!
//! * [`message::prepare`] writes the headers from checked parts (strict ASCII addresses,
//!   no control characters in any header text, encoded words for anything else, a base64
//!   body), so a plugin can't inject headers, recipients or a second message.
//! * [`client::run`] never sends credentials or mail without TLS unless the caller chose
//!   [`Security::Plain`], and never sends a password at all without TLS. STARTTLS is
//!   required when asked for (no fallback when the server doesn't offer it), and bytes
//!   that arrive before the TLS handshake are refused (no response injection).
//! * Every recipient must be accepted or nothing is sent (RSET, then QUIT).
//! * Errors carry reply codes and fixed text, never the server's words, the password or
//!   the message.
//!
//! Who may reach which server is decided before this runs, by the transport ([`host`]):
//! internet servers under `network:http` and `network.allow`, at public addresses the
//! server resolved and pinned; LAN servers ([`is_lan_host`]) under a `lan:tcp` grant through
//! the plugin's LAN session; and [`Security::Plain`] only for a LAN server, without a login.
pub mod client;
pub(crate) mod host;
pub mod message;

#[cfg(test)]
mod host_tests;
#[cfg(test)]
mod tests;

pub use client::{Session, run};
pub use message::{
    MAX_BODY_BYTES, MAX_MESSAGE_BYTES, MAX_RECIPIENTS, MAX_SUBJECT_CHARS, Mail, Prepared, Stamp, prepare,
};

/// How the connection is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Security {
    /// TLS from the first byte (port 465).
    ImplicitTls,
    /// Plain greeting, then STARTTLS before anything else (port 587). Required, never optional.
    StartTls,
    /// No TLS. Only for LAN servers the admin allowed; never with a password.
    Plain,
}

/// Credentials for AUTH PLAIN or AUTH LOGIN.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Login {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login").field("username", &self.username).field("password", &"<redacted>").finish()
    }
}

impl Login {
    /// Usable in AUTH PLAIN (NUL separated) and AUTH LOGIN: 1–256 bytes, no control characters.
    pub fn check(&self) -> Result<(), SmtpError> {
        let ok = |s: &str| (1..=256).contains(&s.len()) && !s.chars().any(char::is_control);
        if ok(&self.username) && ok(&self.password) {
            Ok(())
        } else {
            Err(SmtpError::Invalid(
                "the username and password must be 1 to 256 bytes, without control characters".into(),
            ))
        }
    }
}

/// One mail server as a plugin configured it (`runewatt:smtp` `server`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Server {
    /// The host name or address as configured; the certificate must match it.
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub login: Option<Login>,
    /// Bound on the whole session (0: the host's limit). Clamped by host policy.
    pub timeout_ms: u32,
}

impl Server {
    /// What can be checked without connecting: a usable host and port, a usable login, and
    /// no login without TLS.
    pub fn check(&self) -> Result<(), SmtpError> {
        let host = self.host.trim_matches(['[', ']']);
        let name_ok = (1..=253).contains(&host.len())
            && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:_".contains(&b))
            && !host.starts_with(['-', '.']);
        if !name_ok || rustls::pki_types::ServerName::try_from(host).is_err() {
            return Err(SmtpError::Invalid("the mail server must be a host name or an IP address".into()));
        }
        if self.port == 0 {
            return Err(SmtpError::Invalid("the mail server port must be 1 to 65535".into()));
        }
        if let Some(login) = &self.login {
            login.check()?;
            if self.security == Security::Plain {
                return Err(SmtpError::Insecure(
                    "a password is never sent without TLS; use implicit TLS or STARTTLS".into(),
                ));
            }
        }
        Ok(())
    }

    /// The host without the brackets of an IPv6 literal.
    pub fn bare_host(&self) -> &str {
        self.host.trim_matches(['[', ']'])
    }
}

/// Whether `host` names a LAN server: a private or link-local address, or a name that only
/// means something on the local network (`.local`, `.lan`, `.home.arpa`, no dot). Those go
/// through the plugin's LAN session and its `lan:tcp` grant; everything else is an internet
/// server under `network:http`. A public name that resolves to a private address is neither:
/// the internet path refuses it, and the LAN path never sees it.
pub fn is_lan_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => runewatt_lan::policy::is_private(ip),
        Err(_) => runewatt_lan::policy::is_lan_name(host),
    }
}

/// Why a send failed. The text is safe to show and log: it never contains the password,
/// the message or what the server said.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum SmtpError {
    /// The request itself is wrong; nothing was sent.
    #[error("{0}")]
    Invalid(String),
    /// The plugin may not reach this server (grant, allowlist or address); nothing was sent.
    #[error("{0}")]
    Denied(String),
    /// Going on would have meant sending without TLS; nothing was sent.
    #[error("{0}")]
    Insecure(String),
    /// The server refused the username or password.
    #[error("the mail server refused the username or password (SMTP {0})")]
    Auth(u16),
    /// The server refused the sender, a recipient or the message for good.
    #[error("{0}")]
    Rejected(String),
    /// The server or network failed, or answered "try later". The message may or may not
    /// have been sent only when the text says delivery is unconfirmed.
    #[error("{0}")]
    Unavailable(String),
    /// The plugin used up its sending budget; nothing was sent.
    #[error("{0}")]
    LimitExceeded(String),
}
