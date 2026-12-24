//! Plugin lifecycle inside the server: install/verify (runewatt-pkg), run (runewatt-plugin-host),
//! connect to the home (CoreBridge), and the `runewatt/plugins/*` WebSocket API the UI uses.
//!
//! Layout under `<config>/plugins/`:
//!
//! ```text
//! runewatt-plugins.lock      what is installed + approved capabilities (runewatt-pkg)
//! store/<sha256>.rwp       content-addressed packages
//! trust/*.pub.json         trusted publisher keys, including bundled release signers
//! config/<id>.json         per-plugin user config (defaults come from the manifest schema)
//! data/<id>/kv.json        per-plugin private storage
//! index.json               optional local catalog (plus any --plugin-index files)
//! github.json              the repository each plugin installed from GitHub came from
//! github-auth.json         the GitHub sign-in for private repositories (not backed up)
//! downloads/<sha256>.rwp   GitHub releases waiting to be installed (not backed up)
//! ```

mod auto_update;
pub mod backup_store;
pub mod bridge;
mod bundled;
pub mod device_merge;
pub mod discovery;
pub mod github;
pub mod http;
pub mod inspect;
pub mod inventory;
pub mod media_relay;
mod official;
pub use official::COMMUNITY_URL;
pub mod probes;
pub mod registry;
pub(crate) mod replies;
mod setup;
pub mod smtp;
pub mod storage;
pub mod tesla_key;
mod tracker_location;
pub mod translations;
pub mod ui;
pub(crate) mod updates;
pub mod websocket;

use crate::entity_services::EntityServiceRouter;
use anyhow::{Context as _, Result};
use bridge::{CoreBridge, NetPolicy, PluginPolicy};
use futures::FutureExt;
use parking_lot::Mutex;
use replies::{Category, Status, Tier, reply};
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_core::Runewatt;
use runewatt_pkg::{
    Approval, Capability, CommitOptions, ConsentDiff, Index, IndexVersion, Installer, LocalFetcher, LockEntry,
    Manifest, Package, PackageKind, PackageLimits, PlanKind, ProvenanceInfo, Risk, TrustStore, TrustTier, Verification,
    VerifyPolicy, sha256_digest,
};
use runewatt_plugin_host::{HostPolicy, PluginManager, PluginStatus};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

tokio::task_local! {
    /// The language of the person a `runewatt/plugins/*` command answers: the web app sends the
    /// one picked in the browser as `language` (docs/localization.md). Set for the command's run.
    static VIEWER_LANGUAGE: String;
}

#[derive(Debug, Clone)]
pub struct PluginOptions {
    /// Run plugins at all.
    pub enabled: bool,
    /// Extra local `index.json` catalogs to browse (file sources resolve relative to each).
    pub indexes: Vec<PathBuf>,
    /// Read-only first-party packages shipped with this server release.
    pub bundled_dir: Option<PathBuf>,
    /// Dev mode: allow unsigned / untrusted packages (invalid signatures are still refused).
    pub allow_unsigned: bool,
    pub policy: HostPolicy,
    /// How often `runewatt/plugins/subscribe` pushes stats.
    pub stats_interval: Duration,
    /// Network catalog: a signed `index.json` fetched over https (see docs/distribution.md).
    pub remote_index: Option<RemoteIndex>,
    /// The community catalog's address (docs/distribution.md): `None` is Runewatt's own
    /// (official::COMMUNITY_URL) wherever the official catalog is on by default, an empty
    /// string turns it off. Its plugins install like releases from GitHub.
    pub community_index: Option<String>,
    /// How often the network catalog is refreshed (and revocations applied).
    pub catalog_refresh: Duration,
    /// Downloader settings for network catalogs and packages (https / OCI).
    pub net: runewatt_pkg::net::NetConfig,
    /// Runewatt's own services LAN plugins reach by name (the built-in MQTT broker).
    pub local_services: runewatt_lan::LocalServices,
    /// Serial ports Runewatt uses itself (its radio sticks); `runewatt:serial` plugins can't
    /// open them.
    pub serial_reserved: runewatt_lan::ReservedSerialPorts,
    /// GitHub's API, for installs from a repository's releases (a test server in tests).
    pub github_api: String,
    /// Run plugins in a separate, locked-down worker process (Linux only;
    /// docs/process-isolation.md). Applies when Runewatt starts.
    pub isolation: bool,
    /// Listen for devices that catalog plugins are for ([`discovery`]).
    pub discovery: bool,
    /// Update official plugins by themselves when a release needs no new permission
    /// ([`auto_update`]), after each catalog check.
    pub auto_update: bool,
    /// Where automatic updates are noted (the audit log). None in tests that don't look.
    pub activity: AuditLog,
    /// The built-in MQTT broker's retained messages, for `mqtt` discovery patterns.
    pub mqtt_retained: discovery::Retained,
    /// What devices sign in to the built-in broker with, to point found devices at it.
    pub broker_login: discovery::BrokerLogin,
}

/// The activity log, for [`PluginOptions::activity`].
#[derive(Clone, Default)]
pub struct AuditLog(pub Option<Arc<runewatt_api::activity::ActivityLog>>);

impl std::fmt::Debug for AuditLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "AuditLog(on)" } else { "AuditLog(none)" })
    }
}

/// A network catalog. Its signature must come from a key in `plugins/index-trust/` scoped
/// `index:<name>`; if a fetched copy fails to verify, the last good cached copy is used
/// until it expires.
#[derive(Debug, Clone)]
pub struct RemoteIndex {
    pub name: String,
    pub url: String,
}

impl Default for PluginOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            indexes: vec![],
            bundled_dir: None,
            allow_unsigned: false,
            policy: HostPolicy::default(),
            stats_interval: Duration::from_secs(2),
            remote_index: None,
            community_index: None,
            catalog_refresh: Duration::from_secs(24 * 3600),
            // The catalog fetcher ignores HTTP(S)_PROXY by default: through a proxy the
            // public-address policy can't be enforced (gate L-7). Opt in explicitly.
            net: runewatt_pkg::net::NetConfig { use_env_proxy: false, ..Default::default() },
            local_services: Default::default(),
            serial_reserved: Default::default(),
            github_api: github::API.into(),
            isolation: false,
            discovery: true,
            auto_update: true,
            activity: AuditLog(None),
            mqtt_retained: Default::default(),
            broker_login: Default::default(),
        }
    }
}

pub fn plugins_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("plugins")
}

/// The folder in the plugins directory where compiled plugins are kept between restarts. They
/// are machine code the server runs: backups leave the folder out and a restore never brings it
/// back.
pub const COMPILED_DIR: &str = "compiled";

fn trust_dir(plugins: &Path) -> PathBuf {
    plugins.join("trust")
}

