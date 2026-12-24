//! Signed, declarative setup metadata. Installation never implies connectivity.
use crate::{Error, Manifest, error::Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(rename = "PluginSetup"))]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub instructions: String,
    pub status_entity: StatusEntity,
    pub test_service: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<SetupAction>,
    /// Short plain-text steps, shown as a numbered list under the instructions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    /// Pages to open while setting up, such as where to create a key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<SetupLink>,
    /// Settings that get a "How to get this" disclosure with the steps and links, such as
    /// the API key the steps explain how to create.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub help_fields: Vec<String>,
    /// Browser sign-in whose redirect Runewatt catches (format 1.8): see [`SetupOAuth`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub oauth: Option<SetupOAuth>,
}

/// A sign-in in the browser (an OAuth authorization code) that comes back to Runewatt itself.
///
/// When the panel runs `start`, Runewatt passes the plugin `{"redirect_uri","state"}`: the
/// redirect is Runewatt's own `/api/runewatt/oauth/callback` at the address the browser is
/// using, and `state` is a random value Runewatt keeps for ten minutes. The plugin puts both in
/// its authorization address. When the provider sends the browser back, Runewatt matches the
/// state, forgets it (it works once), and calls `finish` with `{"callback_url"}`: the whole
/// address it came back to, with the code. Then the browser returns to the plugin's settings.
/// Without that data (an older server, or a call from elsewhere) the plugin keeps its own way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct SetupOAuth {
    /// The setup action that starts sign-in; it must be one of `actions`.
    pub start: String,
    /// The service that takes the callback. It need not be a setup action.
    pub finish: String,
}

/// A page to open while setting up. `url` is either a fixed `https` address on a host the
/// plugin already reaches (see [`declared_host`]), or `http(s)://{config.<field>}/...` with a
/// non-secret string setting as the whole host, a setting the plugin's own capabilities reach.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct SetupLink {
    pub title: String,
    pub url: String,
    /// Offer a QR code of the address, to open it on a phone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub qr: bool,
}

pub const MAX_STEPS: usize = 8;
pub const MAX_STEP_LEN: usize = 300;
pub const MAX_LINKS: usize = 4;
pub const MAX_LINK_TITLE_LEN: usize = 80;
pub const MAX_LINK_URL_LEN: usize = 512;
pub const MAX_HELP_FIELDS: usize = 4;

/// Hosts that serve many unrelated owners' subdomains: a link must name the declared host
/// itself there, never a neighbor under the same name.
const SHARED_SITES: &[&str] = &[
    "amazonaws.com",
    "appspot.com",
    "azureedge.net",
    "azurewebsites.net",
    "blogspot.com",
    "cloudfront.net",
    "ddns.net",
    "duckdns.org",
    "firebaseapp.com",
    "fly.dev",
    "github.io",
    "gitlab.io",
    "herokuapp.com",
    "netlify.app",
    "ngrok-free.app",
    "ngrok.io",
    "onrender.com",
    "pages.dev",
    "vercel.app",
    "web.app",
    "windows.net",
    "workers.dev",
];

/// The registered name a host belongs to: its last two labels, or three under a country's
/// shared second level (`example.co.uk`). An approximation of the public suffix list that is
/// enough for the hosts official plugins name; [`SHARED_SITES`] covers shared hosting.
fn site(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').collect();
    let n = labels.len();
    let shared_second = n >= 3
        && labels[n - 1].len() == 2
        && ["ac", "co", "com", "edu", "go", "gov", "gv", "ne", "net", "or", "org"].contains(&labels[n - 2]);
    let keep = if shared_second { 3 } else { 2 };
    labels[n.saturating_sub(keep)..].join(".")
}

/// May a fixed setup link go to `host`? Only to the provider the plugin already talks to: a
/// host in its `network.allow` list (or under one of its `*.` patterns), or another host of
/// the same registered name (`pushover.net` for `api.pushover.net`), never across shared
/// hosting. A plugin without internet access gets no fixed links.
pub fn declared_host(m: &Manifest, host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    m.network.allow.iter().filter(|p| crate::manifest::network_config_key(p).is_none()).any(|p| {
        let body = p.strip_prefix("*.").unwrap_or(p).to_ascii_lowercase();
        let s = site(&body);
        host == body
            || (p.starts_with("*.") && host.ends_with(&format!(".{body}")))
            || (s.contains('.') && !SHARED_SITES.contains(&s.as_str()) && site(&host) == s)
    })
}

