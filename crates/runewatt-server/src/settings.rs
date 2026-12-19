//! Settings changed from the web (Settings), on top of the flags Runewatt started with.
//!
//! A saved setting wins over its flag; clearing it (`null`) goes back to the flag. Saved
//! settings live in `<config>/.storage/runewatt.settings`, so they survive restarts and backups.
//! The home's own settings (name, location, units, ...) are Home Assistant's core config and
//! stay in `core.config`, where HA clients expect them.
//!
//! Every setting is declared once, in [`specs`]: the page and section it shows in, the values
//! it takes, how it reads and writes the server options, and when a change takes effect. The
//! web Settings pages are built from these declarations (`runewatt/settings/get`), so adding a
//! setting needs no web code beyond its English text in `web/src/i18n/locales/en.json`, which the
//! app translates by key (docs/localization.md, "The web app"; a web test lists what's missing).
//! The settings search finds it by its label and help.

use crate::ServerOptions;
use crate::ha_bridge::HaBridge;
use crate::plugins::{PluginSystem, RemoteIndex};
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::{CoreConfig, Runewatt};
use runewatt_plugin_host::EngineKind;
use serde_json::{Map, Value, json};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const STORE_KEY: &str = "runewatt.settings";
/// Longest address a setting takes.
const URL_MAX: usize = 256;

/// Why a change was refused: a key the web app translates it by (`srv.err.<key>`, its
/// `{placeholders}` filled from `args`) and, through [`Refusal::text`], the English. A refusal
/// about one setting names it in `args`: `setting` (the key) and `label` (in English), which the
/// app swaps for its own label.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub key: &'static str,
    pub args: Map<String, Value>,
}

/// Each refusal's English, by key. `web/src/settings/refusals.json` is a copy (a test below
/// rewrites it), which the web app's `en.json` must match word for word.
const REFUSALS: &[(&str, &str)] = &[
    ("field", "{label}: {why}"),
    ("on_off", "expected on or off"),
    ("range", "must be from {min} to {max}"),
    ("whole_number", "expected a whole number"),
    ("number", "expected a number"),
    ("text", "expected text"),
    ("empty", "can't be empty"),
    ("too_short", "is too short"),
    ("too_long", "at most {max} characters"),
    ("control", "control characters aren't allowed"),
    ("http", "must start with http:// or https://"),
    ("one_of", "one of {list}"),
    ("ip", "expected an IP address"),
    ("not_ip", "{value} isn't an IP address"),
    ("ip_list", "expected a list of IP addresses"),
    ("too_many_addresses", "at most {max} addresses"),
    ("net_list", "expected a list of IP addresses or networks"),
    ("not_net", "{value} isn't an IP address or a network such as 172.18.0.0/16"),
    ("host_list", "expected a list of host names or IP addresses"),
    ("not_host", "{value} isn't a host name or IP address"),
    ("too_many_hosts", "at most {max} hosts"),
    ("coordinates", "paste coordinates such as 52.37313, 4.89031, or a link from a map"),
    ("url_list", "expected a list of addresses"),
    ("not_url", "{value} isn't an http:// or https:// address"),
    ("list", "expected a list"),
    ("entry", "each entry at most {max} characters, no control characters"),
    ("too_many_entries", "at most {max} entries"),
    ("spaces", "spaces and control characters aren't allowed"),
    ("time_zone", "{value} isn't a time zone name such as Europe/Amsterdam"),
    ("currency", "three letters, such as EUR"),
    ("country", "two letters, such as NL"),
    ("language", "a code such as en or pt-BR"),
    ("demo_disabled", "Demo is disabled in this deployment"),
    ("unknown", "unknown setting {key}"),
    (
        "unreadable",
        "the saved settings couldn't be read when Runewatt started, so nothing is saved over them; see the log, then restart",
    ),
    ("saving", "saving settings: {error}"),
    ("restart_wait", "Longest wait between restarts can't be shorter than the first restart"),
    ("state_memory", "State memory for all plugins can't be less than for one plugin"),
    ("mqtt_password", "The MQTT broker's password needs 8 characters or more"),
    ("mqtt_user", "The MQTT broker needs a user name"),
    ("lan_agent", "LAN agent: {error}"),
    ("catalog_url", "Give the catalog an address, or clear its name"),
    ("catalog_https", "The catalog address must start with https://"),
    ("catalog_name", "Give the catalog a name (its signing key is scoped to it)"),
    ("community_catalog_https", "The community catalog address must start with https://"),
];

impl Refusal {
    fn new(key: &'static str) -> Self {
        Self { key, args: Map::new() }
    }
    fn with(mut self, name: &str, v: impl Into<Value>) -> Self {
        self.args.insert(name.to_owned(), v.into());
        self
    }
    /// A refusal about the setting `key`, which leads the message.
    fn about(self, key: &'static str) -> Self {
        let label = spec(key).map_or(key, |s| s.label);
        self.with("setting", key).with("label", label)
    }
    /// The message in English.
    pub fn text(&self) -> String {
        let fill = |key: &str, args: &Map<String, Value>| {
            let mut t = REFUSALS.iter().find(|(k, _)| *k == key).map_or(key, |(_, t)| t).to_owned();
            for (name, v) in args {
                t = t.replace(&format!("{{{name}}}"), &v.as_str().map_or_else(|| v.to_string(), str::to_owned));
            }
            t
        };
        let why = fill(self.key, &self.args);
        match self.args.get("label") {
            Some(label) => {
                fill("field", &Map::from_iter([("label".into(), label.clone()), ("why".into(), why.into())]))
            }
            None => why,
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

impl From<Refusal> for WsError {
    fn from(r: Refusal) -> Self {
        WsError::invalid(r.text()).translated(format!("srv.err.{}", r.key), r.args)
    }
}

/// When a change takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applies {
    /// Immediately.
    Now,
    /// Running plugins are restarted under the new value.
    Plugins,
    /// When Runewatt next starts.
    Restart,
}

impl Applies {
    fn as_str(self) -> &'static str {
        match self {
            Applies::Now => "now",
            Applies::Plugins => "plugins",
            Applies::Restart => "restart",
        }
    }
}

/// The values a setting takes. Optional values are an empty string or list.
#[derive(Debug, Clone)]
pub enum Kind {
    Bool,
    Int {
        min: i64,
        max: i64,
    },
    Float {
        min: f64,
        max: f64,
    },
    /// `min_len` 0 allows an empty value. `format` is a hint for the input (`url`, ...).
    Text {
        min_len: usize,
        max_len: usize,
        format: Option<&'static str>,
    },
    Choice(&'static [(&'static str, &'static str)]),
    /// An IP address, or empty for none.
    Ip,
    IpList,
    /// Host names or IP addresses.
    HostList,
    /// IP addresses or networks (`172.18.0.0/16`).
    NetList,
    /// Latitude and longitude, from text people paste (crate::coordinates).
    Coordinates,
    /// http(s) addresses, one per line.
    UrlList {
        max_items: usize,
    },
    /// Free-form lines (origins, paths).
    Lines {
        max_items: usize,
        max_len: usize,
    },
    /// A password or token: written from the web, never read back (the view only says
    /// whether one is saved). Saving an empty one removes it.
    Secret {
        max_len: usize,
    },
}

type GetServer = fn(&ServerOptions) -> Value;
type SetServer = fn(&mut ServerOptions, &Value);
type GetCore = fn(&CoreConfig) -> Value;
type SetCore = fn(&mut CoreConfig, &Value);

#[derive(Clone, Copy)]
enum Target {
    Server(GetServer, SetServer),
    Core(GetCore, SetCore),
}

/// One setting.
pub struct Spec {
    pub key: &'static str,
    pub page: &'static str,
    pub section: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub unit: Option<&'static str>,
    pub kind: Kind,
    pub applies: Applies,
    /// A choice that can also be `plugin:<id>`, a plugin granted this capability (the view lists
    /// them).
    pub plugin_choices: Option<&'static str>,
    target: Target,
}

impl Spec {
    fn server(key: &'static str, label: &'static str, kind: Kind, get: GetServer, set: SetServer) -> Self {
        Spec {
            key,
            page: "",
            section: "",
            label,
            help: "",
            unit: None,
            kind,
            applies: Applies::Restart,
            plugin_choices: None,
            target: Target::Server(get, set),
        }
    }
    fn core(key: &'static str, label: &'static str, kind: Kind, get: GetCore, set: SetCore) -> Self {
        Spec {
            key,
            page: "home",
            section: "",
            label,
            help: "",
            unit: None,
            kind,
            applies: Applies::Now,
            plugin_choices: None,
            target: Target::Core(get, set),
        }
    }
    fn at(mut self, page: &'static str, section: &'static str) -> Self {
        self.page = page;
        self.section = section;
        self
    }
    fn help(mut self, help: &'static str) -> Self {
        self.help = help;
        self
    }
    fn unit(mut self, unit: &'static str) -> Self {
        self.unit = Some(unit);
        self
    }
    fn applies(mut self, applies: Applies) -> Self {
        self.applies = applies;
        self
    }
    fn plugin_choices(mut self, capability: &'static str) -> Self {
        self.plugin_choices = Some(capability);
        self
    }

    fn kind_json(&self) -> Value {
        match &self.kind {
            Kind::Bool => json!({"type": "bool"}),
            Kind::Int { min, max } => json!({"type": "int", "min": min, "max": max}),
            Kind::Float { min, max } => json!({"type": "float", "min": min, "max": max}),
            Kind::Text { min_len, max_len, format } => {
                json!({"type": "text", "min_len": min_len, "max_len": max_len, "format": format})
            }
            Kind::Choice(c) => {
                json!({"type": "choice", "choices": c.iter().map(|(v, l)| json!({"value": v, "label": l})).collect::<Vec<_>>()})
            }
            // `plugin_choices` are added by the view (SettingsExt), which knows the plugins.
            Kind::Ip => json!({"type": "ip"}),
            Kind::IpList => json!({"type": "ip_list"}),
            Kind::HostList => json!({"type": "host_list"}),
            Kind::NetList => json!({"type": "lines", "max_items": 32, "max_len": 64}),
            Kind::Lines { max_items, max_len } => json!({"type": "lines", "max_items": max_items, "max_len": max_len}),
            Kind::UrlList { max_items } => json!({"type": "lines", "max_items": max_items, "max_len": URL_MAX}),
            Kind::Coordinates => json!({"type": "coordinates"}),
            Kind::Secret { max_len } => json!({"type": "secret", "max_len": max_len}),
        }
    }