/// Keys allowed to sign catalogs (`index:<name>` scopes), kept apart from publisher keys.
pub fn index_trust_dir(plugins: &Path) -> PathBuf {
    plugins.join("index-trust")
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// One browsable catalog.
#[derive(Clone)]
struct Catalog {
    /// Directory `file` sources resolve against (local catalogs only).
    base: Option<PathBuf>,
    index: Index,
    /// Signed by a trusted index key (needed for the "Verified build" tier).
    signed: bool,
    /// `owner/repo` for a release looked up on GitHub (installs without a trusted key).
    github: Option<String>,
    /// The community catalog. [`PluginSystem::resolve`] turns its entries into releases of the
    /// repository each names (`github`), so they install, verify and update like those.
    community: bool,
}

impl Catalog {
    /// The community catalog's entry for `id`, as a release from the repository it names. The
    /// catalog pinned the build to that repository's workflow, so install checks it.
    fn community_release(mut self, id: &str) -> Option<Catalog> {
        self.index.plugins.retain(|p| p.id == id);
        let repo = self.index.plugins.first()?.source.as_ref()?.repo.clone();
        self.github = Some(repo);
        Some(self)
    }
}

/// Whether the network catalog still lists `entry`'s release, pinned to the repository and
/// workflow its saved provenance names (gate L-10). The release matches by its `.rwp` bytes or
/// by its manifest digest: the copy bundled with the server is packaged apart from the online
/// one, so its bytes differ, but the manifest digest is what the build attestation names.
fn still_listed(idx: &Index, entry: &LockEntry, p: &ProvenanceInfo) -> bool {
    idx.plugin(&entry.id).is_some_and(|ip| {
        ip.provenance
            .as_ref()
            .is_some_and(|pin| pin.repository.eq_ignore_ascii_case(&p.repository) && pin.workflow == p.workflow)
            && ip.versions.iter().any(|ver| {
                ver.version == entry.version
                    && (ver.package_sha256 == entry.package_sha256 || ver.manifest_digest == entry.manifest_digest)
            })
    })
}

fn resolve_catalogs(
    catalogs: Vec<Catalog>,
    id: &str,
    req: &semver::VersionReq,
    api: &semver::VersionReq,
) -> Option<(Catalog, IndexVersion, String)> {
    let mut best: Option<(Catalog, IndexVersion, String)> = None;
    for c in catalogs {
        if let Ok((_, v)) = c.index.resolve(id, req, api) {
            // Equal versions keep the earlier bundled copy usable offline.
            if best.as_ref().is_none_or(|(_, previous, _)| v.version > previous.version) {
                let v = v.clone();
                best = Some((c, v, id.to_owned()));
            }
        }
    }
    best
}

/// Network catalog state (one for the official catalog, one for the community one), for the UI's
/// "stale catalog" banner.
#[derive(Default, Clone)]
struct RemoteState {
    index: Option<runewatt_pkg::index::VerifiedIndex>,
    fresh: bool,
    last_attempt: Option<u64>,
    problem: Option<String>,
}

/// One network catalog's state, for the UI's "stale catalog" banner.
fn remote_status(r: Option<&RemoteIndex>, st: &RemoteState) -> replies::RemoteCatalog {
    let index = st.index.as_ref();
    replies::RemoteCatalog {
        configured: r.is_some(),
        name: r.map(|r| r.name.clone()),
        fresh: st.fresh,
        stale: r.is_some() && (!st.fresh || index.is_none()),
        signer: index.and_then(|v| v.signer.clone()),
        generated_at: index.and_then(|v| v.index.generated_at),
        expires_at: index.and_then(|v| v.index.expires_at),
        plugins: index.map_or(0, |v| v.index.plugins.len()),
        last_attempt: st.last_attempt,
        problem: st.problem.clone(),
    }
}

/// Contract versions this server installs and loads. Draft (experimental) versions unless
/// the host policy turns them off; the CLI, a developer tool, always accepts them (loading
/// still checks the policy).
fn supported_api(experimental: bool) -> semver::VersionReq {
    runewatt_plugin_host::supported_api(experimental)
}

fn private_dir(p: &Path) -> Result<()> {
    std::fs::create_dir_all(p).with_context(|| format!("creating {}", p.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Defaults from the manifest's config schema (`properties.*.default`).
pub fn default_config(m: &Manifest) -> Value {
    let mut out = Map::new();
    if let Some(props) = m.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(Value::as_object) {
        for (k, p) in props {
            if let Some(d) = p.get("default") {
                out.insert(k.clone(), d.clone());
            }
        }
    }
    Value::Object(out)
}

/// UI capability request: `id` is the capability kind (for copy and risk), `capability` the
/// exact grant string from the manifest grammar, `scope` its argument.
fn capability_request(cap: &str, reason: &str, network_allow: &[String]) -> replies::CapabilityRequest {
    let (id, scope): (&str, Vec<String>) = match cap.parse::<Capability>() {
        Ok(Capability::NetworkHttp) => ("network:http", network_allow.to_vec()),
        Ok(Capability::Lan(l)) => (l.kind(), Some(l.scope()).filter(|s| !s.is_empty()).into_iter().collect()),
        Ok(Capability::Ble(b)) => {
            let s = b.to_string();
            (b.kind(), vec![s[b.kind().len() + 1..].to_string()])
        }
        Ok(Capability::Serial(c)) => (c.kind(), vec![c.scope()]),
        Ok(Capability::BackupsStore) => ("backups:store", vec![]),
        Ok(Capability::EntitiesRead(p)) => ("entities:read", if p == "*" { vec![] } else { vec![p] }),
        Ok(Capability::EventsSubscribe(p)) => ("events:subscribe", if p == "*" { vec![] } else { vec![p] }),
        Ok(Capability::EventsFire(p)) => ("events:fire", vec![p]),
        Ok(Capability::ServicesCall { domain, service }) => (
            "services:call",
            match (domain.as_str(), service) {
                ("*", _) => vec![],
                (d, Some(s)) => vec![format!("{d}.{s}")],
                (d, None) => vec![format!("{d}.*")],
            },
        ),
        Err(_) => (cap, vec![]),
    };
    replies::CapabilityRequest {
        id: id.into(),
        capability: cap.into(),
        scope,
        justification: reason.into(),
        // Catalog-only entries lack requiredness metadata. The inspected manifest overrides
        // this compatibility default before consent or installation.
        optional: true,
        risk: cap.parse::<Capability>().map_or(Risk::High, |c| c.risk()),
    }
}

/// Everything else the user consents to besides capabilities (review M5): the plugin's own
/// service/event namespaces, the entity types it creates (sensitive ones flagged), plain HTTP
/// and its resource limits.
fn consent_of(m: &Manifest) -> replies::Consent {
    let sensitive = m.sensitive_entity_domains();
    replies::Consent {
        domains: m.domains.clone(),
        entity_domains: m
            .entity_domains
            .iter()
            .map(|d| replies::ConsentDomain { domain: d.clone(), sensitive: sensitive.contains(d) })
            .collect(),
        network_allow: m.network.allow.clone(),
        allow_insecure_http: m.network.allow_insecure_http,
        memory_mb: m.limits.memory_mb,
        storage_kb: m.limits.storage_kb,
        config_fields: m.config_schema.as_ref().map(runewatt_pkg::config_schema::fields).unwrap_or_default(),
        ui_pages: m
            .ui_pages
            .iter()
            .map(|p| replies::ConsentPage {
                title: p.title.clone(),
                placements: p.placements.clone(),
                services: p.services.clone(),
            })
            .collect(),
    }
}

/// See [`PluginSystem::note_signer_change`].
fn signer_change(
    first_party: &BTreeSet<String>,
    old: &[String],
    new: &[String],
    github: bool,
) -> Option<runewatt_pkg::SignerChange> {
    let keys = |signers: &[String]| -> BTreeSet<String> {
        signers.iter().filter_map(|s| auto_update::signer_key_id(s)).map(str::to_owned).collect()
    };
    let (old_keys, new_keys) = (keys(old), keys(new));
    let same = old_keys.is_empty() || !old_keys.is_disjoint(&new_keys);
    let official = !github && !new_keys.is_disjoint(first_party);
    (!same && !official).then(|| runewatt_pkg::SignerChange { old: old.to_vec(), new: new.to_vec() })
}

/// A consent diff for the UI / CLI when an upgrade widens what was approved (review M3).
fn diff_reply(d: &ConsentDiff) -> replies::DiffReply {
    replies::DiffReply {
        new_capabilities: d
            .new_capabilities
            .iter()
            .map(|c| {
                let r = capability_request(&c.capability, &c.reason, &[]);
                replies::NewCapability {
                    capability: r.capability,
                    risk: c.risk,
                    justification: r.justification,
                    id: r.id,
                    scope: r.scope,
                }
            })
            .collect(),
        removed_capabilities: d.removed_capabilities.clone(),
        network_allow_added: d.network_allow_added.clone(),
        insecure_http_enabled: d.insecure_http_enabled,
        domains_added: d.domains_added.clone(),
        entity_domains_added: d.entity_domains_added.clone(),
        sensitive_entity_domains_added: d.sensitive_entity_domains_added.clone(),
        grant_defaults_changed: d.grant_defaults_changed.clone(),
        signer_changed: d.signer_changed.clone(),
        summary: d.summary(),
        max_risk: d.max_risk(),
    }
}

fn category(m: &Manifest) -> Category {
    if m.is_theme_pack() {
        return Category::Theme;
    }
    category_words(&m.keywords)
}

fn category_words(keywords: &[String]) -> Category {
    let words: Vec<String> = keywords.iter().map(|k| k.to_lowercase()).collect();
    let has = |xs: &[&str]| words.iter().any(|w| xs.contains(&w.as_str()));
    if has(&["climate", "thermostat", "hvac", "heating"]) {
        Category::Climate
    } else if has(&["light", "lights", "lighting", "hue"]) {
        Category::Lights
    } else if has(&["energy", "power", "solar"]) {
        Category::Energy
    } else if has(&["media", "music", "tv", "speaker"]) {
        Category::Media
    } else if has(&["security", "lock", "alarm", "camera"]) {
        Category::Security
    } else if has(&["weather", "forecast"]) {
        Category::Weather
    } else if has(&["presence", "location"]) {
        Category::Presence
    } else if has(&["sensor", "sensors", "bluetooth"]) {
        Category::Sensors
    } else if has(&["cover", "shades", "blinds"]) {
        Category::Shades
    } else if has(&["backup", "backups", "storage"]) {
        Category::Storage
    } else {
        Category::Utility
    }
}

fn mtime_iso(p: &Path) -> String {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .map(|t| runewatt_core::time::isoformat(&chrono::DateTime::<chrono::Utc>::from(t)))
        .unwrap_or_default()
}

/// A package as the app shows it, installed or not.
///
/// Provenance is reported honestly (review L4/F4): the publisher shown is the name of the
/// trusted key that signed the package (or "Unverified publisher"); the manifest's `authors`
/// and `repository` are only ever shown as *claimed*. "Verified build" is reserved for
/// keyless build provenance (`TrustTier::Verified`), which needs `provenance`.
#[allow(clippy::too_many_arguments, reason = "one view built from every fact about an install")]
fn registry_plugin(
    pkg: &Package,
    package_sha256: &str,
    size: u64,
    verification: &Verification,
    provenance: Option<&ProvenanceInfo>,
    listed_in_signed_index: bool,
    github: Option<&str>,
    updated: String,
    lang: &str,
) -> replies::RegistryPlugin {
    // Shown in the server's language (docs/localization.md); the stored manifest is untouched.
    let catalog = runewatt_pkg::i18n::Catalog::from_package(pkg);
    let localized = runewatt_pkg::i18n::localize_manifest(pkg.manifest(), &catalog, lang);
    let m = &localized;
    let capabilities = m
        .capabilities
        .iter()
        .map(|c| replies::CapabilityRequest {
            optional: c.optional,
            ..capability_request(&c.capability, &c.reason, &m.network.allow)
        })
        .collect();
    let tier = TrustTier::assess(verification, provenance, listed_in_signed_index);
    let signer = verification.trusted_signers.first().map(|s| s.split(" (").next().unwrap_or(s).to_string());
    let publisher = signer.clone().unwrap_or_else(|| "Unverified publisher".into());
    let (shown_tier, label) = match (github, provenance) {
        // Built by a workflow of the repository the admin typed: the "repo" tier.
        (Some(repo), Some(p)) => (Tier::Repo, format!("Built by github.com/{repo} ({})", p.workflow)),
        _ => (tier.into(), tier.label(verification, provenance)),
    };
    let provenance = replies::Provenance {
        tier: shown_tier,
        label,
        verified: tier == TrustTier::Verified,
        signed: verification.is_trusted(),
        signer,
        untrusted_signers: verification.untrusted_signers.clone(),
        source_repo: provenance.map(|p| format!("github.com/{}", p.repository)),
        commit: provenance.and_then(|p| p.commit.clone()),
        workflow: provenance.map(|p| p.workflow.clone()),
        transparency_log_index: provenance.and_then(|p| p.log_index),
        claimed_author: m.authors.first().cloned(),
        claimed_repo: m.repository.as_ref().map(|r| r.trim_start_matches("https://").to_owned()),
        github_repo: github.map(|repo| format!("github.com/{repo}")),
        digest: package_sha256.trim_start_matches("sha256:").to_owned(),
    };
    let base = runewatt_pkg::i18n::BASE_LANGUAGE;
    replies::RegistryPlugin {
        kind: m.kind,
        theme_pack: m.is_theme_pack().then(|| theme_pack_summary(pkg, m)),
        reference: format!("{}@{}", m.id, m.version),
        id: m.id.clone(),
        name: m.name.clone(),
        version: m.version.to_string(),
        publisher,
        summary: m.description.clone(),
        category: category(m),
        tags: m.keywords.clone(),
        capabilities,
        consent: Some(consent_of(m)),
        config_schema: m.config_schema.clone(),
        setup: m.setup.clone(),
        dashboard_suggestion: m.dashboard_suggestion.clone(),
        provenance,
        size_bytes: size,
        updated,
        languages: std::iter::once(base).chain(catalog.languages().filter(|l| *l != base)).map(str::to_owned).collect(),
        listing_only: false,
        github: None,
        source: None,
        stats: None,
        similar_to: vec![],
        same_id_as: None,
    }
}

/// What a theme pack contains, for its card and sheet; `m` is its manifest in the viewer's
/// language.
fn theme_pack_summary(pkg: &Package, m: &Manifest) -> replies::ThemePackSummary {
    let s = match runewatt_pkg::theme_pack::summary(pkg) {
        Ok(s) => s,
        Err(e) => return replies::ThemePackSummary { error: Some(e.to_string()), ..Default::default() },
    };
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let palette = |v: &Value| v.is_object().then(|| v.clone());
    let themes = s.themes.into_iter().map(|(id, name, scheme)| {
        // summary() has validated these theme documents, including their colors.
        let theme = m
            .themes
            .iter()
            .filter_map(|path| pkg.files().get(path))
            .filter_map(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .find(|t| t["id"].as_str() == Some(id.as_str()))
            .unwrap_or(Value::Null);
        replies::PackTheme {
            id,
            name,
            scheme,
            palette: palette(&theme["palette"]),
            family: text(&theme["family"]),
            variant: text(&theme["variant"]),
            app: false,
        }
    });
    let app_themes = s.app_themes.iter().map(|t| {
        // App themes (whole-UI looks) preview from the same palette tokens; `app` marks them,
        // and the family is the pack so a light/dark pair sits together.
        let name = text(&t["name"]).unwrap_or_default();
        replies::PackTheme {
            id: text(&t["id"]).unwrap_or_default(),
            scheme: text(&t["scheme"]).unwrap_or_default(),
            palette: palette(&t["tokens"]),
            family: Some(m.name.clone()),
            variant: (name != m.name).then(|| name.clone()),
            name,
            app: true,
        }
    });
    replies::ThemePackSummary {
        themes: themes.chain(app_themes).collect(),
        templates: s.templates.into_iter().map(|(id, title)| replies::PackTemplate { id, title }).collect(),
        actions: s.actions.into_iter().map(|(service, sensitive)| replies::PackAction { service, sensitive }).collect(),
        images: s.images,
        error: None,
    }
}

/// How long a GitHub repository's latest release is remembered before GitHub is asked again.
const GITHUB_CHECK_EVERY: Duration = Duration::from_secs(3600);

fn pkg_err(e: runewatt_pkg::Error) -> WsError {
    use runewatt_pkg::Error as E;
    match e {
        E::NotFound(m) => WsError::not_found(m),
        E::Untrusted(m) => WsError::new(
            "not_allowed",
            format!("Untrusted package: {m}. Add the publisher's key with `runewatt-server trust add`."),
        ),
        E::Revoked { id, version, reason } => {
            WsError::new("not_allowed", format!("{id} {version} was revoked by the catalog: {reason}"))
        }
        E::Downgrade { id, from, to } => {
            WsError::new("not_allowed", format!("{id}: refusing to downgrade from {from} to {to}"))
        }
        E::IndexStale { name, reason } => {
            WsError::new("home_assistant_error", format!("Catalog {name} is stale: {reason}"))
        }
        E::Fetch(m) => WsError::new("home_assistant_error", format!("Download failed: {m}")),
        E::Provenance(m) => WsError::new("not_allowed", format!("Build provenance did not verify: {m}")),
        E::NeedsConsent { id, diff } => WsError::new(
            "needs_consent",
            format!(
                "{id}: this version asks for more than you approved: {}. Review and install again with accept_changes.",
                diff.summary().join("; ")
            ),
        ),
        E::Signature(m) => WsError::new("not_allowed", format!("Bad signature: {m}")),
        e @ E::DomainsTaken { .. } => WsError::new("not_allowed", e.to_string()),
        e @ (E::Manifest(_) | E::Package(_) | E::Limit(_) | E::Digest { .. } | E::IncompatibleApi { .. }) => {
            WsError::new("invalid_format", e.to_string())
        }
        e => WsError::new("home_assistant_error", e.to_string()),
    }
}

pub struct PluginSystem {
    dir: PathBuf,
    opts: PluginOptions,
    pub manager: PluginManager,
    pub bridge: Arc<CoreBridge>,
    ops: tokio::sync::Mutex<()>,
    cpu: Mutex<HashMap<String, (Instant, u64, f64)>>,
    load_errors: Mutex<HashMap<String, String>>,
    stats_tx: broadcast::Sender<Value>,
    /// What needs the owner's attention, for the counts on the app's navigation; recomputed
    /// with the stats while anyone listens, and sent only when it changes.
    attention_tx: tokio::sync::watch::Sender<Value>,
    /// The entity each running plugin with a shared setup flow reports its setup state on.
    setup_entities: Mutex<HashMap<String, (String, String)>>,
    net: runewatt_pkg::net::NetFetcher,
    remote: Mutex<RemoteState>,
    /// The community catalog, when it's on.
    community_index: Option<RemoteIndex>,
    community: Mutex<RemoteState>,
    /// Enabled theme packs that passed verification (they have no wasm instance).
    theme_packs: Mutex<BTreeSet<String>>,
    /// The verified theme packs, and the state of the store they were verified against.
    theme_cache: Mutex<Option<ThemeCache>>,
    /// How many times theme packs were read and verified from disk (for tests and stats).
    theme_verifications: std::sync::atomic::AtomicU64,
    /// Releases looked up on GitHub, by lowercased `owner/repo`, until installed.
    github: Mutex<HashMap<String, Catalog>>,
    /// Each GitHub repository's latest release tag (if it has one), by lowercased `owner/repo`,
    /// and when GitHub was asked.
    github_latest: Mutex<HashMap<String, (Instant, Option<String>)>>,
    /// Devices heard on the network that catalog plugins are for.
    discovery: Arc<discovery::Scanner>,
    /// Build provenance for the bundled copies, by manifest digest, that a signed network
    /// catalog vouches for ([`PluginSystem::vouch`]); None where the bundle didn't verify.
    vouched: Mutex<HashMap<String, Option<ProvenanceInfo>>>,
    /// Packages downloaded lately, by the digest their catalog entry names, and when: the
    /// consent sheet, the plan and the install of one package download it once
    /// ([`PluginSystem::fetch_package`]). Only bytes that matched that digest are kept.
    recent_packages: Mutex<std::collections::VecDeque<(String, Instant, Vec<u8>)>>,
    /// The `plugin_auto_update` setting, as it is now.
    auto_update: std::sync::atomic::AtomicBool,
    /// Key ids of Runewatt's own signing keys: this release's bundle and the catalog
    /// publisher. Empty without a bundle (development), where nothing updates by itself.
    first_party: BTreeSet<String>,
    /// What the last catalog check did with each installed plugin that has a newer release.
    last_plugin_check: Mutex<Option<auto_update::PluginCheck>>,
}

/// Verified theme packs, reused until the lockfile, trust store, package store or the set of
/// enabled packs changes, or [`THEME_RECHECK`] passes. Every themes, templates or asset request
/// used to re-read and re-verify every pack (v0.3 review L4).
struct ThemeCache {
    stamp: Vec<(PathBuf, Option<(std::time::SystemTime, u64)>)>,
    ids: Vec<String>,
    at: Instant,
    key: String,
    packs: Arc<[(LockEntry, Package)]>,
}

/// Verify theme packs again at least this often, even if nothing on disk seems to change.
const THEME_RECHECK: Duration = Duration::from_secs(300);

impl PluginSystem {
    /// Create the plugin system and start every enabled installed plugin.
    pub async fn start(
        runewatt: &Runewatt,
        router: Arc<EntityServiceRouter>,
        config_dir: &Path,
        mut opts: PluginOptions,
    ) -> Result<(Arc<Self>, tokio::task::JoinHandle<()>)> {
        let dir = plugins_dir(config_dir);
        for d in [
            dir.clone(),
            trust_dir(&dir),
            index_trust_dir(&dir),
            dir.join("config"),
            dir.join("data"),
            dir.join("provenance"),
            dir.join(github::DOWNLOADS_DIR),
        ] {
            private_dir(&d)?;
        }
        let mut first_party = BTreeSet::new();
        if let Some(bundle) = &opts.bundled_dir {
            bundled::register(bundle, &trust_dir(&dir))?;
            first_party = official::first_party_keys(bundle, &trust_dir(&dir))?;
            let official = official::register(&dir)?;
            if opts.remote_index.is_none() {
                opts.remote_index = Some(official);
            }
            if opts.community_index.is_none() {
                opts.community_index = Some(COMMUNITY_URL.into());
            }
            let index = bundle.join("index.json");
            if !opts.indexes.contains(&index) {
                opts.indexes.push(index);
            }
        }
        let net =
            runewatt_pkg::net::NetFetcher::new(runewatt_pkg::net::NetConfig { file_base: None, ..opts.net.clone() })?;
        let bridge = CoreBridge::new(runewatt.clone(), router, dir.join("data"))?;
        // Ends by itself once the bridge is gone.
        drop(bridge.watch_units());
        drop(bridge.watch_locations());
        let mut manager =
            PluginManager::new(bridge.clone(), opts.policy.clone())?.with_compiled_cache(&dir.join(COMPILED_DIR));
        if opts.isolation {
            if !cfg!(target_os = "linux") {
                tracing::warn!("a separate plugin process works only on Linux; plugins run inside Runewatt");
            } else {
                match runewatt_plugin_host::ipc::WorkerCommand::plugin_worker() {
                    Ok(cmd) => {
                        tracing::info!("plugins run in a separate, locked-down process");
                        manager = manager.with_worker(cmd);
                    }
                    Err(e) => tracing::error!(
                        "can't find this executable for the plugin process ({e}); plugins run inside Runewatt"
                    ),
                }
            }
        }
        for s in &opts.local_services.0 {
            manager = manager.with_local_service(s.clone());
        }
        for r in &opts.serial_reserved.0 {
            manager = manager.with_reserved_serial_ports(r.clone());
        }
        let (stats_tx, _) = broadcast::channel(256);
        let discovery = Arc::new(discovery::Scanner::new(opts.discovery, opts.mqtt_retained.clone()));
        // Plugins with `lan:discover:hosts` read what the scanner matched to their own patterns.
        let scanner = Arc::downgrade(&discovery);
        bridge.set_scan_matcher(Arc::new(move |d| scanner.upgrade().map(|s| s.scan_matches(d)).unwrap_or_default()));
        let opts_auto_update = opts.auto_update;
        let community_index = opts
            .community_index
            .clone()
            .filter(|url| !url.is_empty())
            .map(|url| RemoteIndex { name: official::COMMUNITY_NAME.into(), url });
        let me = Arc::new(Self {
            dir,
            opts,
            manager,
            bridge,
            ops: tokio::sync::Mutex::new(()),
            cpu: Mutex::new(HashMap::new()),
            load_errors: Mutex::new(HashMap::new()),
            stats_tx,
            attention_tx: tokio::sync::watch::Sender::new(Value::Null),
            setup_entities: Mutex::new(HashMap::new()),
            net,
            remote: Mutex::new(RemoteState::default()),
            community_index,
            community: Mutex::new(RemoteState::default()),
            theme_packs: Mutex::new(Default::default()),
            theme_cache: Mutex::new(None),
            theme_verifications: std::sync::atomic::AtomicU64::new(0),
            github: Mutex::new(HashMap::new()),
            github_latest: Mutex::new(HashMap::new()),
            discovery,
            vouched: Mutex::new(HashMap::new()),
            recent_packages: Mutex::new(Default::default()),
            auto_update: std::sync::atomic::AtomicBool::new(opts_auto_update),
            first_party,
            last_plugin_check: Mutex::new(None),
        });
        me.migrate_official_ids().await;
        // Lockfiles from before domains were held: settle once who holds each.
        if let Err(e) = me.with_installer(|i| {
            i.record_domains(|e| {
                i.load(&e.id).ok().and_then(|(_, pkg)| i.verifier.verify(&pkg).ok()).is_some_and(|v| v.is_trusted())
            })
        }) {
            tracing::error!("can't record which plugin holds each domain: {e}");
        }
        #[allow(
            clippy::redundant_closure_for_method_calls,
            reason = "`Installer::lockfile` names one lifetime of `Installer`; the closure is general over it"
        )]
        // Unreadable: start without plugins rather than not at all. Installing and removing
        // then fail too, so nothing is saved over it.
        let lock = me.with_installer(|i| i.lockfile()).unwrap_or_else(|e| {
            tracing::error!("the installed plugins can't be read, so none are started: {e:#}");
            runewatt_pkg::install::Lockfile { lock_version: 1, plugins: Default::default() }
        });
        for (id, e) in &lock.plugins {
            if e.state_id.is_some() {
                let prepared = me.with_installer(|i| -> Result<()> {
                    let (_, pkg) = i.load(id)?;
                    me.reverify(i, id, &pkg)?;
                    me.bridge.prepare_identity(e)
                });
                if let Err(err) = prepared {
                    me.load_errors.lock().insert(id.clone(), format!("Could not restore plugin identity: {err:#}"));
                    continue;
                }
            }
            if e.enabled
                && let Err(err) = me.load(id).await
            {
                // A plugin installed but not set up yet (no address or key) is waiting, not broken.
                // Required settings empty, or the plugin's `init` said it isn't set up.
                let unset = err.chain().any(|e| match e.downcast_ref() {
                    Some(runewatt_plugin_host::HostError::Unset(_)) => true,
                    Some(runewatt_plugin_host::HostError::Start(m)) => runewatt_plugin_host::waits_for_setup(m),
                    _ => false,
                });
                if unset {
                    tracing::info!(plugin = %id, "waiting for setup: {err:#}");
                } else {
                    tracing::error!(plugin = %id, "failed to start plugin: {err:#}");
                }
            }
        }
        if me.opts.remote_index.is_some() || me.community_index.is_some() {
            // Start from the cached copy right away; refresh in the background.
            me.load_cached_catalog();
            let weak = Arc::downgrade(&me);
            let every = me.opts.catalog_refresh;
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(every);
                loop {
                    tick.tick().await;
                    let Some(me) = weak.upgrade() else { break };
                    me.check_catalog().await;
                }
            });
        }
        let weak = Arc::downgrade(&me);
        tokio::spawn(async move {
            tokio::time::sleep(discovery::FIRST_SCAN).await;
            let mut tick = tokio::time::interval(discovery::EVERY);
            for n in 0u64.. {
                tick.tick().await;
                let Some(me) = weak.upgrade() else { break };
                me.discover(false).await;
                // The first time and every few hours, list the network as well: devices that
                // announce nothing are known by their names and makers.
                if me.discovery.enabled() && n % discovery::NETWORK_EVERY == 0 {
                    me.discovery.scan_network(unix_now()).await;
                }
            }
        });
        let weak = Arc::downgrade(&me);
        let interval = me.opts.stats_interval;
        let task = tokio::spawn(async move {
            let mut tick = tokio::time::interval(interval);
            loop {
                tick.tick().await;
                let Some(me) = weak.upgrade() else { break };
                if me.attention_tx.receiver_count() > 0 {
                    let now = reply(me.attention());
                    me.attention_tx.send_if_modified(|v| {
                        let changed = *v != now;
                        *v = now;
                        changed
                    });
                }
                if me.stats_tx.receiver_count() == 0 {
                    continue;
                }
                for (info, _) in me.manager.list() {
                    let _ = me.stats_tx.send(reply(me.stats_event(&info.id, true)));
                }
            }
        });
        Ok((me, task))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Enabled, verified theme packs (signatures checked against the current trust store).
    /// The key changes whenever the set of installed packs changes, so callers can cache what
    /// they derive from them.
    pub fn theme_packages(&self) -> (String, Arc<[(LockEntry, Package)]>) {
        let ids: Vec<String> = self.theme_packs.lock().iter().cloned().collect();
        let stamp = self.store_stamp();
        let mut cache = self.theme_cache.lock();
        if let Some(c) = cache.as_ref()
            && c.ids == ids
            && c.stamp == stamp
            && c.at.elapsed() < THEME_RECHECK
        {
            return (c.key.clone(), c.packs.clone());
        }
        let (key, packs) = self.verify_theme_packages(&ids);
        let packs: Arc<[(LockEntry, Package)]> = packs.into();
        *cache = Some(ThemeCache { stamp, ids, at: Instant::now(), key: key.clone(), packs: packs.clone() });
        (key, packs)
    }

    /// How many times theme packs were read and verified from disk.
    pub fn theme_verifications(&self) -> u64 {
        self.theme_verifications.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Size and modification time of every file a theme pack's verification depends on: the
    /// lockfile, the trust store and the package store. Only `stat` calls.
    fn store_stamp(&self) -> Vec<(PathBuf, Option<(std::time::SystemTime, u64)>)> {
        let stat = |p: &Path| std::fs::metadata(p).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        let mut out = vec![(self.dir.join(runewatt_pkg::install::LOCKFILE), None)];
        out[0].1 = stat(&out[0].0);
        for d in [trust_dir(&self.dir), self.dir.join("store")] {
            let mut files: Vec<PathBuf> =
                std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).collect();
            files.sort();
            out.push((d.clone(), stat(&d)));
            out.extend(files.into_iter().map(|f| {
                let s = stat(&f);
                (f, s)
            }));
        }
        out
    }

    fn verify_theme_packages(&self, ids: &[String]) -> (String, Vec<(LockEntry, Package)>) {
        self.theme_verifications.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut key = String::new();
        let mut out = Vec::new();
        for id in ids {
            let r = self.with_installer(|i| -> runewatt_pkg::Result<_> {
                let (entry, pkg) = i.load(id)?;
                self.reverify(i, id, &pkg)?;
                Ok((entry, pkg))
            });
            match r {
                Ok((entry, pkg)) if entry.enabled && pkg.manifest().is_theme_pack() => {
                    key.push_str(&entry.package_sha256);
                    key.push(';');
                    out.push((entry, pkg));
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(pack = %id, "theme pack no longer loads: {e}"),
            }
        }
        (key, out)
    }

    fn verify_policy(&self) -> VerifyPolicy {
        if self.opts.allow_unsigned { VerifyPolicy::AllowUnsigned } else { VerifyPolicy::RequireTrusted }
    }

    fn with_installer<R>(&self, f: impl FnOnce(&Installer<'_>) -> R) -> R {
        self.with_installer_as(self.verify_policy(), f)
    }

    /// A release from GitHub needs no trusted key: the repository the admin typed, and its
    /// build attestation when there is one, stand in for it. Bad signatures are still refused.
    fn with_installer_for<R>(&self, c: &Catalog, f: impl FnOnce(&Installer<'_>) -> R) -> R {
        let policy = if c.github.is_some() { VerifyPolicy::AllowUnsigned } else { self.verify_policy() };
        self.with_installer_as(policy, f)
    }

    /// Verify an installed package again before it runs (the store could have been tampered
    /// with). A plugin installed from GitHub answers to its repository instead of a signing
    /// key: if it came with a verified build, its build must still verify for that workflow.
    fn reverify(&self, i: &Installer<'_>, id: &str, pkg: &Package) -> runewatt_pkg::Result<()> {
        let Some(rec) = github::load(&self.dir).remove(id) else {
            return runewatt_pkg::sign::verify_with_policy(i.verifier, pkg, i.policy).map(drop);
        };
        if let Some(pinned) = &rec.workflow {
            let built = runewatt_pkg::provenance::verify_package_from_repo(pkg, &rec.repo)?;
            if built.as_ref().map(|p| p.workflow.as_str()) != Some(pinned.as_str()) {
                return Err(runewatt_pkg::Error::Untrusted(format!(
                    "{id} was installed as built by {pinned} in github.com/{}, and its package no longer shows that",
                    rec.repo
                )));
            }
        }
        runewatt_pkg::sign::verify_with_policy(i.verifier, pkg, VerifyPolicy::AllowUnsigned).map(drop)
    }

    fn with_installer_as<R>(&self, policy: VerifyPolicy, f: impl FnOnce(&Installer<'_>) -> R) -> R {
        let trust = TrustStore::load_dir(trust_dir(&self.dir)).unwrap_or_else(|e| {
            tracing::error!("cannot read trust store: {e}");
            TrustStore::default()
        });
        let inst = Installer::new(&self.dir, &trust, policy, supported_api(self.manager.policy().experimental_async));
        f(&inst)
    }

    fn config_for(&self, m: &Manifest) -> Value {
        let state_id =
            self.entry(&m.id).ok().and_then(|e| e.state_id().ok().map(str::to_owned)).unwrap_or_else(|| m.id.clone());
        self.config_in(m, &state_id)
    }

    /// The trusted application bundle supplies the replacement bytes. Keep the normal
    /// consent/downgrade checks: a rename never silently grants additional access.
    async fn migrate_official_ids(&self) {
        let Some(bundle) = &self.opts.bundled_dir else {
            return;
        };
        let Some(index) = std::fs::read(bundle.join("index.json")).ok().and_then(|b| Index::from_slice(&b).ok()) else {
            return;
        };
        #[allow(
            clippy::redundant_closure_for_method_calls,
            reason = "`Installer::lockfile` names one lifetime; the closure is general over it"
        )]
        let Ok(lock) = self.with_installer(|i| i.lockfile()) else {
            return;
        };
        let github = github::load(&self.dir);
        for old in lock.plugins.values() {
            let id = runewatt_pkg::official_ids::canonical(&old.id);
            if id == old.id || old.revoked.is_some() || github.contains_key(&old.id) {
                continue;
            }
            let result = async {
                // Do not migrate a corrupt/untrusted legacy install merely because its ID matches.
                let previous_schema = self.with_installer(|i| -> Result<Option<Value>> {
                    let (_, pkg) = i.load(&old.id)?;
                    self.reverify(i, &old.id, &pkg)?;
                    Ok(pkg.manifest().config_schema.clone())
                })?;
                let (_, version) = index.resolve(
                    id,
                    &semver::VersionReq::STAR,
                    &supported_api(self.manager.policy().experimental_async),
                )?;
                let bytes = runewatt_pkg::Fetcher::fetch(&LocalFetcher { base: bundle.clone() }, &version.source)?;
                let plan =
                    self.with_installer(|i| i.plan(bytes, Some(version.source.clone()), Some((&index, id, version))))?;
                if plan.manifest.config_schema != previous_schema {
                    let config = self.config_in(&plan.manifest, old.state_id()?);
                    runewatt_plugin_host::manager::validate_config_async(plan.manifest.config_schema.as_ref(), &config)
                        .await?;
                }
                let entry = self.with_installer(|i| {
                    i.commit(plan, CommitOptions { approval: Approval::KeepExisting, allow_downgrade: false })
                })?;
                tracing::info!(previous = %old.id, plugin = %entry.id, "migrated official plugin ID");
                anyhow::Ok(())
            }
            .await;
            if let Err(e) = result {
                tracing::warn!(plugin = %old.id, "official plugin rename needs review; keeping the existing install: {e:#}");
            }
        }
    }

    fn config_in(&self, m: &Manifest, state_id: &str) -> Value {
        let path = self.dir.join("config").join(format!("{state_id}.json"));
        let mut cfg = default_config(m);
        if let Ok(bytes) = std::fs::read(&path) {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(user)) => {
                    if let Value::Object(c) = &mut cfg {
                        c.extend(user);
                    }
                }
                _ => tracing::warn!(path = %path.display(), "ignoring invalid plugin config"),
            }
        }
        cfg
    }

    /// Verify (again — the store could have been tampered with) and start an installed plugin.
    async fn load(&self, id: &str) -> Result<()> {
        let r = async {
            let (entry, pkg, ver) = self.with_installer(|i| -> runewatt_pkg::Result<_> {
                let (entry, pkg) = i.load(id)?;
                self.reverify(i, id, &pkg)?;
                let ver = i.verifier.verify(&pkg).unwrap_or_default();
                Ok((entry, pkg, ver))
            })?;
            let m = pkg.manifest();
            self.bridge.prepare_identity(&entry)?;
            if m.is_theme_pack() {
                // Appearance only: nothing runs. The dashboards module reads the package's themes,
                // templates and (re-encoded) images through `theme_packages()`.
                runewatt_pkg::theme_pack::check_files(m, pkg.files())?;
                self.theme_packs.lock().insert(m.id.clone());
                return anyhow::Ok(());
            }
            // Only the domains this plugin holds: one another plugin holds gets it no services
            // or events (runewatt_pkg::domains).
            let (domains, refused) =
                self.with_installer(|i| i.usable_domains(&entry, m, ver.is_trusted())).unwrap_or_default();
            for r in &refused {
                tracing::warn!(plugin = %id, "{r}: the plugin gets no services or events there");
            }
            let mut policy =
                bridge_policy_with_config(m, &entry.approved_capabilities, &self.manager.policy(), &self.config_for(m));
            if let Some(g) = &mut policy.grants {
                Arc::make_mut(g).domains.clone_from(&domains);
            }
            self.bridge.set_policy(&m.id, policy);
            self.bridge.set_catalog(m, &domains, runewatt_pkg::i18n::Catalog::from_package(&pkg));
            match &m.setup {
                Some(s) => {
                    let e = (s.status_entity.domain.clone(), s.status_entity.unique_id.clone());
                    self.setup_entities.lock().insert(m.id.clone(), e);
                }
                None => {
                    self.setup_entities.lock().remove(&m.id);
                }
            }
            let tier = self.worker_tier(&entry, &ver);
            self.manager.load_in(&pkg, &entry.approved_capabilities, self.config_for(m), tier).await?;
            anyhow::Ok(())
        }
        .await;
        match &r {
            Ok(()) => {
                self.load_errors.lock().remove(id);
            }
            Err(e) => {
                self.load_errors.lock().insert(id.to_owned(), format!("{e:#}"));
            }
        }
        r
    }

    async fn unload(&self, id: &str) {
        self.theme_packs.lock().remove(id);
        if self.manager.status(id).is_some() {
            let _ = self.manager.unload(id).await;
        }
        self.cpu.lock().remove(id);
    }

    pub async fn shutdown(&self) {
        self.manager.unload_all().await;
    }

    /// The host policy plugins started from now on get.
    pub fn policy(&self) -> Arc<HostPolicy> {
        self.manager.policy()
    }

    /// Use a new host policy (limits, LAN settings) and restart every running plugin under it.
    pub async fn set_policy(&self, policy: HostPolicy) {
        let _g = self.ops.lock().await;
        self.manager.set_policy(policy);
        let running: Vec<String> = self.manager.list().into_iter().map(|(info, _)| info.id).collect();
        for id in running {
            self.unload(&id).await;
            if let Err(e) = self.load(&id).await {
                tracing::warn!(plugin = %id, "failed to restart under the new settings: {e:#}");
            }
        }
    }

    // ------------------------------------------------------------- catalog

    fn index_trust(&self) -> TrustStore {
        TrustStore::load_dir(index_trust_dir(&self.dir)).unwrap_or_else(|e| {
            tracing::error!("cannot read index trust store: {e}");
            TrustStore::default()
        })
    }

    /// The network catalogs that are on, each with its state: the official one, then the
    /// community one.
    fn remotes(&self) -> Vec<(RemoteIndex, &Mutex<RemoteState>, bool)> {
        let official = self.opts.remote_index.iter().map(|r| (r.clone(), &self.remote, false));
        official.chain(self.community_index.iter().map(|r| (r.clone(), &self.community, true))).collect()
    }

    fn load_cached_catalog(&self) {
        for (r, slot, _) in self.remotes() {
            let cache = runewatt_pkg::IndexCache::new(self.dir.join("index-cache"), r.name.clone());
            match cache.last_good(&self.index_trust(), unix_now(), runewatt_pkg::IndexPolicy::STRICT) {
                Ok(Some(v)) => slot.lock().index = Some(v),
                Ok(None) => {}
                Err(e) => slot.lock().problem = Some(e.to_string()),
            }
        }
    }

    /// Fetch the network catalogs, verify them, fall back to the last good copy if needed, and
    /// apply their revocation lists (revoked plugins are disabled and stopped). The community
    /// catalog can't revoke Runewatt's own plugins.
    pub async fn refresh_catalog(&self) -> Result<Value, WsError> {
        let remotes = self.remotes();
        if remotes.is_empty() {
            return Err(WsError::new("not_supported", "No network catalog is configured."));
        }
        // Serialize with install/set_* so the lockfile isn't written concurrently (gate L-5).
        let _g = self.ops.lock().await;
        let mut revoked = vec![];
        for (r, slot, community) in remotes {
            let fetched = async {
                let idx = self.net.fetch_https(&r.url, 16 << 20).await.map_err(|e| e.to_string())?;
                let sig = self.net.fetch_https(&format!("{}.sig", r.url), 1 << 16).await.ok();
                Ok::<_, String>((idx, sig))
            }
            .await;
            let cache = runewatt_pkg::IndexCache::new(self.dir.join("index-cache"), r.name.clone());
            let now = unix_now();
            let outcome = cache.refresh(fetched, &self.index_trust(), now, runewatt_pkg::IndexPolicy::STRICT);
            let mut st = slot.lock();
            st.last_attempt = Some(now);
            match outcome {
                Ok(o) => {
                    st.fresh = o.fresh;
                    st.problem = o.fallback_reason.clone();
                    st.index = Some(o.index.clone());
                    let hits = if community {
                        let mut idx = o.index.index.clone();
                        idx.revoked.retain(|r| !runewatt_pkg::official_ids::reserved(&r.id));
                        self.with_installer(|i| i.apply_revocations(&idx))
                    } else {
                        self.with_installer(|i| i.apply_revocations(&o.index.index))
                    };
                    revoked.extend(hits.unwrap_or_default());
                }
                Err(e) => {
                    st.fresh = false;
                    st.problem = Some(e.to_string());
                    st.index = None;
                }
            }
        }
        for (id, reason) in &revoked {
            tracing::warn!(plugin = %id, %reason, "plugin revoked by the catalog; stopping it");
            self.unload(id).await;
            self.load_errors.lock().insert(id.clone(), format!("revoked by the catalog: {reason}"));
        }
        Ok(self.catalog_status())
    }

    /// The separate plugin process, for the Plugins page: whether it's turned on, and how each
    /// trust tier's worker is doing (`null` when plugins run inside Runewatt).
    pub fn worker_status(&self) -> Value {
        reply(replies::PluginProcess {
            enabled: self.opts.isolation,
            supported: cfg!(target_os = "linux"),
            workers: self.manager.worker_status(),
        })
    }

    /// Listen for devices catalog plugins are for, unless that was done in the last minute.
    /// `sweep` (someone asked) also asks every host around whether it runs Tasmota.
    pub async fn discover(&self, sweep: bool) {
        let patterns = || {
            // Not the community catalog's: a plugin someone published suggests itself for
            // devices only once installed.
            let catalogs: Vec<Catalog> = self.catalogs().into_iter().filter(|c| !c.community).collect();
            let mut p = discovery::patterns(catalogs.iter().map(|c| &c.index));
            let installed = self.installed_ids();
            // An installed plugin no catalog lists (from a file, or withheld from the catalogs
            // since) still finds its devices, by its own manifest's patterns.
            let listed: BTreeSet<&str> =
                catalogs.iter().flat_map(|c| c.index.plugins.iter().map(|p| p.id.as_str())).collect();
            for id in installed.iter().filter(|id| {
                !listed.contains(id.as_str()) && !listed.contains(runewatt_pkg::official_ids::canonical(id))
            }) {
                match self.with_installer(|i| i.load(id)) {
                    Ok((_, pkg)) => p.extend(discovery::own_pattern(pkg.manifest())),
                    Err(e) => tracing::debug!(plugin = %id, "discovery patterns: {e}"),
                }
            }
            discovery::skip_held_ports(&mut p, &installed);
            p
        };
        self.discovery.scan(patterns, unix_now(), sweep).await;
    }

    fn installed_ids(&self) -> BTreeSet<String> {
        #[allow(
            clippy::redundant_closure_for_method_calls,
            reason = "`Installer::lockfile` names one lifetime of `Installer`; the closure is general over it"
        )]
        self.with_installer(|i| i.lockfile()).map(|l| l.plugins.into_keys().collect()).unwrap_or_default()
    }

    /// List everything on the network now (several seconds), after a discovery scan so the
    /// hosts carry the plugins found for them.
    pub async fn scan_network(&self) -> Value {
        self.discover(false).await;
        self.discovery.scan_network(unix_now()).await;
        self.network_view()
    }

    /// The last network scan's hosts, each with the plugins for it that [`Self::discovered`]
    /// lists at its address.
    pub fn network_view(&self) -> Value {
        self.discovery.network_view(&self.installed_ids())
    }

    /// The host at `address`, which the last network scan must have listed (never this machine).
    fn scanned_host(&self, address: &str) -> Result<(std::net::Ipv4Addr, inventory::Host), WsError> {
        let ip = address.parse().map_err(|_| WsError::invalid("address is an IPv4 address"))?;
        let host = self.discovery.network_host(address, &self.installed_ids()).ok_or_else(|| {
            WsError::not_found("Scan the network first: only a device the last scan listed can be looked at")
        })?;
        Ok((ip, host))
    }

    /// Look closer at a host the network scan found: its open ports, what they say.
    pub async fn inspect_device(&self, address: &str) -> Result<Value, WsError> {
        let (ip, host) = self.scanned_host(address)?;
        let ports = inspect::inspect(ip).await;
        tracing::info!(target: "runewatt::audit", address, open = ports.len(), "inspected a network device");
        Ok(reply(replies::Inspection { host, ports }))
    }

    /// Send one request of the asker's own to a host the network scan found ([`inspect::probe`]).
    pub async fn probe_device(&self, address: &str, req: &Value) -> Result<Value, WsError> {
        let (ip, _) = self.scanned_host(address)?;
        tracing::info!(target: "runewatt::audit", address, kind = ?req["kind"].as_str(), port = ?req["port"].as_u64(), "probed a network device");
        inspect::probe(ip, req).await.map_err(|e| WsError::new("probe_failed", e))
    }

    /// What the last scan found, and for which plugins (installed or not).
    pub fn discovered(&self) -> Value {
        self.discovery.view(&self.installed_ids())
    }

    /// Point a device the last scan found at the built-in broker. Tasmota: a backlog of its
    /// MQTT settings over its web API (user `admin` and `web_password` when it has one); it
    /// restarts, connects, and announces itself.
    pub async fn setup_device(&self, address: &str, web_password: Option<&str>) -> Result<Value, WsError> {
        let Some(setup) = self.discovery.setup_for(address) else {
            return Err(WsError::new(
                "not_found",
                "That isn't a device the last scan found to set up. Look again, then try.",
            ));
        };
        let Some(login) = self.opts.broker_login.0.get().cloned() else {
            return Err(WsError::new(
                "not_allowed",
                "The built-in MQTT broker isn't listening, so there's nothing to point the device at. Turn it on, or free its port, in Settings › Local network.",
            ));
        };
        let ip: std::net::Ipv4Addr =
            address.parse().map_err(|_| WsError::invalid("address must be an IPv4 address"))?;
        let host = discovery::address_toward(ip).ok_or_else(|| {
            WsError::new("home_assistant_error", "This machine has no address on the way to that device.")
        })?;
        if setup.kind != "tasmota" {
            return Err(WsError::invalid(format!("can't set up a {} device", setup.kind)));
        }
        let cmnd = discovery::tasmota_backlog(&host.to_string(), &login).map_err(WsError::invalid)?;
        let mut url = reqwest::Url::parse(&format!("http://{ip}/cm")).map_err(|e| WsError::invalid(e.to_string()))?;
        {
            let mut q = url.query_pairs_mut();
            if let Some(pw) = web_password.filter(|p| !p.is_empty()) {
                q.append_pair("user", "admin").append_pair("password", pw);
            }
            q.append_pair("cmnd", &cmnd);
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|e| WsError::new("home_assistant_error", e.to_string()))?;
        let unreachable = |e: reqwest::Error| {
            WsError::new("home_assistant_error", format!("The device at {ip} didn't answer: {}", e.without_url()))
        };
        let mut resp = client.get(url).send().await.map_err(unreachable)?;
        let status = resp.status().as_u16();
        // Only the start of the answer matters; don't take in more than that from the device.
        let mut body = Vec::new();
        while body.len() < 64 * 1024
            && let Some(chunk) = resp.chunk().await.map_err(unreachable)?
        {
            body.extend_from_slice(&chunk);
        }
        match discovery::tasmota_reply(status, &body[..body.len().min(64 * 1024)]) {
            Ok(()) => {
                tracing::info!(device = %ip, broker = %host, "pointed a Tasmota device at the built-in MQTT broker");
                self.discovery.mark_set_up(address);
                Ok(self.discovered())
            }
            Err(true) => Err(WsError::new(
                "needs_password",
                if web_password.is_some() {
                    "The device didn't take that web password."
                } else {
                    "The device has a web password: enter it to set it up."
                },
            )),
            Err(false) => Err(WsError::new(
                "home_assistant_error",
                format!("The device at {ip} answered with HTTP {status}, not as Tasmota does."),
            )),
        }
    }

    /// The `network_discovery` setting.
    pub fn set_discovery(&self, on: bool) {
        self.discovery.set_enabled(on);
    }

    pub fn catalog_status(&self) -> Value {
        reply(replies::CatalogStatus {
            own: remote_status(self.opts.remote_index.as_ref(), &self.remote.lock()),
            community: remote_status(self.community_index.as_ref(), &self.community.lock()),
        })
    }

    /// All catalogs: local `--plugin-index` files / `plugins/index.json` (dev, unsigned
    /// allowed) plus the verified network catalog.
    fn catalogs(&self) -> Vec<Catalog> {
        let mut paths = self.opts.indexes.clone();
        let local = self.dir.join("index.json");
        if local.exists() {
            paths.push(local);
        }
        let mut out: Vec<Catalog> = paths
            .iter()
            .filter_map(|p| {
                let bytes = std::fs::read(p).map_err(|e| tracing::warn!(path = %p.display(), "index: {e}")).ok()?;
                let idx =
                    Index::from_slice(&bytes).map_err(|e| tracing::warn!(path = %p.display(), "index: {e}")).ok()?;
                Some(Catalog {
                    base: Some(p.parent().map(Path::to_path_buf).unwrap_or_default()),
                    index: idx,
                    signed: false,
                    github: None,
                    community: false,
                })
            })
            .collect();
        if let Some(v) = self.remote.lock().index.clone() {
            out.push(Catalog {
                base: None,
                signed: v.signer.is_some(),
                index: v.index,
                github: None,
                community: false,
            });
        }
        // An older online catalog may coexist with the current offline bundle during release
        // publication. Do not offer the previous identity as a second install.
        let ids: BTreeSet<String> = out.iter().flat_map(|c| c.index.plugins.iter().map(|p| p.id.clone())).collect();
        for catalog in &mut out {
            catalog.index.plugins.retain(|p| {
                let new = runewatt_pkg::official_ids::canonical(&p.id);
                new == p.id || !ids.contains(new)
            });
        }
        // The community catalog never lists Runewatt's own ids, nor one another catalog lists:
        // that catalog's plugin wins, whatever version each has.
        if let Some(v) = self.community.lock().index.clone() {
            let mut index = v.index;
            index.plugins.retain(|p| {
                !runewatt_pkg::official_ids::reserved(&p.id)
                    && !ids.contains(&p.id)
                    && p.source.is_some()
                    && p.provenance.is_some()
            });
            out.push(Catalog { base: None, signed: false, index, github: None, community: true });
        }
        out
    }

    /// Resolve `id@version` (or `id` = newest), or `github:owner/repo@version` for a release
    /// looked up on GitHub, to an index entry and the plugin id.
    fn resolve(&self, r: &str) -> Result<(Catalog, IndexVersion, String), WsError> {
        if let Some(gh) = r.strip_prefix(github::REF_PREFIX) {
            let (repo, ver) = gh.split_once('@').unwrap_or((gh, ""));
            let again = || WsError::not_found(format!("Look up github.com/{repo} again."));
            let c = self.github.lock().get(&repo.to_ascii_lowercase()).cloned().ok_or_else(again)?;
            let p = c.index.plugins.first().ok_or_else(again)?;
            let v = p.versions.first().filter(|v| ver.is_empty() || v.version.to_string() == ver).ok_or_else(again)?;
            let (v, id) = (v.clone(), p.id.clone());
            return Ok((c, v, id));
        }
        let (id, ver) = r.split_once('@').unwrap_or((r, "*"));
        let req = if ver == "*" {
            semver::VersionReq::STAR
        } else {
            format!("={ver}").parse().map_err(|_| WsError::invalid("bad version"))?
        };
        let catalogs = self.catalogs();
        let api = supported_api(self.manager.policy().experimental_async);
        let (c, v, id) = resolve_catalogs(catalogs.clone(), id, &req, &api)
            .or_else(|| resolve_catalogs(catalogs, runewatt_pkg::official_ids::canonical(id), &req, &api))
            .ok_or_else(|| WsError::not_found(format!("No package {r} in the configured catalogs.")))?;
        if !c.community {
            return Ok((c, v, id));
        }
        let c = c.community_release(&id).ok_or_else(|| WsError::not_found(format!("No package {r}.")))?;
        Ok((c, v, id))
    }

    /// Download a source: local catalogs read files; network sources go through `NetFetcher`
    /// (https, OCI by digest). Callers verify digests.
    async fn fetch(&self, c: &Catalog, src: &runewatt_pkg::Source) -> Result<Vec<u8>, WsError> {
        match (src, &c.base) {
            (runewatt_pkg::Source::File { .. }, Some(base)) => {
                LocalFetcher { base: base.clone() }.fetch_source(src).map_err(pkg_err)
            }
            (runewatt_pkg::Source::File { .. }, None) => {
                Err(WsError::new("not_allowed", "network catalogs can't use file sources"))
            }
            (runewatt_pkg::Source::Oci { .. }, _) => {
                let mut cfg = self.opts.net.clone();
                cfg.file_base = None;
                for (host, c) in registry::load(&self.dir)? {
                    cfg.credentials.insert(host, (c.username, c.token));
                }
                runewatt_pkg::net::NetFetcher::new(cfg).map_err(pkg_err)?.fetch(src).await.map_err(pkg_err)
            }
            _ => self.net.fetch(src).await.map_err(pkg_err),
        }
    }

    /// A catalog entry's package: downloaded, or the copy downloaded in the last few minutes
    /// when its bytes matched the digest the entry names. A republished package has a new
    /// digest, so it is downloaded again. Callers still check the digest.
    async fn fetch_package(&self, c: &Catalog, v: &IndexVersion) -> Result<Vec<u8>, WsError> {
        /// How long, how many and how much is kept.
        const KEEP: Duration = Duration::from_secs(10 * 60);
        const COUNT: usize = 4;
        const BYTES: usize = 64 << 20;
        let want = v.package_sha256.as_str();
        if want.is_empty() {
            return self.fetch(c, &v.source).await;
        }
        {
            let mut recent = self.recent_packages.lock();
            recent.retain(|(_, at, _)| at.elapsed() < KEEP);
            if let Some((_, _, bytes)) = recent.iter().find(|(d, _, _)| d == want) {
                return Ok(bytes.clone());
            }
        }
        let bytes = self.fetch(c, &v.source).await?;
        if sha256_digest(&bytes) == want {
            let mut recent = self.recent_packages.lock();
            recent.retain(|(d, _, _)| d != want);
            recent.push_back((want.to_owned(), Instant::now(), bytes.clone()));
            while recent.len() > COUNT
                || (recent.len() > 1 && recent.iter().map(|(_, _, b)| b.len()).sum::<usize>() > BYTES)
            {
                recent.pop_front();
            }
        }
        Ok(bytes)
    }

    /// Check the build provenance a signed network catalog pins for packages the bundled
    /// catalog also has: the same plugin with the same manifest digest. The bundled copy was
    /// built by the same release as the one online, but it is packed before the release is
    /// attested, so it carries no bundle; the network catalog points at it (`attestation`).
    /// Each digest is checked once; a download that fails is tried again next time. Installed
    /// plugins are vouched for too, and one installed without its build checked (from the
    /// bundled catalog before the check ran) keeps the result, so it shows as a verified build.
    async fn vouch(&self) {
        let catalogs = self.catalogs();
        let read = |i: &Installer<'_>| i.lockfile();
        let installed: Vec<LockEntry> =
            self.with_installer(read).map(|l| l.plugins.into_values().collect()).unwrap_or_default();
        let local: BTreeSet<&str> = catalogs
            .iter()
            .filter(|c| c.base.is_some())
            .flat_map(|c| c.index.plugins.iter().flat_map(|p| p.versions.iter().map(|v| v.manifest_digest.as_str())))
            .chain(installed.iter().map(|e| e.manifest_digest.as_str()))
            .collect();
        for c in catalogs.iter().filter(|c| c.signed && c.base.is_none() && c.github.is_none() && !c.community) {
            for p in &c.index.plugins {
                let Some(policy) = &p.provenance else { continue };
                for v in &p.versions {
                    let digest = v.manifest_digest.as_str();
                    let Some(src) = &v.attestation else { continue };
                    if !local.contains(digest) || self.vouched.lock().contains_key(digest) {
                        continue;
                    }
                    let bundle = match self.fetch(c, src).await {
                        Ok(b) => b,
                        Err(e) => {
                            tracing::debug!(plugin = %p.id, "build attestation: {}", e.message);
                            continue;
                        }
                    };
                    let info = runewatt_pkg::provenance::verify_bundle(digest, &bundle, policy)
                        .map_err(|e| tracing::warn!(plugin = %p.id, "build attestation didn't verify: {e}"))
                        .ok();
                    self.vouched.lock().insert(digest.to_owned(), info);
                }
            }
        }
        let from_github = github::load(&self.dir);
        for entry in installed.iter().filter(|e| !from_github.contains_key(&e.id)) {
            if self.stored_provenance(entry).0.is_some() {
                continue;
            }
            let vouched = self.vouched.lock().get(&entry.manifest_digest).cloned().flatten();
            if let Some(p) = vouched {
                self.save_provenance(entry, Some(&p), true);
            }
        }
    }

    /// Provenance for a package from catalog `c`: verified now when `c` pins it, or checked
    /// earlier by [`Self::vouch`] for a bundled copy. The bool: whether a signed catalog lists it.
    async fn provenance_listed(
        &self,
        c: &Catalog,
        id: &str,
        v: &IndexVersion,
        pkg: &Package,
        sha: &str,
    ) -> Result<(Option<ProvenanceInfo>, bool), WsError> {
        let prov = self.provenance(c, id, v, pkg, sha).await?;
        if prov.is_none() && c.base.is_some() {
            let vouched = self.vouched.lock().get(pkg.digest()).cloned().flatten();
            if vouched.is_some() {
                return Ok((vouched, true));
            }
        }
        Ok((prov, c.signed))
    }

    /// Verify build provenance when the catalog pins it for this plugin. `Ok(None)` when not pinned.
    async fn provenance(
        &self,
        c: &Catalog,
        id: &str,
        v: &IndexVersion,
        pkg: &Package,
        sha: &str,
    ) -> Result<Option<ProvenanceInfo>, WsError> {
        let Some(policy) = c.index.plugin(id).and_then(|p| p.provenance.clone()) else { return Ok(None) };
        let bundle = match &v.attestation {
            Some(src) => Some(self.fetch(c, src).await?),
            None => None,
        };
        runewatt_pkg::provenance::verify_package(pkg, Some(sha), bundle.as_deref(), &policy).map(Some).map_err(pkg_err)
    }

    async fn catalog_entry(&self, c: &Catalog, id: &str, v: &IndexVersion) -> Result<replies::RegistryPlugin, WsError> {
        let bytes = self.fetch_package(c, v).await?;
        let sha = sha256_digest(&bytes);
        if sha != v.package_sha256 {
            return Err(WsError::new("invalid_format", format!("package digest mismatch for {}", v.version)));
        }
        let pkg = Package::from_bytes(&bytes, &PackageLimits::default()).map_err(pkg_err)?;
        // The sheet must describe the package the entry names (gate L-10): install already
        // refused a mismatch, but inspect could show package Y under X's provenance pin.
        if pkg.manifest().id != id || pkg.manifest().version != v.version {
            return Err(WsError::new(
                "invalid_format",
                format!("catalog entry {id}@{} points to {}", v.version, pkg.manifest().package_ref()),
            ));
        }
        let ver: Verification = self.with_installer(|i| i.verifier.verify(&pkg)).map_err(pkg_err)?;
        let (prov, listed) = self.provenance_listed(c, id, v, &pkg, &sha).await?;
        let updated = match (&v.source, &c.base) {
            (runewatt_pkg::Source::File { path }, Some(base)) => mtime_iso(&base.join(path)),
            _ => String::new(),
        };
        let mut out = registry_plugin(
            &pkg,
            &sha,
            bytes.len() as u64,
            &ver,
            prov.as_ref(),
            listed,
            c.github.as_deref(),
            updated,
            &self.shown_language(),
        );
        if let Some(repo) = c.github.as_ref().filter(|_| !c.community) {
            out.reference = format!("{}{repo}@{}", github::REF_PREFIX, v.version);
        }
        if let Some(p) = c.index.plugin(id) {
            listing_facts(&mut out, p, &catalog_names(&self.catalogs()));
        }
        Ok(out)
    }

    /// Look up a GitHub repository's release (the latest, or the one a link names), download
    /// its `.rwp`, and check its build attestation against that repository. Returns the
    /// package as `inspect` does, with a `github:` ref for `plan` and `install`.
    pub async fn from_github(&self, source: &str) -> Result<Value, WsError> {
        let r = github::parse(source).map_err(WsError::invalid)?;
        let api = self.opts.github_api.trim_end_matches('/');
        let auth = github::load_auth(&self.dir);
        let raw = self
            .github_get(&github::release_url(api, &r), 1 << 20, "application/vnd.github+json", auth.as_ref())
            .await
            .map_err(|e| {
                if e.message.contains("HTTP 404") {
                    let hidden = match &auth {
                        Some(a) => format!("or {} can't see it", a.login),
                        None => "or it's private (sign in to GitHub below)".to_string(),
                    };
                    WsError::not_found(match &r.tag {
                        Some(t) => format!("github.com/{} has no release {t}, {hidden}.", r.repo),
                        None => format!("github.com/{} has no releases, {hidden}.", r.repo),
                    })
                } else {
                    e
                }
            })?;
        let rel: github::Release = serde_json::from_slice(&raw)
            .map_err(|e| WsError::new("invalid_format", format!("GitHub's answer for {}: {e}", r.repo)))?;
        if rel.draft {
            return Err(WsError::invalid(format!("Release {} is a draft; publish it first.", rel.tag_name)));
        }
        let asset = github::pick_asset(api, &r.repo, &rel).map_err(WsError::invalid)?;
        let url = github::download_url(api, &r.repo, asset, auth.is_some()).map_err(WsError::invalid)?;
        let bytes =
            self.github_get(&url, self.opts.net.max_package_bytes, "application/octet-stream", auth.as_ref()).await?;
        let sha = sha256_digest(&bytes);
        let pkg = Package::from_bytes(&bytes, &PackageLimits::default()).map_err(pkg_err)?;
        // A bundle that doesn't verify for this repository is refused outright: tampered with,
        // or built somewhere else. No bundle at all is allowed, and shown as unverified.
        let prov = runewatt_pkg::provenance::verify_package_from_repo(&pkg, &r.repo).map_err(|e| {
            WsError::new("provenance", format!("{} can't be traced to github.com/{}: {e}", asset.name, r.repo))
        })?;
        let m = pkg.manifest();
        github::check_pin(github::load(&self.dir).get(&m.id), &r.repo, prov.as_ref().map(|p| p.workflow.as_str()))
            .map_err(|e| WsError::new("provenance", e))?;
        // Runewatt's own ids come only from Runewatt, whatever repository builds them.
        if runewatt_pkg::official_ids::reserved(&m.id) {
            let ver: Verification = self.with_installer(|i| i.verifier.verify(&pkg)).map_err(pkg_err)?;
            let ours = ver.trusted_signers.iter().filter_map(|s| auto_update::signer_key_id(s));
            if !ours.into_iter().any(|k| self.first_party.contains(k)) {
                return Err(WsError::new(
                    "provenance",
                    format!("{} is the id of one of Runewatt's own plugins; only Runewatt publishes it.", m.id),
                ));
            }
        }
        // Shown before consent: a fork says whose, an archived repository gets no more fixes.
        // Best effort: without it the release still installs.
        let info: github::RepoInfo = match self
            .github_get(&github::repo_url(api, &r.repo), 1 << 20, "application/vnd.github+json", auth.as_ref())
            .await
        {
            Ok(raw) => serde_json::from_slice(&raw).unwrap_or_default(),
            Err(e) => {
                tracing::debug!(repo = %r.repo, "repository details: {}", e.message);
                github::RepoInfo::default()
            }
        };
        let downloads = self.dir.join(github::DOWNLOADS_DIR);
        prune_downloads(&downloads);
        let file = format!("{}.rwp", sha.trim_start_matches("sha256:"));
        write_private(&downloads.join(&file), &bytes).map_err(|e| WsError::new("io", e.to_string()))?;
        let index = Index {
            index_version: runewatt_pkg::index::INDEX_VERSION,
            name: format!("github.com/{}", r.repo),
            generated_at: None,
            expires_at: None,
            server: None,
            plugins: vec![runewatt_pkg::IndexPlugin {
                id: m.id.clone(),
                name: m.name.clone(),
                description: m.description.clone(),
                repository: Some(format!("https://github.com/{}", r.repo)),
                keywords: vec![],
                provenance: prov.as_ref().map(|p| runewatt_pkg::index::ProvenancePolicy {
                    repository: r.repo.clone(),
                    workflow: p.workflow.clone(),
                    refs: vec!["refs/tags/*".into()],
                }),
                versions: vec![IndexVersion {
                    version: m.version.clone(),
                    api: m.api.clone(),
                    format: pkg.required_format(),
                    source: runewatt_pkg::Source::File { path: file },
                    package_sha256: sha,
                    manifest_digest: pkg.digest().to_string(),
                    capabilities: m.capabilities.iter().map(|c| c.capability.clone()).collect(),
                    yanked: false,
                    attestation: None,
                    discovery: m.discovery.clone(),
                }],
                ..Default::default()
            }],
            revoked: vec![],
        };
        let c = Catalog { base: Some(downloads), index, signed: false, github: Some(r.repo.clone()), community: false };
        let (id, v) = (m.id.clone(), c.index.plugins[0].versions[0].clone());
        self.github.lock().insert(r.repo.to_ascii_lowercase(), c.clone());
        let mut out = self.catalog_entry(&c, &id, &v).await?;
        out.source = Some(replies::PluginSource {
            repo: r.repo.clone(),
            repo_id: None,
            fork_of: info.parent.filter(|_| info.fork).map(|p| p.full_name),
            archived: info.archived,
        });
        out.github =
            Some(replies::GithubRelease { file: Some(asset.name.clone()), tag: rel.tag_name.clone(), repo: r.repo });
        // Another plugin of that id in a catalog: this one would take its place.
        let canonical = runewatt_pkg::official_ids::canonical(&id);
        if let Some((name, p)) = self.catalogs().iter().find_map(|c| {
            c.index.plugins.iter().find(|p| p.id == id || p.id == canonical).map(|p| (c.index.name.clone(), p.clone()))
        }) {
            out.same_id_as = Some(replies::SameIdPlugin { id: p.id, name: p.name, catalog: name });
        }
        Ok(reply(out))
    }

    /// GET from GitHub, with the sign-in if there is one. A refused token says so.
    async fn github_get(
        &self,
        url: &str,
        cap: u64,
        accept: &str,
        auth: Option<&github::Auth>,
    ) -> Result<Vec<u8>, WsError> {
        let h = github::headers(auth, accept);
        let h: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.net.fetch_https_with(url, cap, &h).await.map_err(|e| match auth {
            Some(a) if e.to_string().contains("HTTP 401") => WsError::new(
                "github_auth",
                format!(
                    "GitHub refused the token for {}: it expired or was revoked. Sign in to GitHub again.",
                    a.login
                ),
            ),
            _ => pkg_err(e),
        })
    }

    /// Plugins installed from GitHub whose repository has a newer release:
    /// `{id: {repo, installed, latest}}` (tags). GitHub is asked about each repository at most
    /// once every [`GITHUB_CHECK_EVERY`]; a repository it doesn't answer for is left out.
    pub async fn github_updates(&self) -> Value {
        let recs = github::load(&self.dir);
        let api = self.opts.github_api.trim_end_matches('/').to_owned();
        let auth = github::load_auth(&self.dir);
        let now = Instant::now();
        let stale: Vec<String> = {
            let known = self.github_latest.lock();
            let mut repos: Vec<String> = recs.values().map(|r| r.repo.to_ascii_lowercase()).collect();
            repos.sort();
            repos.dedup();
            repos
                .into_iter()
                .filter(|r| known.get(r).is_none_or(|(at, _)| now.duration_since(*at) >= GITHUB_CHECK_EVERY))
                .collect()
        };
        let asked = futures::future::join_all(stale.into_iter().map(|repo| {
            let url = github::release_url(&api, &github::RepoRef { repo: repo.clone(), tag: None });
            let auth = auth.clone();
            async move {
                let tag = match self.github_get(&url, 1 << 20, "application/vnd.github+json", auth.as_ref()).await {
                    Ok(raw) => {
                        serde_json::from_slice::<github::Release>(&raw).ok().filter(|r| !r.draft).map(|r| r.tag_name)
                    }
                    Err(e) => {
                        tracing::debug!("checking github.com/{repo} for a newer release: {}", e.message);
                        None
                    }
                };
                (repo, tag)
            }
        }))
        .await;
        let mut known = self.github_latest.lock();
        for (repo, tag) in asked {
            known.insert(repo, (now, tag));
        }
        let mut out = std::collections::BTreeMap::new();
        for (id, rec) in recs {
            if let Some((_, Some(latest))) = known.get(&rec.repo.to_ascii_lowercase())
                && github::newer(&rec.tag, latest)
            {
                out.insert(id, replies::GithubUpdate { repo: rec.repo, installed: rec.tag, latest: latest.clone() });
            }
        }
        reply(out)
    }

    /// Who Runewatt is signed in to GitHub as, for private repositories. Never the token.
    pub fn github_account(&self) -> Value {
        reply(match github::load_auth(&self.dir) {
            Some(a) => replies::GithubAccount { signed_in: true, login: Some(a.login), kind: Some(a.kind) },
            None => replies::GithubAccount::default(),
        })
    }

    /// Sign in to GitHub with a token an admin pasted: checked by asking GitHub whose it is.
    pub async fn github_set_token(&self, token: &str) -> Result<Value, WsError> {
        let token = token.trim();
        if !github::token_ok(token) {
            return Err(WsError::invalid(
                "That doesn't look like a GitHub token. Copy the whole token GitHub showed you.",
            ));
        }
        let api = self.opts.github_api.trim_end_matches('/');
        let mut auth = github::Auth { token: token.into(), login: String::new(), kind: "token".into() };
        let raw = self
            .github_get(&format!("{api}/user"), 1 << 20, "application/vnd.github+json", Some(&auth))
            .await
            .map_err(|e| {
                if e.code == "github_auth" {
                    WsError::new("github_auth", "GitHub didn't accept that token.")
                } else {
                    e
                }
            })?;
        let user: github::User = serde_json::from_slice(&raw)
            .map_err(|e| WsError::new("invalid_format", format!("GitHub's answer for the token: {e}")))?;
        auth.login = user.login;
        github::save_auth(&self.dir, &auth).map_err(|e| WsError::new("io", e.to_string()))?;
        tracing::info!("signed in to GitHub as {} for plugin installs", auth.login);
        Ok(self.github_account())
    }

    /// Forget the GitHub sign-in. Plugins already installed keep working.
    pub fn github_sign_out(&self) -> Result<Value, WsError> {
        github::forget_auth(&self.dir).map_err(|e| WsError::new("io", e.to_string()))?;
        Ok(self.github_account())
    }

    /// Search results. Local packages are opened and verified; network entries are described
    /// from the catalog's metadata (no download until inspect / install).
    pub async fn search(&self, query: &str) -> Vec<Value> {
        let mut out: Vec<replies::RegistryPlugin> = Vec::new();
        let mut versions = HashMap::<String, semver::Version>::new();
        let catalogs = self.catalogs();
        let names = catalog_names(&catalogs);
        for c in catalogs {
            for p in c.index.search(query) {
                let Ok((_, v)) = c.index.resolve(
                    &p.id,
                    &semver::VersionReq::STAR,
                    &supported_api(self.manager.policy().experimental_async),
                ) else {
                    continue;
                };
                if versions.get(&p.id).is_some_and(|previous| previous >= &v.version) {
                    continue;
                }
                versions.insert(p.id.clone(), v.version.clone());
                out.retain(|entry| entry.id != p.id);
                if c.base.is_some() {
                    match self.catalog_entry(&c, &p.id, v).await {
                        Ok(e) => out.push(e),
                        Err(e) => tracing::warn!(plugin = %p.id, "catalog entry: {}", e.message),
                    }
                } else {
                    out.push(listing(p, v, &c, &names));
                }
            }
        }
        out.into_iter().map(reply).collect()
    }

    pub async fn inspect(&self, r: &str) -> Result<Value, WsError> {
        let (c, v, id) = self.resolve(r)?;
        self.catalog_entry(&c, &id, &v).await.map(reply)
    }

    // ------------------------------------------------------------- installed

    fn status_of(&self, id: &str, enabled: bool) -> (Status, Option<String>) {
        if !enabled {
            return (Status::Disabled, None);
        }
        if self.theme_packs.lock().contains(id) {
            return (Status::Active, None);
        }
        match self.manager.status(id) {
            Some(PluginStatus::Running) => (Status::Running, None),
            Some(PluginStatus::Starting) => (Status::Starting, None),
            Some(PluginStatus::Restarting { last_error, .. }) => (Status::Crashed, Some(last_error)),
            // `init` said no (the network is down, a device doesn't answer): not a crash.
            Some(PluginStatus::Waiting { last_error, .. }) => (Status::Retrying, Some(last_error)),
            Some(PluginStatus::Disabled { error }) => (Status::Crashed, Some(error)),
            Some(PluginStatus::Stopped) => (Status::Stopped, None),
            None => match self.load_errors.lock().get(id) {
                Some(e) => (Status::Crashed, Some(e.clone())),
                None => (Status::Stopped, None),
            },
        }
    }

    /// Whether a plugin is waiting for its owner to set it up: settings it requires are empty
    /// (or it says so itself), or its setup flow reports it needs setting up or pairing.
    fn needs_setup(&self, id: &str, status: Status, last_error: Option<&str>) -> bool {
        match status {
            Status::Crashed | Status::Retrying => {
                last_error.is_some_and(|e| e.contains(runewatt_plugin_host::NOT_SET_UP))
            }
            Status::Running => {
                let Some((domain, unique_id)) = self.setup_entities.lock().get(id).cloned() else { return false };
                self.bridge
                    .setup_observation(id, &domain, &unique_id)
                    .is_some_and(|o| matches!(o["state"].as_str(), Some("needs_setup" | "needs_pairing")))
            }
            _ => false,
        }
    }

    /// How many enabled plugins wait for setup, and how many have stopped working.
    fn attention(&self) -> replies::Attention {
        let mut ids: BTreeSet<String> = self.manager.list().into_iter().map(|(info, _)| info.id).collect();
        ids.extend(self.load_errors.lock().keys().cloned());
        let (mut setup, mut broken) = (0, 0);
        for id in &ids {
            let (status, last_error) = self.status_of(id, true);
            if self.needs_setup(id, status, last_error.as_deref()) {
                setup += 1;
            } else if status == Status::Crashed {
                broken += 1;
            }
        }
        replies::Attention { plugins: replies::PluginAttention { setup, broken, updates: self.updates_to_review() } }
    }

    fn resources(&self, id: &str) -> replies::PluginResources {
        let Some(s) = self.manager.stats(id) else {
            return replies::PluginResources::default();
        };
        let now = Instant::now();
        let pct = {
            let mut g = self.cpu.lock();
            let e = g.entry(id.to_owned()).or_insert((now, s.busy_ns, 0.0));
            let dt = now.duration_since(e.0).as_nanos() as f64;
            if dt >= 500e6 {
                let pct = (s.busy_ns.saturating_sub(e.1)) as f64 / dt * 100.0;
                *e = (now, s.busy_ns, pct);
            }
            e.2
        };
        replies::PluginResources {
            cpu_pct: (pct * 100.0).round() / 100.0,
            mem_bytes: s.mem_bytes,
            mem_limit_bytes: s.mem_limit_bytes,
            restarts: s.crashes,
            state_bytes: s.state_bytes,
            state_bytes_limit: s.state_bytes_limit,
            writes_refused: s.writes_refused,
            call_timeouts: s.call_timeouts,
        }
    }

    fn stats_event(&self, id: &str, enabled: bool) -> replies::PluginStatsEvent {
        let (status, last_error) = self.status_of(id, enabled);
        replies::PluginStatsEvent {
            plugin_id: id.to_owned(),
            status,
            resources: self.resources(id),
            needs_setup: self.needs_setup(id, status, last_error.as_deref()),
            last_error,
        }
    }

    fn installed_plugin(&self, entry: &LockEntry) -> Result<replies::InstalledPlugin, WsError> {
        let (_, pkg) = self.with_installer(|i| i.load(&entry.id)).map_err(pkg_err)?;
        let store = self.dir.join("store").join(format!("{}.rwp", entry.package_sha256.trim_start_matches("sha256:")));
        let size = std::fs::metadata(&store).map(|m| m.len()).unwrap_or(0);
        // Recompute trust against the *current* trust store, not the install-time snapshot.
        let ver = self.with_installer(|i| i.verifier.verify(&pkg)).unwrap_or_default();
        let (prov, listed) = self.stored_provenance(entry);
        let from = github::load(&self.dir).remove(&entry.id);
        let mut plugin = registry_plugin(
            &pkg,
            &entry.package_sha256,
            size,
            &ver,
            prov.as_ref(),
            listed,
            from.as_ref().map(|r| r.repo.as_str()),
            mtime_iso(&store),
            &self.shown_language(),
        );
        let update = self.update_for(entry, from.is_some());
        plugin.github = from.map(|r| replies::GithubRelease { repo: r.repo, tag: r.tag, file: None });
        let (status, last_error) = self.status_of(&entry.id, entry.enabled);
        let entities = match self.manager.stats(&entry.id) {
            Some(s) if s.entities > 0 => s.entities,
            _ => self.bridge.entities_of(&entry.id).len(),
        };
        // Secret fields (format "password", or named like one) are write-only for everybody,
        // admins included: the listing says only whether each is set (v0.3 review M2).
        let config = self.manager.config(&entry.id).unwrap_or_else(|| self.config_for(pkg.manifest()));
        let (config, secrets) = redact_config(config, pkg.manifest());
        Ok(replies::InstalledPlugin {
            plugin,
            plugin_id: entry.id.clone(),
            status,
            needs_setup: self.needs_setup(&entry.id, status, last_error.as_deref()),
            grants: entry.approved_capabilities.clone(),
            entities,
            resources: self.resources(&entry.id),
            config: Some(config),
            config_secrets: Some(secrets),
            config_hidden: false,
            last_error,
            warnings: self.bridge.warnings_of(&entry.id),
            revoked: entry.revoked.clone(),
            update,
            package_sha256: None,
        })
    }

    /// A lockfile entry whose stored package no longer loads (corrupt, or refused by stricter
    /// validation after an upgrade). Shown instead of failing the whole list (v0.2-rerun M-3),
    /// so the owner can still see and remove it from the UI.
    fn invalid_plugin(&self, entry: &LockEntry, err: &WsError) -> replies::InstalledPlugin {
        replies::InstalledPlugin {
            // The rest of the registry shape, so any UI version can render the row.
            plugin: replies::RegistryPlugin {
                kind: PackageKind::Plugin,
                theme_pack: None,
                reference: entry.id.clone(),
                id: entry.id.clone(),
                name: entry.id.clone(),
                version: entry.version.to_string(),
                publisher: String::new(),
                summary: String::new(),
                category: Category::Utility,
                tags: vec![],
                capabilities: vec![],
                consent: None,
                config_schema: None,
                setup: None,
                dashboard_suggestion: None,
                provenance: replies::Provenance {
                    tier: Tier::Sideloaded,
                    label: "Unknown: the package can't be read".into(),
                    verified: false,
                    signed: false,
                    signer: None,
                    untrusted_signers: vec![],
                    source_repo: None,
                    commit: None,
                    workflow: None,
                    transparency_log_index: None,
                    claimed_author: None,
                    claimed_repo: None,
                    github_repo: None,
                    digest: entry.package_sha256.trim_start_matches("sha256:").to_owned(),
                },
                size_bytes: 0,
                updated: String::new(),
                languages: vec![],
                listing_only: false,
                github: None,
                source: None,
                stats: None,
                similar_to: vec![],
                same_id_as: None,
            },
            plugin_id: entry.id.clone(),
            status: Status::Invalid,
            needs_setup: false,
            grants: entry.approved_capabilities.clone(),
            entities: self.bridge.entities_of(&entry.id).len(),
            resources: self.resources(&entry.id),
            config: None,
            config_secrets: None,
            config_hidden: false,
            last_error: Some(format!("This installed package can no longer be loaded: {}", err.message)),
            warnings: self.bridge.warnings_of(&entry.id),
            revoked: None,
            update: None,
            package_sha256: Some(entry.package_sha256.clone()),
        }
    }

    fn entry(&self, id: &str) -> Result<LockEntry, WsError> {
        #[allow(
            clippy::redundant_closure_for_method_calls,
            reason = "`Installer::lockfile` names one lifetime of `Installer`; the closure is general over it"
        )]
        let lock = self.with_installer(|i| i.lockfile()).map_err(pkg_err)?;
        lock.plugins
            .get(id)
            .or_else(|| lock.plugins.get(runewatt_pkg::official_ids::canonical(id)))
            .cloned()
            .ok_or_else(|| WsError::not_found(format!("{id} is not installed")))
    }

    /// HA `frontend/get_translations` (see [`translations`]). `language` defaults to the
    /// server's. A token without `plugins:read` sees only the plugins that own an entity it
    /// can read, so a share link can't list what's installed.
    pub fn ha_translations(&self, msg: &Value, scopes: &runewatt_api::scope::ScopeSet) -> Value {
        let lang = msg
            .get("language")
            .and_then(Value::as_str)
            .and_then(runewatt_pkg::i18n::normalize_language)
            .unwrap_or_else(|| self.bridge.language());
        let category = msg.get("category").and_then(Value::as_str).unwrap_or_default();
        let integrations: Option<Vec<String>> = match msg.get("integration") {
            Some(Value::String(s)) => Some(vec![s.clone()]),
            Some(Value::Array(a)) => Some(a.iter().filter_map(Value::as_str).map(str::to_owned).collect()),
            _ => None,
        };
        let mut plugins = self.bridge.catalogs();
        if !scopes.satisfies(Need::PluginsRead) {
            plugins.retain(|(id, _)| self.bridge.entities_of(id).iter().any(|e| scopes.can_read_entity(e.as_str())));
        }
        translations::resources(&plugins, &lang, category, integrations.as_deref())
    }

    pub fn list(&self) -> Result<Vec<Value>, WsError> {
        #[allow(
            clippy::redundant_closure_for_method_calls,
            reason = "`Installer::lockfile` names one lifetime of `Installer`; the closure is general over it"
        )]
        let lock = self.with_installer(|i| i.lockfile()).map_err(pkg_err)?;
        Ok(lock
            .plugins
            .values()
            .map(|e| reply(self.installed_plugin(e).unwrap_or_else(|err| self.invalid_plugin(e, &err))))
            .collect())
    }

    pub fn installed(&self, id: &str) -> Result<Value, WsError> {
        self.installed_plugin(&self.entry(id)?).map(reply)
    }

    /// The language plugin names, descriptions, settings forms and consent sheets are shown in:
    /// the one the command came with ([`VIEWER_LANGUAGE`]), else the server's.
    fn shown_language(&self) -> String {
        VIEWER_LANGUAGE.try_with(Clone::clone).unwrap_or_else(|_| self.bridge.language())
    }

    /// Install (or upgrade) from a catalog and start it.
    ///
    /// `grants` is the complete set the user approved on the install sheet. For an upgrade
    /// that widens anything previously approved (capabilities, hosts, plain HTTP, domains,
    /// entity domains, limits) the call fails with `needs_consent` and the diff, unless the
    /// UI showed that diff and passes `accept_changes` (review M3).
    pub async fn install(
        &self,
        r: &str,
        grants: &[String],
        accept_changes: bool,
        expected_sha256: Option<&str>,
    ) -> Result<Value, WsError> {
        self.install_as(&Caller::admin(), r, grants, accept_changes, expected_sha256).await
    }

    /// [`install`](Self::install) on behalf of `caller`: a non-admin may approve only
    /// capabilities its own scopes already cover (v0.3 review M3).
    pub async fn install_as(
        &self,
        caller: &Caller,
        r: &str,
        grants: &[String],
        accept_changes: bool,
        expected_sha256: Option<&str>,
    ) -> Result<Value, WsError> {
        let _g = self.ops.lock().await;
        let (c, v, id) = self.resolve(r)?;
        if c.github.is_some() && !caller.is_admin {
            return Err(WsError::new("unauthorized", "Installing from GitHub needs an admin."));
        }
        let bytes = self.fetch_package(&c, &v).await?;
        // Gate L-6: the consent sheet showed one package (inspect = fetch #1); if the catalog
        // republished the same version since, refuse rather than install what wasn't shown.
        let got = sha256_digest(&bytes);
        if let Some(want) = expected_sha256
            && got.trim_start_matches("sha256:") != want.trim_start_matches("sha256:")
        {
            return Err(WsError::new(
                "package_changed",
                format!("{r} changed since it was reviewed (expected {want}, got {got}); review it again"),
            ));
        }
        // Provenance pinned by the catalog must verify before anything is installed.
        let pkg = Package::from_bytes(&bytes, &PackageLimits::default()).map_err(pkg_err)?;
        caller.authorize(pkg.manifest(), grants)?;
        let (prov, listed) = self.provenance_listed(&c, &id, &v, &pkg, &sha256_digest(&bytes)).await?;
        if let Some(repo) = c.github.as_ref().filter(|_| c.community) {
            github::check_pin(github::load(&self.dir).get(&id), repo, prov.as_ref().map(|p| p.workflow.as_str()))
                .map_err(|e| WsError::new("provenance", e))?;
        }
        let source = match &c.github {
            // Remember where it came from, not the download that's about to be deleted.
            Some(repo) => runewatt_pkg::Source::Https { url: format!("https://github.com/{repo}") },
            None => v.source.clone(),
        };
        let entry = self
            .with_installer_for(&c, |i| -> runewatt_pkg::Result<LockEntry> {
                let mut plan = i.plan(bytes, Some(source), Some((&c.index, &id, &v)))?;
                self.note_signer_change(&mut plan, &c);
                if let Some(d) = &plan.consent_diff
                    && d.needs_consent()
                    && !accept_changes
                {
                    return Err(runewatt_pkg::Error::NeedsConsent { id: id.clone(), diff: Box::new(d.clone()) });
                }
                i.commit(plan, CommitOptions { approval: Approval::Grants(grants.to_vec()), allow_downgrade: false })
            })
            .map_err(pkg_err)?;
        if let Some(old) = &entry.state_id {
            self.unload(old).await;
        }
        self.update_settled(&entry.id);
        self.save_provenance(&entry, prov.as_ref(), listed);
        self.remember_github(&entry, &c, prov.as_ref());
        self.unload(&entry.id).await;
        if let Err(e) = self.load(&entry.id).await {
            tracing::warn!(plugin = %entry.id, "installed but failed to start: {e:#}");
        }
        self.installed_plugin(&entry).map(reply)
    }

    /// Mark a plan that replaces a signed install with a package its signer didn't sign (an
    /// unsigned one, a GitHub build, another publisher's): installing it needs the user to
    /// accept the change, like a wider request does. Runewatt's own keys vouch for official
    /// plugins from a catalog, whichever of them signed the installed copy (the bundle's key
    /// changes with each release).
    fn note_signer_change(&self, plan: &mut runewatt_pkg::InstallPlan, c: &Catalog) {
        let (Some(existing), Some(diff)) = (&plan.existing, &mut plan.consent_diff) else { return };
        diff.signer_changed = signer_change(
            &self.first_party,
            &existing.signed_by,
            &plan.verification.trusted_signers,
            c.github.is_some(),
        );
    }

    /// The plugin worker an installed plugin runs in, in worker mode: the one for its trust
    /// tier as the Plugins page shows it, against the current trust store and catalog.
    fn worker_tier(&self, entry: &LockEntry, ver: &Verification) -> runewatt_plugin_host::WorkerTier {
        let (prov, listed) = self.stored_provenance(entry);
        let github_build = prov.is_some() && github::load(&self.dir).contains_key(&entry.id);
        runewatt_plugin_host::WorkerTier::of(TrustTier::assess(ver, prov.as_ref(), listed), github_build)
    }

    /// Remember what was verified at install time, bound to the exact package digest.
    fn save_provenance(&self, entry: &LockEntry, prov: Option<&ProvenanceInfo>, listed_in_signed_index: bool) {
        let path = self.dir.join("provenance").join(format!("{}.json", entry.id));
        match prov {
            Some(p) => {
                let v = json!({"package_sha256": entry.package_sha256, "listed_in_signed_index": listed_in_signed_index, "provenance": p});
                if let Err(e) = write_private(&path, v.to_string().as_bytes()) {
                    tracing::warn!("saving provenance: {e}");
                }
            }
            None => {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Record (or forget) the repository a plugin was installed from, and drop the download.
    fn remember_github(&self, entry: &LockEntry, c: &Catalog, prov: Option<&ProvenanceInfo>) {
        let mut recs = github::load(&self.dir);
        let changed = match &c.github {
            Some(repo) => {
                let tag = prov.map(|p| p.git_ref.trim_start_matches("refs/tags/").to_string());
                recs.insert(
                    entry.id.clone(),
                    github::Record {
                        repo: repo.clone(),
                        workflow: prov.map(|p| p.workflow.clone()),
                        tag: tag.unwrap_or_else(|| format!("v{}", entry.version)),
                    },
                );
                if let Some(base) = &c.base {
                    let _ = std::fs::remove_file(
                        base.join(entry.package_sha256.trim_start_matches("sha256:")).with_extension("rwp"),
                    );
                }
                self.github.lock().remove(&repo.to_ascii_lowercase());
                true
            }
            None => recs.remove(&entry.id).is_some(),
        };
        if changed && let Err(e) = github::save(&self.dir, &recs) {
            tracing::warn!("saving {}: {e}", github::RECORDS_FILE);
        }
    }

    fn stored_provenance(&self, entry: &LockEntry) -> (Option<ProvenanceInfo>, bool) {
        let path = self.dir.join("provenance").join(format!("{}.json", entry.id));
        let Ok(v) =
            std::fs::read(&path).map_err(|_| ()).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|_| ()))
        else {
            return (None, false);
        };
        if v["package_sha256"] != json!(entry.package_sha256) {
            return (None, false);
        }
        let prov: Option<ProvenanceInfo> = serde_json::from_value(v["provenance"].clone()).ok();
        let listed = v["listed_in_signed_index"].as_bool().unwrap_or(false);
        // Gate L-10: "Verified build" was saved at install and shown forever. When the network
        // catalog is loaded, it must still list this exact release with the same pinned
        // repository and workflow; otherwise (delisted, re-pinned, catalog key removed) the
        // badge is withdrawn. Offline, the last verification stands. A plugin installed from
        // GitHub was never in a catalog: its build was checked against the repository itself.
        if github::load(&self.dir).contains_key(&entry.id) {
            return (prov, listed);
        }
        if let (Some(p), Some(idx)) = (&prov, self.remote.lock().index.as_ref().map(|i| i.index.clone()))
            && !still_listed(&idx, entry, p)
        {
            return (None, false);
        }
        (prov, listed)
    }

    /// What installing `r` would change: the full request for a fresh install, or the
    /// consent diff for an upgrade.
    pub async fn plan(&self, r: &str) -> Result<Value, WsError> {
        let (c, v, id) = self.resolve(r)?;
        let bytes = self.fetch_package(&c, &v).await?;
        let mut plan = self
            .with_installer_for(&c, |i| i.plan(bytes, Some(v.source.clone()), Some((&c.index, &id, &v))))
            .map_err(pkg_err)?;
        self.note_signer_change(&mut plan, &c);
        // The consent sheet in the viewer's language; the plan already verified the bytes.
        let catalog = Package::from_bytes(&plan.bytes, &PackageLimits::default())
            .map(|p| runewatt_pkg::i18n::Catalog::from_package(&p))
            .unwrap_or_default();
        let shown = runewatt_pkg::i18n::localize_manifest(&plan.manifest, &catalog, &self.shown_language());
        Ok(reply(replies::InstallPlan {
            needs_consent: plan.consent_diff.as_ref().is_none_or(ConsentDiff::needs_consent),
            diff: plan.consent_diff.as_ref().map(diff_reply),
            consent: consent_of(&shown),
            kind: plan.kind,
        }))
    }

    /// Validate a new user config against the manifest schema, save it, restart the plugin.
    pub async fn set_config(&self, id: &str, config: Value) -> Result<Value, WsError> {
        let _g = self.ops.lock().await;
        let entry = self.entry(id)?;
        let (_, pkg) = self.with_installer(|i| i.load(id)).map_err(pkg_err)?;
        let m = pkg.manifest();
        // Secret fields are write-only: a missing or null secret keeps the stored value, so a
        // settings form that never saw the secret doesn't wipe it.
        let mut config = config;
        let secrets = secret_fields(m);
        if let Some(obj) = config.as_object_mut() {
            let stored = self.manager.config(id).unwrap_or_else(|| self.config_for(m));
            let props = m.config_schema.as_ref().and_then(|s| s.get("properties"));
            for k in &secrets {
                // A list of objects keeps each entry's secrets from the stored entry that is
                // the same one (same address and user), never from another.
                if let Some(p) = props.and_then(|p| p.get(k)).filter(|p| entry_secrets(p).is_some())
                    && let Some(list) = obj.get_mut(k).filter(|v| v.is_array())
                {
                    keep_entry_secrets(p, list, stored.get(k));
                    continue;
                }
                if obj.get(k).is_none_or(Value::is_null) {
                    match stored.get(k).filter(|v| !v.is_null()) {
                        Some(old) => {
                            obj.insert(k.clone(), old.clone());
                        }
                        None => {
                            obj.remove(k);
                        }
                    }
                }
            }
        }
        runewatt_plugin_host::manager::validate_config_async(m.config_schema.as_ref(), &config)
            .await
            .map_err(|e| WsError::invalid(e.to_string()))?;
        let path = self.dir.join("config").join(format!("{}.json", entry.state_id().map_err(pkg_err)?));
        let bytes = serde_json::to_vec_pretty(&config).map_err(|e| WsError::new("unknown_error", e.to_string()))?;
        write_private(&path, &bytes).map_err(|e| WsError::new("unknown_error", e.to_string()))?;
        if entry.enabled && self.manager.status(id).is_some() {
            self.bridge.set_policy(
                id,
                bridge_policy_with_config(m, &entry.approved_capabilities, &self.manager.policy(), &config),
            );
            self.manager
                .set_config(id, m.config_schema.as_ref(), config)
                .await
                .map_err(|e| WsError::new("home_assistant_error", e.to_string()))?;
        } else if entry.enabled
            && let Err(e) = self.load(id).await
        {
            tracing::warn!(plugin = %id, "failed to start: {e:#}");
        }
        self.installed(id)
    }

    pub async fn uninstall(&self, id: &str) -> Result<(), WsError> {
        let _g = self.ops.lock().await;
        let entry = self.entry(id)?;
        self.bridge.prepare_identity(&entry).map_err(|e| WsError::new("home_assistant_error", e.to_string()))?;
        self.unload(id).await;
        self.with_installer(|i| i.uninstall(id)).map_err(pkg_err)?;
        self.manager.forget_compiled(id).await;
        self.bridge.purge(id);
        let _ =
            std::fs::remove_file(self.dir.join("config").join(format!("{}.json", entry.state_id().map_err(pkg_err)?)));
        let mut recs = github::load(&self.dir);
        if recs.remove(id).is_some()
            && let Err(e) = github::save(&self.dir, &recs)
        {
            tracing::warn!("saving {}: {e}", github::RECORDS_FILE);
        }
        self.load_errors.lock().remove(id);
        self.update_settled(&entry.id);
        Ok(())
    }

    pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<Value, WsError> {
        let _g = self.ops.lock().await;
        self.entry(id)?;
        self.with_installer(|i| i.set_enabled(id, enabled)).map_err(pkg_err)?;
        self.unload(id).await;
        if !enabled {
            self.load_errors.lock().remove(id);
        }
        if enabled && let Err(e) = self.load(id).await {
            tracing::warn!(plugin = %id, "failed to start: {e:#}");
        }
        self.installed(id)
    }

    pub async fn set_grants(&self, id: &str, grants: &[String]) -> Result<Value, WsError> {
        self.set_grants_as(&Caller::admin(), id, grants).await
    }

    pub async fn set_grants_as(&self, caller: &Caller, id: &str, grants: &[String]) -> Result<Value, WsError> {
        let _g = self.ops.lock().await;
        let (_, pkg) = self.with_installer(|i| i.load(id)).map_err(pkg_err)?;
        caller.authorize(pkg.manifest(), grants)?;
        let entry = self.with_installer(|i| i.set_approved(id, grants)).map_err(pkg_err)?;
        // Grants are fixed for an instance's lifetime: restart with the new set.
        if entry.enabled {
            self.unload(id).await;
            if let Err(e) = self.load(id).await {
                tracing::warn!(plugin = %id, "failed to restart: {e:#}");
            }
        }
        self.installed(id)
    }
}

