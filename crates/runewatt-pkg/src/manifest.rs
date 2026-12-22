//! `runewatt-plugin.json`.

use crate::capability::{Capability, CapabilityRequest};
use crate::error::{Error, Result};
use crate::util::validate_rel_path;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MANIFEST_FILE: &str = "runewatt-plugin.json";
pub const MANIFEST_VERSION: u32 = 1;

/// The newest package format this build reads: the manifest and the files it names (app themes,
/// themes, templates). They are parsed strictly, so a field or choice an older build doesn't
/// know makes it refuse the whole package; instead of loosening that, each format revision that
/// adds something gets a minor version here, catalogs list the format every release needs
/// ([`Package::required_format`](crate::Package::required_format), `format` on index entries),
/// and a build skips releases it can't read and says they need a newer Runewatt. A major bump
/// means a package older builds can't be told apart from; none has happened yet.
///
/// - 1.0: the format as first released.
/// - 1.1: `by_area` on dashboard suggestion sections.
/// - 1.2: the `skyscape` backdrop pattern in app themes.
/// - 1.3: the `todo` dashboard card, in templates and themes' card styles.
/// - 1.4: the `people` dashboard card, the same way.
/// - 1.5: `{config.<list>.<field>}` in `network.allow`: a field of each entry in a list of objects.
/// - 1.6: `x-enum-labels` on a choice field of a list's entries, and up to 24 fields in each entry.
/// - 1.7: the `floorplan` dashboard card, in templates and themes' card styles.
/// - 1.8: `setup.oauth`, a browser sign-in whose redirect Runewatt catches.
/// - 1.9: the `device` and `power-flow` dashboard cards, in templates and themes' card styles, and
///   a floor plan's 3D view.
pub const MANIFEST_FORMAT: semver::Version = semver::Version::new(1, 9, 0);

/// The format of manifests that use nothing added since the first release.
pub const MANIFEST_FORMAT_BASE: semver::Version = semver::Version::new(1, 0, 0);

/// Whether this build reads manifests of format `v`: the same major, no newer than
/// [`MANIFEST_FORMAT`].
pub fn format_supported(v: &semver::Version) -> bool {
    v.major == MANIFEST_FORMAT.major && *v <= MANIFEST_FORMAT
}

/// Domains a plugin may never claim as its own service/event namespace: core
/// integrations, and names that would let "own-domain" events collide with core
/// event types (`call_service`, `entity_registry_updated`, `state_changed`, ...).
pub const RESERVED_DOMAINS: &[&str] = &[
    "homeassistant",
    "runewatt",
    "system",
    "persistent_notification",
    "recorder",
    "auth",
    "config",
    "frontend",
    "api",
    "websocket_api",
    "http",
    "onboarding",
    "cloud",
    "mobile_app",
    "webhook",
    "lovelace",
    "panel",
    "themes",
    "logbook",
    "history",
    "backup",
    crate::capability::BACKUP_DOMAIN,
    "repairs",
    "update",
    "group",
    "template",
    "automation",
    "script",
    "scene",
    "zone",
    "person",
    "sun",
    "input",
    // prefixes of core event types
    "call",
    "service",
    "services",
    "state",
    "states",
    "entity",
    "device",
    "area",
    "floor",
    "label",
    "component",
    "core",
    "user",
    "event",
    "events",
    "config_entry",
    "data_entry_flow",
    "lovelace_updated",
    "input_boolean",
    "input_button",
    "input_datetime",
    "input_number",
    "input_select",
    "input_text",
    "counter",
    "timer",
    "logger",
    "system_log",
    "diagnostics",
    "analytics",
    "energy",
    "hassio",
    "supervisor",
    "hardware",
    "network",
    "usb",
    "zeroconf",
    "ssdp",
    "dhcp",
    "bluetooth",
    // Well-known integrations whose events external consumers (Node-RED flows, AppDaemon)
    // trust, e.g. `tag_scanned`, `zha_event` (gate L-1). A plugin owning one of these domains
    // could fire them without an `events:fire` grant. This is a denylist and so incomplete by
    // nature; the long-term fix is namespacing plugin events (roadmap).
    "tag",
    "nfc",
    "zha",
    "zigbee",
    "zigbee2mqtt",
    "deconz",
    "zwave",
    "zwave_js",
    "matter",
    "thread",
    "knx",
    "mqtt",
    "esphome",
    "homekit",
    "homekit_controller",
    "hue",
    "ios",
    "android",
    "alexa",
    "google_assistant",
    "conversation",
    "assist_pipeline",
    "intent",
    "tts",
    "stt",
    "wake_word",
    "shelly",
    "tasmota",
    "unifi",
    "sonos",
    "cast",
    "nest",
    "ring",
    "ecobee",
    "tuya",
    "lifx",
    "wled",
];