    /// Check a value from the web and put it in its stored form (trimmed, deduplicated).
    fn check(&self, v: &Value) -> Result<Value, Refusal> {
        let bad = |key: &'static str| Refusal::new(key).about(self.key);
        match &self.kind {
            Kind::Bool => v.as_bool().map(Value::from).ok_or_else(|| bad("on_off")),
            Kind::Int { min, max } => {
                match v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)) {
                    Some(n) if (*min..=*max).contains(&n) => Ok(json!(n)),
                    Some(_) => Err(bad("range").with("min", min.to_string()).with("max", max.to_string())),
                    None => Err(bad("whole_number")),
                }
            }
            Kind::Float { min, max } => match v.as_f64() {
                Some(n) if n.is_finite() && (*min..=*max).contains(&n) => Ok(json!(n)),
                Some(_) => Err(bad("range").with("min", min.to_string()).with("max", max.to_string())),
                None => Err(bad("number")),
            },
            Kind::Text { min_len, max_len, format } => {
                let Some(s) = v.as_str().map(str::trim) else { return Err(bad("text")) };
                let n = s.chars().count();
                if n < *min_len {
                    return Err(bad(if *min_len == 1 { "empty" } else { "too_short" }));
                }
                if n > *max_len {
                    return Err(bad("too_long").with("max", *max_len));
                }
                if s.chars().any(char::is_control) {
                    return Err(bad("control"));
                }
                if *format == Some("url") && !s.is_empty() && !(s.starts_with("https://") || s.starts_with("http://")) {
                    return Err(bad("http"));
                }
                Ok(json!(s))
            }
            Kind::Choice(c) => match v.as_str() {
                Some(s) if c.iter().any(|(k, _)| *k == s) => Ok(json!(s)),
                // Checked when it's used: plugins aren't loaded when the settings are.
                Some(s) if self.plugin_choices.is_some() && s.strip_prefix("plugin:").is_some_and(plugin_id_like) => {
                    Ok(json!(s))
                }
                _ => Err(bad("one_of").with("list", c.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", "))),
            },
            Kind::Ip => match v.as_str().map(str::trim) {
                Some("") => Ok(json!("")),
                Some(s) => s
                    .parse::<IpAddr>()
                    .map(|ip| json!(ip.to_string()))
                    .map_err(|_| bad("not_ip").with("value", format!("{s:?}"))),
                None => Err(bad("ip")),
            },
            Kind::IpList => {
                let items = lines(v).ok_or_else(|| bad("ip_list"))?;
                let mut out = Vec::new();
                for s in items {
                    let ip: IpAddr = s.parse().map_err(|_| bad("not_ip").with("value", format!("{s:?}")))?;
                    push_unique(&mut out, ip.to_string());
                }
                if out.len() > 64 {
                    return Err(bad("too_many_addresses").with("max", 64));
                }
                Ok(json!(out))
            }
            Kind::NetList => {
                let items = lines(v).ok_or_else(|| bad("net_list"))?;
                let mut out = Vec::new();
                for s in items {
                    let net = runewatt_api::proxy::Net::parse(&s)
                        .ok_or_else(|| bad("not_net").with("value", format!("{s:?}")))?;
                    push_unique(&mut out, net.to_string());
                }
                if out.len() > 32 {
                    return Err(bad("too_many_addresses").with("max", 32));
                }
                Ok(json!(out))
            }
            Kind::HostList => {
                let items = lines(v).ok_or_else(|| bad("host_list"))?;
                let mut out = Vec::new();
                for s in items {
                    let ok = s.parse::<IpAddr>().is_ok()
                        || (s.len() <= 253
                            && s.split('.').all(|l| {
                                !l.is_empty()
                                    && l.len() <= 63
                                    && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                            }));
                    if !ok {
                        return Err(bad("not_host").with("value", format!("{s:?}")));
                    }
                    push_unique(&mut out, s.to_ascii_lowercase());
                }
                if out.len() > 64 {
                    return Err(bad("too_many_hosts").with("max", 64));
                }
                Ok(json!(out))
            }
            Kind::Coordinates => {
                let pair = match v {
                    Value::String(s) => crate::coordinates::parse(s),
                    Value::Array(a) => match a.as_slice() {
                        [lat, lon] => lat
                            .as_f64()
                            .zip(lon.as_f64())
                            .and_then(|(a, b)| crate::coordinates::parse(&crate::coordinates::format(a, b))),
                        _ => None,
                    },
                    _ => None,
                };
                let (lat, lon) = pair.ok_or_else(|| bad("coordinates"))?;
                Ok(json!(crate::coordinates::format(lat, lon)))
            }
            Kind::UrlList { max_items } => {
                let items = lines(v).ok_or_else(|| bad("url_list"))?;
                let mut out = Vec::new();
                for s in items {
                    let ok = s.chars().count() <= URL_MAX
                        && (s.starts_with("http://") || s.starts_with("https://"))
                        && runewatt_api::login::origin(&s).is_some();
                    if !ok {
                        return Err(bad("not_url").with("value", format!("{s:?}")));
                    }
                    push_unique(&mut out, s.trim_end_matches('/').to_string());
                }
                if out.len() > *max_items {
                    return Err(bad("too_many_addresses").with("max", *max_items));
                }
                Ok(json!(out))
            }
            Kind::Lines { max_items, max_len } => {
                let items = lines(v).ok_or_else(|| bad("list"))?;
                let mut out = Vec::new();
                for s in items {
                    if s.chars().count() > *max_len || s.chars().any(char::is_control) {
                        return Err(bad("entry").with("max", *max_len));
                    }
                    push_unique(&mut out, s);
                }
                if out.len() > *max_items {
                    return Err(bad("too_many_entries").with("max", *max_items));
                }
                Ok(json!(out))
            }
            Kind::Secret { max_len } => {
                let Some(s) = v.as_str().map(str::trim) else { return Err(bad("text")) };
                if s.chars().count() > *max_len {
                    return Err(bad("too_long").with("max", *max_len));
                }
                if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
                    return Err(bad("spaces"));
                }
                Ok(json!(s))
            }
        }
    }
}

/// A list from the web: an array of strings, or text with one entry per line or comma.
fn lines(v: &Value) -> Option<Vec<String>> {
    let raw: Vec<String> = match v {
        Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_owned)).collect::<Option<_>>()?,
        Value::String(s) => s.split(['\n', ',']).map(str::to_owned).collect(),
        _ => return None,
    };
    Some(raw.into_iter().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect())
}

fn push_unique(out: &mut Vec<String>, s: String) {
    if !out.contains(&s) {
        out.push(s);
    }
}

// Readers for values that already passed `Spec::check`.
fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}
fn uint(v: &Value) -> u64 {
    v.as_i64().unwrap_or_default().max(0) as u64
}
fn float(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}
fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
fn opt_text(v: &Value) -> Option<String> {
    Some(text(v)).filter(|s| !s.is_empty())
}
fn strings(v: &Value) -> Vec<String> {
    lines(v).unwrap_or_default()
}
fn ips(v: &Value) -> Vec<IpAddr> {
    strings(v).iter().filter_map(|s| s.parse().ok()).collect()
}
fn secs(d: Duration) -> Value {
    json!(d.as_secs())
}
fn ms(d: Duration) -> Value {
    json!(d.as_millis() as u64)
}
const MIB: usize = 1 << 20;
const KIB: usize = 1 << 10;

const PAGES: &[(&str, &str, &str)] = &[
    ("home", "Home", "Your home's name, location, units, time zone and addresses."),
    (
        "network",
        "Local network",
        "How plugins reach devices on your network: addresses, gateways, announcements, and the MQTT broker devices connect to.",
    ),
    ("plugins", "Plugins", "Running plugins, the engine they run on, and where new ones come from."),
    ("limits", "Plugin limits", "How much memory, time, storage and traffic each plugin may use."),
    (
        "server",
        "Server",
        "Updates, web access, history, automation runs, the demo house, and what Runewatt was started with.",
    ),
    (
        "homeassistant",
        "Home Assistant",
        "Bridge mode: use a running Home Assistant's devices in Runewatt while you switch over.",
    ),
    ("backups", "Backups", "Encrypted backups of this house: make one now, download one, and when they're made."),
    (
        "radios",
        "Radios",
        "Zigbee and Z-Wave USB sticks plugged into this machine, and what Runewatt needs to use them.",
    ),
];

/// Every setting, in the order the web shows them.
pub fn specs() -> &'static [Spec] {
    static SPECS: LazyLock<Vec<Spec>> = LazyLock::new(build_specs);
    &SPECS
}

fn spec(key: &str) -> Option<&'static Spec> {
    specs().iter().find(|s| s.key == key)
}

