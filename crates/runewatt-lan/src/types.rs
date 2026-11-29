//! Plain Rust mirrors of the runewatt:lan WIT records. Hosts convert to and
//! from their generated bindings at the boundary.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Mirrors `runewatt:plugin/types.host-error`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LanError {
    Denied(String),
    NotFound(String),
    Invalid(String),
    Conflict(String),
    LimitExceeded(String),
    Unavailable(String),
    /// A valid request this host can't do yet (an IPv6 UDP target, a backend without UDP).
    Unsupported(String),
    Internal(String),
}

impl LanError {
    pub fn message(&self) -> &str {
        match self {
            Self::Denied(m)
            | Self::NotFound(m)
            | Self::Invalid(m)
            | Self::Conflict(m)
            | Self::LimitExceeded(m)
            | Self::Unavailable(m)
            | Self::Unsupported(m)
            | Self::Internal(m) => m,
        }
    }
}

impl fmt::Display for LanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied(m) => write!(f, "permission denied: {m}"),
            Self::NotFound(m) => write!(f, "not found: {m}"),
            Self::Invalid(m) => write!(f, "invalid: {m}"),
            Self::Conflict(m) => write!(f, "conflict: {m}"),
            Self::LimitExceeded(m) => write!(f, "limit exceeded: {m}"),
            Self::Unavailable(m) => write!(f, "unavailable: {m}"),
            Self::Unsupported(m) => write!(f, "not supported: {m}"),
            Self::Internal(m) => write!(f, "internal: {m}"),
        }
    }
}

impl std::error::Error for LanError {}

pub type LanResult<T> = Result<T, LanError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// `runewatt:lan/tls.trust`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trust {
    PublicRoots,
    CaPem(String),
    CertSha256(String),
    TrustOnFirstUse,
}

/// `runewatt:lan/tls.tls-options`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsOptions {
    pub trust: Trust,
    pub server_name: Option<String>,
    pub verify_hostname: bool,
    pub client_identity: Option<String>,
}

/// `runewatt:plugin/types.http-request`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout_ms: Option<u32>,
}

/// `runewatt:plugin/types.http-response`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// `runewatt:lan/discovery.mdns-service`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdnsService {
    pub instance_name: String,
    pub service_type: String,
    pub hostname: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub txt: Vec<(String, String)>,
}

/// `runewatt:lan/discovery.ssdp-response`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsdpResponse {
    pub address: String,
    pub location: String,
    pub search_target: String,
    pub usn: String,
    pub server: Option<String>,
    pub headers: Vec<(String, String)>,
}

/// `runewatt:lan/keystore.key-algorithm`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyAlgorithm {
    EcdsaP256,
    Rsa2048,
    Ed25519,
}

/// An accepted inbound connection: the session handle and the client's address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundConn {
    pub conn: u32,
    pub peer: String,
}

/// A datagram a runewatt:udp socket received.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Datagram {
    /// The sender's address (an IP literal).
    pub address: String,
    pub port: u16,
    pub data: Vec<u8>,
}
