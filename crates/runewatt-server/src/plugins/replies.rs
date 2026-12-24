//! What the `runewatt/plugins/*` commands and events answer with (REST and WebSocket alike).
//!
//! The web app's types are written from these (and from the packages' and the plugin host's
//! own: `Setup`, `DashboardSuggestion`, `WorkerStatus`, …) by `web_types.rs`, so a field added,
//! renamed or dropped here reaches it, and its type check says what no longer fits.
//! `config_schema` is a JSON Schema: the app describes the part it reads itself
//! (`web/src/plugins/types.ts`).

pub(crate) use crate::automations::replies::reply;

use super::discovery::Device;
use super::inspect::Port;
use super::inventory::Host;
use super::updates::Held;
use runewatt_pkg::config_schema::ConfigField;
use runewatt_pkg::consent::{DefaultChange, SignerChange};
use runewatt_pkg::dashboard_suggestion::DashboardSuggestion;
use runewatt_pkg::index::PluginStats;
use runewatt_pkg::manifest::PackageKind;
use runewatt_pkg::plugin_ui::UiPage;
use runewatt_pkg::setup::Setup;
use runewatt_pkg::{PlanKind, Risk, TrustTier};
use runewatt_plugin_host::ipc::WorkerStatus;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::ops::Not;

// ------------------------------------------------------------- a plugin, installed or not

/// One thing a plugin asks to be allowed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct CapabilityRequest {
    /// The kind of capability, for its words and risk: `network:http`, `entities:read`, …
    pub id: String,
    /// The exact grant from the manifest, such as `entities:read:light.*`: what is approved.
    pub capability: String,
    /// What it is limited to, such as a list of hosts or a domain.
    pub scope: Vec<String>,
    /// The author's reason, shown as they wrote it.
    pub justification: String,
    /// It can be declined without breaking the plugin.
    pub optional: bool,
    #[cfg_attr(test, ts(inline))]
    pub risk: Risk,
}

/// How much a package can be trusted, strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "TrustTier"))]
#[serde(rename_all = "lowercase")]
pub(crate) enum Tier {
    /// In a signed catalog, and its build checked against the workflow the catalog names.
    Verified,
    /// From a GitHub repository an admin typed (or the community catalog names), built by one
    /// of its workflows.
    Repo,
    /// Signed by a key in the trust store.
    Signed,
    /// In a signed catalog, but neither of those.
    Community,
    /// A file or link the admin supplied.
    Sideloaded,
}

impl From<TrustTier> for Tier {
    fn from(t: TrustTier) -> Self {
        match t {
            TrustTier::Verified => Tier::Verified,
            TrustTier::Signed => Tier::Signed,
            TrustTier::Community => Tier::Community,
            TrustTier::Sideloaded => Tier::Sideloaded,
        }
    }
}

/// Where a package comes from, and what vouches for it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct Provenance {
    pub tier: Tier,
    /// One line for people, such as "Signed by Alice (3f2a…)".
    pub label: String,
    /// The build itself was checked (a Sigstore attestation a signed catalog pins).
    pub verified: bool,
    /// Signed by a key in the trust store.
    pub signed: bool,
    /// The name of the trusted key that signed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub signer: Option<String>,
    /// Signers whose keys aren't in the trust store.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<String>>"))]
    pub untrusted_signers: Vec<String>,
    /// Where it was built: only from a checked build, never from the manifest.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub source_repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub workflow: Option<String>,
    /// Where the attestation is in Rekor, the public log.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub transparency_log_index: Option<u64>,
    /// What the manifest claims (the packager's word, unchecked).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub claimed_author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub claimed_repo: Option<String>,
    /// The GitHub repository it was installed from or looked up in (`github.com/alice/thermo`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub github_repo: Option<String>,
    /// SHA-256 of the `.rwp`, in hex.
    pub digest: String,
}

/// A kind of entity a plugin creates.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct ConsentDomain {
    pub domain: String,
    /// Locks, alarms, covers, cameras and the like.
    pub sensitive: bool,
}

/// A page a plugin adds to the app.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct ConsentPage {
    pub title: String,
    pub placements: Vec<String>,
    pub services: Vec<String>,
}

/// What the owner agrees to besides capabilities.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct Consent {
    /// The service and event namespaces the plugin owns.
    pub domains: Vec<String>,
    pub entity_domains: Vec<ConsentDomain>,
    pub network_allow: Vec<String>,
    pub allow_insecure_http: bool,
    pub memory_mb: u32,
    pub storage_kb: u32,
    /// The settings its config schema declares.
    pub config_fields: Vec<ConfigField>,
    pub ui_pages: Vec<ConsentPage>,
}

