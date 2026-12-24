//! Runewatt plugin packages (`.rwp`).
//!
//! An `.rwp` is a zip archive:
//!
//! ```text
//! runewatt-plugin.json        manifest (pins sha256 of every other file)
//! plugin.wasm               the component (wasm32-wasip2), name set by `entry`
//! assets/...                optional icon, translations, UI assets
//! signatures/<key-id>.json  zero or more detached ed25519 signatures
//! ```
//!
//! The *manifest digest* (sha256 of the manifest bytes) is the package's content
//! address: because the manifest pins every file's digest, signing the manifest
//! digest signs the whole package. Signature files are excluded from the digest
//! so signatures can be added without changing the package identity.

pub mod app_theme;
pub mod ble;
pub mod capability;
pub mod code_card;
pub mod config_schema;
pub mod consent;
pub mod dashboard;
mod dashboard_calendar;
pub mod dashboard_floorplan;
pub mod dashboard_gauge;
pub mod dashboard_home;
pub mod dashboard_suggestion;
pub mod dashboard_theme;
pub mod discovery;
pub mod domains;
pub mod error;
pub mod i18n;
pub mod index;
pub mod install;
pub mod lan;
pub mod manifest;
#[cfg(feature = "net")]
pub mod net;
pub mod official_ids;
pub mod pack_fonts;
pub mod package;
pub mod plugin_ui;
pub mod provenance;
pub mod serial;
pub mod setup;
pub mod sign;
#[cfg(feature = "sigstore")]
mod sigstore_crypto;
pub mod theme_pack;
pub mod theme_text;
mod util;
pub mod wasm_shape;
#[cfg(test)]
mod web_rules;

pub use capability::{Capability, CapabilityRequest, Risk, is_core_event};
pub use consent::{ConsentDiff, ConsentProfile, SignerChange};
pub use error::{Error, Result};
pub use index::{
    Index, IndexCache, IndexPlugin, IndexPolicy, IndexSignature, IndexVersion, PluginSource, PluginStats,
    ProvenancePolicy, Revocation, ServerArchive, ServerRelease, Source,
};
pub use install::{
    Approval, CommitOptions, Fetcher, InstallPlan, Installer, LocalFetcher, LockEntry, Lockfile, PlanKind,
};
pub use lan::{LanCapability, LanPort, LanTarget};
pub use manifest::{
    MANIFEST_FILE, MANIFEST_FORMAT, MANIFEST_FORMAT_BASE, MANIFEST_VERSION, Manifest, PackageKind, format_supported,
};
pub use package::{Package, PackageLimits};
pub use provenance::{ProvenanceInfo, TrustTier};
pub use sign::{SecretKeyFile, Signature, TrustStore, TrustedKey, Verification, VerifyPolicy};
pub use util::{glob_match, sha256_digest};
pub use wasm_shape::{ShapeError, ShapeLimits, ShapeReport, check_component};