#[rustfmt::skip]
fn build_specs() -> Vec<Spec> {
    use Applies::{Now, Plugins};
    let int_k = |min, max| Kind::Int { min, max };
    let float_k = |min, max| Kind::Float { min, max };
    let text_k = |min_len, max_len| Kind::Text { min_len, max_len, format: None };
    vec![
        // ---------------------------------------------------------------- home
        Spec::core("location_name", "Name", text_k(1, 64),
            |c| json!(c.location_name), |c, v| c.location_name = text(v))
            .at("home", "Home").help("What your home is called in the app, in Home Assistant clients and in notifications."),
        Spec::core("coordinates", "Coordinates", Kind::Coordinates,
            |c| json!(crate::coordinates::format(c.latitude, c.longitude)),
            |c, v| if let Some((lat, lon)) = v.as_str().and_then(crate::coordinates::parse) {
                c.latitude = lat;
                c.longitude = lon;
            })
            .at("home", "Location").help("Latitude and longitude, for sunrise and sunset, the sun entity, and the home zone. Paste them from a map: in Google Maps, right-click your home and click the numbers at the top, or paste the link. 52°22'23\"N 4°53'25\"E works too."),
        Spec::core("elevation", "Elevation", int_k(-500, 9000),
            |c| json!(c.elevation), |c, v| c.elevation = int(v))
            .at("home", "Location").help("Height above sea level, for Home Assistant clients that use it.").unit("m"),
        Spec::core("radius", "Home radius", int_k(0, 100_000),
            |c| json!(c.radius), |c, v| c.radius = int(v))
            .at("home", "Location").help("How close a tracked device must be to count as home.").unit("m"),
        Spec::core("unit_system", "Units", Kind::Choice(&[("metric", "Metric (°C, km)"), ("us_customary", "US units (°F, mi)")]),
            |c| json!(c.unit_system), |c, v| c.unit_system = text(v))
            .at("home", "Units and region")
            .help("Temperatures from sensors, thermostats and weather are shown in these units, whatever the device reports in."),
        Spec::core("time_zone", "Time zone", text_k(1, 64),
            |c| json!(c.time_zone), |c, v| c.time_zone = text(v))
            .at("home", "Units and region").help("An IANA time zone, such as Europe/Amsterdam or America/New_York."),
        Spec::core("currency", "Currency", text_k(3, 3),
            |c| json!(c.currency), |c, v| c.currency = text(v).to_ascii_uppercase())
            .at("home", "Units and region").help("ISO 4217 code, such as EUR or USD."),
        Spec::core("country", "Country", text_k(0, 2),
            |c| json!(c.country.clone().unwrap_or_default()), |c, v| c.country = opt_text(v).map(|s| s.to_ascii_uppercase()))
            .at("home", "Units and region").help("Two-letter code, such as NL or US. Empty: not set."),
        Spec::core("language", "Language", text_k(2, 16),
            |c| json!(c.language), |c, v| c.language = text(v))
            .at("home", "Units and region").help("Language code, such as en or nl."),
        Spec::core("external_url", "External address", Kind::Text { min_len: 0, max_len: 256, format: Some("url") },
            |c| json!(c.external_url.clone().unwrap_or_default()), |c, v| c.external_url = opt_text(v))
            .at("home", "Addresses").help("Where Runewatt is reached from outside your home, if it is. Empty: not reachable from outside."),
        Spec::core("internal_url", "Internal address", Kind::Text { min_len: 0, max_len: 256, format: Some("url") },
            |c| json!(c.internal_url.clone().unwrap_or_default()), |c, v| c.internal_url = opt_text(v))
            .at("home", "Addresses").help("Where Runewatt is reached on your own network. Empty: worked out from the request."),
        Spec::core("other_urls", "Other addresses", Kind::UrlList { max_items: 16 },
            |c| json!(c.other_urls), |c, v| c.other_urls = strings(v))
            .at("home", "Addresses").help("More addresses Runewatt answers at, one per line, such as http://runewatt.lan or https://home.example.ts.net. Web pages on any of the home's addresses may use its API."),
        Spec::core("trusted_proxies", "Trusted proxies", Kind::NetList,
            |c| json!(c.trusted_proxies), |c, v| c.trusted_proxies = strings(v))
            .at("home", "Addresses").help("When Runewatt is behind a reverse proxy, such as tailscale serve (127.0.0.1 and ::1), Caddy or nginx, list the proxy's addresses or network, one per line. Requests through it are then seen as coming from the person's own address, which wrong-password bans, the activity log and local-only webhooks depend on. Leave empty without a proxy."),

        // ------------------------------------------------------------- network
        Spec::server("lan_advertise_ip", "Announce address", Kind::Ip,
            |o| json!(o.plugins.policy.lan_advertise_ip.map(|ip| ip.to_string()).unwrap_or_default()),
            |o, v| o.plugins.policy.lan_advertise_ip = text(v).parse().ok())
            .at("network", "Announcements").applies(Plugins)
            .help("The address plugins announce over mDNS (the HomeKit bridge, for example). Set it when Runewatt runs in a container on a bridge network and can't see its own LAN address. Empty: Runewatt's own address."),
        Spec::server("lan_agent", "LAN agent", Kind::Text { min_len: 0, max_len: 256, format: None },
            |o| json!(o.plugins.policy.lan_agent.clone().unwrap_or_default()),
            |o, v| o.plugins.policy.lan_agent = opt_text(v))
            .at("network", "LAN agent").applies(Plugins)
            .help("Where the LAN agent listens, when Runewatt runs without a network of its own and a separate agent reaches your devices for it: a socket path such as /run/runewatt-agent/agent.sock, or tcp://10.0.0.2:9300. Plugins then reach the LAN only through the agent, within the limits in its lan-agent.toml. Empty: this machine's own network."),
        Spec::server("lan_extra_hosts", "Extra LAN hosts", Kind::HostList,
            |o| json!(o.plugins.policy.lan_extra_hosts), |o, v| o.plugins.policy.lan_extra_hosts = strings(v))
            .at("network", "What counts as local").applies(Plugins)
            .help("Host names or addresses to treat as part of your LAN although they aren't private addresses: a device behind a tunnel, or on a routed subnet. Loopback, cloud metadata and Runewatt's own addresses stay blocked."),
        Spec::server("lan_self_ips", "This machine's addresses", Kind::IpList,
            |o| json!(o.plugins.policy.lan_self_ips.iter().flatten().map(IpAddr::to_string).collect::<Vec<_>>()),
            |o, v| o.plugins.policy.lan_self_ips = Some(ips(v)).filter(|l| !l.is_empty()))
            .at("network", "What counts as local").applies(Plugins)
            .help("Addresses plugins may never connect to, because they reach Runewatt itself. Empty: detected automatically."),
        Spec::server("lan_gateways", "Gateways", Kind::IpList,
            |o| json!(o.plugins.policy.lan_gateways.iter().flatten().map(IpAddr::to_string).collect::<Vec<_>>()),
            |o, v| o.plugins.policy.lan_gateways = Some(ips(v)).filter(|l| !l.is_empty()))
            .at("network", "What counts as local").applies(Plugins)
            .help("Your router's addresses. Plugins reach them only when you type one into a plugin's settings. Empty: detected automatically (Linux)."),
        Spec::server("lan_listen_port_base", "First listener port", int_k(1024, 65000),
            |o| json!(o.plugins.policy.lan_listen_port_base), |o, v| o.plugins.policy.lan_listen_port_base = uint(v) as u16)
            .at("network", "Listeners").applies(Plugins)
            .help("Plugins that accept connections (the HomeKit bridge) get ports from here up, the same port each time."),
        Spec::server("network_discovery", "Suggest plugins for your devices", Kind::Bool,
            |o| json!(o.plugins.discovery), |o, v| o.plugins.discovery = v.as_bool().unwrap_or(true))
            .at("network", "Finding devices").applies(Now)
            .help("Every half hour Runewatt listens for devices announcing themselves on your network, and looks at what's plugged into its USB ports, to point out plugins for them. Only Runewatt listens, no plugin runs, and nothing leaves your network."),
        Spec::server("online_maps", "Look up places and maps online (OpenStreetMap)", Kind::Bool,
            |o| json!(o.online_maps), |o, v| o.online_maps = v.as_bool().unwrap_or(true))
            .at("home", "Maps and places").applies(Now)
            .help("Search for addresses and see a street map when you pick where your home is. Runewatt's server sends what you search for, the place you pin and the map area you look at to OpenStreetMap; your browser only talks to Runewatt. Off: the map picker uses only the world map and city list built into Runewatt. With it on, the Skyscape theme also downloads public elevation maps (Terrain Tiles) of the land within 80 km of your home, once, to draw the real hills."),
        Spec::server("mqtt_broker", "Built-in MQTT broker", Kind::Bool,
            |o| json!(o.mqtt.enabled), |o, v| o.mqtt.enabled = v.as_bool().unwrap_or(true))
            .at("network", "MQTT broker")
            .help("Devices that talk MQTT, such as a SofaBaton X2 hub, ESPHome, Shelly or Tasmota, connect to this machine's address with the port, user name and password below. Plugins reach it as runewatt (the broker address the MQTT and SofaBaton plugins start with), with nothing to fill in. Off: use a broker of your own."),
        Spec::server("mqtt_port", "Port", int_k(1, 65535),
            |o| json!(o.mqtt.port), |o, v| o.mqtt.port = uint(v) as u16)
            .at("network", "MQTT broker")
            .help("1883 is the usual one. In Docker, publish it as well: -p 1883:1883, or ports: [\"1883:1883\"] in compose. If another broker already uses the port, devices can't reach this one; plugins still can."),
        Spec::server("mqtt_username", "User name", text_k(1, 64),
            |o| json!(o.mqtt.username), |o, v| o.mqtt.username = text(v))
            .at("network", "MQTT broker").help("What devices sign in with. Plugins don't need it."),
        // Empty keeps the one made up on first start (the flags' value).
        Spec::server("mqtt_password", "Password", text_k(0, 128),
            |o| json!(o.mqtt.password), |o, v| if !text(v).is_empty() { o.mqtt.password = text(v) })
            .at("network", "MQTT broker")
            .help("Made up when Runewatt first started. Copy it into the device, or type one of your own (8 characters or more). Plugins don't need it."),
        Spec::server("mqtt_anonymous", "Devices without a password", Kind::Bool,
            |o| json!(o.mqtt.anonymous), |o, v| o.mqtt.anonymous = v.as_bool().unwrap_or(false))
            .at("network", "MQTT broker")
            .help("For devices that can't send a user name and password. Anything on your network could then read MQTT messages and send commands to your devices."),

        // ------------------------------------------------------------- plugins
        Spec::server("plugins_enabled", "Run plugins", Kind::Bool,
            |o| json!(o.plugins.enabled), |o, v| o.plugins.enabled = v.as_bool().unwrap_or(true))
            .at("plugins", "Runtime").help("Off: no plugin runs and the Plugins page is empty."),
        Spec::server("plugin_engine", "Engine", Kind::Choice(&[("cranelift", "Cranelift (native code, fastest)"), ("pulley", "Pulley (interpreter, no native code from plugins)")]),
            |o| json!(match o.plugins.policy.engine { EngineKind::Cranelift => "cranelift", EngineKind::Pulley => "pulley" }),
            |o, v| o.plugins.policy.engine = text(v).parse().unwrap_or_default())
            .at("plugins", "Runtime").help("How plugin code runs. Pulley is slower but never turns plugin input into native code, an extra layer against compiler bugs."),
        Spec::server("plugin_isolation", "Separate plugin process", Kind::Bool,
            |o| json!(o.plugins.isolation), |o, v| o.plugins.isolation = v.as_bool().unwrap_or(false))
            .at("plugins", "Runtime").help("Linux only, experimental. Plugins run in a process of their own that can't open files, reach the network or start programs. Where Runewatt's cgroup is delegated to it, that process also has a memory limit. A plugin that breaks out of its sandbox is still stuck there. The Plugins page shows how it's doing."),
        Spec::server("plugin_auto_update", "Update official plugins by themselves", Kind::Bool,
            |o| json!(o.plugins.auto_update), |o, v| o.plugins.auto_update = v.as_bool().unwrap_or(true))
            .at("plugins", "Catalog").applies(Now)
            .help("After each catalog check, official plugins update to a newer release when it asks for nothing new: no new permissions, devices, addresses or more memory. They keep the permissions you gave them, and the audit log lists each update. A release that asks for more waits on the Plugins page for you to review."),
        Spec::server("catalog_url", "Catalog address", Kind::Text { min_len: 0, max_len: 512, format: Some("url") },
            |o| json!(o.plugins.remote_index.as_ref().map(|r| r.url.clone()).unwrap_or_default()),
            |o, v| o.plugins.remote_index.get_or_insert_with(|| RemoteIndex { name: String::new(), url: String::new() }).url = text(v))
            .at("plugins", "Catalog").help("A signed index.json to browse and install plugins from (https). Empty: no network catalog."),
        Spec::server("catalog_name", "Catalog name", text_k(0, 64),
            |o| json!(o.plugins.remote_index.as_ref().map(|r| r.name.clone()).unwrap_or_default()),
            |o, v| o.plugins.remote_index.get_or_insert_with(|| RemoteIndex { name: String::new(), url: String::new() }).name = text(v))
            .at("plugins", "Catalog").help("Its signature must come from a key in plugins/index-trust/ scoped index:<name>."),
        Spec::server("community_catalog_url", "Community catalog address", Kind::Text { min_len: 0, max_len: 512, format: Some("url") },
            |o| json!(o.plugins.community_index.clone().unwrap_or_default()),
            |o, v| o.plugins.community_index = Some(text(v)))
            .at("plugins", "Catalog").help("Plugins other people publish on GitHub, found and checked every day by Runewatt's own GitHub workflow, with no one reviewing them. Each is built by the repository it names, which install checks. Empty: no community catalog."),
        Spec::server("catalog_refresh_hours", "Refresh every", int_k(1, 168),
            |o| json!(o.plugins.catalog_refresh.as_secs() / 3600), |o, v| o.plugins.catalog_refresh = Duration::from_secs(uint(v) * 3600))
            .at("plugins", "Catalog").unit("h").help("How often the catalog is fetched again, which also checks for updates and applies revocations. Settings › Server › Updates › Check now fetches it right away."),
        Spec::server("catalog_use_proxy", "Use the system proxy", Kind::Bool,
            |o| json!(o.plugins.net.use_env_proxy), |o, v| o.plugins.net.use_env_proxy = v.as_bool().unwrap_or(false))
            .at("plugins", "Catalog").help("Fetch catalogs and packages through HTTPS_PROXY. Through a proxy Runewatt can't check that downloads only reach public addresses."),
        Spec::server("plugin_indexes", "Local catalogs", Kind::Lines { max_items: 32, max_len: 1024 },
            |o| json!(o.plugins.indexes.iter().map(|p| p.display().to_string()).collect::<Vec<_>>()),
            |o, v| o.plugins.indexes = strings(v).into_iter().map(PathBuf::from).collect())
            .at("plugins", "Catalog").help("index.json files on this machine to browse, one path per line (plugins/build.sh writes plugins/dist/index.json)."),

        // -------------------------------------------------------------- limits
        Spec::server("max_memory_mb", "Memory per plugin", int_k(1, 4096),
            |o| json!(o.plugins.policy.max_memory_bytes / MIB), |o, v| o.plugins.policy.max_memory_bytes = uint(v) as usize * MIB)
            .at("limits", "Memory and time").unit("MiB").applies(Plugins).help("Ceiling for a plugin's memory, whatever its manifest asks for."),
        Spec::server("fuel_per_call_millions", "Work per call", int_k(1, 1_000_000),
            |o| json!(o.plugins.policy.fuel_per_call / 1_000_000), |o, v| o.plugins.policy.fuel_per_call = uint(v) * 1_000_000)
            .at("limits", "Memory and time").unit("million instructions").applies(Plugins).help("A call that runs longer is stopped, so a plugin stuck in a loop can't hold a CPU."),
        Spec::server("async_fuel_per_sec_millions", "Work per second (async plugins)", int_k(1, 1_000_000),
            |o| json!(o.plugins.policy.async_fuel_per_sec / 1_000_000), |o, v| o.plugins.policy.async_fuel_per_sec = uint(v) * 1_000_000)
            .at("limits", "Memory and time").unit("million instructions").applies(Plugins).help("Experimental async plugins run continuously, so their CPU budget is a rate. A plugin that uses more is stopped and restarted."),
        Spec::server("call_timeout_s", "Time per call", int_k(1, 600),
            |o| secs(o.plugins.policy.call_timeout), |o, v| o.plugins.policy.call_timeout = Duration::from_secs(uint(v)))
            .at("limits", "Memory and time").unit("s").applies(Plugins).help("Wall-clock limit for one call into a plugin, including the time its network calls take."),
        Spec::server("init_timeout_s", "Time to start", int_k(1, 600),
            |o| secs(o.plugins.policy.init_timeout), |o, v| o.plugins.policy.init_timeout = Duration::from_secs(uint(v)))
            .at("limits", "Memory and time").unit("s").applies(Plugins),
        Spec::server("service_call_deadline_s", "Answer within", int_k(1, 600),
            |o| secs(o.plugins.policy.service_call_deadline), |o, v| o.plugins.policy.service_call_deadline = Duration::from_secs(uint(v)))
            .at("limits", "Service calls").unit("s").applies(Plugins).help("How long a caller waits for a plugin to answer a service call. Plugins that are slow on average get less."),
        Spec::server("max_inflight_calls", "Calls at once", int_k(1, 64),
            |o| json!(o.plugins.policy.max_inflight_calls), |o, v| o.plugins.policy.max_inflight_calls = uint(v) as usize)
            .at("limits", "Service calls").applies(Plugins).help("Service calls a plugin may have waiting or running; more are refused straight away."),
        Spec::server("max_call_timeouts", "Missed answers before restart", int_k(1, 100),
            |o| json!(o.plugins.policy.max_call_timeouts), |o, v| o.plugins.policy.max_call_timeouts = uint(v) as u32)
            .at("limits", "Service calls").applies(Plugins),
        Spec::server("restart_base_s", "First restart after", int_k(1, 60),
            |o| secs(o.plugins.policy.restart_base), |o, v| o.plugins.policy.restart_base = Duration::from_secs(uint(v)))
            .at("limits", "Crashes").unit("s").applies(Plugins).help("A crashed plugin restarts after this, then twice as long each time it crashes again."),
        Spec::server("restart_max_s", "Longest wait between restarts", int_k(1, 86_400),
            |o| secs(o.plugins.policy.restart_max), |o, v| o.plugins.policy.restart_max = Duration::from_secs(uint(v)))
            .at("limits", "Crashes").unit("s").applies(Plugins),
        Spec::server("max_consecutive_failures", "Crashes before giving up", int_k(1, 1000),
            |o| json!(o.plugins.policy.max_consecutive_failures), |o, v| o.plugins.policy.max_consecutive_failures = uint(v) as u32)
            .at("limits", "Crashes").applies(Plugins).help("After this many crashes in a row the plugin is disabled until you start it again."),
        Spec::server("max_entities", "Entities per plugin", int_k(1, 100_000),
            |o| json!(o.plugins.policy.max_entities), |o, v| o.plugins.policy.max_entities = uint(v) as usize)
            .at("limits", "Entities and state").applies(Plugins),
        Spec::server("max_state_mb", "State memory per plugin", int_k(1, 1024),
            |o| json!(o.plugins.policy.max_state_bytes_total / MIB), |o, v| o.plugins.policy.max_state_bytes_total = uint(v) as usize * MIB)
            .at("limits", "Entities and state").unit("MiB").applies(Plugins).help("Host memory a plugin's entity states and attributes may take."),
        Spec::server("max_state_global_mb", "State memory, all plugins", int_k(1, 16_384),
            |o| json!(o.plugins.policy.max_state_bytes_global / MIB), |o, v| o.plugins.policy.max_state_bytes_global = uint(v) as usize * MIB)
            .at("limits", "Entities and state").unit("MiB").applies(Plugins),
        Spec::server("state_writes_per_sec", "State updates", float_k(0.1, 1000.0),
            |o| json!(o.plugins.policy.state_writes_per_sec), |o, v| o.plugins.policy.state_writes_per_sec = float(v))
            .at("limits", "Entities and state").unit("per second").applies(Plugins).help("Sustained rate per plugin; short bursts may go above it."),
        Spec::server("state_write_burst", "State update burst", int_k(1, 100_000),
            |o| json!(o.plugins.policy.state_write_burst as i64), |o, v| o.plugins.policy.state_write_burst = float(v))
            .at("limits", "Entities and state").applies(Plugins),
        Spec::server("max_attributes_kb", "Attributes per entity", int_k(1, 1024),
            |o| json!(o.plugins.policy.max_attributes_bytes / KIB), |o, v| o.plugins.policy.max_attributes_bytes = uint(v) as usize * KIB)
            .at("limits", "Entities and state").unit("KiB").applies(Plugins).help("Home Assistant's recorder drops attributes over 16 KiB."),
        Spec::server("event_fires_per_sec", "Events", float_k(0.1, 1000.0),
            |o| json!(o.plugins.policy.event_fires_per_sec), |o, v| o.plugins.policy.event_fires_per_sec = float(v))
            .at("limits", "Events and timers").unit("per second").applies(Plugins),
        Spec::server("event_fire_burst", "Event burst", int_k(1, 100_000),
            |o| json!(o.plugins.policy.event_fire_burst as i64), |o, v| o.plugins.policy.event_fire_burst = float(v))
            .at("limits", "Events and timers").applies(Plugins),
        Spec::server("max_event_kb", "Event size", int_k(1, 1024),
            |o| json!(o.plugins.policy.max_event_bytes / KIB), |o, v| o.plugins.policy.max_event_bytes = uint(v) as usize * KIB)
            .at("limits", "Events and timers").unit("KiB").applies(Plugins),
        Spec::server("max_subscriptions", "Event subscriptions", int_k(1, 1024),
            |o| json!(o.plugins.policy.max_subscriptions), |o, v| o.plugins.policy.max_subscriptions = uint(v) as usize)
            .at("limits", "Events and timers").applies(Plugins),
        Spec::server("max_timers", "Timers", int_k(1, 4096),
            |o| json!(o.plugins.policy.max_timers), |o, v| o.plugins.policy.max_timers = uint(v) as usize)
            .at("limits", "Events and timers").applies(Plugins),
        Spec::server("min_timer_period_ms", "Shortest timer", int_k(10, 60_000),
            |o| ms(o.plugins.policy.min_timer_period), |o, v| o.plugins.policy.min_timer_period = Duration::from_millis(uint(v)))
            .at("limits", "Events and timers").unit("ms").applies(Plugins),
        Spec::server("max_storage_mb", "Storage per plugin", int_k(1, 1024),
            |o| json!(o.plugins.policy.max_storage_bytes / MIB as u64), |o, v| o.plugins.policy.max_storage_bytes = uint(v) * MIB as u64)
            .at("limits", "Storage and messages").unit("MiB").applies(Plugins).help("Ceiling for a plugin's private storage, whatever its manifest asks for."),
        Spec::server("max_storage_value_kb", "Largest stored value", int_k(1, 65_536),
            |o| json!(o.plugins.policy.max_storage_value / KIB), |o, v| o.plugins.policy.max_storage_value = uint(v) as usize * KIB)
            .at("limits", "Storage and messages").unit("KiB").applies(Plugins),
        Spec::server("max_json_kb", "Message size", int_k(1, 4096),
            |o| json!(o.plugins.policy.max_json_bytes / KIB), |o, v| o.plugins.policy.max_json_bytes = uint(v) as usize * KIB)
            .at("limits", "Storage and messages").unit("KiB").applies(Plugins).help("Largest service data, response or config a plugin sends or gets."),
        Spec::server("mailbox", "Queued messages", int_k(16, 65_536),
            |o| json!(o.plugins.policy.mailbox), |o, v| o.plugins.policy.mailbox = uint(v) as usize)
            .at("limits", "Storage and messages").applies(Plugins).help("Events waiting for a busy plugin beyond this are dropped."),
        Spec::server("log_lines_per_sec", "Log lines", float_k(0.1, 1000.0),
            |o| json!(o.plugins.policy.log_lines_per_sec), |o, v| o.plugins.policy.log_lines_per_sec = float(v))
            .at("limits", "Logs").unit("per second").applies(Plugins).help("Lines over the limit are dropped and counted."),
        Spec::server("log_burst", "Log burst", int_k(1, 100_000),
            |o| json!(o.plugins.policy.log_burst as i64), |o, v| o.plugins.policy.log_burst = float(v))
            .at("limits", "Logs").applies(Plugins),
        Spec::server("max_log_len", "Log line length", int_k(64, 65_536),
            |o| json!(o.plugins.policy.max_log_len), |o, v| o.plugins.policy.max_log_len = uint(v) as usize)
            .at("limits", "Logs").unit("characters").applies(Plugins),
        Spec::server("http_timeout_s", "Request time", int_k(1, 300),
            |o| secs(o.plugins.policy.http_max_timeout), |o, v| o.plugins.policy.http_max_timeout = Duration::from_secs(uint(v)))
            .at("limits", "Internet requests").unit("s").applies(Plugins),
        Spec::server("http_max_request_kb", "Request size", int_k(1, 65_536),
            |o| json!(o.plugins.policy.http_max_request_body / KIB), |o, v| o.plugins.policy.http_max_request_body = uint(v) as usize * KIB)
            .at("limits", "Internet requests").unit("KiB").applies(Plugins),
        Spec::server("http_max_response_mb", "Response size", int_k(1, 256),
            |o| json!(o.plugins.policy.http_max_response_body / MIB), |o, v| o.plugins.policy.http_max_response_body = uint(v) as usize * MIB)
            .at("limits", "Internet requests").unit("MiB").applies(Plugins),

        // -------------------------------------------------------------- server
        Spec::server("server_updates", "Update Runewatt by itself", Kind::Choice(&[("off", "Off"), ("nightly", "At the hour below")]),
            |o| json!(o.updates.mode), |o, v| o.updates.mode = text(v))
            .at("server", "Updates").applies(Now)
            .help("Runewatt looks for a newer release in the catalog, downloads it into the config folder, checks it's Runewatt's own, and restarts into it nightly at the hour you pick. When a release is out, Update now installs it right away, whatever this says. A release that doesn't stay up goes back to this one by itself, and the audit log notes each step. Off goes back to the version you installed (the image, in Docker) at the next start, unless you chose Update now. On Linux."),
        Spec::server("server_update_hour", "At", int_k(0, 23),
            |o| json!(o.updates.hour), |o, v| o.updates.hour = uint(v) as u32)
            .at("server", "Updates").unit(":00").applies(Now)
            .help("The hour of the day, in the home's time zone, to restart into a downloaded release."),
        Spec::server("cors_origins", "Allowed web origins", Kind::Lines { max_items: 32, max_len: 256 },
            |o| json!(o.cors_origins), |o, v| o.cors_origins = strings(v))
            .at("server", "Web access").help("Other web apps allowed to call Runewatt's API from a browser, one origin per line (https://dashboard.example.com)."),
        Spec::server("picture_folders", "Picture folders", Kind::Lines { max_items: 16, max_len: 1024 },
            |o| json!(o.picture_folders.iter().map(|p| p.display().to_string()).collect::<Vec<_>>()),
            |o, v| o.picture_folders = strings(v).into_iter().map(PathBuf::from).collect())
            .at("server", "Pictures").applies(Now)
            .help("Folders on this machine that slideshows and e-ink frames may show pictures from, one path per line, as well as the pictures folder in the config folder. Only admins add a folder as a picture source, and only one inside these. In Docker, mount your photos read-only: -v /path/to/photos:/pictures:ro (the image lists /pictures)."),
        Spec::server("demo", "Demo house", Kind::Bool,
            |o| json!(o.demo), |o, v| o.demo = v.as_bool().unwrap_or(true))
            .at("server", "Demo").help("Add the built-in demo devices, for trying Runewatt out."),
        Spec::server("history_days", "Keep history for", int_k(0, 3650),
            |o| json!(o.history_days), |o, v| o.history_days = uint(v) as u32)
            .at("server", "History").unit("days")
            .help("State changes are saved to history.db in the config folder, for graphs, logbooks and replaying automations. 0: keep the last 48 hours in memory only."),
        Spec::server("history_max_mb", "History size limit", int_k(16, 1_048_576),
            |o| json!(o.history_max_mb), |o, v| o.history_max_mb = uint(v) as u32)
            .at("server", "History").unit("MiB").help("When history.db grows past this, the oldest days are removed first."),
        Spec::server("trace_days", "Keep automation runs for", int_k(0, 3650),
            |o| json!(o.trace_days), |o, v| o.trace_days = uint(v) as u32)
            .at("server", "Automation runs").unit("days")
            .help("Each run (what triggered it, every condition and step) is saved to traces.db in the config folder, up to 1000 per automation. 0: keep each automation's last 20 runs in memory only."),
        Spec::server("trace_max_mb", "Automation runs size limit", int_k(4, 65_536),
            |o| json!(o.trace_max_mb), |o, v| o.trace_max_mb = uint(v) as u32)
            .at("server", "Automation runs").unit("MiB").help("When traces.db grows past this, the oldest runs are removed first."),
        Spec::server("code_cards", "Code cards", Kind::Bool,
            |o| json!(o.code_cards), |o, v| o.code_cards = v.as_bool().unwrap_or(false))
            .at("server", "Code cards").applies(Now)
            .help("A preview: dashboard cards written in JavaScript. Each one runs sandboxed, sees only what it declares and the person looking may see, and can't reach anything outside Runewatt. Off until its independent review is done."),
        Spec::server("camera_webrtc", "WebRTC video", Kind::Bool,
            |o| json!(o.cameras.webrtc), |o, v| o.cameras.webrtc = v.as_bool().unwrap_or(true))
            .at("server", "Cameras")
            .help("Live camera video with the least delay, on the home network. Browsers that can't reach Runewatt directly (through a proxy, or from outside) use the WebSocket stream instead."),
        Spec::server("camera_webrtc_ip", "WebRTC address", Kind::Ip,
            |o| json!(o.cameras.webrtc_ip.map(|ip| ip.to_string()).unwrap_or_default()),
            |o, v| o.cameras.webrtc_ip = text(v).parse().ok())
            .at("server", "Cameras")
            .help("The address browsers connect to for WebRTC video. Set it when Runewatt runs in a container on a bridge network. Empty: every address this machine has."),
        Spec::server("camera_viewers", "Viewers per camera", int_k(1, 64),
            |o| json!(o.cameras.max_viewers), |o, v| o.cameras.max_viewers = uint(v) as usize)
            .at("server", "Cameras")
            .help("Runewatt connects to each camera once, however many people watch; this is how many may watch one camera at a time."),
        Spec::server("camera_audio", "Camera sound", Kind::Bool,
            |o| json!(o.cameras.audio), |o, v| o.cameras.audio = v.as_bool().unwrap_or(true))
            .at("server", "Cameras")
            .help("Bring each camera's sound along with its video. Players start muted; anyone who may watch a camera may unmute it."),
        Spec::server("camera_talk", "Talk through cameras", Kind::Bool,
            |o| json!(o.cameras.talk), |o, v| o.cameras.talk = v.as_bool().unwrap_or(true))
            .at("server", "Cameras")
            .help("Push to talk on cameras that have a speaker. It needs WebRTC and a token allowed to call camera.talk; guest share links never can."),

        // ------------------------------------------------------- home assistant
        Spec::server("ha_bridge", "Bridge to Home Assistant", Kind::Bool,
            |o| json!(o.ha.enabled), |o, v| o.ha.enabled = v.as_bool().unwrap_or(false))
            .at("homeassistant", "Connection").applies(Now)
            .help("Mirror a running Home Assistant's entities into Runewatt. Their states flow in as they change, and controlling one here asks Home Assistant to do it. Keep Home Assistant's integrations (a Zigbee stick, something Runewatt has no plugin for yet) while you move everything else over."),
        Spec::server("ha_url", "Home Assistant address", Kind::Text { min_len: 0, max_len: 512, format: Some("url") },
            |o| json!(o.ha.url), |o, v| o.ha.url = text(v))
            .at("homeassistant", "Connection").applies(Now)
            .help("Such as http://homeassistant.local:8123. Behind a reverse proxy, the address you open Home Assistant at."),
        Spec::server("ha_token", "Access token", Kind::Secret { max_len: 1024 },
            |o| json!(o.ha.token), |o, v| o.ha.token = text(v))
            .at("homeassistant", "Connection").applies(Now)
            .help("A long-lived access token: in Home Assistant, open your profile, then Security, then Create token. An administrator's token also brings over devices and rooms. Runewatt keeps it in its config folder and never shows it again; paste a new one to replace it."),
        Spec::server("ha_include", "Entities to mirror", Kind::Lines { max_items: 64, max_len: 255 },
            |o| json!(o.ha.include), |o, v| o.ha.include = strings(v))
            .at("homeassistant", "What to mirror").applies(Now)
            .help("Entity ids, one per line. * matches anything: light.*, sensor.kitchen_*. Entities keep their Home Assistant ids when Runewatt doesn't already use them, so automations written for Home Assistant work unchanged."),
        Spec::server("ha_exclude", "Entities to leave out", Kind::Lines { max_items: 64, max_len: 255 },
            |o| json!(o.ha.exclude), |o, v| o.ha.exclude = strings(v))
            .at("homeassistant", "What to mirror").applies(Now)
            .help("Checked after the list above. Zones are left out because Runewatt has its own. Entities you leave out are removed from Runewatt."),
        Spec::server("ha_diagnostic", "Diagnostic and configuration entities", Kind::Bool,
            |o| json!(o.ha.diagnostic), |o, v| o.ha.diagnostic = v.as_bool().unwrap_or(false))
            .at("homeassistant", "What to mirror").applies(Now)
            .help("Off: leave out what Home Assistant files under Diagnostic and Configuration (signal strength, firmware, device settings). Needs an administrator's token to tell them apart."),
        Spec::server("ha_actions", "Home Assistant actions to offer", Kind::Lines { max_items: 64, max_len: 255 },
            |o| json!(o.ha.actions), |o, v| o.ha.actions = strings(v))
            .at("homeassistant", "Actions").applies(Now)
            .help("Actions Runewatt doesn't have itself that automations, dashboards and apps may call on Home Assistant, one per line: notify.* sends phone notifications through Home Assistant's app. Controlling a mirrored entity always works. A wildcard never offers actions that restart or change Home Assistant itself (homeassistant, hassio, backup, shell_command, ...); write the domain out to offer them."),

        // -------------------------------------------------------------- backups
        Spec::server("backup_every", "Back up", Kind::Choice(&[("daily", "Every day"), ("weekly", "Every Sunday"), ("off", "Only when asked")]),
            |o| json!(o.backups.every), |o, v| o.backups.every = text(v))
            .at("backups", "Schedule").applies(Now)
            .help("A server that's off at that time makes the backup when it next starts."),
        Spec::server("backup_hour", "At", int_k(0, 23),
            |o| json!(o.backups.hour), |o, v| o.backups.hour = uint(v) as u32)
            .at("backups", "Schedule").unit(":00").applies(Now)
            .help("The hour of the day, in the home's time zone."),
        Spec::server("backup_keep", "Keep the newest", int_k(1, 1000),
            |o| json!(o.backups.keep), |o, v| o.backups.keep = uint(v) as u32)
            .at("backups", "Schedule").unit("backups").applies(Now)
            .help("Older backups in the folder are deleted once a new one is made, never before."),
        Spec::server("backup_history", "History and automation runs", Kind::Bool,
            |o| json!(o.backups.history), |o, v| o.backups.history = v.as_bool().unwrap_or(false))
            .at("backups", "Schedule").applies(Now)
            .help("Put history.db and traces.db in scheduled backups too. They can be large, and the house works without them."),
        Spec::server("backup_folder", "Folder", Kind::Text { min_len: 0, max_len: 1024, format: None },
            |o| json!(o.backups.folder), |o, v| o.backups.folder = text(v))
            .at("backups", "Where").applies(Now)
            .help("Where backups go: a disk or network share mounted on this machine is safest. Empty: backups in the config folder. A relative path is inside the config folder."),
        Spec::server("backup_offsite", "Copy each backup to", Kind::Choice(&[("off", "Nowhere else"), ("s3", "S3-compatible storage"), ("webdav", "A WebDAV folder")]),
            |o| json!(o.backups.offsite.kind), |o, v| o.backups.offsite.kind = text(v))
            .at("backups", "Off-site copies").applies(Now).plugin_choices(runewatt_pkg::capability::BACKUPS_STORE)
            .help("A copy away from this machine survives a fire, a theft or a dead disk. S3-compatible storage: Backblaze B2, Cloudflare R2, Wasabi, MinIO or Amazon S3. WebDAV: Nextcloud, ownCloud, or a NAS (Synology, QNAP). Plugins allowed to keep copies of your backups are listed too; they need none of the settings below but how many to keep. Backups are encrypted before they leave, and the backup key never goes with them."),
        Spec::server("backup_offsite_url", "Address", Kind::Text { min_len: 0, max_len: 1024, format: Some("url") },
            |o| json!(o.backups.offsite.url), |o, v| o.backups.offsite.url = text(v))
            .at("backups", "Off-site copies").applies(Now)
            .help("S3: the endpoint, the bucket and a folder if you like, such as https://s3.eu-central-003.backblazeb2.com/my-bucket/runewatt. WebDAV: the folder's address, such as https://cloud.example.com/remote.php/dav/files/me/Runewatt. Give Runewatt a folder of its own: copies there beyond the number kept are deleted."),
        Spec::server("backup_offsite_region", "Region", Kind::Text { min_len: 0, max_len: 64, format: None },
            |o| json!(o.backups.offsite.region), |o, v| o.backups.offsite.region = text(v))
            .at("backups", "Off-site copies").applies(Now)
            .help("S3 only. Empty: worked out from the address (s3.<region>.<provider>, auto for Cloudflare R2, else us-east-1)."),
        Spec::server("backup_offsite_user", "Access key or user name", Kind::Text { min_len: 0, max_len: 256, format: None },
            |o| json!(o.backups.offsite.user), |o, v| o.backups.offsite.user = text(v))
            .at("backups", "Off-site copies").applies(Now)
            .help("S3: the access key id (Backblaze calls it the key id). WebDAV: the user name."),
        Spec::server("backup_offsite_secret", "Secret key or password", Kind::Secret { max_len: 1024 },
            |o| json!(o.backups.offsite.secret), |o, v| o.backups.offsite.secret = text(v))
            .at("backups", "Off-site copies").applies(Now)
            .help("S3: the secret access key (Backblaze: the application key). WebDAV: the password, or an app password. A key that can only write to and read this bucket or folder is safest. Kept in the config folder and never shown again."),
        Spec::server("backup_offsite_keep", "Keep the newest there", int_k(1, 1000),
            |o| json!(o.backups.offsite.keep), |o, v| o.backups.offsite.keep = uint(v) as u32)
            .at("backups", "Off-site copies").unit("backups").applies(Now)
            .help("Older copies there are deleted after a new one is copied."),
    ]
}

