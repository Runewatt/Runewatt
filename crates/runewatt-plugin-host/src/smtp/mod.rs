//! Sending email for plugins (the `runewatt:smtp@0.1.0` draft in `wit/smtp/v0.1.0`).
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
//! Who may reach which server is decided before this runs, by the transport: internet
//! servers under `network:http` and `network.allow`, LAN servers under a `lan:tcp` grant,
//! and [`Security::Plain`] only for a LAN server whose admin allowed it.
pub mod client;
pub mod message;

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

/// Why a send failed. The text is safe to show and log: it never contains the password,
/// the message or what the server said.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum SmtpError {
    /// The request itself is wrong; nothing was sent.
    #[error("{0}")]
    Invalid(String),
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
}