/// A network-catalog search result built from index metadata only (nothing downloaded yet).
/// Capabilities are the catalog's *claim*; the real manifest is checked at install. A signed
/// catalog that pins the build workflow lists it as Verified: install refuses the package unless
/// its Sigstore bundle verifies against that pin, before anything of it runs. The community
/// catalog's plugins are built by the repositories it names, which install checks the same way.
fn listing(
    p: &runewatt_pkg::IndexPlugin,
    v: &IndexVersion,
    c: &Catalog,
    names: &HashMap<String, String>,
) -> replies::RegistryPlugin {
    let pinned = p.provenance.as_ref().filter(|_| c.signed || c.community);
    let repo = p.source.as_ref().map(|s| s.repo.as_str()).filter(|_| c.community);
    let tier = match (pinned, repo) {
        (Some(_), Some(_)) => Tier::Repo,
        (Some(_), None) => Tier::Verified,
        _ if c.signed => Tier::Community,
        _ => Tier::Sideloaded,
    };
    let theme = p.keywords.iter().any(|k| k.eq_ignore_ascii_case("theme"));
    let mut out = replies::RegistryPlugin {
        kind: if theme { PackageKind::Theme } else { PackageKind::Plugin },
        theme_pack: None,
        reference: format!("{}@{}", p.id, v.version),
        id: p.id.clone(),
        name: p.name.clone(),
        version: v.version.to_string(),
        publisher: match repo {
            Some(repo) => format!("github.com/{}", repo.split('/').next().unwrap_or(repo)),
            None => "Catalog listing".into(),
        },
        summary: p.description.clone(),
        category: if theme { Category::Theme } else { category_words(&p.keywords) },
        tags: p.keywords.clone(),
        capabilities: v.capabilities.iter().map(|c| capability_request(c, "", &[])).collect(),
        consent: None,
        config_schema: None,
        setup: None,
        dashboard_suggestion: None,
        provenance: replies::Provenance {
            tier,
            label: match (pinned, repo) {
                (Some(_), Some(repo)) => format!("Built by github.com/{repo} (checked at install)"),
                (Some(pin), None) => {
                    format!("Verified build from github.com/{} (checked at install)", pin.repository)
                }
                _ => "Community listing (not verified)".into(),
            },
            verified: false,
            signed: false,
            signer: None,
            untrusted_signers: vec![],
            source_repo: pinned.map(|pin| format!("github.com/{}", pin.repository)),
            commit: None,
            workflow: pinned.map(|pin| pin.workflow.clone()),
            transparency_log_index: None,
            claimed_author: None,
            claimed_repo: p.repository.clone(),
            github_repo: repo.map(|repo| format!("github.com/{repo}")),
            digest: v.package_sha256.trim_start_matches("sha256:").to_owned(),
        },
        size_bytes: 0,
        updated: String::new(),
        languages: vec![],
        listing_only: true,
        github: None,
        source: None,
        stats: None,
        similar_to: vec![],
        same_id_as: None,
    };
    listing_facts(&mut out, p, names);
    out
}