/// Whether `s` could be a plugin's id (`acme.dropbox`), before the plugins are loaded.
fn plugin_id_like(s: &str) -> bool {
    s.len() <= 128
        && s.contains('.')
        && s.split('.').all(|seg| {
            seg.starts_with(|c: char| c.is_ascii_lowercase())
                && seg.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        })
}

/// `view` with each setting's `plugin_choices` listed: the plugins granted that capability,
/// and the one chosen even if it's gone.
pub fn view_with_plugins(settings: &Settings, core: &CoreConfig, plugins: Option<&PluginSystem>) -> Value {
    let mut view = settings.view(core);
    let Some(list) = view.get_mut("settings").and_then(Value::as_array_mut) else { return view };
    for v in list {
        let Some(cap) = v["key"].as_str().and_then(spec).and_then(|s| s.plugin_choices) else { continue };
        let mut extra: Vec<(String, String)> = plugins
            .map(|p| crate::plugins::backup_store::granted(p, cap))
            .unwrap_or_default()
            .into_iter()
            .map(|(id, name)| (format!("plugin:{id}"), format!("{name} (a plugin)")))
            .collect();
        if let Some(chosen) = v["value"].as_str().and_then(|s| s.strip_prefix("plugin:")) {
            let current = format!("plugin:{}", runewatt_pkg::official_ids::canonical(chosen));
            if extra.iter().any(|(id, _)| id == &current) {
                v["value"] = json!(current);
            }
        }
        if let Some(chosen) = v["value"].as_str().filter(|s| s.starts_with("plugin:"))
            && !extra.iter().any(|(k, _)| k == chosen)
        {
            extra.push((chosen.to_owned(), format!("{} (a plugin that isn't running)", &chosen["plugin:".len()..])));
        }
        if let Some(choices) = v["kind"]["choices"].as_array_mut() {
            choices.extend(extra.into_iter().map(|(value, label)| json!({"value": value, "label": label})));
        }
    }
    view
}