/// Why a setup link is refused, if it is.
pub fn link_problem(m: &Manifest, l: &SetupLink) -> Option<String> {
    let text_ok = |v: &str, max| !v.trim().is_empty() && v.len() <= max && !v.chars().any(char::is_control);
    if !text_ok(&l.title, MAX_LINK_TITLE_LEN) {
        return Some(format!("a link title is 1 to {MAX_LINK_TITLE_LEN} characters of plain text"));
    }
    let url = l.url.as_str();
    if url.len() > MAX_LINK_URL_LEN || !url.chars().all(|c| c.is_ascii_graphic()) {
        return Some(format!("link {url:?}: up to {MAX_LINK_URL_LEN} printable ASCII characters, no spaces"));
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Some(format!("link {url:?}: must be an absolute address"));
    };
    let (parsed, field) = if let Some(after) = rest.strip_prefix("{config.") {
        let Some((field, tail)) = after.split_once('}') else {
            return Some(format!("link {url:?}: unclosed placeholder"));
        };
        if !(tail.is_empty() || tail.starts_with(['/', '?', '#'])) || tail.contains(['{', '}']) {
            return Some(format!("link {url:?}: a placeholder must be the whole host, and only one"));
        }
        if !matches!(scheme, "http" | "https") {
            return Some(format!("link {url:?}: must be http or https"));
        }
        if let Some(why) = placeholder_problem(m, field) {
            return Some(format!("link {url:?}: {why}"));
        }
        (url::Url::parse(&format!("{scheme}://placeholder.invalid{tail}")), Some(field))
    } else {
        if url.contains(['{', '}']) {
            return Some(format!("link {url:?}: a placeholder may only be the whole host"));
        }
        if scheme != "https" {
            return Some(format!("link {url:?}: a fixed address must be https"));
        }
        (url::Url::parse(url), None)
    };
    let Ok(parsed) = parsed else { return Some(format!("link {url:?}: not a valid address")) };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Some(format!("link {url:?}: no credentials in a link"));
    }
    if parsed.port().is_some() {
        return Some(format!("link {url:?}: no port; a setting's value may carry one"));
    }
    match (field, parsed.host()) {
        (Some(_), Some(url::Host::Domain("placeholder.invalid"))) => None,
        (None, Some(url::Host::Domain(host))) if declared_host(m, host) => None,
        (None, Some(url::Host::Domain(host))) => {
            Some(format!("link {url:?}: {host} is not among the hosts in network.allow (or their registered name)"))
        }
        _ => Some(format!("link {url:?}: must name a host")),
    }
}

