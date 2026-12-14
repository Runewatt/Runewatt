use crate::bindings::runewatt::lan::types::Error as LanError;
use std::fmt;

/// The contract's error (`runewatt:plugin/types.error`), returned by host calls and by your
/// handlers. Hosts may add cases in later minor versions, so match with a `_` arm.
pub use crate::bindings::runewatt::plugin::types::Error as HostError;

/// How an [`Error::needs_setup`] begins; the host and the server look for it.
pub const NOT_SET_UP: &str = "not set up yet";

#[derive(Debug)]
pub enum Error {
    /// A typed error: from a host call (denied, not-found, limit-exceeded, ...) or one of
    /// yours made with [`Error::invalid`], [`Error::unsupported`], ... Returned from a
    /// handler, the caller sees exactly this case (HA maps `invalid`/`unsupported` to a
    /// validation error, so the user sees your message).
    Host(HostError),
    /// Anything else. Returned from a handler, the caller sees an `internal` error.
    Msg(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn msg(m: impl Into<String>) -> Self {
        Error::Msg(m.into())
    }
    /// Bad input from the caller (service data, config).
    pub fn invalid(m: impl Into<String>) -> Self {
        Error::Host(HostError::Invalid(m.into()))
    }
    /// The plugin can't work until its owner sets something up: signs in, enters a token or
    /// an account. Returned from `init`, Runewatt shows the plugin as waiting for setup (not
    /// as failing), with `reason` as what to do, and starts it again when its settings change
    /// (or after an hour), instead of retrying. Write `reason` as an instruction: "sign in to
    /// Plex in the plugin's setup, or enter a token". An `invalid` error whose text starts
    /// "not set up yet: ", so older hosts show the same text.
    pub fn needs_setup(reason: impl Into<String>) -> Self {
        Error::Host(HostError::Invalid(format!("{NOT_SET_UP}: {}", reason.into())))
    }
    /// True for an [`Error::needs_setup`].
    pub fn is_needs_setup(&self) -> bool {
        self.setup_reason().is_some()
    }
    /// The reason an [`Error::needs_setup`] gives, for a status entity's `error`.
    pub fn setup_reason(&self) -> Option<&str> {
        match self {
            Error::Host(HostError::Invalid(m)) => m.strip_prefix(NOT_SET_UP)?.strip_prefix(": "),
            _ => None,
        }
    }
    /// A request this plugin doesn't implement.
    pub fn unsupported(m: impl Into<String>) -> Self {
        Error::Host(HostError::Unsupported(m.into()))
    }
    /// The thing asked about doesn't exist.
    pub fn not_found(m: impl Into<String>) -> Self {
        Error::Host(HostError::NotFound(m.into()))
    }
    /// The device or service behind this plugin can't be reached right now.
    pub fn unavailable(m: impl Into<String>) -> Self {
        Error::Host(HostError::Unavailable(m.into()))
    }
    /// True if the host refused for lack of a capability.
    pub fn is_denied(&self) -> bool {
        matches!(self, Error::Host(HostError::Denied(_)))
    }
    /// True if the host refused because a rate, count or size limit was hit.
    pub fn is_limited(&self) -> bool {
        matches!(self, Error::Host(HostError::LimitExceeded(_)))
    }
    /// True if the host doesn't support the request (an older host, or a feature it lacks).
    pub fn is_unsupported(&self) -> bool {
        matches!(self, Error::Host(HostError::Unsupported(_)))
    }
    /// The contract error a handler returns for this.
    pub fn into_wire(self) -> HostError {
        match self {
            Error::Host(h) => h,
            Error::Msg(m) => HostError::Internal(m),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Host(h) => match h {
                HostError::Denied(s) => write!(f, "permission denied: {s}"),
                HostError::NotFound(s) => write!(f, "not found: {s}"),
                HostError::Invalid(s) => write!(f, "invalid: {s}"),
                HostError::Conflict(s) => write!(f, "conflict: {s}"),
                HostError::LimitExceeded(s) => write!(f, "limit exceeded: {s}"),
                HostError::Unavailable(s) => write!(f, "unavailable: {s}"),
                HostError::Timeout(s) => write!(f, "timed out: {s}"),
                HostError::Unsupported(s) => write!(f, "not supported: {s}"),
                HostError::Internal(s) => write!(f, "internal error: {s}"),
            },
            Error::Msg(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

impl From<HostError> for Error {
    fn from(e: HostError) -> Self {
        Error::Host(e)
    }
}
/// The LAN extension has its own (identical) error type; fold it into the core one.
impl From<LanError> for Error {
    fn from(e: LanError) -> Self {
        Error::Host(match e {
            LanError::Denied(s) => HostError::Denied(s),
            LanError::NotFound(s) => HostError::NotFound(s),
            LanError::Invalid(s) => HostError::Invalid(s),
            LanError::Conflict(s) => HostError::Conflict(s),
            LanError::LimitExceeded(s) => HostError::LimitExceeded(s),
            LanError::Unavailable(s) => HostError::Unavailable(s),
            LanError::Timeout(s) => HostError::Timeout(s),
            LanError::Unsupported(s) => HostError::Unsupported(s),
            LanError::Internal(s) => HostError::Internal(s),
        })
    }
}
impl From<Error> for String {
    fn from(e: Error) -> String {
        e.to_string()
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Msg(format!("json: {e}"))
    }
}
impl From<String> for Error {
    fn from(e: String) -> Self {
        Error::Msg(e)
    }
}
impl From<&str> for Error {
    fn from(e: &str) -> Self {
        Error::Msg(e.to_string())
    }
}
impl From<std::string::FromUtf8Error> for Error {
    fn from(e: std::string::FromUtf8Error) -> Self {
        Error::Msg(format!("utf8: {e}"))
    }
}

/// `bail!("...")` returns early with an [`Error::Msg`] (the caller sees `internal`).
#[macro_export]
macro_rules! bail {
    ($($t:tt)*) => { return Err($crate::Error::Msg(format!($($t)*))) };
}

/// `invalid!("...")` returns early with [`Error::invalid`]: the caller's input was wrong.
#[macro_export]
macro_rules! invalid {
    ($($t:tt)*) => { return Err($crate::Error::invalid(format!($($t)*))) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_setup_is_an_invalid_error_the_host_recognizes() {
        let e = Error::needs_setup("sign in to Plex in the plugin's setup");
        assert!(e.is_needs_setup());
        assert_eq!(e.setup_reason(), Some("sign in to Plex in the plugin's setup"));
        assert_eq!(e.to_string(), "invalid: not set up yet: sign in to Plex in the plugin's setup");
        assert!(!Error::invalid("not set up yetx").is_needs_setup());
        assert!(!Error::unavailable("not set up yet: no").is_needs_setup());
    }
}