/// What `update` changed, for the caller to apply.
#[derive(Debug, Default)]
pub struct Changed {
    pub core: bool,
    pub plugins: bool,
    /// A Home Assistant bridge setting changed.
    pub bridge: bool,
}

/// The saved settings, the flags they sit on, and what was in effect at startup.
pub struct Settings {
    dir: Option<PathBuf>,
    flags: ServerOptions,
    boot: ServerOptions,
    saved: Mutex<Map<String, Value>>,
    /// The saved settings couldn't be read (a disk or permissions error): run on the flags, and
    /// never save over the file.
    unreadable: bool,
    pub apply_requested: tokio::sync::Notify,
}

impl Settings {
    /// Load the saved settings and return them with the options to start with.
    pub fn load(config_dir: &Path, flags: ServerOptions) -> (Arc<Self>, ServerOptions) {
        let store = runewatt_core::storage::Store::new(Some(config_dir), STORE_KEY, 1, 1).expect("config dir given");
        let mut unreadable = false;
        let raw: Map<String, Value> = match store.load::<Map<String, Value>>() {
            Ok(m) => m.unwrap_or_default(),
            Err(e) => {
                // Damaged beyond repair: a copy was kept aside, so a later save loses nothing.
                // A disk or permissions error: what's in the file isn't known, so it's kept.
                unreadable = matches!(e, runewatt_core::storage::StorageError::Io { .. });
                tracing::error!("running without the saved settings: {e}");
                Map::new()
            }
        };
        // A setting this build doesn't know (saved by a newer one) or that no longer passes its
        // checks is dropped rather than refusing to start.
        let mut saved = Map::new();
        for (k, mut v) in raw {
            if k == "server_updates" && v == "now" {
                // "As soon as one is out" was a choice before the Update now button; updates stay on.
                v = json!("nightly");
            }
            match spec(&k).filter(|s| matches!(s.target, Target::Server(..))).map(|s| s.check(&v)) {
                Some(Ok(v)) => {
                    saved.insert(k, v);
                }
                Some(Err(e)) => tracing::warn!("ignoring saved setting {k}: {e}"),
                None => tracing::warn!("ignoring unknown saved setting {k}"),
            }
        }
        let mut boot = overlay(&flags, &saved);
        if let Err(e) = validate(&boot) {
            tracing::warn!("ignoring saved settings: {e}");
            saved.clear();
            boot = flags.clone();
        }
        let me = Arc::new(Settings {
            dir: Some(config_dir.to_owned()),
            flags,
            boot: boot.clone(),
            saved: Mutex::new(saved),
            unreadable,
            apply_requested: tokio::sync::Notify::new(),
        });
        (me, boot)
    }

