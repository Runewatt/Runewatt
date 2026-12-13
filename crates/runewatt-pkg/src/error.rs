use thiserror::Error;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid manifest: {0}")]
    Manifest(String),
    #[error("invalid package: {0}")]
    Package(String),
    #[error("package exceeds limit: {0}")]
    Limit(String),
    #[error("digest mismatch for {what}: expected {expected}, got {actual}")]
    Digest { what: String, expected: String, actual: String },
    #[error("signature error: {0}")]
    Signature(String),
    #[error("untrusted package: {0}")]
    Untrusted(String),
    #[error("incompatible plugin API {api}; host supports {supported}")]
    IncompatibleApi { api: String, supported: String },
    #[error("not found: {0}")]
    NotFound(String),
    #[error("update of {id} requests new capabilities that need approval: {new:?}")]
    NeedsApproval { id: String, new: Vec<String> },
    /// An install/update would change what the user consented to. The diff says
    /// exactly what (new capabilities, wider network allowlist, new entity
    /// domains, ...) so a UI can show a re-consent prompt.
    #[error("{id} needs re-consent: {}", diff.summary().join("; "))]
    NeedsConsent { id: String, diff: Box<crate::consent::ConsentDiff> },
    #[error("refusing to downgrade {id} from {from} to {to} (pass allow_downgrade)")]
    Downgrade { id: String, from: String, to: String },
    #[error("{id}@{version} has been revoked: {reason}")]
    Revoked { id: String, version: String, reason: String },
    /// The package declares service domains other plugins hold ([`crate::domains`]).
    #[error("{id} can't be installed: {}", refused.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    DomainsTaken { id: String, refused: Vec<crate::domains::DomainRefusal> },
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("index error: {0}")]
    Index(String),
    /// The index (or its cached last-good copy) is past its `expires_at`.
    #[error("index {name} is stale: {reason}")]
    IndexStale { name: String, reason: String },
    #[error("fetch error: {0}")]
    Fetch(String),
    #[error("provenance error: {0}")]
    Provenance(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
}