/// A capability a new version asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct NewCapability {
    pub capability: String,
    #[cfg_attr(test, ts(inline))]
    pub risk: Risk,
    pub justification: String,
    /// As on a `CapabilityRequest`, so it can be said in words.
    pub id: String,
    pub scope: Vec<String>,
}

/// What a new version asks for beyond what was approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ConsentDiff"))]
pub(crate) struct DiffReply {
    pub new_capabilities: Vec<NewCapability>,
    pub removed_capabilities: Vec<String>,
    pub network_allow_added: Vec<String>,
    pub insecure_http_enabled: bool,
    pub domains_added: Vec<String>,
    pub entity_domains_added: Vec<String>,
    pub sensitive_entity_domains_added: Vec<String>,
    /// Settings a grant reads whose default the update changes.
    pub grant_defaults_changed: Vec<DefaultChange>,
    /// Set when the package isn't signed by whoever signed the installed copy.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub signer_changed: Option<SignerChange>,
    /// All of it in words, a line each.
    pub summary: Vec<String>,
    #[cfg_attr(test, ts(inline))]
    pub max_risk: Risk,
}

/// What installing a package would do.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct InstallPlan {
    pub kind: PlanKind,
    pub needs_consent: bool,
    /// null for a fresh install.
    pub diff: Option<DiffReply>,
    pub consent: Consent,
}

/// What a plugin is for, from its keywords.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PluginCategory"))]
#[serde(rename_all = "lowercase")]
pub(crate) enum Category {
    Climate,
    Lights,
    Energy,
    Media,
    Security,
    Weather,
    Presence,
    Sensors,
    Shades,
    Storage,
    Theme,
    Utility,
}

/// A theme in a theme pack.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PackTheme {
    pub id: String,
    pub name: String,
    #[cfg_attr(test, ts(type = "'light' | 'dark'"))]
    pub scheme: String,
    /// Its colors by name, for the preview.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional, type = "Record<string, string>"))]
    pub palette: Option<Value>,
    /// Themes of one family are light and dark, or other variants, of each other.
    pub family: Option<String>,
    pub variant: Option<String>,
    /// An app theme (Settings › Appearance) rather than a dashboard theme.
    #[serde(skip_serializing_if = "Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub app: bool,
}

/// A dashboard template in a theme pack.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PackTemplate {
    pub id: String,
    pub title: String,
}

/// A service a template's buttons call.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PackAction {
    pub service: String,
    /// It always asks for confirmation.
    pub sensitive: bool,
}

/// What a theme pack contains.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct ThemePackSummary {
    pub themes: Vec<PackTheme>,
    pub templates: Vec<PackTemplate>,
    pub actions: Vec<PackAction>,
    pub images: usize,
    /// Why the pack can't be read (the rest is empty then).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub error: Option<String>,
}

/// The GitHub release a plugin was looked up in or installed from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct GithubRelease {
    /// `owner/repo`
    pub repo: String,
    pub tag: String,
    /// The release file (only when looked up).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub file: Option<String>,
}

/// The GitHub repository a community plugin (or a GitHub lookup) comes from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PluginSource {
    /// `owner/repo`
    pub repo: String,
    /// GitHub's id for it (only from a catalog).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub repo_id: Option<u64>,
    /// `owner/repo` this repository is a fork of.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub fork_of: Option<String>,
    /// Its owner archived it: read-only, no more fixes.
    #[serde(skip_serializing_if = "Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub archived: bool,
}

impl From<&runewatt_pkg::index::PluginSource> for PluginSource {
    fn from(s: &runewatt_pkg::index::PluginSource) -> Self {
        PluginSource {
            repo: s.repo.clone(),
            repo_id: Some(s.repo_id),
            fork_of: s.fork_of.clone(),
            archived: s.archived,
        }
    }
}

/// Another plugin this one's name or id looks like.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SimilarPlugin {
    pub id: String,
    pub name: String,
}

/// Another catalog's plugin with this id: installing this one would take its place.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SameIdPlugin {
    pub id: String,
    pub name: String,
    pub catalog: String,
}