    /// Options as they are now (flags + saved), whether or not a restart has applied them.
    /// Whether the location picker may look things up on OpenStreetMap (read at each request,
    /// so without building all of [`Settings::effective`]).
    pub fn online_maps(&self) -> bool {
        self.saved.lock().get("online_maps").and_then(Value::as_bool).unwrap_or(self.flags.online_maps)
    }

    /// Folders picture sources may be in, besides the config folder's `pictures/` (read at
    /// each use, as [`Settings::online_maps`]).
    pub fn picture_folders(&self) -> Vec<PathBuf> {
        match self.saved.lock().get("picture_folders") {
            Some(v) => strings(v).into_iter().map(PathBuf::from).collect(),
            None => self.flags.picture_folders.clone(),
        }
    }

    pub fn effective(&self) -> ServerOptions {
        overlay(&self.flags, &self.saved.lock())
    }

    /// Everything the Settings pages show.
    pub fn view(&self, core: &CoreConfig) -> Value {
        let saved = self.saved.lock().clone();
        let now = overlay(&self.flags, &saved);
        let core_default = CoreConfig::default();
        let settings: Vec<Value> = specs()
            .iter()
            .filter(|s| s.key != "demo" || self.flags.demo)
            .map(|s| {
                let (value, default, is_saved) = match s.target {
                    // A secret is never read back; `saved` says whether there is one.
                    Target::Server(..) if matches!(s.kind, Kind::Secret { .. }) => {
                        (json!(""), json!(""), saved.contains_key(s.key))
                    }
                    Target::Server(get, _) => (get(&now), get(&self.flags), saved.contains_key(s.key)),
                    Target::Core(get, _) => {
                        let (v, d) = (get(core), get(&core_default));
                        let differs = v != d;
                        (v, d, differs)
                    }
                };
                let mut v = json!({
                    "key": s.key, "page": s.page, "section": s.section, "label": s.label, "help": s.help,
                    "unit": s.unit, "kind": s.kind_json(), "applies": s.applies.as_str(),
                    "value": value, "default": default, "saved": is_saved,
                });
                if s.key == "trusted_proxies"
                    && let Some(ip) = runewatt_api::proxy::unlisted_proxy(&runewatt_api::proxy::trusted(core))
                {
                    v["notice"] = json!(format!(
                        "Runewatt seems to be behind a proxy at {ip}: a request from it said it was forwarded for someone else. List it here, or everyone it lets in counts as being at {ip}."
                    ));
                }
                v
            })
            .collect();
        let restart_pending: Vec<&str> = specs()
            .iter()
            .filter(|s| s.applies == Applies::Restart)
            .filter(|s| matches!(s.target, Target::Server(get, _) if get(&now) != get(&self.boot)))
            .map(|s| s.key)
            .collect();
        let pages: Vec<Value> =
            PAGES.iter().map(|(id, label, blurb)| json!({"id": id, "label": label, "blurb": blurb})).collect();
        json!({
            "pages": pages,
            "settings": settings,
            "restart_pending": restart_pending,
            "startup": self.startup(),
        })
    }