/// WIT extensions a manifest may declare in `extensions`.
pub const KNOWN_EXTENSIONS: &[&str] = &[
    crate::lan::EXTENSION,
    crate::i18n::EXTENSION,
    crate::lan::UDP_EXTENSION,
    crate::lan::UDP_DISCOVERY_EXTENSION,
    crate::lan::UDP_IPV6_EXTENSION,
    crate::lan::SCAN_EXTENSION,
    crate::ble::EXTENSION,
    crate::serial::EXTENSION,
    crate::capability::BACKUP_EXTENSION,
    "runewatt:inventory@0.1.0",
    "runewatt:media-relay@0.1.0",
    "runewatt:http-stream@0.1.0",
    "runewatt:websocket@0.1.0",
    "runewatt:smtp@0.1.0",
];

/// Home Assistant entity platforms a plugin may create entities in (declared in
/// `entity_domains`). Plugins can never create entities in other domains.
pub const KNOWN_ENTITY_DOMAINS: &[&str] = &[
    "air_quality",
    "alarm_control_panel",
    "binary_sensor",
    "button",
    "calendar",
    "camera",
    "climate",
    "cover",
    "date",
    "datetime",
    "device_tracker",
    "event",
    "fan",
    "humidifier",
    "image",
    "infrared",
    "lawn_mower",
    "light",
    "lock",
    "media_player",
    "notify",
    "number",
    "remote",
    "scene",
    "select",
    "sensor",
    "siren",
    "switch",
    "text",
    "time",
    "todo",
    "update",
    "vacuum",
    "valve",
    "water_heater",
    "weather",
];

/// Entity domains whose entities receive security-relevant service calls
/// (codes, unlock/open commands) or reveal presence/video. Creating entities in
/// these domains is flagged high-risk at consent time.
pub const SENSITIVE_ENTITY_DOMAINS: &[&str] =
    &["alarm_control_panel", "camera", "cover", "device_tracker", "lock", "siren", "valve"];

/// What a package is: a wasm plugin (the default) or a theme pack (appearance only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageKind {
    #[default]
    Plugin,
    Theme,
}