/// A plugin that can be installed: from a catalog, or looked up on GitHub.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct RegistryPlugin {
    /// `theme`: a theme pack, appearance only: no wasm, no permissions.
    #[cfg_attr(test, ts(type = "'plugin' | 'theme'"))]
    pub kind: PackageKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub theme_pack: Option<ThemePackSummary>,
    /// What to inspect, plan and install: `id@version`, or `github:owner/repo@version`.
    #[serde(rename = "ref")]
    pub reference: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub summary: String,
    pub category: Category,
    pub tags: Vec<String>,
    pub capabilities: Vec<CapabilityRequest>,
    /// Left out where the package itself wasn't read (`listing_only`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub consent: Option<Consent>,
    /// The JSON Schema of its settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional, type = "JsonSchema"))]
    pub config_schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub setup: Option<Setup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub dashboard_suggestion: Option<DashboardSuggestion>,
    pub provenance: Provenance,
    pub size_bytes: u64,
    /// ISO time, or empty when it isn't known.
    pub updated: String,
    /// The languages its text is translated into, English first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<String>>"))]
    pub languages: Vec<String>,
    /// Described from a network catalog's words alone; inspect it before installing.
    #[serde(skip_serializing_if = "Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub listing_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub github: Option<GithubRelease>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub source: Option<PluginSource>,
    /// Public numbers from GitHub and release dates, as of a day.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub stats: Option<PluginStats>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<SimilarPlugin>>"))]
    pub similar_to: Vec<SimilarPlugin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub same_id_as: Option<SameIdPlugin>,
}

/// How an installed plugin is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS, serde::Deserialize), ts(rename = "PluginStatus"))]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    Running,
    Starting,
    /// Its start-up said no (the network is down, a device doesn't answer); it tries again on
    /// its own.
    Retrying,
    Stopped,
    Crashed,
    Disabled,
    /// The installed package can no longer be loaded.
    Invalid,
    /// An enabled theme pack: nothing runs.
    Active,
}

/// What a plugin uses.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PluginResources {
    pub cpu_pct: f64,
    pub mem_bytes: u64,
    pub mem_limit_bytes: u64,
    pub restarts: u64,
    /// Host memory the plugin pins through its entities' state, and its budget (review H1).
    pub state_bytes: u64,
    pub state_bytes_limit: u64,
    /// State writes refused by the rate limit or the budget.
    pub writes_refused: u64,
    /// Service calls that missed their deadline.
    pub call_timeouts: u64,
}

/// A newer release an installed plugin can take from Runewatt's own catalogs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PluginUpdate {
    /// What to inspect, plan and install (`id@version`).
    #[serde(rename = "ref")]
    pub reference: String,
    pub version: String,
    pub held: Held,
    /// The owner has to approve it: counted on the navigation.
    pub needs_ok: bool,
    /// Why it waits, in the server's own words (English).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub reason: Option<String>,
    /// What it asks for beyond what was approved, when that's why it waits.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub changes: Option<DiffReply>,
}

/// An installed plugin: everything about its package, and how it's doing here.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct InstalledPlugin {
    #[serde(flatten)]
    pub plugin: RegistryPlugin,
    pub plugin_id: String,
    pub status: Status,
    /// It waits for its owner: settings it requires are empty, or its setup says so.
    pub needs_setup: bool,
    /// The capabilities that were approved.
    pub grants: Vec<String>,
    /// How many entities it has.
    pub entities: usize,
    pub resources: PluginResources,
    /// The settings it runs with, without its secrets.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional, type = "Record<string, unknown>"))]
    pub config: Option<Value>,
    /// Which secret settings are set; they're never sent back. For a list of objects, one
    /// `{field: set}` per entry, in the list's order.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional, type = "Record<string, boolean | Record<string, boolean>[]>"))]
    pub config_secrets: Option<Value>,
    /// The asker may not see the settings (`view_for` leaves them out and sets this).
    #[serde(skip_serializing_if = "Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub config_hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub last_error: Option<String>,
    /// Things the owner should look at, such as an entity id another plugin holds.
    pub warnings: Vec<String>,
    /// Why the catalog revoked it, if it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub revoked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub update: Option<PluginUpdate>,
    /// Only for a package that can no longer be loaded (`invalid`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub package_sha256: Option<String>,
}

/// How a plugin is doing now, every couple of seconds (`runewatt/plugins/subscribe`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PluginStatsEvent {
    pub plugin_id: String,
    pub status: Status,
    pub resources: PluginResources,
    pub needs_setup: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub last_error: Option<String>,
}

/// A release that waits for the owner's approval.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct HeldRelease {
    pub id: String,
    pub version: String,
}

/// How many enabled plugins need their owner, and why.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PluginAttention {
    /// Waiting for setup.
    pub setup: usize,
    /// Stopped working.
    pub broken: usize,
    pub updates: Vec<HeldRelease>,
}