    /// What can only be set when Runewatt starts, shown so it can be found.
    fn startup(&self) -> Value {
        let f = &self.flags;
        json!([
            {"label": "Config folder", "value": f.config_dir.display().to_string(), "flag": "--config-dir"},
            {"label": "Listening on", "value": f.bind.to_string(), "flag": "--bind"},
            {"label": "Web app folder", "value": f.web_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "none (API only)".into()), "flag": "--web-dir"},
            {"label": "Unsigned plugins", "value": if f.plugins.allow_unsigned { "allowed (development only)" } else { "refused" }, "flag": "--allow-unsigned"},
        ])
    }

    /// Check and apply `changes` (`key: value`, `null` resets one). Server settings are saved
    /// to `runewatt.settings`; home settings are written to `core` (the caller saves and
    /// announces it). Nothing changes if any value is refused.
    pub fn update(&self, changes: &Map<String, Value>, core: &mut CoreConfig) -> Result<Changed, Refusal> {
        let mut saved = self.saved.lock();
        let mut next = saved.clone();
        let mut next_core = core.clone();
        let mut changed = Changed::default();
        for (k, v) in changes {
            if k == "demo" && !self.flags.demo {
                return Err(Refusal::new("demo_disabled"));
            }
            let s = spec(k).ok_or_else(|| Refusal::new("unknown").with("key", format!("{k:?}")))?;
            match s.target {
                Target::Server(..) => {
                    let v = if v.is_null() { Value::Null } else { s.check(v)? };
                    let empty_secret = matches!(s.kind, Kind::Secret { .. }) && v.as_str() == Some("");
                    if v.is_null() || empty_secret {
                        next.remove(k);
                    } else {
                        next.insert(k.clone(), v);
                    }
                }
                Target::Core(get, set) => {
                    let v = if v.is_null() { get(&CoreConfig::default()) } else { s.check(v)? };
                    set(&mut next_core, &v);
                    changed.core = true;
                }
            }
        }
        if changed.core {
            check_core(&next_core)?;
        }
        let before = overlay(&self.flags, &saved);
        let after = overlay(&self.flags, &next);
        validate(&after)?;
        changed.plugins = specs()
            .iter()
            .filter(|s| s.applies == Applies::Plugins)
            .any(|s| matches!(s.target, Target::Server(get, _) if get(&before) != get(&after)));
        changed.bridge = before.ha != after.ha;
        if *saved != next && self.unreadable {
            return Err(Refusal::new("unreadable"));
        }
        if *saved != next
            && let Some(store) = runewatt_core::storage::Store::new(self.dir.as_deref(), STORE_KEY, 1, 1)
        {
            store.save(&next).map_err(|e| Refusal::new("saving").with("error", e.to_string()))?;
        }
        *saved = next;
        if changed.core {
            *core = next_core;
        }
        Ok(changed)
    }
}

/// The flags with the saved settings on top.
fn overlay(flags: &ServerOptions, saved: &Map<String, Value>) -> ServerOptions {
    let mut o = flags.clone();
    for s in specs() {
        if let (Target::Server(_, set), Some(v)) = (s.target, saved.get(s.key)) {
            set(&mut o, v);
        }
    }
    if o.plugins.remote_index.as_ref().is_some_and(|r| r.url.is_empty() && r.name.is_empty()) {
        o.plugins.remote_index = None;
    }
    if !flags.demo {
        o.demo = false;
    }
    o
}

/// Rules that involve more than one setting.
fn validate(o: &ServerOptions) -> Result<(), Refusal> {
    let p = &o.plugins.policy;
    if p.restart_max < p.restart_base {
        return Err(Refusal::new("restart_wait"));
    }
    if p.max_state_bytes_global < p.max_state_bytes_total {
        return Err(Refusal::new("state_memory"));
    }
    if !o.mqtt.password.is_empty() && o.mqtt.password.len() < 8 {
        return Err(Refusal::new("mqtt_password"));
    }
    if o.mqtt.username.trim().is_empty() {
        return Err(Refusal::new("mqtt_user"));
    }
    if let Some(a) = &p.lan_agent {
        runewatt_lan::AgentAddr::parse(a).map_err(|e| Refusal::new("lan_agent").with("error", e))?;
    }
    if let Some(r) = &o.plugins.remote_index {
        if r.url.is_empty() {
            return Err(Refusal::new("catalog_url"));
        }
        if !r.url.starts_with("https://") {
            return Err(Refusal::new("catalog_https"));
        }
        if r.name.is_empty() {
            return Err(Refusal::new("catalog_name"));
        }
    }
    if let Some(url) = o.plugins.community_index.as_deref().filter(|u| !u.is_empty())
        && !url.starts_with("https://")
    {
        return Err(Refusal::new("community_catalog_https"));
    }
    Ok(())
}

fn check_core(c: &CoreConfig) -> Result<(), Refusal> {
    let tz_ok = c.time_zone == "UTC"
        || c.time_zone
            .split('/')
            .all(|p| !p.is_empty() && p.chars().all(|ch| ch.is_ascii_alphanumeric() || "_-+".contains(ch)));
    if !tz_ok {
        return Err(Refusal::new("time_zone").about("time_zone").with("value", format!("{:?}", c.time_zone)));
    }
    if !c.currency.chars().all(|ch| ch.is_ascii_uppercase()) {
        return Err(Refusal::new("currency").about("currency"));
    }
    if c.country.as_ref().is_some_and(|k| k.len() != 2 || !k.chars().all(|ch| ch.is_ascii_uppercase())) {
        return Err(Refusal::new("country").about("country"));
    }
    if !c.language.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
        return Err(Refusal::new("language").about("language"));
    }
    Ok(())
}

/// `runewatt/settings/*`: read and change settings (admin only).
pub struct SettingsExt {
    pub settings: Arc<Settings>,
    /// To revoke code cards' tokens when they're turned off.
    pub auth: Arc<runewatt_api::auth::AuthStore>,
    pub runewatt: Runewatt,
    pub plugins: Option<Arc<PluginSystem>>,
    pub bridge: Option<Arc<HaBridge>>,
}