/// Why `{config.<field>}` may not be a link's host, if it may not: it must be a string
/// setting that isn't a secret, and one the plugin's own capabilities or `network.allow`
/// reach, so the link goes to a device or server the plugin already talks to.
fn placeholder_problem(m: &Manifest, field: &str) -> Option<String> {
    let prop = m.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(|p| p.get(field));
    let Some(prop) = prop else { return Some(format!("{field} is not a setting in config_schema")) };
    if prop.get("type").and_then(serde_json::Value::as_str) != Some("string") {
        return Some(format!("{field} must be a string setting"));
    }
    if crate::config_schema::secret_fields(m).iter().any(|f| f == field) {
        return Some(format!("{field} is a secret and can never go into a link or QR code"));
    }
    let needle = format!("{{config.{field}}}");
    if !m.capabilities.iter().any(|c| c.capability.contains(&needle)) && !m.network.allow.contains(&needle) {
        return Some(format!("{field} is not a host the plugin's capabilities reach"));
    }
    None
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct StatusEntity {
    pub domain: String,
    pub unique_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct SetupAction {
    pub service: String,
    pub title: String,
    pub description: String,
}

pub fn validate(m: &Manifest) -> Result<()> {
    let Some(s) = &m.setup else { return Ok(()) };
    let text = |v: &str, max| !v.trim().is_empty() && v.len() <= max && !v.chars().any(char::is_control);
    let own_service = |v: &str| {
        v.split_once('.').is_some_and(|(d, n)| {
            m.domains.iter().any(|domain| domain == d)
                && !n.is_empty()
                && n.len() <= 64
                && n.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        })
    };
    if m.is_theme_pack()
        || !text(&s.instructions, 2000)
        || !m.entity_domains.contains(&s.status_entity.domain)
        || !text(&s.status_entity.unique_id, 255)
        || !own_service(&s.test_service)
        || s.actions.len() > 4
    {
        return Err(Error::Manifest("invalid setup metadata or service outside the plugin's domains".into()));
    }
    let mut services = std::collections::BTreeSet::from([s.test_service.as_str()]);
    for a in &s.actions {
        if !own_service(&a.service)
            || !services.insert(&a.service)
            || !text(&a.title, 100)
            || !text(&a.description, 1000)
        {
            return Err(Error::Manifest("invalid or duplicate setup action".into()));
        }
    }
    if let Some(o) = &s.oauth
        && (!s.actions.iter().any(|a| a.service == o.start)
            || !own_service(&o.finish)
            || o.finish == o.start
            || o.finish == s.test_service)
    {
        return Err(Error::Manifest(
            "setup.oauth: start must be a setup action and finish another service of the plugin's own".into(),
        ));
    }
    if s.steps.len() > MAX_STEPS || s.steps.iter().any(|t| !text(t, MAX_STEP_LEN)) {
        return Err(Error::Manifest(format!(
            "setup.steps: at most {MAX_STEPS} steps of 1 to {MAX_STEP_LEN} characters of plain text"
        )));
    }
    if s.links.len() > MAX_LINKS {
        return Err(Error::Manifest(format!("setup.links: at most {MAX_LINKS} links")));
    }
    if let Some(why) = s.links.iter().find_map(|l| link_problem(m, l)) {
        return Err(Error::Manifest(format!("setup.links: {why}")));
    }
    let props = m.config_schema.as_ref().and_then(|c| c.get("properties"));
    let mut fields = std::collections::BTreeSet::new();
    if s.help_fields.len() > MAX_HELP_FIELDS
        || (!s.help_fields.is_empty() && s.steps.is_empty() && s.links.is_empty())
        || s.help_fields.iter().any(|f| !fields.insert(f) || props.and_then(|p| p.get(f)).is_none())
    {
        return Err(Error::Manifest(format!(
            "setup.help_fields: up to {MAX_HELP_FIELDS} different settings from config_schema, with steps or links to show"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn setup_cannot_invoke_foreign_services_or_read_foreign_domains() {
        let mut m: Manifest = serde_json::from_value(json!({"manifest_version":1,"id":"runewatt.test",
            "name":"Test","version":"0.1.0","api":"0.2.0","domains":["example"],"entity_domains":["sensor"],
            "setup":{"instructions":"Enter the address, then test.","status_entity":{"domain":"sensor","unique_id":"connection"},
                "test_service":"example.test_connection","actions":[{"service":"example.pair","title":"Pair","description":"Press the link button first."}]}})).unwrap();
        validate(&m).unwrap();
        let good = m.clone();
        m.setup.as_mut().unwrap().test_service = "lock.unlock".into();
        assert!(validate(&m).is_err());
        m = good.clone();
        m.setup.as_mut().unwrap().status_entity.domain = "lock".into();
        assert!(validate(&m).is_err());
        m = good.clone();
        m.setup.as_mut().unwrap().actions[0].service = "example.test_connection".into();
        assert!(validate(&m).is_err());
        m = good.clone();
        let oauth = |start: &str, finish: &str| Some(SetupOAuth { start: start.into(), finish: finish.into() });
        m.setup.as_mut().unwrap().oauth = oauth("example.pair", "example.finish");
        validate(&m).unwrap();
        for (start, finish) in [
            ("example.finish", "example.pair"),
            ("example.pair", "example.pair"),
            ("example.pair", "example.test_connection"),
            ("example.pair", "lock.unlock"),
        ] {
            m.setup.as_mut().unwrap().oauth = oauth(start, finish);
            assert!(validate(&m).is_err(), "{start} {finish}");
        }
        m = good;
        m.setup = None;
        assert!(serde_json::to_value(m).unwrap().get("setup").is_none(), "old package digests stay stable");
    }

    fn with_links(links: serde_json::Value, steps: serde_json::Value) -> Manifest {
        serde_json::from_value(json!({"manifest_version":1,"id":"runewatt.test","name":"Test","version":"0.1.0",
            "api":"0.2.0","domains":["example"],"entity_domains":["sensor"],
            "capabilities":[{"capability":"lan:http:{config.host}","reason":"Reads the console."},
                {"capability":"network:http","reason":"Sends notifications."}],
            "network":{"allow":["api.example.com","*.example-cdn.net","sub.example.co.uk","cognito.us-east-1.amazonaws.com","{config.server}"]},
            "config_schema":{"type":"object","properties":{
                "host":{"type":"string"},"server":{"type":"string"},"label":{"type":"string"},
                "hosts":{"type":"array","items":{"type":"string"}},
                "api_key":{"type":"string","format":"password"},"pass_phrase":{"type":"string","format":"password"},
                "port":{"type":"integer"}}},
            "setup":{"instructions":"Enter the address, then test.","status_entity":{"domain":"sensor","unique_id":"connection"},
                "test_service":"example.test_connection","steps":steps,"links":links}})).unwrap()
    }

    fn link(url: &str) -> Result<()> {
        validate(&with_links(json!([{"title":"Open it","url":url,"qr":true}]), json!([])))
    }

    #[test]
    fn steps_and_links_are_bounded() {
        let steps: Vec<String> = (1..=8).map(|i| format!("Step {i}.")).collect();
        let links: Vec<_> = (0..4).map(|_| json!({"title":"Create a key","url":"https://example.com/keys"})).collect();
        validate(&with_links(json!(links), json!(steps))).unwrap();
        let mut too_many = steps.clone();
        too_many.push("Nine.".into());
        assert!(validate(&with_links(json!([]), json!(too_many))).is_err());
        assert!(validate(&with_links(json!([]), json!(["x".repeat(301)]))).is_err());
        validate(&with_links(json!([]), json!(["x".repeat(300)]))).unwrap();
        assert!(validate(&with_links(json!([]), json!([" "]))).is_err());
        assert!(validate(&with_links(json!([]), json!(["Line one\nline two"]))).is_err());
        let mut five = links.clone();
        five.push(json!({"title":"Fifth","url":"https://example.com/"}));
        assert!(validate(&with_links(json!(five), json!([]))).is_err());
        let titled = |t: &str| validate(&with_links(json!([{"title":t,"url":"https://example.com/"}]), json!([])));
        titled(&"t".repeat(80)).unwrap();
        assert!(titled(&"t".repeat(81)).is_err());
        assert!(titled("").is_err());
        assert!(
            serde_json::from_value::<SetupLink>(json!({"title":"x","url":"https://example.com/","script":"x"}))
                .is_err()
        );
        assert!(link(&format!("https://example.com/{}", "a".repeat(512))).is_err());
    }

    #[test]
    fn placeholders_are_whole_hosts_of_non_secret_reached_settings() {
        link("https://{config.host}/protect/").unwrap();
        link("http://{config.host}").unwrap();
        link("https://{config.host}?page=keys#top").unwrap();
        link("https://{config.server}/settings").unwrap(); // reached through network.allow
        // Secrets never go into a link or QR code, by format or by name.
        assert!(link("https://{config.api_key}/").is_err());
        assert!(link("https://{config.pass_phrase}/").is_err());
        // Settings the plugin doesn't talk to, missing settings and non-strings.
        assert!(link("https://{config.label}/").is_err());
        assert!(link("https://{config.missing}/").is_err());
        assert!(link("https://{config.hosts}/").is_err());
        assert!(link("https://{config.port}/").is_err());
        // Only the whole host, only once.
        assert!(link("https://{config.host}.evil.example/").is_err());
        assert!(link("https://{config.host}@evil.example/").is_err());
        assert!(link("https://{config.host}:8443/").is_err());
        assert!(link("https://evil.example/?h={config.host}").is_err());
        assert!(link("https://{config.host}/{config.host}").is_err());
        assert!(link("https://user@{config.host}/").is_err());
        assert!(link("https://{config.host").is_err());
        assert!(link("ftp://{config.host}/").is_err());
        assert!(link("javascript://{config.host}/").is_err());
    }

    #[test]
    fn fixed_links_are_https_to_hosts_the_plugin_reaches() {
        link("https://api.example.com/keys").unwrap();
        link("https://example.com/apps").unwrap(); // the same registered name as api.example.com
        link("https://developer.example.com/").unwrap();
        link("https://files.example-cdn.net/").unwrap(); // under a *. pattern
        link("https://example-cdn.net/").unwrap();
        link("https://www.example.co.uk/tokens").unwrap();
        link("https://cognito.us-east-1.amazonaws.com/").unwrap(); // the exact host
        // Plain http, other schemes, credentials, ports, addresses and odd characters.
        assert!(link("http://api.example.com/keys").is_err());
        assert!(link("javascript:alert(1)").is_err());
        assert!(link("data:text/html,hi").is_err());
        assert!(link("https://user:pass@api.example.com/").is_err());
        assert!(link("https://user@api.example.com/").is_err());
        assert!(link("https://api.example.com:8443/").is_err());
        assert!(link("https://93.184.216.34/").is_err());
        assert!(link("https://api.example.com/a b").is_err());
        assert!(link("https://ex\u{e4}mple.com/").is_err());
        assert!(link("//example.com/").is_err());
        assert!(link("api.example.com/keys").is_err());
        // Hosts the plugin never talks to, other names under a shared second level or
        // shared hosting, and look-alikes.
        assert!(link("https://evil.example/").is_err());
        assert!(link("https://example.com.evil.example/").is_err());
        assert!(link("https://other.co.uk/").is_err());
        assert!(link("https://evil.us-east-1.amazonaws.com/").is_err());
        assert!(link("https://amazonaws.com/").is_err());
        assert!(link("https://notexample.com/").is_err());
    }

    #[test]
    fn help_fields_name_settings_and_need_something_to_show() {
        let mut m = with_links(json!([]), json!(["Create a key."]));
        m.setup.as_mut().unwrap().help_fields = vec!["api_key".into(), "host".into()];
        validate(&m).unwrap();
        m.setup.as_mut().unwrap().help_fields = vec!["api_key".into(), "api_key".into()];
        assert!(validate(&m).is_err());
        m.setup.as_mut().unwrap().help_fields = vec!["missing".into()];
        assert!(validate(&m).is_err());
        m.setup.as_mut().unwrap().help_fields = vec!["api_key".into()];
        m.setup.as_mut().unwrap().steps.clear();
        assert!(validate(&m).is_err());
    }

    /// Every official plugin's setup steps and links pass, and the ones that explain a key
    /// stay in place.
    #[test]
    fn official_setup_guides_validate() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let mut guided = std::collections::BTreeSet::new();
        for e in std::fs::read_dir(&root).unwrap() {
            let Ok(bytes) = std::fs::read(e.unwrap().path().join("pkg/runewatt-plugin.json")) else { continue };
            let m: Manifest = serde_json::from_slice(&bytes).unwrap();
            validate(&m).unwrap_or_else(|e| panic!("{}: {e}", m.id));
            if m.setup.as_ref().is_some_and(|s| !s.steps.is_empty()) {
                guided.insert(m.id);
            }
        }
        for id in ["runewatt.unifi_protect", "runewatt.unifi", "runewatt.pushover", "runewatt.lg-thinq"] {
            assert!(guided.contains(id), "{id} lost its setup steps");
        }
    }

    #[test]
    fn a_plugin_without_internet_access_gets_no_fixed_links() {
        let mut m = with_links(json!([{"title":"Docs","url":"https://example.com/"}]), json!([]));
        m.network.allow.clear();
        assert!(validate(&m).is_err());
        m.setup.as_mut().unwrap().links[0].url = "https://{config.host}/".into();
        validate(&m).unwrap();
    }
}