/// What needs the owner's attention, now and on change (`runewatt/plugins/attention`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct Attention {
    pub plugins: PluginAttention,
}

// ------------------------------------------------------------- catalogs and GitHub

/// One network catalog's state.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct RemoteCatalog {
    pub configured: bool,
    pub name: Option<String>,
    pub fresh: bool,
    pub stale: bool,
    pub signer: Option<String>,
    /// Unix seconds.
    pub generated_at: Option<u64>,
    pub expires_at: Option<u64>,
    /// How many plugins it lists.
    pub plugins: usize,
    pub last_attempt: Option<u64>,
    pub problem: Option<String>,
}

/// Runewatt's own catalog's state, and the community's.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct CatalogStatus {
    #[serde(flatten)]
    pub own: RemoteCatalog,
    pub community: RemoteCatalog,
}

/// Who Runewatt is signed in to GitHub as, for private repositories. Never the token.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct GithubAccount {
    pub signed_in: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub login: Option<String>,
    /// `token`: one an admin pasted.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub kind: Option<String>,
}

/// A newer release of a plugin installed from GitHub.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct GithubUpdate {
    /// `owner/repo`
    pub repo: String,
    /// Release tags.
    pub installed: String,
    pub latest: String,
}

/// A container registry Runewatt has a sign-in for. Never the token.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct RegistryAccount {
    pub registry: String,
    pub username: String,
}

/// The separate plugin process (Settings › Plugins › Runtime).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PluginProcess {
    /// The setting is on (as Runewatt started).
    pub enabled: bool,
    /// Linux: the only place it works.
    pub supported: bool,
    /// One per trust tier that has started; null while plugins run inside Runewatt.
    pub workers: Option<Vec<WorkerStatus>>,
}

// ------------------------------------------------------------- the network

/// A plugin the last scan found devices for.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct FoundPlugin {
    pub plugin_id: String,
    pub name: String,
    pub installed: bool,
    pub devices: Vec<Device>,
}

/// What the last scan found (`runewatt/plugins/discovered`), one plugin suggested per device.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct Discovered {
    pub enabled: bool,
    pub scanning: bool,
    /// Unix seconds; null before the first scan.
    pub scanned_at: Option<u64>,
    pub found: Vec<FoundPlugin>,
}

/// Every host the last network scan heard (`runewatt/plugins/network`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct NetworkView {
    pub scanning: bool,
    /// Unix seconds; null before the first scan.
    pub scanned_at: Option<u64>,
    pub hosts: Vec<Host>,
}

/// A closer look at one host (`runewatt/plugins/inspect_device`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct Inspection {
    pub host: Host,
    pub ports: Vec<Port>,
}

// ------------------------------------------------------------- setup

/// How far a plugin's setup is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub(crate) enum SetupState {
    Installed,
    NeedsSetup,
    NeedsPairing,
    Connected,
    Unavailable,
}

/// Sign in on another device: open `url`, enter `code`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SetupSignIn {
    pub url: String,
    pub code: String,
    /// The address with the code in it, for a QR code.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub url_complete: Option<String>,
    /// Seconds left when the server answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub expires_in: Option<u64>,
}

/// Something to do at the device itself, such as pressing its link button.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SetupPrompt {
    pub text: String,
    /// Seconds left when the server answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub expires_in: Option<u64>,
}

/// A value the plugin found for one of its settings.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct ConfigChoice {
    pub value: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub description: Option<String>,
}

/// Where a plugin's setup is (`runewatt/plugins/setup_status`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SetupStatus {
    pub state: SetupState,
    pub runtime: Status,
    /// What is wrong or still to do, in the plugin's own words.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub detail: Option<String>,
    /// Why the setup action that was just run failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub action_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub authorization_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub sign_in: Option<SetupSignIn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub prompt: Option<SetupPrompt>,
    /// Values found for its settings, by setting.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<BTreeMap<String, Vec<ConfigChoice>>>"))]
    pub config_choices: BTreeMap<String, Vec<ConfigChoice>>,
}

// ------------------------------------------------------------- a plugin's own pages

/// A page a plugin adds to the app, in the viewer's language.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PluginPage {
    #[serde(flatten)]
    pub page: UiPage,
    pub plugin_id: String,
    pub plugin_name: String,
    /// The package's digest: a call names it, so a page never acts for another version.
    pub digest: String,
    /// The entity an entity's page is about.
    pub entity_id: Option<String>,
}