/// Plugin names by id, across catalogs, to name the plugins `similar_to` points at.
fn catalog_names(catalogs: &[Catalog]) -> HashMap<String, String> {
    catalogs.iter().flat_map(|c| c.index.plugins.iter().map(|p| (p.id.clone(), p.name.clone()))).collect()
}

/// What a catalog says about where a plugin comes from and how it's doing, for its card and
/// sheet: `source` (repository, fork, archived), `stats` (public numbers from GitHub and release
/// dates, as of a day) and `similar_to` (plugins its name or id looks like, with their names).
fn listing_facts(out: &mut replies::RegistryPlugin, p: &runewatt_pkg::IndexPlugin, names: &HashMap<String, String>) {
    out.source = p.source.as_ref().map(Into::into);
    out.stats = p.stats.clone();
    out.similar_to = p
        .similar_to
        .iter()
        .map(|id| replies::SimilarPlugin { id: id.clone(), name: names.get(id).cloned().unwrap_or_else(|| id.clone()) })
        .collect();
}

/// Who is asking a plugin-management question.
pub struct Caller {
    pub scopes: Arc<runewatt_api::scope::ScopeSet>,
    pub is_admin: bool,
}

impl Caller {
    pub fn admin() -> Self {
        Caller { scopes: Arc::new(runewatt_api::scope::ScopeSet::admin()), is_admin: true }
    }