impl WsExtension for SettingsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "runewatt/settings/apply",
                Need::Admin,
                "Apply pending settings by reinitializing the server in this process",
            ),
            WsCommandSpec::new(
                "runewatt/settings/get",
                Need::Admin,
                "Every server setting: value, default, whether it's saved, and when a change applies",
            ),
            WsCommandSpec::new(
                "runewatt/settings/update",
                Need::Admin,
                "Change settings ({key: value}; null goes back to the default) and apply them",
            )
            .params(json!({"type": "object", "properties": {"changes": {"type": "object"}}, "required": ["changes"]})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let settings = self.settings.clone();
        let runewatt = self.runewatt.clone();
        let plugins = self.plugins.clone();
        let bridge = self.bridge.clone();
        let auth = self.auth.clone();
        match ty {
            "runewatt/settings/apply" => Some(
                async move {
                    let s = settings.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        s.apply_requested.notify_one();
                    });
                    Ok(json!({"applying": true}))
                }
                .boxed(),
            ),
            "runewatt/settings/get" => Some(
                async move { Ok(view_with_plugins(&settings, &runewatt.config.read(), plugins.as_deref())) }.boxed(),
            ),
            "runewatt/settings/update" => Some(
                async move {
                    let changes = req
                        .msg
                        .get("changes")
                        .and_then(Value::as_object)
                        .ok_or_else(|| WsError::invalid("changes must be an object"))?;
                    // Copy, change, save and swap in under one lock: two changes racing each
                    // other (different fields) must both land, not the second over the first.
                    let changed = {
                        let mut config = runewatt.config.write();
                        let mut core = config.clone();
                        let changed = settings.update(changes, &mut core).map_err(WsError::from)?;
                        if changed.core {
                            core.save(runewatt.config_dir.as_deref())
                                .map_err(|e| WsError::new("unknown_error", e.to_string()))?;
                            *config = core;
                        }
                        changed
                    };
                    if changed.core {
                        runewatt.bus.fire("core_config_updated", json!({}), Default::default());
                        if let Some(b) = &bridge {
                            b.units_changed();
                        }
                    }
                    if changed.plugins
                        && let Some(p) = &plugins
                    {
                        p.set_policy(settings.effective().plugins.policy).await;
                    }
                    if changes.contains_key("network_discovery")
                        && let Some(p) = &plugins
                    {
                        p.set_discovery(settings.effective().plugins.discovery);
                    }
                    if changes.contains_key("plugin_auto_update")
                        && let Some(p) = &plugins
                    {
                        p.set_auto_update(settings.effective().plugins.auto_update);
                    }
                    if changed.bridge
                        && let Some(b) = &bridge
                    {
                        b.configure(settings.effective().ha);
                    }
                    // Turning code cards off stops the ones running now, not when their tokens end.
                    if changes.contains_key("code_cards") && !settings.effective().code_cards {
                        crate::code_cards::revoke(&auth, None);
                    }
                    tracing::info!(user = %req.user_id, keys = ?changes.keys().collect::<Vec<_>>(), "settings changed");
                    Ok(view_with_plugins(&settings, &runewatt.config.read(), plugins.as_deref()))
                }
                .boxed(),
            ),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn offsite_copies_can_go_to_a_plugin() {
        let s = spec("backup_offsite").unwrap();
        assert_eq!(s.check(&json!("plugin:acme.dropbox")).unwrap(), json!("plugin:acme.dropbox"));
        assert_eq!(s.check(&json!("s3")).unwrap(), json!("s3"));
        for bad in ["plugin:", "plugin:Acme.Dropbox", "plugin:nodot", "plugin:a..b", "ftp"] {
            assert!(s.check(&json!(bad)).is_err(), "{bad}");
        }
        // Only where a setting says so.
        assert!(spec("backup_every").unwrap().check(&json!("plugin:acme.dropbox")).is_err());
        let dir = tmp();
        let (settings, _) = Settings::load(dir.path(), ServerOptions::default());
        let mut core = CoreConfig::default();
        let changes = json!({"backup_offsite": "plugin:acme.gone"});
        settings.update(changes.as_object().unwrap(), &mut core).unwrap();
        let view = view_with_plugins(&settings, &core, None);
        let field = view["settings"].as_array().unwrap().iter().find(|v| v["key"] == "backup_offsite").unwrap();
        let labels: Vec<&str> =
            field["kind"]["choices"].as_array().unwrap().iter().filter_map(|c| c["label"].as_str()).collect();
        assert!(labels.contains(&"acme.gone (a plugin that isn't running)"), "{labels:?}");
    }

    #[test]
    fn every_setting_reads_back_what_it_writes() {
        let flags = ServerOptions::default();
        for s in specs() {
            assert!(PAGES.iter().any(|(p, ..)| *p == s.page), "{} has no page", s.key);
            assert!(!s.section.is_empty(), "{} has no section", s.key);
            if let Target::Server(get, set) = s.target {
                let v = get(&flags);
                let checked = s.check(&v).unwrap_or_else(|e| panic!("default of {} fails its own check: {e}", s.key));
                let mut o = flags.clone();
                set(&mut o, &checked);
                assert_eq!(get(&o), v, "{} doesn't round-trip", s.key);
            }
        }
        let core = CoreConfig::default();
        for s in specs() {
            if let Target::Core(get, _) = s.target {
                s.check(&get(&core)).unwrap_or_else(|e| panic!("default of {} fails its own check: {e}", s.key));
            }
        }
        let keys: std::collections::HashSet<_> = specs().iter().map(|s| s.key).collect();
        assert_eq!(keys.len(), specs().len(), "duplicate keys");
    }

    #[test]
    fn saved_settings_win_over_flags_and_reset_goes_back() {
        let dir = tmp();
        let flags = ServerOptions { config_dir: dir.path().into(), ..Default::default() };
        let (s, boot) = Settings::load(dir.path(), flags.clone());
        assert_eq!(boot.plugins.policy.max_entities, 500);
        let mut core = CoreConfig::default();
        let c = s
            .update(
                json!({"max_entities": 20, "lan_advertise_ip": "192.168.1.5", "demo": false}).as_object().unwrap(),
                &mut core,
            )
            .unwrap();
        assert!(c.plugins && !c.core);
        let now = s.effective();
        assert_eq!(now.plugins.policy.max_entities, 20);
        assert_eq!(now.plugins.policy.lan_advertise_ip, Some("192.168.1.5".parse().unwrap()));
        let view = s.view(&core);
        assert_eq!(view["restart_pending"], json!(["demo"]));

        // Saved across restarts.
        let (_, boot) = Settings::load(dir.path(), flags.clone());
        assert_eq!(boot.plugins.policy.max_entities, 20);
        assert!(!boot.demo);

        let c = s.update(json!({"max_entities": null}).as_object().unwrap(), &mut core).unwrap();
        assert!(c.plugins);
        assert_eq!(s.effective().plugins.policy.max_entities, 500);
    }

    #[test]
    fn the_lan_agent_setting() {
        let dir = tmp();
        let (s, _) = Settings::load(dir.path(), ServerOptions { config_dir: dir.path().into(), ..Default::default() });
        let mut core = CoreConfig::default();
        for (given, kept) in [
            ("/run/runewatt-agent/agent.sock", Some("/run/runewatt-agent/agent.sock")),
            (" tcp://10.0.0.2:9300 ", Some("tcp://10.0.0.2:9300")),
            ("", None),
        ] {
            let c = s.update(json!({ "lan_agent": given }).as_object().unwrap(), &mut core).unwrap();
            assert!(c.plugins, "{given}");
            assert_eq!(s.effective().plugins.policy.lan_agent.as_deref(), kept);
        }
    }

    #[test]
    fn bad_values_change_nothing() {
        let dir = tmp();
        let (s, _) = Settings::load(dir.path(), ServerOptions { config_dir: dir.path().into(), ..Default::default() });
        let mut core = CoreConfig::default();
        for bad in [
            json!({"max_entities": 0}),
            json!({"max_entities": "many"}),
            json!({"lan_advertise_ip": "not-an-ip"}),
            json!({"lan_agent": "tcp://nowhere"}),
            json!({"lan_extra_hosts": ["ok.lan", "bad host"]}),
            json!({"restart_base_s": 60, "restart_max_s": 5}),
            json!({"catalog_url": "http://insecure.example/index.json", "catalog_name": "x"}),
            json!({"catalog_url": "https://example.com/index.json"}),
            json!({"nope": 1}),
            json!({"time_zone": "Mars Standard"}),
            json!({"max_entities": 7, "location_name": ""}),
        ] {
            assert!(s.update(bad.as_object().unwrap(), &mut core).is_err(), "accepted {bad}");
        }
        assert_eq!(s.effective().plugins.policy.max_entities, 500);
        assert_eq!(core, CoreConfig::default());
    }

    #[test]
    fn home_settings_change_the_core_config() {
        let dir = tmp();
        let (s, _) = Settings::load(dir.path(), ServerOptions { config_dir: dir.path().into(), ..Default::default() });
        let mut core = CoreConfig::default();
        let c = s
            .update(
                json!({"location_name": "Cabin", "country": "nl", "external_url": ""}).as_object().unwrap(),
                &mut core,
            )
            .unwrap();
        assert!(c.core && !c.plugins);
        assert_eq!(core.location_name, "Cabin");
        assert_eq!(core.country.as_deref(), Some("NL"));
        let v = s.view(&core);
        let name = v["settings"].as_array().unwrap().iter().find(|x| x["key"] == "location_name").unwrap();
        assert_eq!((name["value"].clone(), name["saved"].clone()), (json!("Cabin"), json!(true)));
        s.update(json!({"location_name": null}).as_object().unwrap(), &mut core).unwrap();
        assert_eq!(core.location_name, "Home");
    }

    /// One field for where the home is, filled by pasting from a map.
    #[test]
    fn coordinates_take_what_a_map_gives() {
        let dir = tmp();
        let (s, _) = Settings::load(dir.path(), ServerOptions { config_dir: dir.path().into(), ..Default::default() });
        let mut core = CoreConfig::default();
        let shown = |s: &Settings, core: &CoreConfig| {
            let v = s.view(core);
            v["settings"].as_array().unwrap().iter().find(|x| x["key"] == "coordinates").unwrap()["value"].clone()
        };
        let link = "https://www.google.com/maps/place/Dam/@52.37,4.88,17z/data=!3m1!4b1!8m2!3d41.8781136!4d-87.6297982";
        s.update(json!({"coordinates": link}).as_object().unwrap(), &mut core).unwrap();
        assert_eq!((core.latitude, core.longitude), (41.8781136, -87.6297982));
        assert_eq!(shown(&s, &core), json!("41.8781136, -87.6297982"));
        s.update(json!({"coordinates": [-33.8688, 151.2093]}).as_object().unwrap(), &mut core).unwrap();
        assert_eq!((core.latitude, core.longitude), (-33.8688, 151.2093));

        let e = s.update(json!({"coordinates": "my house"}).as_object().unwrap(), &mut core).unwrap_err();
        assert!(e.text().contains("Coordinates: paste coordinates"), "{e}");
        assert_eq!((e.key, e.args["setting"].as_str()), ("coordinates", Some("coordinates")));
        assert_eq!((core.latitude, core.longitude), (-33.8688, 151.2093));
        s.update(json!({"coordinates": null}).as_object().unwrap(), &mut core).unwrap();
        let home = CoreConfig::default();
        assert_eq!((core.latitude, core.longitude), (home.latitude, home.longitude));
    }

    #[test]
    fn disabled_demo_is_hidden_and_cannot_be_enabled_by_saved_or_api_settings() {
        let dir = tmp();
        let store = runewatt_core::storage::Store::new(Some(dir.path()), STORE_KEY, 1, 1).unwrap();
        store.save(&json!({"demo": true})).unwrap();
        let (settings, boot) = Settings::load(
            dir.path(),
            ServerOptions { demo: false, config_dir: dir.path().into(), ..Default::default() },
        );
        assert!(!boot.demo);
        let mut core = CoreConfig::default();
        assert!(settings.view(&core)["settings"].as_array().unwrap().iter().all(|s| s["key"] != "demo"));
        assert!(settings.update(json!({"demo": true}).as_object().unwrap(), &mut core).is_err());
    }

    #[test]
    fn unknown_or_invalid_saved_settings_are_dropped() {
        let dir = tmp();
        let store = runewatt_core::storage::Store::new(Some(dir.path()), STORE_KEY, 1, 1).unwrap();
        store.save(&json!({"max_entities": 42, "from_the_future": true, "max_timers": -3, "plugin_experimental_async": false})).unwrap();
        let (_, boot) =
            Settings::load(dir.path(), ServerOptions { config_dir: dir.path().into(), ..Default::default() });
        assert_eq!(boot.plugins.policy.max_entities, 42);
        assert_eq!(boot.plugins.policy.max_timers, 64);
        assert!(boot.plugins.policy.experimental_async, "retired toggle must not disable automatic async support");
        assert!(spec("plugin_experimental_async").is_none());
    }

    /// "As soon as one is out" is gone: Update now does that. A server saved with it keeps
    /// updating by itself, nightly at the hour set, and the choice is refused from now on.
    #[test]
    fn updates_saved_as_soon_as_one_is_out_go_nightly() {
        let dir = tmp();
        let store = runewatt_core::storage::Store::new(Some(dir.path()), STORE_KEY, 1, 1).unwrap();
        store.save(&json!({"server_updates": "now", "server_update_hour": 3})).unwrap();
        let (s, boot) =
            Settings::load(dir.path(), ServerOptions { config_dir: dir.path().into(), ..Default::default() });
        assert_eq!(boot.updates.mode, "nightly");
        assert_eq!(boot.updates.hour, 3);
        let mut core = CoreConfig::default();
        assert!(s.update(json!({"server_updates": "now"}).as_object().unwrap(), &mut core).is_err());
        assert_eq!(s.effective().updates.mode, "nightly");
    }

    /// Saved settings that can't be read (here a folder where the file should be: a disk or
    /// permissions error) aren't saved over: Runewatt runs on its flags and refuses changes
    /// until a restart can read them. Damaged ones (a copy kept aside) are replaced as usual.
    #[test]
    fn unreadable_saved_settings_are_never_saved_over() {
        let dir = tmp();
        let flags = || ServerOptions { config_dir: dir.path().into(), ..Default::default() };
        let file = dir.path().join(".storage").join(STORE_KEY);
        std::fs::create_dir_all(&file).unwrap();
        let (s, boot) = Settings::load(dir.path(), flags());
        assert_eq!(boot.plugins.policy.max_entities, flags().plugins.policy.max_entities);
        let mut core = CoreConfig::default();
        let e = s.update(json!({"max_entities": 42}).as_object().unwrap(), &mut core).unwrap_err();
        assert!(e.text().contains("couldn't be read"), "{e}");
        assert!(file.is_dir());

        std::fs::remove_dir(&file).unwrap();
        std::fs::write(&file, b"\0\0\0 not json").unwrap();
        let (s, _) = Settings::load(dir.path(), flags());
        s.update(json!({"max_entities": 42}).as_object().unwrap(), &mut core).unwrap();
        assert_eq!(Settings::load(dir.path(), flags()).1.plugins.policy.max_entities, 42);
    }

    /// Every refusal the code makes has its English, so the app has a key to translate it by.
    #[test]
    fn every_refusal_has_its_english() {
        let src = include_str!("settings.rs");
        let keys: Vec<&str> = REFUSALS.iter().map(|(k, _)| *k).collect();
        let mut used = 0;
        for pat in ["Refusal::new(\"", "bad(\""] {
            for (i, _) in src.match_indices(pat) {
                let rest = &src[i + pat.len()..];
                let key = &rest[..rest.find('"').unwrap()];
                assert!(keys.contains(&key), "no English for refusal {key:?}");
                used += 1;
            }
        }
        assert!(used > 40, "found {used}");
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), keys.len(), "a key is listed twice");
        let e = Refusal::new("range").about("max_entities").with("min", "1").with("max", "10");
        assert_eq!(e.text(), format!("{}: must be from 1 to 10", spec("max_entities").unwrap().label));
        let w = WsError::from(e);
        assert_eq!(w.translation.unwrap().0, "srv.err.range");
        assert_eq!(w.message, format!("{}: must be from 1 to 10", spec("max_entities").unwrap().label));
    }

    /// The web app translates refusals by key: `web/src/settings/refusals.json` is [`REFUSALS`],
    /// which `en.json` must match. Rewritten (and the test fails once) when it drifts.
    #[test]
    fn web_refusals_are_current() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/settings/refusals.json");
        // Sorted whatever serde_json's features are (`preserve_order` comes and goes with the build).
        let map: std::collections::BTreeMap<&str, &str> = REFUSALS.iter().copied().collect();
        let text = serde_json::to_string_pretty(&map).unwrap() + "\n";
        let old = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        if old != text {
            std::fs::write(&path, &text).unwrap();
            panic!("{} was out of date and has been rewritten; check it in", path.display());
        }
    }

    /// The web app's demo mode shows the real settings: `web/src/settings/demo-settings.json`
    /// is this view with default values. Rewritten (and the test fails once) when it drifts.
    #[test]
    fn web_demo_settings_are_current() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/settings/demo-settings.json");
        let flags = ServerOptions { config_dir: "/config".into(), ..Default::default() };
        let s = Settings {
            dir: None,
            boot: flags.clone(),
            flags,
            saved: Mutex::new(Map::new()),
            unreadable: false,
            apply_requested: tokio::sync::Notify::new(),
        };
        let text = serde_json::to_string_pretty(&s.view(&CoreConfig::default())).unwrap() + "\n";
        let old = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        if old != text {
            std::fs::write(&path, &text).unwrap();
            panic!("{} was out of date and has been rewritten; check it in", path.display());
        }
    }
}
