//! Email through the host (`runewatt:smtp@0.1.0`). The host speaks SMTP and writes the
//! message from checked parts; the plugin passes the server settings and what to send.
//! Declare `"extensions": ["runewatt:smtp@0.1.0"]` in the manifest, plus how the server is
//! reached:
//!
//! * an internet server: `network:http`, with the host in `network.allow` (usually
//!   `"{config.host}"`); always implicit TLS or STARTTLS, verified by the platform;
//! * a LAN server (a private address, or a name ending in `.local`, `.lan` or `.home.arpa`,
//!   or without a dot): `runewatt:lan@0.1.0` and a `lan:tcp:{config.host}:{config.port}`
//!   grant. [`Security::Plain`] works only here, and never with a username or password.
//!
//! The host limits how many sessions (sends and checks) a plugin runs per hour; past that,
//! calls fail with [`SmtpError::LimitExceeded`].
//!
//! ```ignore
//! let server = Server {
//!     host: "smtp.example.com".into(),
//!     port: 587,
//!     security: Security::Starttls,
//!     username: Some("me@example.com".into()),
//!     password: Some(password),
//!     timeout_ms: 0,
//! };
//! smtp::send(&server, &Mail {
//!     sender: "me@example.com".into(),
//!     sender_name: Some("Runewatt".into()),
//!     recipients: vec!["you@example.org".into()],
//!     subject: "Garage door".into(),
//!     body: "The garage door has been open for 10 minutes.".into(),
//! })?;
//! ```
use crate::bindings::runewatt::smtp::smtp as host;
use crate::{Error, HostError};
pub use host::{Error as SmtpError, Mail, Security, Server};

/// Send one message. Every recipient gets it, or none does.
pub fn send(server: &Server, mail: &Mail) -> Result<(), SmtpError> {
    host::send(server, mail)
}

/// Connect, secure the connection and sign in, then quit without sending: a setup test.
pub fn check(server: &Server) -> Result<(), SmtpError> {
    host::check(server)
}

impl SmtpError {
    /// A sentence for a log line or a status entity. Never contains the password or what
    /// the server said.
    pub fn message(&self) -> String {
        match self {
            SmtpError::Auth(code) => format!("the mail server refused the username or password ({code})"),
            SmtpError::Invalid(m)
            | SmtpError::Denied(m)
            | SmtpError::Insecure(m)
            | SmtpError::Rejected(m)
            | SmtpError::Unavailable(m)
            | SmtpError::LimitExceeded(m) => m.clone(),
        }
    }

    /// True when trying again later may work (the network, the server or the budget).
    pub fn is_transient(&self) -> bool {
        matches!(self, SmtpError::Unavailable(_) | SmtpError::LimitExceeded(_))
    }
}

impl From<SmtpError> for Error {
    fn from(e: SmtpError) -> Self {
        let m = e.message();
        Error::Host(match e {
            SmtpError::Invalid(_) | SmtpError::Insecure(_) | SmtpError::Rejected(_) => HostError::Invalid(m),
            SmtpError::Denied(_) => HostError::Denied(m),
            SmtpError::LimitExceeded(_) => HostError::LimitExceeded(m),
            SmtpError::Auth(_) | SmtpError::Unavailable(_) => HostError::Unavailable(m),
        })
    }
}