    /// A non-admin may approve a capability only if its own token already holds the matching
    /// power: `entities:read:G` needs `states:read:G`, `services:call:D[.s]` the same
    /// `services:call`, `events:*` the same `events:*`. `network:http` and sensitive entity
    /// domains (locks, alarms, covers, …) need admin. (v0.3 review M3)
    pub fn authorize(&self, m: &Manifest, grants: &[String]) -> Result<(), WsError> {
        use runewatt_api::scope::{Glob, Scope, ScopeSet};
        if self.is_admin {
            return Ok(());
        }
        let denied = |what: String| {
            WsError::new("unauthorized", format!("{what} needs admin, or a token whose own scopes cover it"))
        };
        let sensitive = m.sensitive_entity_domains();
        if !sensitive.is_empty() {
            return Err(denied(format!("a plugin that creates {} entities", sensitive.join(", "))));
        }
        for g in grants {
            let cap: Capability = g.parse().map_err(|_| denied(format!("granting {g}")))?;
            let need = match &cap {
                Capability::EntitiesRead(p) => Glob::parse(p).ok().map(Scope::StatesRead),
                Capability::ServicesCall { domain, service } => {
                    Some(Scope::ServicesCall { domain: domain.clone(), service: service.clone() })
                }
                Capability::EventsSubscribe(p) => Glob::parse(p).ok().map(Scope::EventsSubscribe),
                Capability::EventsFire(p) => Glob::parse(p).ok().map(Scope::EventsFire),
                // Network, LAN, Bluetooth and serial access have no token scope equivalent:
                // admin only.
                Capability::NetworkHttp
                | Capability::Lan(_)
                | Capability::Ble(_)
                | Capability::Serial(_)
                | Capability::BackupsStore => None,
            };
            let covered = need.is_some_and(|n| self.scopes.covers_all(&ScopeSet::new(vec![n])).is_ok());
            if !covered {
                return Err(denied(format!("granting {g}")));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
use runewatt_pkg::config_schema::holds_password;
pub use runewatt_pkg::config_schema::secret_fields;
use runewatt_pkg::config_schema::{entry_secrets, keep_entry_secrets, redact_entries};

/// Replace secret values with nothing; report which secrets are set. In a list of objects
/// only each entry's secret fields go, and the report has one `{field: set}` per entry.
pub fn redact_config(mut config: Value, m: &Manifest) -> (Value, Value) {
    let mut set = Map::new();
    let props = m.config_schema.as_ref().and_then(|s| s.get("properties"));
    if let Some(obj) = config.as_object_mut() {
        for k in &secret_fields(m) {
            if let Some(fields) = props.and_then(|p| p.get(k)).and_then(entry_secrets)
                && let Some(list) = obj.get_mut(k).filter(|v| v.is_array())
            {
                set.insert(k.clone(), redact_entries(list, &fields));
                continue;
            }
            let present = obj.remove(k).is_some_and(|v| !v.is_null() && v != json!(""));
            set.insert(k.clone(), json!(present));
        }
    }
    (config, Value::Object(set))
}

/// What a caller may see of an installed-plugin record: plugin managers get the (masked)
/// config, `plugins:read` alone gets none.
pub fn view_for(scopes: &runewatt_api::scope::ScopeSet, mut v: Value) -> Value {
    if !scopes.satisfies(Need::PluginsManage)
        && let Some(o) = v.as_object_mut()
    {
        o.remove("config");
        o.remove("config_secrets");
        o.insert("config_hidden".into(), json!(true));
    }
    v
}

/// The bridge's independent copy of what a plugin was granted (review L11).
pub fn bridge_policy(m: &Manifest, approved: &[String], host: &HostPolicy) -> PluginPolicy {
    bridge_policy_with_config(m, approved, host, &json!({}))
}

pub fn bridge_policy_with_config(m: &Manifest, approved: &[String], host: &HostPolicy, config: &Value) -> PluginPolicy {
    let g = runewatt_plugin_host::Grants::from_manifest(m, approved, host);
    let settings = runewatt_pkg::config_schema::with_defaults(m.config_schema.as_ref(), config);
    PluginPolicy {
        net: NetPolicy {
            allow: runewatt_pkg::manifest::resolve_network_allow(&g.network_allow, &settings),
            allow_insecure_http: g.allow_insecure_http,
        },
        entity_domains: g.entity_domains.clone(),
        lan: device_merge::LanReach::of(&g.capabilities, &settings),
        read: g
            .capabilities
            .iter()
            .filter_map(|c| match c {
                Capability::EntitiesRead(p) => Some(p.clone()),
                _ => None,
            })
            .collect(),
        discovery: g
            .lan()
            .contains(&runewatt_pkg::lan::LanCapability::DiscoverHosts)
            .then(|| m.discovery.clone().filter(|d| !d.is_empty() && d.validate().is_ok()).map(Arc::new))
            .flatten(),
        grants: Some(Arc::new(g)),
    }
}

/// Drop GitHub downloads nobody installed within an hour.
fn prune_downloads(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(3600));
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Created 0600, under a name of its own: it isn't readable by others for a moment before a
    // chmod, and two saves don't share a temp file (v0.4 review).
    runewatt_core::storage::write_atomic(path, bytes)
}

/// `LocalFetcher` lives in runewatt-pkg; give it a name that doesn't need the trait in scope.
trait FetchExt {
    fn fetch_source(&self, s: &runewatt_pkg::Source) -> runewatt_pkg::Result<Vec<u8>>;
}
impl FetchExt for LocalFetcher {
    fn fetch_source(&self, s: &runewatt_pkg::Source) -> runewatt_pkg::Result<Vec<u8>> {
        runewatt_pkg::Fetcher::fetch(self, s)
    }
}

// ----------------------------------------------------------------- WebSocket API

/// `runewatt/plugins/*` (admin only).
pub struct PluginsExt(pub Arc<PluginSystem>);

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// The `language` a command's plugin text is shown in (the server's when it's left out).
fn language_param() -> Value {
    json!({"type": "string", "description": "BCP 47 language for plugin names, descriptions, settings and consent text"})
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

const INSPECT_SUMMARY: &str = "Look closer at a host the last network scan listed: which common ports accept a connection, what a web server on them says (status, server, page title, whether it wants a login) and what line-based services greet with";
const PROBE_SUMMARY: &str =
    "Send one request to a host the last network scan listed and return its answer, to try a device's protocol out";

fn probe_schema() -> Value {
    obj(
        json!({
            "address": {"type": "string", "description": "IPv4 address of a host the last network scan listed"},
            "kind": {"type": "string", "enum": ["http", "tcp", "udp"], "description": "default http"},
            "port": {"type": "integer", "description": "default 80 (443 with tls) for http; required for tcp and udp"},
            "method": {"type": "string", "description": "http: GET, POST, PUT, …"},
            "path": {"type": "string", "description": "http: starts with /"},
            "headers": {"type": "object", "additionalProperties": {"type": "string"}, "description": "http: at most 32"},
            "body": {"type": "string", "description": "http: the request body"},
            "tls": {"type": "boolean", "description": "http: https (self-signed certificates accepted)"},
            "send": {"type": "string", "description": "tcp/udp: what to send, text with \\r \\n \\t escapes, or hex digits when hex is true"},
            "hex": {"type": "boolean", "description": "tcp/udp: send is hex digits"},
            "wait_ms": {"type": "integer", "description": "how long to wait for an answer, at most 8000"}
        }),
        &["address"],
    )
}

/// A [`WsError`] as a REST answer.
fn rest_error(e: WsError) -> axum::response::Response {
    use axum::http::StatusCode;
    let status = match e.code {
        "not_found" => StatusCode::NOT_FOUND,
        "invalid_format" => StatusCode::BAD_REQUEST,
        "probe_failed" => StatusCode::BAD_GATEWAY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    runewatt_api::rest::message(status, e.message)
}

/// Where a plugin's browser sign-in comes back (`setup.oauth`): no sign-in of Runewatt's own is
/// needed, because only the browser that started the sign-in has its one-time state.
fn oauth_callback_route(sys: &Arc<PluginSystem>) -> RouteSpec {
    let sys = sys.clone();
    RouteSpec::get(
        setup::OAUTH_CALLBACK,
        "plugin_oauth_callback",
        "plugins",
        Need::Public,
        "Where a plugin's browser sign-in comes back: hands the address to the plugin that started it, once, then returns to its settings",
        move || {
            let sys = sys.clone();
            axum::routing::get(move |axum::extract::RawQuery(query): axum::extract::RawQuery| {
                let sys = sys.clone();
                async move {
                    use axum::response::{Html, IntoResponse, Redirect};
                    let query = query.unwrap_or_default();
                    let none = || {
                        let message = "This address only works when a sign-in sends you back here.";
                        (axum::http::StatusCode::BAD_REQUEST, Html(setup::oauth_failure_page(None, message)))
                            .into_response()
                    };
                    if query.len() > 8192 {
                        return none();
                    }
                    match sys.oauth_callback(&query).await {
                        setup::OAuthOutcome::Done { plugin } => {
                            let to: String = url::form_urlencoded::byte_serialize(plugin.as_bytes()).collect();
                            Redirect::to(&format!("/plugins?plugin={to}")).into_response()
                        }
                        setup::OAuthOutcome::Failed { plugin, message } => (
                            axum::http::StatusCode::BAD_REQUEST,
                            Html(setup::oauth_failure_page(plugin.as_deref(), &message)),
                        )
                            .into_response(),
                    }
                }
            })
        },
    )
    .query("state", true, "The sign-in's one-time state", json!({"type": "string"}))
    .not_for_agents()
}

/// The network list and device inspector over REST, so MCP agents can help work a device out.
fn network_routes(sys: &Arc<PluginSystem>) -> Vec<RouteSpec> {
    use axum::response::IntoResponse;
    let any = || json!({"type": "object", "additionalProperties": true});
    let (s1, s2, s3, s4) = (sys.clone(), sys.clone(), sys.clone(), sys.clone());
    vec![
        RouteSpec::get("/api/runewatt/network", "list_network_hosts", "network", Need::PluginsManage, "Every host the last network scan found: address, maker, name, model, kind, mDNS and UPnP services (with TXT records) and the plugins for it", move || {
            let s = s1.clone();
            axum::routing::get(move |runewatt_api::Authed(_): runewatt_api::Authed| {
                let s = s.clone();
                async move { axum::Json(s.network_view()).into_response() }
            })
        })
        .response(any()),
        RouteSpec::post("/api/runewatt/network/scan", "scan_network", "network", Need::PluginsManage, "Scan the network now (about ten seconds) and return every host on it", move || {
            let s = s2.clone();
            axum::routing::post(move |runewatt_api::Authed(_): runewatt_api::Authed| {
                let s = s.clone();
                async move { axum::Json(s.scan_network().await).into_response() }
            })
        })
        .response(any()),
        RouteSpec::post("/api/runewatt/network/inspect", "inspect_network_host", "network", Need::PluginsManage, INSPECT_SUMMARY, move || {
            let s = s3.clone();
            axum::routing::post(move |runewatt_api::Authed(_): runewatt_api::Authed, axum::Json(b): axum::Json<Value>| {
                let s = s.clone();
                async move {
                    let Some(address) = b["address"].as_str() else {
                        return rest_error(WsError::invalid("address is required"));
                    };
                    match s.inspect_device(address).await {
                        Ok(v) => axum::Json(v).into_response(),
                        Err(e) => rest_error(e),
                    }
                }
            })
        })
        .body(obj(json!({"address": {"type": "string"}}), &["address"]))
        .response(any()),
        RouteSpec::post("/api/runewatt/network/probe", "probe_network_host", "network", Need::PluginsManage, PROBE_SUMMARY, move || {
            let s = s4.clone();
            axum::routing::post(move |runewatt_api::Authed(_): runewatt_api::Authed, axum::Json(b): axum::Json<Value>| {
                let s = s.clone();
                async move {
                    let Some(address) = b["address"].as_str() else {
                        return rest_error(WsError::invalid("address is required"));
                    };
                    match s.probe_device(address, &b).await {
                        Ok(v) => axum::Json(v).into_response(),
                        Err(e) => rest_error(e),
                    }
                }
            })
        })
        .describe("Only hosts the last scan listed, never this machine; at most 16 KB out and 64 KB back. http answers {status, headers, body}; tcp and udp answer what came back as text or hex. Each probe is written to the audit log.")
        .body(probe_schema())
        .response(any()),
    ]
}

/// `GET /api/runewatt/plugins` — installed plugins over REST (for scripts and MCP agents).
pub fn plugin_routes(sys: Arc<PluginSystem>) -> Vec<RouteSpec> {
    let mut routes = network_routes(&sys);
    routes.extend(media_relay::routes(&sys));
    routes.extend(tesla_key::routes(&sys));
    routes.push(oauth_callback_route(&sys));
    routes.extend([RouteSpec::get(
        "/api/runewatt/plugins",
        "list_plugins",
        "plugins",
        Need::PluginsRead,
        "Installed plugins with status, grants and resource use",
        move || {
            let sys = sys.clone();
            axum::routing::get(move |runewatt_api::Authed(p): runewatt_api::Authed| {
                let sys = sys.clone();
                async move {
                    use axum::response::IntoResponse;
                    match sys.list() {
                        Ok(v) => {
                            axum::Json(Value::from(v.into_iter().map(|x| view_for(&p.scopes, x)).collect::<Vec<_>>()))
                                .into_response()
                        }
                        Err(e) => runewatt_api::rest::message(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.message),
                    }
                }
            })
        },
    )
    .response(json!({"type": "array", "items": {"type": "object", "additionalProperties": true}}))]);
    routes
}

impl WsExtension for PluginsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let id = json!({"plugin_id": {"type": "string"}});
        let pref = json!({"ref": {"type": "string", "description": "catalog id, index entry or file path"}, "language": language_param()});
        vec![
            WsCommandSpec::new("runewatt/plugins/logs", Need::Admin, "Recent plugin output (may contain sensitive information)"),
            WsCommandSpec::new("runewatt/plugins/list", Need::PluginsRead, "Installed plugins with status, grants and resource use, and `update` {ref, version, held, needs_ok, reason?, changes?} when Runewatt's own catalogs have a newer release")
                .params(obj(json!({"language": language_param()}), &[])),
            WsCommandSpec::new("runewatt/plugins/setup_status", Need::Admin, "Current connection status from the plugin's declared setup entity")
                .params(obj(id.clone(), &["plugin_id"])),
            WsCommandSpec::new("runewatt/plugins/setup_action", Need::Admin, "Run a declared setup action on the installed plugin; never changes grants. For the plugin's browser sign-in (setup.oauth.start), `origin` is the browser's own address, so the sign-in comes back to Runewatt")
                .params(obj(json!({"plugin_id":{"type":"string"},"service":{"type":"string"},"origin":{"type":"string"}}), &["plugin_id", "service"])),
            WsCommandSpec::new("runewatt/plugins/search", Need::PluginsRead, "Search the plugin catalogs")
                .params(obj(json!({"query": {"type": "string"}, "language": language_param()}), &[])),
            WsCommandSpec::new("runewatt/plugins/inspect", Need::PluginsRead, "Manifest, trust tier and provenance of a package").params(obj(pref.clone(), &["ref"])),
            WsCommandSpec::new("runewatt/plugins/plan", Need::PluginsRead, "What installing a package would change (consent diff)").params(obj(pref.clone(), &["ref"])),
            WsCommandSpec::new("runewatt/plugins/catalog_status", Need::PluginsRead, "Network catalog freshness"),
            WsCommandSpec::new("runewatt/plugins/discovered", Need::PluginsManage, "Devices heard on the network or plugged in that catalog plugins are for, from the last scan"),
            WsCommandSpec::new("runewatt/plugins/discover", Need::PluginsManage, "Listen for such devices now, and ask every host around whether it runs Tasmota (several seconds; at most once a minute), and return what was found"),
            WsCommandSpec::new("runewatt/plugins/setup_device", Need::PluginsManage, "Point a device the last scan found at the built-in MQTT broker (Tasmota, over its web API); returns what was found")
                .params(obj(json!({"address": {"type": "string"}, "web_password": {"type": "string"}}), &["address"])),
            WsCommandSpec::new("runewatt/plugins/network", Need::PluginsManage, "Every host on the network from the last network scan: address, MAC address and maker, names, a guess at what it is, what it advertises over mDNS and SSDP, the plugins found for it and its web page"),
            WsCommandSpec::new("runewatt/plugins/scan_network", Need::PluginsManage, "Scan the network now (about ten seconds) and return every host on it"),
            WsCommandSpec::new("runewatt/plugins/inspect_device", Need::PluginsManage, INSPECT_SUMMARY)
                .params(obj(json!({"address": {"type": "string"}}), &["address"])),
            WsCommandSpec::new("runewatt/plugins/probe_device", Need::PluginsManage, PROBE_SUMMARY).params(probe_schema()),
            WsCommandSpec::new("runewatt/plugins/worker", Need::PluginsRead, "The separate plugin process: whether it's on, its lockdown, memory and restarts"),
            WsCommandSpec::new("runewatt/plugins/refresh_catalog", Need::PluginsManage, "Refresh the network catalog now"),
            WsCommandSpec::new("runewatt/plugins/install", Need::PluginsManage, "Install or upgrade a plugin with the approved grants (non-admins may approve only capabilities their own scopes cover)")
                .params(obj(json!({
                    "ref": {"type": "string"}, "grants": {"type": "array", "items": {"type": "string"}},
                    "accept_changes": {"type": "boolean"}, "expected_sha256": {"type": "string"}, "language": language_param()}), &["ref"])),
            WsCommandSpec::new("runewatt/plugins/from_github", Need::Admin, "Look up a GitHub repository's release (owner/repo or a release link) and check its build attestation; returns the package with a ref for plan and install")
                .params(obj(json!({"source": {"type": "string"}, "language": language_param()}), &["source"])),
            WsCommandSpec::new("runewatt/plugins/github_account", Need::Admin, "Who Runewatt is signed in to GitHub as, for installing from private repositories (never the token)"),
            WsCommandSpec::new("runewatt/plugins/github_set_token", Need::Admin, "Sign in to GitHub with a token that can read the repositories' contents; checked with GitHub before it's kept")
                .params(obj(json!({"token": {"type": "string"}}), &["token"])),
            WsCommandSpec::new("runewatt/plugins/github_sign_out", Need::Admin, "Forget the GitHub sign-in"),
            WsCommandSpec::new("runewatt/plugins/registry_accounts", Need::Admin, "Saved registry usernames; never tokens"),
            WsCommandSpec::new("runewatt/plugins/registry_set_credentials", Need::Admin, "Save credentials for a private plugin registry")
                .params(obj(json!({"registry": {"type": "string"}, "username": {"type": "string"}, "token": {"type": "string"}}), &["registry", "username", "token"])),
            WsCommandSpec::new("runewatt/plugins/registry_remove_credentials", Need::Admin, "Forget a registry's credentials")
                .params(obj(json!({"registry": {"type": "string"}}), &["registry"])),
            WsCommandSpec::new("runewatt/plugins/github_updates", Need::Admin, "Plugins installed from GitHub whose repository has a newer release: {plugin id: {repo, installed, latest}}, asked of GitHub at most hourly"),
            WsCommandSpec::new("runewatt/plugins/uninstall", Need::PluginsManage, "Remove a plugin").params(obj(id.clone(), &["plugin_id"])),
            WsCommandSpec::new("runewatt/plugins/set_enabled", Need::PluginsManage, "Start or stop a plugin")
                .params(obj(json!({"plugin_id": {"type": "string"}, "enabled": {"type": "boolean"}}), &["plugin_id", "enabled"])),
            WsCommandSpec::new("runewatt/plugins/set_grants", Need::PluginsManage, "Change a plugin's approved capabilities (non-admins: only capabilities their own scopes cover)")
                .params(obj(json!({"plugin_id": {"type": "string"}, "grants": {"type": "array", "items": {"type": "string"}}}), &["plugin_id", "grants"])),
            WsCommandSpec::new("runewatt/plugins/set_config", Need::Admin, "Change a plugin's configuration (validated against its schema; admin only: config can point a plugin at other hosts)")
                .params(obj(json!({"plugin_id": {"type": "string"}, "config": {"type": "object"}}), &["plugin_id", "config"])),
            WsCommandSpec::new("runewatt/plugins/subscribe", Need::PluginsRead, "Live plugin status and resource-use events").subscription(),
            WsCommandSpec::new("runewatt/plugins/attention", Need::PluginsRead, "How many enabled plugins wait for setup and how many stopped working: {plugins: {setup, broken, updates: [{id, version}] held for the owner's OK}}, now and whenever it changes").subscription(),
            WsCommandSpec::new("frontend/get_translations", Need::Authenticated, "HA frontend translations: plugin entity names, services and titles, and common states (docs/localization.md)")
                .params(obj(json!({
                    "language": {"type": "string"}, "category": {"type": "string"},
                    "integration": {"description": "a component or a list of them"}, "config_flow": {"type": "boolean"}}), &["category"])),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty == "frontend/get_translations" {
            let sys = self.0.clone();
            return Some(async move { Ok(sys.ha_translations(&req.msg, &req.scopes)) }.boxed());
        }
        let op = ty.strip_prefix("runewatt/plugins/")?.to_owned();
        if !matches!(
            op.as_str(),
            "list"
                | "search"
                | "inspect"
                | "plan"
                | "from_github"
                | "github_account"
                | "github_set_token"
                | "github_sign_out"
                | "registry_accounts"
                | "registry_set_credentials"
                | "registry_remove_credentials"
                | "github_updates"
                | "install"
                | "uninstall"
                | "set_enabled"
                | "set_grants"
                | "set_config"
                | "setup_status"
                | "setup_action"
                | "catalog_status"
                | "discovered"
                | "discover"
                | "setup_device"
                | "network"
                | "scan_network"
                | "inspect_device"
                | "probe_device"
                | "worker"
                | "logs"
                | "refresh_catalog"
        ) {
            return None;
        }
        let sys = self.0.clone();
        let lang = req
            .str("language")
            .and_then(runewatt_pkg::i18n::normalize_language)
            .unwrap_or_else(|| sys.bridge.language());
        Some(
            VIEWER_LANGUAGE
                .scope(lang, async move {
                    // Access was checked against the declared scope (commands()) before dispatch.
                    let plugin_id = || {
                        let id = req.str("plugin_id").ok_or_else(|| WsError::invalid("plugin_id is required"))?;
                        sys.entry(id).map(|entry| entry.id)
                    };
                    let caller = Caller { scopes: req.scopes.clone(), is_admin: req.is_admin };
                    // Config (even with secrets masked) is for plugin managers, not plugins:read.
                    let view = |v: Value| view_for(&req.scopes, v);
                    match op.as_str() {
                        "logs" => {
                            let id = plugin_id()?;
                            sys.installed(&id)?;
                            Ok(sys.bridge.logs(&id))
                        }
                        "list" => sys.list().map(|l| Value::from(l.into_iter().map(view).collect::<Vec<_>>())),
                        "search" => Ok(Value::from(sys.search(req.str("query").unwrap_or("")).await)),
                        "inspect" => {
                            sys.inspect(req.str("ref").ok_or_else(|| WsError::invalid("ref is required"))?).await
                        }
                        "plan" => sys.plan(req.str("ref").ok_or_else(|| WsError::invalid("ref is required"))?).await,
                        "from_github" => {
                            sys.from_github(req.str("source").ok_or_else(|| WsError::invalid("source is required"))?)
                                .await
                        }
                        "github_account" => Ok(sys.github_account()),
                        "github_updates" => Ok(sys.github_updates().await),
                        "github_set_token" => {
                            sys.github_set_token(req.str("token").ok_or_else(|| WsError::invalid("token is required"))?)
                                .await
                        }
                        "github_sign_out" => sys.github_sign_out(),
                        "registry_accounts" => registry::list(&sys.dir),
                        "registry_set_credentials" | "registry_remove_credentials" => {
                            let host = req.str("registry").ok_or_else(|| WsError::invalid("registry is required"))?;
                            let credential = if op == "registry_set_credentials" {
                                Some(registry::Credential {
                                    username: req
                                        .str("username")
                                        .ok_or_else(|| WsError::invalid("username is required"))?
                                        .to_owned(),
                                    token: req
                                        .str("token")
                                        .ok_or_else(|| WsError::invalid("token is required"))?
                                        .to_owned(),
                                })
                            } else {
                                None
                            };
                            let _guard = sys.ops.lock().await;
                            registry::save(&sys.dir, host, credential)
                        }
                        "catalog_status" => Ok(sys.catalog_status()),
                        "discovered" => Ok(sys.discovered()),
                        "discover" => {
                            sys.discover(true).await;
                            Ok(sys.discovered())
                        }
                        "setup_device" => {
                            let address = req.str("address").ok_or_else(|| WsError::invalid("address is required"))?;
                            sys.setup_device(address, req.str("web_password")).await
                        }
                        "network" => Ok(sys.network_view()),
                        "scan_network" => Ok(sys.scan_network().await),
                        "inspect_device" => {
                            let address = req.str("address").ok_or_else(|| WsError::invalid("address is required"))?;
                            sys.inspect_device(address).await
                        }
                        "probe_device" => {
                            let address = req.str("address").ok_or_else(|| WsError::invalid("address is required"))?;
                            sys.probe_device(address, &req.msg).await
                        }
                        "worker" => Ok(sys.worker_status()),
                        "refresh_catalog" => sys.refresh_catalog().await,
                        "install" => {
                            let r = req.str("ref").ok_or_else(|| WsError::invalid("ref is required"))?.to_owned();
                            let accept = req.msg.get("accept_changes").and_then(Value::as_bool).unwrap_or(false);
                            let expected = req.str("expected_sha256").map(str::to_owned);
                            sys.install_as(&caller, &r, &strings(req.msg.get("grants")), accept, expected.as_deref())
                                .await
                        }
                        "set_config" => {
                            let config =
                                req.msg.get("config").cloned().ok_or_else(|| WsError::invalid("config is required"))?;
                            sys.set_config(&plugin_id()?, config).await
                        }
                        "setup_status" => sys.setup_status(&plugin_id()?),
                        "setup_action" => {
                            let service = req.str("service").ok_or_else(|| WsError::invalid("service is required"))?;
                            sys.setup_action(&plugin_id()?, service, req.str("origin"), req.context()).await
                        }
                        "uninstall" => sys.uninstall(&plugin_id()?).await.map(|()| Value::Null),
                        "set_enabled" => {
                            let enabled = req
                                .msg
                                .get("enabled")
                                .and_then(Value::as_bool)
                                .ok_or_else(|| WsError::invalid("enabled is required"))?;
                            sys.set_enabled(&plugin_id()?, enabled).await
                        }
                        "set_grants" => {
                            sys.set_grants_as(&caller, &plugin_id()?, &strings(req.msg.get("grants"))).await
                        }
                        _ => unreachable!(),
                    }
                })
                .boxed(),
        )
    }

    fn subscribe(&self, ty: &str, req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        let _ = req; // scope (plugins:read) checked by the dispatcher
        let sys = self.0.clone();
        if ty == "runewatt/plugins/attention" {
            return Some(Ok(Box::new(move |sink: EventSink| {
                let mut rx = sys.attention_tx.subscribe();
                tokio::spawn(async move {
                    // The count now, then each change (the stats tick recomputes it while anyone listens).
                    if !sink(reply(sys.attention())) {
                        return;
                    }
                    drop(sys);
                    while rx.changed().await.is_ok() {
                        let v = rx.borrow_and_update().clone();
                        if !sink(v) {
                            break;
                        }
                    }
                })
            })));
        }
        if ty != "runewatt/plugins/subscribe" {
            return None;
        }
        Some(Ok(Box::new(move |sink: EventSink| {
            let mut rx = sys.stats_tx.subscribe();
            tokio::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            if !sink(ev) {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            })
        })))
    }
}

// ----------------------------------------------------------------- offline CLI helpers

/// Install a `.rwp` file directly (CLI). Takes effect on the next server start.
///
/// Upgrades go through the same consent check as the UI (review M3): with `Grants::Keep`
/// the previous approvals carry over and any widening is refused; with explicit grants
/// (`--grant`, `--grant-all`) a widening upgrade still needs `accept_changes`
/// (`--accept-changes`), after the diff was shown.
pub fn cli_install(
    config_dir: &Path,
    file: &Path,
    grants: Grants,
    allow_unsigned: bool,
    config: Option<Value>,
) -> Result<LockEntry> {
    cli_install_with(config_dir, file, grants, allow_unsigned, config, false)
}

pub fn cli_install_with(
    config_dir: &Path,
    file: &Path,
    grants: Grants,
    allow_unsigned: bool,
    config: Option<Value>,
    accept_changes: bool,
) -> Result<LockEntry> {
    let dir = plugins_dir(config_dir);
    for d in [dir.clone(), trust_dir(&dir), dir.join("config")] {
        private_dir(&d)?;
    }
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let trust = TrustStore::load_dir(trust_dir(&dir))?;
    let policy = if allow_unsigned { VerifyPolicy::AllowUnsigned } else { VerifyPolicy::RequireTrusted };
    let inst = Installer::new(&dir, &trust, policy, supported_api(true));
    let mut plan = inst.plan(bytes, Some(runewatt_pkg::Source::File { path: file.display().to_string() }), None)?;
    if let (Some(existing), Some(diff)) = (&plan.existing, &mut plan.consent_diff) {
        let official: BTreeSet<String> = official::publisher_key_id().into_iter().collect();
        diff.signer_changed = signer_change(&official, &existing.signed_by, &plan.verification.trusted_signers, false);
    }
    let approval = match grants {
        Grants::All => Approval::Grants(plan.manifest.capabilities.iter().map(|c| c.capability.clone()).collect()),
        Grants::Some(v) => Approval::Grants(v),
        Grants::Keep if plan.existing.is_some() => Approval::KeepExisting,
        Grants::Keep => Approval::Grants(vec![]),
    };
    if let (Approval::Grants(_), Some(d)) = (&approval, &plan.consent_diff)
        && d.needs_consent()
        && !accept_changes
    {
        anyhow::bail!(
            "{} {} asks for more than you approved:\n  - {}\nRe-run with --accept-changes to approve.",
            plan.manifest.id,
            plan.manifest.version,
            d.summary().join("\n  - ")
        );
    }
    let allow_downgrade = matches!(plan.kind, PlanKind::Downgrade { .. }) && accept_changes;
    let entry = inst.commit(plan, CommitOptions { approval, allow_downgrade })?;
    if let Some(cfg) = config {
        write_private(
            &dir.join("config").join(format!("{}.json", entry.state_id()?)),
            &serde_json::to_vec_pretty(&cfg)?,
        )?;
    }
    Ok(entry)
}

pub enum Grants {
    /// Approve everything the manifest requests.
    All,
    /// Approve exactly these.
    Some(Vec<String>),
    /// Keep what was approved for the installed version; refuse if the new one asks for more.
    Keep,
}

pub fn cli_list(config_dir: &Path) -> Result<Vec<LockEntry>> {
    let dir = plugins_dir(config_dir);
    let trust = TrustStore::default();
    let inst = Installer::new(&dir, &trust, VerifyPolicy::RequireTrusted, supported_api(true));
    Ok(inst.lockfile()?.plugins.into_values().collect())
}

pub fn cli_remove(config_dir: &Path, id: &str) -> Result<LockEntry> {
    let dir = plugins_dir(config_dir);
    let trust = TrustStore::default();
    let inst = Installer::new(&dir, &trust, VerifyPolicy::RequireTrusted, supported_api(true));
    Ok(inst.uninstall(id)?)
}

/// Trust a publisher key (`*.pub.json` from `rwp keygen`).
///
/// The file name is derived from the public key, never taken from the file (review L6), and
/// a key whose scopes would let it vouch for every plugin needs `allow_wildcard`.
pub fn cli_trust_add(config_dir: &Path, key_file: &Path) -> Result<runewatt_pkg::TrustedKey> {
    cli_trust_add_with(config_dir, key_file, false)
}

pub fn cli_trust_add_with(
    config_dir: &Path,
    key_file: &Path,
    allow_wildcard: bool,
) -> Result<runewatt_pkg::TrustedKey> {
    let key: runewatt_pkg::TrustedKey =
        serde_json::from_slice(&std::fs::read(key_file)?).context("not a trusted-key file")?;
    let dir = trust_dir(&plugins_dir(config_dir));
    private_dir(&dir)?;
    // Validates that key_id is derived from the public key (so it is safe as a file name),
    // checks name/scopes, and refuses wildcard scopes unless asked (review L6).
    TrustStore::write_key(&dir, &key, allow_wildcard).map_err(|e| match e {
        runewatt_pkg::Error::Untrusted(m) => {
            anyhow::anyhow!("{m}. Re-run with --allow-wildcard-scope if you really mean that.")
        }
        e => e.into(),
    })?;
    Ok(key)
}

/// Trust a key to sign catalogs. Only `index:<name>` scopes are accepted here, so a catalog
/// key can never vouch for plugin packages (and vice versa: publisher keys live elsewhere).
pub fn cli_trust_add_index(config_dir: &Path, key_file: &Path) -> Result<runewatt_pkg::TrustedKey> {
    let key: runewatt_pkg::TrustedKey =
        serde_json::from_slice(&std::fs::read(key_file)?).context("not a trusted-key file")?;
    if key.scopes.iter().any(|s| !s.starts_with("index:") || s.len() <= "index:".len()) {
        anyhow::bail!("catalog keys must only have `index:<name>` scopes, got {:?}", key.scopes);
    }
    let dir = index_trust_dir(&plugins_dir(config_dir));
    private_dir(&dir)?;
    TrustStore::write_key(&dir, &key, false)?;
    Ok(key)
}

pub fn cli_trust_list(config_dir: &Path) -> Result<Vec<runewatt_pkg::TrustedKey>> {
    Ok(TrustStore::load_dir(trust_dir(&plugins_dir(config_dir)))?.keys)
}

#[cfg(test)]
mod secret_tests {
    use super::*;

    #[test]
    fn bridge_network_policy_resolves_only_the_configured_server() {
        let m = Manifest::from_slice(include_bytes!("../../../../plugins/ntfy/pkg/runewatt-plugin.json")).unwrap();
        let grants = ["network:http".into()];
        let host = HostPolicy::default();
        assert_eq!(bridge_policy(&m, &grants, &host).net.allow, ["ntfy.sh"]);
        let config = json!({"server":"https://notify.example.com:8443"});
        assert_eq!(bridge_policy_with_config(&m, &grants, &host, &config).net.allow, ["notify.example.com"]);
        assert!(bridge_policy_with_config(&m, &[], &host, &config).net.allow.is_empty());
        assert!(
            bridge_policy_with_config(&m, &grants, &host, &json!({"server":"https://*.example.com"}))
                .net
                .allow
                .is_empty()
        );
    }

    /// `runewatt:scan` reads a plugin's own installed patterns, and only with `lan:discover:hosts`.
    #[test]
    fn scan_matches_use_the_plugins_own_patterns_only_when_granted() {
        let m = manifest("samsung-tv");
        let host = HostPolicy::default();
        let all: Vec<String> = m.capabilities.iter().map(|c| c.capability.clone()).collect();
        assert!(all.iter().any(|c| c == "lan:discover:hosts"));
        let d = bridge_policy(&m, &all, &host).discovery.expect("granted");
        assert_eq!(Some(&*d), m.discovery.as_ref());
        let without: Vec<String> = all.iter().filter(|c| *c != "lan:discover:hosts").cloned().collect();
        assert!(bridge_policy(&m, &without, &host).discovery.is_none());
        // On the consent sheet it is a grant with no argument.
        let r = capability_request("lan:discover:hosts", "Finds TVs", &[]);
        assert_eq!(r.id, "lan:discover:hosts");
        assert!(r.scope.is_empty());
    }

    fn manifest(dir: &str) -> Manifest {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins").join(dir).join("pkg/runewatt-plugin.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Lists of keys are write-only like one key: ESPHome's per-device keys and the bindkeys
    /// (v0.4 review).
    #[test]
    fn keys_in_lists_are_never_shown() {
        let secrets = secret_fields(&manifest("esphome"));
        for k in ["encryption_keys", "encryption_key", "bindkeys", "password"] {
            assert!(secrets.contains(&k.to_owned()), "{k}: {secrets:?}");
        }
        assert!(!secrets.contains(&"hosts".to_owned()));
        let config = json!({
            "hosts": ["192.168.1.40"],
            "encryption_keys": ["ratgdov25i-1a2b3c=px7tsbK3C7bpXHr2OevEV2ZMg/FrNBw2+O2pNPbedtA="],
            "encryption_key": "fallback-key",
        });
        let (shown, set) = redact_config(config, &manifest("esphome"));
        assert_eq!(shown, json!({ "hosts": ["192.168.1.40"] }));
        assert_eq!((&set["encryption_keys"], &set["bindkeys"]), (&json!(true), &json!(false)));
        // The list of keys shows each device and hides its key.
        let config = json!({ "api_keys": [{ "device": "ratgdov25i-1a2b3c", "key": "px7tsbK3C7bpXHr2OevEV2ZMg/FrNBw2+O2pNPbedtA=" }] });
        let (shown, set) = redact_config(config, &manifest("esphome"));
        assert_eq!(shown, json!({ "api_keys": [{ "device": "ratgdov25i-1a2b3c" }] }));
        assert_eq!(set["api_keys"], json!([{ "key": true }]));
        for dir in ["bthome", "ble-sensors"] {
            assert!(secret_fields(&manifest(dir)).contains(&"keys".to_owned()), "{dir}");
        }
        let nested = json!({ "type": "array", "items": { "type": "object", "properties": { "pin": { "type": "string", "format": "password" } } } });
        assert!(holds_password(&nested));
    }

    /// What `runewatt/plugins/list` sends for a packed plugin: its settings in the order the
    /// manifest declares them (the form follows it), each with a title.
    #[test]
    fn listed_settings_keep_their_declared_order_and_titles() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/ecobee/pkg");
        let text = std::fs::read_to_string(dir.join("runewatt-plugin.json")).unwrap();
        // Its settings as the file has them, found by their text rather than by a JSON map.
        let mut positions: Vec<(usize, &str)> = ["poll_seconds", "refresh_token", "password", "username"]
            .into_iter()
            .map(|k| (text.find(&format!("\"{k}\": {{")).expect("ecobee's settings changed: update this test"), k))
            .collect();
        positions.sort();
        let manifest = Manifest::from_slice(text.as_bytes()).unwrap();
        // A valid, empty component: its header and one custom section.
        let wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00, 0, 6, 1, b'x', 1, 2, 3, 4];
        let files = std::collections::BTreeMap::from([(manifest.entry.clone(), wasm)]);
        let packed = Package::build(manifest, files).unwrap().to_bytes().unwrap();
        let pkg = Package::from_bytes(&packed, &Default::default()).unwrap();
        let listed = registry_plugin(&pkg, "sha256:00", 0, &Default::default(), None, false, None, String::new(), "en");
        let schema = listed.config_schema.unwrap();
        let props = schema["properties"].as_object().unwrap();
        let keys: Vec<&str> = props.keys().map(String::as_str).collect();
        assert_eq!(keys, positions.iter().map(|(_, k)| *k).collect::<Vec<_>>());
        // Each has a title in words, common-dictionary ones looked up.
        for (key, p) in props {
            let title = p["title"].as_str().unwrap_or_else(|| panic!("{key} has no title"));
            assert!(!title.is_empty() && !title.starts_with('@'), "{key}: {title:?}");
        }
        assert_eq!(props["password"]["title"], "Password");
        assert_eq!(props["poll_seconds"]["title"], "Poll every (seconds)");
    }
}

#[cfg(test)]
mod catalog_resolution_tests {
    use super::*;

    /// The copy bundled with the server is packaged apart from the online release: other
    /// `.rwp` bytes, same manifest. Its verified build stays verified while the catalog lists
    /// that manifest under the same pin; a different release or pin still withdraws it.
    #[test]
    fn bundled_copy_stays_listed_by_manifest_digest() {
        let idx = |workflow: &str, manifest: &str| {
            Index::from_slice(
                json!({"index_version":1, "name":"runewatt", "plugins":[{"id":"runewatt.hue", "name":"Hue",
                    "provenance":{"repository":"Runewatt/Runewatt", "workflow":workflow, "refs":["refs/heads/main"]},
                    "versions":[{"version":"0.7.3", "api":"0.1.0", "source":{"type":"https", "url":"https://example.com/hue.rwp"},
                        "package_sha256":"sha256:7f0c", "manifest_digest":manifest}]}]})
                .to_string()
                .as_bytes(),
            )
            .unwrap()
        };
        let entry: LockEntry = serde_json::from_value(json!({"id":"runewatt.hue", "version":"0.7.3", "api":"0.1.0",
            "manifest_digest":"sha256:0b7c", "package_sha256":"sha256:a792", "approved_capabilities":[]}))
        .unwrap();
        let prov: ProvenanceInfo = serde_json::from_value(json!({"repository":"Runewatt/Runewatt",
            "workflow":".github/workflows/docker.yml", "git_ref":"refs/heads/main", "identity":"x", "subject_digest":"sha256:0b7c"}))
        .unwrap();
        assert!(still_listed(&idx(".github/workflows/docker.yml", "sha256:0b7c"), &entry, &prov));
        assert!(!still_listed(&idx(".github/workflows/docker.yml", "sha256:ffff"), &entry, &prov));
        assert!(!still_listed(&idx(".github/workflows/other.yml", "sha256:0b7c"), &entry, &prov));
    }

    #[tokio::test]
    async fn bundled_official_rename_survives_restart_without_losing_config_or_disabled_state() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        let dir = plugins_dir(&config);
        let bundle = root.path().join("bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        let packed =
            Package::pack_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/themes/linen/pkg")).unwrap();
        let new_id = "runewatt.theme_linen";
        let old_id = "dev.runewatt.examples.theme_linen";
        let old_key = runewatt_pkg::SecretKeyFile::generate();
        let new_key = runewatt_pkg::SecretKeyFile::generate();
        let mut old_manifest = packed.manifest().clone();
        old_manifest.id = old_id.into();
        let mut old = Package::build(old_manifest, packed.files().clone()).unwrap();
        old.add_signature(old_key.sign(&old).unwrap());
        let old_trust = old_key.trusted_key("Previous release", vec![old_id.into()]);
        TrustStore::write_key(trust_dir(&dir), &old_trust, true).unwrap();
        let trust = TrustStore::load_dir(trust_dir(&dir)).unwrap();
        let installer = Installer::new(&dir, &trust, VerifyPolicy::RequireTrusted, "*".parse().unwrap());
        installer.install_bytes(&old.to_bytes().unwrap(), None, None, &[]).unwrap();
        installer.set_enabled(old_id, false).unwrap();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config").join(format!("{old_id}.json")), r#"{"marker":"keep"}"#).unwrap();
        let mut new = packed;
        new.add_signature(new_key.sign(&new).unwrap());
        let bytes = new.to_bytes().unwrap();
        std::fs::write(bundle.join("linen.rwp"), &bytes).unwrap();
        TrustStore::write_key(bundle.join("trust"), &new_key.trusted_key("This release", vec![new_id.into()]), true)
            .unwrap();
        std::fs::write(
            bundle.join("index.json"),
            json!({
                "index_version":1, "name":"runewatt", "plugins":[{"id":new_id, "name":"Linen", "versions":[{
                    "version":new.manifest().version, "api":new.manifest().api,
                    "source":{"type":"file", "path":"linen.rwp"},
                    "package_sha256":sha256_digest(&bytes), "manifest_digest":new.digest()
                }]}]
            })
            .to_string(),
        )
        .unwrap();
        for _ in 0..2 {
            let rw = Runewatt::new_in_memory();
            let (system, task) = PluginSystem::start(
                &rw,
                EntityServiceRouter::new(rw.clone()),
                &config,
                PluginOptions {
                    bundled_dir: Some(bundle.clone()),
                    discovery: false,
                    remote_index: Some(RemoteIndex { name: "test".into(), url: "https://127.0.0.1/unused".into() }),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            let entry = system.entry(new_id).unwrap();
            assert!(!entry.enabled);
            assert_eq!(entry.state_id().unwrap(), old_id);
            assert_eq!(system.list().unwrap().len(), 1);
            assert_eq!(system.config_for(new.manifest())["marker"], "keep");
            assert_eq!(system.entry(old_id).unwrap().id, new_id);
            system.shutdown().await;
            task.abort();
        }
    }

    fn catalog(name: &str, version: &str, api: &str) -> Catalog {
        let index = serde_json::from_value(json!({
            "index_version": 1, "name": name, "plugins": [{
                "id": "test.plugin", "name": "Plugin", "versions": [{
                    "version": version, "api": api, "source": {"type": "file", "path": "plugin.rwp"},
                    "package_sha256": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
                    "manifest_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                }]
            }]
        }))
        .unwrap();
        Catalog { base: None, index, signed: true, github: None, community: false }
    }

    #[tokio::test]
    async fn community_catalog_lists_only_ids_no_one_else_has_and_installs_as_releases_of_their_repository() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let root = tempfile::tempdir().unwrap();
        let rw = Runewatt::new_in_memory();
        let (system, task) = PluginSystem::start(
            &rw,
            EntityServiceRouter::new(rw.clone()),
            root.path(),
            PluginOptions { discovery: false, ..Default::default() },
        )
        .await
        .unwrap();
        let version = |id: &str| {
            json!({"version": "1.0.0", "api": "0.1.0", "source": {"type": "https", "url": format!("https://github.com/x/y/releases/download/v1/{id}.rwp")},
                   "package_sha256": format!("sha256:{}", "0".repeat(64)), "manifest_digest": format!("sha256:{}", "1".repeat(64))})
        };
        let listed = |id: &str, repo: &str, extra: Value| {
            let mut p = json!({"id": id, "name": id, "versions": [version(id)],
                "provenance": {"repository": repo, "workflow": ".github/workflows/release.yml", "refs": ["refs/tags/*"]},
                "source": {"repo": repo, "repo_id": 7}});
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            p
        };
        let index = |name: &str, plugins: Vec<Value>| -> Index {
            serde_json::from_value(json!({"index_version": 1, "name": name, "plugins": plugins})).unwrap()
        };
        *system.remote.lock() = RemoteState {
            index: Some(runewatt_pkg::index::VerifiedIndex {
                index: index(
                    "runewatt-online",
                    vec![json!({"id": "com.shared.blinds", "name": "Official blinds", "versions": [version("a")]})],
                ),
                signer: Some(format!("runewatt-index ({})", official::index_key_id().unwrap())),
                digest: String::new(),
            }),
            fresh: true,
            ..Default::default()
        };
        *system.community.lock() = RemoteState {
            index: Some(runewatt_pkg::index::VerifiedIndex {
                index: index(
                    official::COMMUNITY_NAME,
                    vec![
                        listed(
                            "io.github.ann.blinds",
                            "ann/blinds",
                            json!({"stats": {"stars": 12, "as_of": "2026-12-13"}, "similar_to": ["com.shared.blinds"]}),
                        ),
                        listed("com.shared.blinds", "eve/blinds", json!({})),
                        listed("runewatt.hue", "eve/hue", json!({})),
                        listed("dev.runewatt.examples.awair", "eve/awair", json!({})),
                        json!({"id": "io.github.bob.unpinned", "name": "Unpinned", "versions": [version("b")], "source": {"repo": "bob/x", "repo_id": 8}}),
                    ],
                ),
                signer: Some(format!("runewatt-index ({})", official::index_key_id().unwrap())),
                digest: String::new(),
            }),
            fresh: true,
            ..Default::default()
        };
        let community: Vec<String> = system
            .catalogs()
            .into_iter()
            .filter(|c| c.community)
            .flat_map(|c| c.index.plugins.into_iter().map(|p| p.id))
            .collect();
        assert_eq!(community, ["io.github.ann.blinds"]);
        // The official catalog's plugin, not the community one of the same id.
        let (c, _, _) = system.resolve("com.shared.blinds").unwrap();
        assert!(!c.community && c.github.is_none());
        // A community plugin installs as a release of its repository: no trusted key needed,
        // the pinned build checked, recorded for updates only with consent.
        let (c, _, id) = system.resolve("io.github.ann.blinds").unwrap();
        assert_eq!((c.community, c.github.as_deref(), id.as_str()), (true, Some("ann/blinds"), "io.github.ann.blinds"));
        assert!(c.index.plugin(&id).unwrap().provenance.is_some());
        assert!(system.official_catalogs().iter().all(|c| !c.community));
        let found = system.search("blinds").await;
        let ann = found.iter().find(|p| p["id"] == "io.github.ann.blinds").unwrap();
        assert_eq!(ann["provenance"]["tier"], "repo");
        assert_eq!(ann["provenance"]["label"], "Built by github.com/ann/blinds (checked at install)");
        assert_eq!(ann["publisher"], "github.com/ann");
        assert_eq!(ann["source"]["repo"], "ann/blinds");
        assert_eq!(ann["stats"]["stars"], 12);
        assert_eq!(ann["similar_to"], json!([{"id": "com.shared.blinds", "name": "Official blinds"}]));
        let official = found.iter().find(|p| p["id"] == "com.shared.blinds").unwrap();
        assert_eq!(official["name"], "Official blinds");
        assert!(official.get("stats").is_none());
        assert_eq!(system.catalog_status()["community"]["configured"], false);
        system.shutdown().await;
        task.abort();
    }

    #[test]
    fn online_updates_win_but_ties_and_incompatible_updates_keep_the_bundle() {
        let local = catalog("bundled", "1.0.0", "0.1.0");
        let api = "^0.1".parse().unwrap();
        for (remote_version, remote_api, expected) in [
            ("1.1.0", "0.1.0", "online"),
            ("1.0.0", "0.1.0", "bundled"),
            ("0.9.0", "0.1.0", "bundled"),
            ("2.0.0", "9.0.0", "bundled"),
        ] {
            let (chosen, _, _) = resolve_catalogs(
                vec![local.clone(), catalog("online", remote_version, remote_api)],
                "test.plugin",
                &semver::VersionReq::STAR,
                &api,
            )
            .unwrap();
            assert_eq!(chosen.index.name, expected);
        }
        let (chosen, _, _) = resolve_catalogs(
            vec![local, catalog("online", "1.1.0", "0.1.0")],
            "test.plugin",
            &"=1.0.0".parse().unwrap(),
            &api,
        )
        .unwrap();
        assert_eq!(chosen.index.name, "bundled");
    }
}