impl PackageKind {
    pub fn is_plugin(&self) -> bool {
        *self == PackageKind::Plugin
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub manifest_version: u32,
    /// `plugin` (default, omitted when serialized so existing package digests don't change)
    /// or `theme` (a theme pack: dashboard themes, templates and images; no wasm, no
    /// capabilities). See [`crate::theme_pack`].
    #[serde(default, skip_serializing_if = "PackageKind::is_plugin")]
    pub kind: PackageKind,
    /// Reverse-DNS id, e.g. `io.github.alice.virtual_thermostat`.
    pub id: String,
    pub name: String,
    pub version: semver::Version,
    /// The `runewatt:plugin` WIT version the component was built against.
    pub api: semver::Version,
    /// Optional WIT extensions the component imports, e.g. `runewatt:lan@0.1.0`
    /// (see [`KNOWN_EXTENSIONS`]). Required for `lan:*` capabilities; the host
    /// refuses a component that imports an undeclared extension.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Path of the component inside the package.
    #[serde(default = "default_entry")]
    pub entry: String,
    /// HA domains this plugin provides (services/events namespace). At least one for plugins;
    /// none for theme packs.
    #[serde(default)]
    pub domains: Vec<String>,
    /// Entity platforms the plugin may create entities in, e.g. `["climate", "sensor"]`.
    /// Shown at consent; enforced by the host. Empty = the plugin creates no entities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entity_domains: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<CapabilityRequest>,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub limits: Limits,
    /// JSON Schema for the user config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_schema: Option<serde_json::Value>,
    /// Shared installation/recovery UI; actions only call this plugin's own services.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<crate::setup::Setup>,
    /// An opt-in dashboard proposal, populated only from this plugin's discovered entities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard_suggestion: Option<DashboardSuggestion>,
    /// Sandboxed interfaces shipped and signed with this plugin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ui_pages: Vec<crate::plugin_ui::UiPage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// language -> path of a translations JSON file.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub translations: BTreeMap<String, String>,
    /// Theme packs: dashboard theme files (`themes/*.json`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<String>,
    /// Theme packs: dashboard template files (`templates/*.json`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<String>,
    /// Theme packs: app theme files (`app-themes/*.json`), whole-app looks offered in
    /// Settings › Appearance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub app_themes: Vec<String>,
    /// Theme packs: typefaces (`fonts/*.woff2`) with their licenses, for the pack's app themes.
    /// See [`crate::pack_fonts`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<crate::pack_fonts::FontFamily>,
    /// What the plugin's devices look like when they announce themselves (mDNS, SSDP, USB,
    /// Bluetooth), so the server can point at it before it is installed. Data only. Kinds and
    /// probes from a newer format are skipped, not refused.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::discovery::tolerant")]
    pub discovery: Option<crate::discovery::Discovery>,
    /// path -> `sha256:<hex>` for every file in the package except the manifest
    /// and signatures. Filled in by `rwp pack`.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

pub use crate::dashboard_suggestion::{DashboardSuggestion, DashboardSuggestionSection};

fn default_entry() -> String {
    "plugin.wasm".into()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    /// Host patterns or `{config.<key>}` for an exact user-selected host/URL (or a list of
    /// them). Requires `network:http`; config selectors must name string schema properties
    /// or arrays of strings.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Permit plain `http://` (e.g. LAN devices). Off by default.
    #[serde(default)]
    pub allow_insecure_http: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Requested linear-memory ceiling. The host clamps to its own policy.
    #[serde(default = "default_memory_mb")]
    pub memory_mb: u32,
    /// Storage quota in KiB.
    #[serde(default = "default_storage_kb")]
    pub storage_kb: u32,
}

fn default_memory_mb() -> u32 {
    32
}
fn default_storage_kb() -> u32 {
    1024
}

impl Default for Limits {
    fn default() -> Self {
        Limits { memory_mb: default_memory_mb(), storage_kb: default_storage_kb() }
    }
}

fn valid_domain(d: &str) -> bool {
    !d.is_empty()
        && d.len() <= 64
        && d.starts_with(|c: char| c.is_ascii_lowercase())
        && d.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub(crate) fn valid_id(id: &str) -> bool {
    let segs: Vec<&str> = id.split('.').collect();
    id.len() <= 128
        && segs.len() >= 2
        && segs.iter().all(|s| {
            !s.is_empty()
                && s.starts_with(|c: char| c.is_ascii_lowercase())
                && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        })
}

fn valid_host_pattern(h: &str) -> bool {
    let body = h.strip_prefix("*.").unwrap_or(h);
    !body.is_empty()
        && body.contains('.')
        && body.len() <= 253
        && body.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// A user-selected internet host. Config values can be host names or server URLs,
/// but never wildcard patterns. This uses URL parsing rather than string substitution.
/// The key is a setting (`key`) or a field of each entry in a list of objects (`list.field`,
/// format 1.5).
pub fn network_config_key(pattern: &str) -> Option<&str> {
    let key = pattern.strip_prefix("{config.")?.strip_suffix('}')?;
    let name = |k: &str| !k.is_empty() && k.len() <= 64 && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
    let ok = match key.split_once('.') {
        Some((list, field)) => name(list) && name(field),
        None => name(key),
    };
    ok.then_some(key)
}

/// Most hosts one `{config.<key>}` list can grant.
pub const MAX_NETWORK_CONFIG_HOSTS: usize = 64;

pub fn resolve_network_allow(patterns: &[String], config: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    for pattern in patterns {
        let Some(key) = network_config_key(pattern) else {
            out.push(pattern.clone());
            continue;
        };
        // One host or a list of them (v0.9.8). The server validates settings against the
        // schema first, so a list only reaches here from a field declared as one.
        let hosts: Vec<String> = crate::lan::config_strings(config, key)
            .into_iter()
            .take(MAX_NETWORK_CONFIG_HOSTS)
            .filter_map(config_network_host)
            .collect();
        for host in hosts {
            if !out.contains(&host) {
                out.push(host);
            }
        }
    }
    out
}

/// The exact host in a user-entered host name or HTTP(S) URL. Calendar subscription
/// addresses (`webcal://`, `webcals://`) are HTTPS addresses under another name.
fn config_network_host(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    let input = match value.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("webcal") || scheme.eq_ignore_ascii_case("webcals") => {
            format!("https://{rest}")
        }
        Some(_) => value.to_owned(),
        None => format!("https://{value}"),
    };
    let url = url::Url::parse(&input).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host()?.to_string().trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    // Dynamic values are exact hosts; they must never introduce a glob.
    ((valid_host_pattern(&host) || host.parse::<std::net::IpAddr>().is_ok()) && !host.contains('*')).then_some(host)
}

impl Manifest {
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let m: Manifest = serde_json::from_slice(bytes).map_err(|e| Error::Manifest(e.to_string()))?;
        m.validate()?;
        Ok(m)
    }

    /// Is this a theme pack (appearance only, no wasm)?
    pub fn is_theme_pack(&self) -> bool {
        self.kind == PackageKind::Theme
    }

    /// `id@version`.
    pub fn package_ref(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }

    /// May this plugin create entities in `domain`?
    pub fn allows_entity_domain(&self, domain: &str) -> bool {
        self.entity_domains.iter().any(|d| d == domain)
    }

    /// The declared entity domains that are high-risk (locks, alarms, covers, ...).
    pub fn sensitive_entity_domains(&self) -> Vec<String> {
        self.entity_domains.iter().filter(|d| SENSITIVE_ENTITY_DOMAINS.contains(&d.as_str())).cloned().collect()
    }

    /// May this plugin fire `event_type` without an `events:fire` grant? Only
    /// `<domain>` or `<domain>_<suffix>` for one of its own domains, and never a
    /// core event type.
    pub fn allows_own_event(&self, event_type: &str) -> bool {
        !crate::capability::is_core_event(event_type)
            && self.domains.iter().any(|d| {
                event_type == d
                    || event_type.strip_prefix(d.as_str()).is_some_and(|rest| rest.starts_with('_') && rest.len() > 1)
            })
    }

    /// Does the manifest declare `extension` (e.g. [`crate::lan::EXTENSION`])?
    pub fn has_extension(&self, extension: &str) -> bool {
        self.extensions.iter().any(|e| e == extension)
    }

    pub fn parsed_capabilities(&self) -> Result<Vec<Capability>> {
        self.capabilities.iter().map(|r| r.capability.parse().map_err(Error::Manifest)).collect()
    }

    /// The oldest format ([`MANIFEST_FORMAT`]) that has everything this manifest itself uses;
    /// [`Package::required_format`](crate::Package::required_format) adds the files it names.
    pub fn required_format(&self) -> semver::Version {
        let nested_network = self.network.allow.iter().any(|p| network_config_key(p).is_some_and(|k| k.contains('.')));
        let by_area = self.dashboard_suggestion.as_ref().is_some_and(|s| s.sections.iter().any(|x| x.by_area));
        let entries_1_6 = |s: &serde_json::Value| {
            crate::config_schema::has_entry_labels(s) || crate::config_schema::has_wide_entries(s)
        };
        if self.setup.as_ref().is_some_and(|s| s.oauth.is_some()) {
            semver::Version::new(1, 8, 0)
        } else if self.config_schema.as_ref().is_some_and(entries_1_6) {
            semver::Version::new(1, 6, 0)
        } else if nested_network {
            semver::Version::new(1, 5, 0)
        } else if by_area {
            semver::Version::new(1, 1, 0)
        } else {
            MANIFEST_FORMAT_BASE
        }
    }

    /// Structural validation (does not check file digests; see `Package`).
    pub fn validate(&self) -> Result<()> {
        crate::setup::validate(self)?;
        crate::plugin_ui::validate(self)?;
        let err = |m: String| Err(Error::Manifest(m));
        if self.manifest_version != MANIFEST_VERSION {
            return err(format!("unsupported manifest_version {}", self.manifest_version));
        }
        if !valid_id(&self.id) {
            return err(format!("id {:?} must be reverse-DNS, lowercase (e.g. io.github.you.plugin)", self.id));
        }
        if self.name.trim().is_empty() || self.name.len() > 100 {
            return err("name must be 1..=100 chars".into());
        }
        if self.description.len() > 2000 {
            return err("description too long".into());
        }
        if let Some(s) = &self.dashboard_suggestion {
            if self.is_theme_pack() {
                return err("theme packs have no devices to suggest a dashboard for".into());
            }
            crate::dashboard_suggestion::validate(s, &self.entity_domains).map_err(Error::Manifest)?;
        }
        if let Some(d) = &self.discovery {
            if self.is_theme_pack() {
                return err("theme packs have no devices to discover".into());
            }
            d.validate().map_err(Error::Manifest)?;
        }
        if self.is_theme_pack() {
            crate::theme_pack::validate_manifest(self).map_err(Error::Manifest)?;
            for (path, digest) in &self.files {
                validate_rel_path(path).map_err(Error::Manifest)?;
                let ok = digest.strip_prefix("sha256:").is_some_and(|h| {
                    h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                });
                if !ok {
                    return err(format!("bad digest for {path}: {digest}"));
                }
            }
            if !self.files.is_empty() {
                let referenced = self
                    .themes
                    .iter()
                    .chain(self.templates.iter())
                    .chain(self.app_themes.iter())
                    .chain(self.icon.iter())
                    .chain(crate::pack_fonts::declared_paths(&self.fonts));
                for r in referenced {
                    if !self.files.contains_key(r) {
                        return err(format!("{r} is referenced but not in files"));
                    }
                }
            }
            return Ok(());
        }
        if !self.themes.is_empty()
            || !self.templates.is_empty()
            || !self.app_themes.is_empty()
            || !self.fonts.is_empty()
        {
            return err(
                "themes, app themes, templates and fonts are only allowed in theme packs (\"kind\": \"theme\")".into(),
            );
        }
        validate_rel_path(&self.entry).map_err(Error::Manifest)?;
        if !self.entry.ends_with(".wasm") {
            return err("entry must be a .wasm file".into());
        }
        if self.domains.is_empty() {
            return err("at least one domain is required".into());
        }
        for d in &self.domains {
            if !valid_domain(d) {
                return err(format!("invalid domain {d:?}"));
            }
            if RESERVED_DOMAINS.contains(&d.as_str()) {
                return err(format!("domain {d:?} is reserved"));
            }
            // Entity platforms (`light`, `lock`, ...) aren't plugin namespaces: owning one would
            // let a plugin register `light.*` services and fire `light_*` events. The host
            // refused these at load; refuse them at pack/install too.
            if KNOWN_ENTITY_DOMAINS.contains(&d.as_str()) {
                return err(format!("domain {d:?} is an entity platform; declare it in entity_domains instead"));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for d in &self.entity_domains {
            if !KNOWN_ENTITY_DOMAINS.contains(&d.as_str()) {
                return err(format!("entity_domains: {d:?} is not a known entity platform"));
            }
            if !seen.insert(d) {
                return err(format!("entity_domains: duplicate {d:?}"));
            }
        }
        let mut seen_ext = std::collections::BTreeSet::new();
        for e in &self.extensions {
            if !KNOWN_EXTENSIONS.contains(&e.as_str()) {
                return err(format!("unknown extension {e:?} (known: {})", KNOWN_EXTENSIONS.join(", ")));
            }
            if !seen_ext.insert(e) {
                return err(format!("extensions: duplicate {e:?}"));
            }
        }
        let caps = self.parsed_capabilities()?;
        for (r, c) in self.capabilities.iter().zip(&caps) {
            if r.reason.trim().is_empty() {
                return err(format!("capability {} needs a reason", r.capability));
            }
            if let Some(ext) = c.extension()
                && !self.has_extension(ext)
            {
                return err(format!("capability {} requires \"extensions\": [\"{}\"]", r.capability, ext));
            }
        }
        let has_net = caps.contains(&Capability::NetworkHttp);
        if has_net && self.network.allow.is_empty() {
            return err("network:http requires a non-empty network.allow list".into());
        }
        if !has_net && !self.network.allow.is_empty() {
            return err("network.allow is set but network:http is not requested".into());
        }
        for h in &self.network.allow {
            if !valid_host_pattern(h) && network_config_key(h).is_none() {
                return err(format!(
                    "invalid network host pattern {h:?} (use host, *.host or {{config.key}}; no scheme/port in static patterns)"
                ));
            }
            if let Some(key) = network_config_key(h) {
                fn ty(v: Option<&serde_json::Value>) -> Option<&str> {
                    v.and_then(|p| p.get("type")).and_then(serde_json::Value::as_str)
                }
                let props = self.config_schema.as_ref().and_then(|s| s.get("properties"));
                let string = match key.split_once('.') {
                    Some((list, name)) => {
                        let items = props.and_then(|p| p.get(list)).filter(|f| ty(Some(f)) == Some("array"));
                        let items = items.and_then(|f| f.get("items")).filter(|i| ty(Some(i)) == Some("object"));
                        ty(items.and_then(|i| i.get("properties")).and_then(|p| p.get(name))) == Some("string")
                    }
                    None => {
                        let field = props.and_then(|p| p.get(key));
                        ty(field) == Some("string")
                            || (ty(field) == Some("array") && ty(field.and_then(|f| f.get("items"))) == Some("string"))
                    }
                };
                if !string {
                    return err(format!(
                        "network.allow config field {key:?} must be declared as a string, a list of strings or \
                         a string field of a list of objects"
                    ));
                }
            }
        }
        if self.limits.memory_mb == 0 || self.limits.memory_mb > 4096 {
            return err("limits.memory_mb out of range".into());
        }
        if let Some(schema) = &self.config_schema {
            crate::config_schema::check(schema).map_err(Error::Manifest)?;
        }
        for (lang, path) in &self.translations {
            if !crate::i18n::valid_language(lang) {
                return err(format!("translations: {lang:?} is not a language tag (e.g. \"fr\", \"pt-BR\")"));
            }
            validate_rel_path(path).map_err(Error::Manifest)?;
            if !path.ends_with(".json") {
                return err(format!("translations: {path} must be a .json file"));
            }
        }
        for (path, digest) in &self.files {
            validate_rel_path(path).map_err(Error::Manifest)?;
            if path == MANIFEST_FILE || path.starts_with("signatures/") {
                return err(format!("{path} may not be listed in files"));
            }
            let ok = digest
                .strip_prefix("sha256:")
                .is_some_and(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            if !ok {
                return err(format!("bad digest for {path}: {digest}"));
            }
        }
        if !self.files.is_empty() {
            let mut referenced: Vec<&String> = vec![&self.entry];
            referenced.extend(self.icon.iter());
            referenced.extend(self.translations.values());
            for r in referenced {
                if !self.files.contains_key(r) {
                    return err(format!("{r} is referenced but not in files"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> serde_json::Value {
        serde_json::json!({
            "manifest_version": 1,
            "id": "io.github.alice.demo",
            "name": "Demo",
            "version": "0.1.0",
            "api": "0.1.0",
            "domains": ["demo"],
        })
    }

    #[test]
    fn minimal_ok() {
        Manifest::from_slice(base().to_string().as_bytes()).unwrap();
    }

    #[test]
    fn configured_network_hosts_are_exact_and_invalid_settings_grant_nothing() {
        use serde_json::json;
        let patterns = vec!["fixed.example.com".into(), "{config.server}".into()];
        for value in ["https://Notify.Example.com:8443/ntfy", "notify.example.com", "https://notify.example.com./"] {
            assert_eq!(
                resolve_network_allow(&patterns, &json!({"server":value})),
                ["fixed.example.com", "notify.example.com"]
            );
        }
        for value in [
            json!("*.example.com"),
            json!("https://*.example.com"),
            json!("https://user:secret@example.com"),
            json!("file:///tmp/x"),
            json!(""),
            json!([]),
            json!(null),
            json!("https://ex\nample.com"),
        ] {
            assert_eq!(resolve_network_allow(&patterns, &json!({"server":value})), ["fixed.example.com"]);
        }
        let mut m = base();
        m["capabilities"] = json!([{"capability":"network:http", "reason":"Chosen server"}]);
        assert_eq!(
            resolve_network_allow(&patterns, &json!({"server":"https://[2001:4860:4860::8888]:8443"})),
            ["fixed.example.com", "2001:4860:4860::8888"]
        );
        m["network"] = json!({"allow":["{config.server}"]});
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
        m["config_schema"] = json!({"type":"object","properties":{"server":{"type":"string"}}});
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_ok());
    }

    #[test]
    fn configured_network_host_lists_grant_each_exact_host() {
        use serde_json::json;
        let patterns = vec!["{config.feeds}".into()];
        let feeds = json!({"feeds":[
            "webcal://Calendar.Example.com/private/secret/basic.ics",
            "webcals://other.example.org/feed.ics",
            "https://calendar.example.com/second.ics",
            "https://*.example.net/x.ics",
            "https://user:pw@example.org/x.ics",
            "ftp://files.example.com/x.ics",
            7
        ]});
        assert_eq!(resolve_network_allow(&patterns, &feeds), ["calendar.example.com", "other.example.org"]);
        let many: Vec<_> = (0..100).map(|n| format!("https://h{n}.example.com/")).collect();
        assert_eq!(resolve_network_allow(&patterns, &json!({"feeds": many})).len(), MAX_NETWORK_CONFIG_HOSTS);
        let mut m = base();
        m["capabilities"] = json!([{"capability":"network:http", "reason":"Chosen feeds"}]);
        m["network"] = json!({"allow":["{config.feeds}"]});
        m["config_schema"] =
            json!({"type":"object","properties":{"feeds":{"type":"array","items":{"type":"integer"}}}});
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
        m["config_schema"] = json!({"type":"object","properties":{"feeds":{"type":"array","items":{"type":"string"}}}});
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_ok());
    }

    /// `{config.list.field}` grants the host in that field of every entry (format 1.5), and only
    /// for a string field of a list of objects.
    #[test]
    fn configured_network_hosts_from_a_field_of_each_entry() {
        use serde_json::json;
        let patterns = vec!["{config.calendars.address}".into(), "fixed.example.com".into()];
        let config = json!({"calendars":[
            {"name":"Work","address":"https://dav.example.com/alice/"},
            {"name":"Holidays","address":"webcal://feeds.example.org/h.ics"},
            {"name":"Odd","address":7},
            {"name":"No address"}
        ]});
        assert_eq!(
            resolve_network_allow(&patterns, &config),
            ["dav.example.com", "feeds.example.org", "fixed.example.com"]
        );
        assert_eq!(
            resolve_network_allow(&patterns, &json!({"calendars":"https://dav.example.com/"})),
            ["fixed.example.com"]
        );
        for bad in ["{config.a.b.c}", "{config..b}", "{config.a.}", "{config.a-b.c}"] {
            assert_eq!(network_config_key(bad), None, "{bad}");
        }
        let mut m = base();
        m["capabilities"] = json!([{"capability":"network:http", "reason":"Chosen calendars"}]);
        m["network"] = json!({"allow":["{config.calendars.address}"]});
        let entries = |field: serde_json::Value| {
            json!({"type":"object","properties":{"calendars":{"type":"array","items":{
                "type":"object","properties":{"name":{"type":"string"},"address":field}}}}})
        };
        m["config_schema"] = entries(json!({"type":"integer"}));
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
        m["config_schema"] =
            json!({"type":"object","properties":{"calendars":{"type":"array","items":{"type":"string"}}}});
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
        m["config_schema"] = entries(json!({"type":"string","format":"password"}));
        let ok = Manifest::from_slice(m.to_string().as_bytes()).unwrap();
        assert_eq!(ok.required_format(), semver::Version::new(1, 5, 0));
        m["network"] = json!({"allow":["fixed.example.com"]});
        assert_eq!(Manifest::from_slice(m.to_string().as_bytes()).unwrap().required_format(), MANIFEST_FORMAT_BASE);
        // Labels for an entry field's choices need format 1.6.
        m["config_schema"] = entries(json!({"type":"string","enum":["a","b"],"x-enum-labels":{"a":"First"}}));
        let labeled = Manifest::from_slice(m.to_string().as_bytes()).unwrap();
        assert_eq!(labeled.required_format(), semver::Version::new(1, 6, 0));
        assert!(format_supported(&labeled.required_format()));
        // So do entries of more than 16 fields.
        let fields: serde_json::Map<String, serde_json::Value> =
            (0..17).map(|i| (format!("f{i}"), json!({"type":"string"}))).collect();
        m["network"] = json!({"allow":["fixed.example.com"]});
        m["config_schema"] = json!({"type":"object","properties":{"calendars":{"type":"array","items":{
            "type":"object","properties":fields}}}});
        let wide = Manifest::from_slice(m.to_string().as_bytes()).unwrap();
        assert_eq!(wide.required_format(), semver::Version::new(1, 6, 0));
    }

    #[test]
    fn discovery_is_checked_and_only_for_plugins() {
        let plain = Manifest::from_slice(base().to_string().as_bytes()).unwrap();
        assert!(serde_json::to_value(plain).unwrap().get("discovery").is_none());
        let mut m = base();
        m["discovery"] = serde_json::json!({"mdns": ["_hue._tcp.local."]});
        assert_eq!(Manifest::from_slice(m.to_string().as_bytes()).unwrap().discovery.unwrap().mdns.len(), 1);
        m["discovery"] = serde_json::json!({"ssdp": [{"st": "ssdp:all"}]});
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
        m["discovery"] = serde_json::json!({"mdns": ["_hue._tcp.local."]});
        m["kind"] = "theme".into();
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
    }

    /// The bundled plugins' manifests, discovery blocks included, pass the checks a package gets,
    /// and the catalog's publisher key may sign each of them (a plugin outside its scopes stops the
    /// whole catalog from publishing).
    #[test]
    fn bundled_plugin_manifests_are_valid() {
        let plugins = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let list: serde_json::Value =
            serde_json::from_slice(&std::fs::read(plugins.join("release-plugins.json")).unwrap()).unwrap();
        let publisher: serde_json::Value = serde_json::from_slice(
            &std::fs::read(plugins.join("../packaging/catalog/publisher/runewatt-publisher.pub.json")).unwrap(),
        )
        .unwrap();
        let scopes: Vec<&str> = publisher["scopes"].as_array().unwrap().iter().filter_map(|s| s.as_str()).collect();
        let mut discovering = 0;
        for name in list["integrations"].as_array().unwrap() {
            let path = plugins.join(name.as_str().unwrap()).join("pkg/runewatt-plugin.json");
            let m = Manifest::from_slice(&std::fs::read(&path).unwrap()).unwrap_or_else(|e| panic!("{path:?}: {e}"));
            discovering += usize::from(m.discovery.is_some_and(|d| !d.is_empty()));
            assert!(scopes.contains(&m.id.as_str()), "{} is missing from the publisher key's scopes", m.id);
        }
        assert!(discovering >= 29, "{discovering} bundled plugins describe their devices");
    }

    /// A setting without a title shows its key in the form (`poll_seconds`), so every official
    /// plugin names each of its settings in words.
    #[test]
    fn bundled_plugin_settings_have_titles() {
        let plugins = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let list: serde_json::Value =
            serde_json::from_slice(&std::fs::read(plugins.join("release-plugins.json")).unwrap()).unwrap();
        let mut untitled = Vec::new();
        for name in list["integrations"].as_array().unwrap() {
            let path = plugins.join(name.as_str().unwrap()).join("pkg/runewatt-plugin.json");
            let m = Manifest::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let Some(props) = m.config_schema.as_ref().and_then(|s| s["properties"].as_object()) else { continue };
            for (key, p) in props {
                if p["title"].as_str().is_none_or(|t| t.trim().is_empty()) {
                    untitled.push(format!("{}: {key}", name.as_str().unwrap()));
                }
            }
        }
        assert!(untitled.is_empty(), "settings without a title: {untitled:?}");
    }

    #[test]
    fn dashboard_proposals_are_bounded_and_only_select_owned_domains() {
        let plain = Manifest::from_slice(base().to_string().as_bytes()).unwrap();
        assert!(serde_json::to_value(plain).unwrap().get("dashboard_suggestion").is_none());
        let mut m = base();
        m["entity_domains"] = serde_json::json!(["climate"]);
        m["dashboard_suggestion"] = serde_json::json!({"title": "Pool", "icon": "mdi:pool", "sections": [
            {"title": "Pool & spa", "icon": "mdi:hot-tub", "domains": ["climate"]}
        ]});
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_ok());
        m["dashboard_suggestion"]["sections"][0]["domains"] = serde_json::json!(["lock"]);
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
        m["dashboard_suggestion"]["sections"][0]["domains"] = serde_json::json!(["climate"]);
        m["dashboard_suggestion"]["title"] = serde_json::json!("x".repeat(61));
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
    }

    #[test]
    fn entity_domains_and_own_events() {
        let mut m = base();
        m["entity_domains"] = serde_json::json!(["climate", "lock", "scene"]);
        let m = Manifest::from_slice(m.to_string().as_bytes()).unwrap();
        assert!(m.allows_entity_domain("climate"));
        assert!(m.allows_entity_domain("scene"));
        assert!(!m.allows_entity_domain("light"));
        assert_eq!(m.sensitive_entity_domains(), vec!["lock"]);
        assert!(m.allows_own_event("demo"));
        assert!(m.allows_own_event("demo_button_pressed"));
        assert!(!m.allows_own_event("demo_"));
        assert!(!m.allows_own_event("demonstration"));
        assert!(!m.allows_own_event("call_service"));
    }

    #[test]
    fn lan_extension() {
        let mut m = base();
        m["extensions"] = serde_json::json!(["runewatt:lan@0.1.0"]);
        m["capabilities"] = serde_json::json!([
            {"capability": "lan:tcp:{config.host}:20554", "reason": "Talks to the projector"},
            {"capability": "lan:discover:mdns:_hue._tcp.local.", "reason": "Finds the bridge"},
        ]);
        let m = Manifest::from_slice(m.to_string().as_bytes()).unwrap();
        assert!(m.has_extension(crate::lan::EXTENSION));
        let caps = m.parsed_capabilities().unwrap();
        assert!(caps.iter().all(|c| c.as_lan().is_some()));
        // extensions round-trips; omitted when empty so existing digests don't change
        let back: serde_json::Value = serde_json::to_value(&m).unwrap();
        assert_eq!(back["extensions"], serde_json::json!(["runewatt:lan@0.1.0"]));
        let plain: serde_json::Value =
            serde_json::to_value(Manifest::from_slice(base().to_string().as_bytes()).unwrap()).unwrap();
        assert!(plain.get("extensions").is_none());
    }

    /// UDP grants belong to their own extension, not runewatt:lan's.
    #[test]
    fn udp_extension() {
        let with = |ext: &str| {
            let mut m = base();
            m["extensions"] = serde_json::json!([ext]);
            m["capabilities"] = serde_json::json!([
                {"capability": "lan:udp-broadcast:38899", "reason": "Finds the bulbs"},
                {"capability": "lan:udp:{discovered}:38899", "reason": "Talks to the bulbs"},
            ]);
            Manifest::from_slice(m.to_string().as_bytes())
        };
        assert!(with(crate::lan::UDP_EXTENSION).unwrap().has_extension(crate::lan::UDP_EXTENSION));
        let e = with(crate::lan::EXTENSION).unwrap_err().to_string();
        assert!(e.contains(crate::lan::UDP_EXTENSION), "{e}");
    }

    #[test]
    fn ipv6_udp_uses_existing_grants_and_declares_its_own_contract() {
        let mut m = base();
        m["extensions"] = serde_json::json!([crate::lan::UDP_IPV6_EXTENSION]);
        m["capabilities"] = serde_json::json!([
            {"capability":"lan:udp:{config.peer}:5540","reason":"Talks to the selected device"},
            {"capability":"lan:udp-bind:5540","reason":"Receives replies on the configured port"}
        ]);
        assert!(
            Manifest::from_slice(m.to_string().as_bytes()).unwrap_err().to_string().contains(crate::lan::UDP_EXTENSION)
        );
        m["extensions"] = serde_json::json!([crate::lan::UDP_EXTENSION, crate::lan::UDP_IPV6_EXTENSION]);
        let manifest = Manifest::from_slice(m.to_string().as_bytes()).unwrap();
        assert!(manifest.has_extension(crate::lan::UDP_IPV6_EXTENSION));
        assert!(manifest.parsed_capabilities().unwrap().iter().all(|c| c.as_lan().is_some()));
        m["extensions"] = serde_json::json!([crate::lan::UDP_EXTENSION, "runewatt:udp@0.3.1"]);
        assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err());
    }

    /// Serial grants need the serial extension declared.
    #[test]
    fn serial_extension() {
        let with = |exts: serde_json::Value| {
            let mut m = base();
            m["extensions"] = exts;
            m["capabilities"] = serde_json::json!([
                {"capability": "dev:serial:usb:0403:6001", "reason": "Talks to the EnOcean stick"},
                {"capability": "dev:serial:{config.port}", "reason": "Talks to the stick you pick"},
            ]);
            Manifest::from_slice(m.to_string().as_bytes())
        };
        let m = with(serde_json::json!([crate::serial::EXTENSION])).unwrap();
        let caps = m.parsed_capabilities().unwrap();
        assert!(caps.iter().all(|c| c.as_serial().is_some()));
        let e = with(serde_json::json!([crate::lan::EXTENSION])).unwrap_err().to_string();
        assert!(e.contains(crate::serial::EXTENSION), "{e}");
    }

    #[test]
    fn rejects() {
        let cases: Vec<(&str, serde_json::Value)> = vec![
            ("id", serde_json::json!("Demo")),
            ("domains", serde_json::json!(["homeassistant"])),
            ("entry", serde_json::json!("../x.wasm")),
            ("capabilities", serde_json::json!([{"capability": "network:http", "reason": "x"}])),
            ("capabilities", serde_json::json!([{"capability": "root:all", "reason": "x"}])),
            ("unknown_field", serde_json::json!(1)),
            ("domains", serde_json::json!(["call"])),
            ("domains", serde_json::json!(["entity"])),
            ("entity_domains", serde_json::json!(["not_a_platform"])),
            ("entity_domains", serde_json::json!(["light", "light"])),
            ("extensions", serde_json::json!(["runewatt:lan@0.1.0-draft"])),
            ("extensions", serde_json::json!(["runewatt:lan@0.1.0", "runewatt:lan@0.1.0"])),
            ("capabilities", serde_json::json!([{"capability": "lan:http:{config.host}", "reason": "x"}])),
        ];
        for (k, v) in cases {
            let mut m = base();
            m[k] = v;
            assert!(Manifest::from_slice(m.to_string().as_bytes()).is_err(), "{k} should be rejected");
        }
    }

    #[test]
    fn the_format_a_manifest_needs_follows_what_it_uses() {
        let shipped = |dir: &str| {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../plugins")
                .join(dir)
                .join("pkg/runewatt-plugin.json");
            serde_json::from_slice::<Manifest>(&std::fs::read(path).unwrap()).unwrap()
        };
        assert_eq!(shipped("sonos").required_format(), semver::Version::new(1, 1, 0), "by_area sections");
        assert_eq!(shipped("themes/linen").required_format(), MANIFEST_FORMAT_BASE);
        assert_eq!(shipped("miele").required_format(), semver::Version::new(1, 8, 0), "setup.oauth");
        assert!(format_supported(&MANIFEST_FORMAT) && format_supported(&MANIFEST_FORMAT_BASE));
        let next = semver::Version::new(1, MANIFEST_FORMAT.minor + 1, 0);
        assert!(!format_supported(&next) && !format_supported(&semver::Version::new(2, 0, 0)));
    }
}
