//! Settings, the Tesla account sign-in (authorization code with PKCE, handed over by pasting
//! the address the browser was sent back to) and the Fleet API's regions. Nothing here talks
//! to the network.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::util::{base64_decode, base64url_encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

pub const AUTHORIZE: &str = "https://auth.tesla.com/oauth2/v3/authorize";
pub const TOKEN: &str = "https://fleet-auth.prd.vn.cloud.tesla.com/oauth2/v3/token";
/// North America and Asia-Pacific (except China).
pub const NA: &str = "https://fleet-api.prd.na.vn.cloud.tesla.com";
/// Europe, the Middle East and Africa.
pub const EU: &str = "https://fleet-api.prd.eu.vn.cloud.tesla.com";
pub const REGIONS: [&str; 2] = [NA, EU];
/// Read the car's data and location, and send commands (including charging ones).
pub const SCOPES: &str =
    "openid offline_access vehicle_device_data vehicle_location vehicle_cmds vehicle_charging_cmds";
/// What the app asks for when it registers its domain.
pub const PARTNER_SCOPES: &str = "openid vehicle_device_data vehicle_cmds vehicle_charging_cmds";
/// A loopback address nobody needs to serve: the page doesn't have to load, only its address
/// is copied back.
pub const DEFAULT_REDIRECT: &str = "http://localhost:8888/callback";
/// How long a started sign-in may be finished in.
pub const PENDING_MS: u64 = 600_000;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Cfg {
    pub client_id: String,
    pub client_secret: String,
    pub domain: String,
    pub redirect_uri: String,
    pub callback_url: String,
    pub vehicles: Vec<String>,
    pub active_minutes: u64,
}

impl Cfg {
    pub fn client(&self) -> &str {
        self.client_id.trim()
    }
    pub fn secret(&self) -> &str {
        self.client_secret.trim()
    }
    pub fn redirect(&self) -> &str {
        match self.redirect_uri.trim() {
            "" => DEFAULT_REDIRECT,
            r => r,
        }
    }
    /// The public domain the key is served from, as Tesla wants it: a lower-case host name.
    /// An address pasted with `https://` and a trailing slash is taken too.
    pub fn domain(&self) -> Result<String> {
        let raw = self.domain.trim();
        let host = raw.strip_prefix("https://").unwrap_or(raw).trim_end_matches('/').to_ascii_lowercase();
        let labels: Vec<&str> = host.split('.').collect();
        let ok = host.len() <= 253
            && labels.len() >= 2
            && labels.iter().all(|l| {
                !l.is_empty()
                    && l.len() <= 63
                    && !l.starts_with('-')
                    && !l.ends_with('-')
                    && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            && !labels.last().is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()));
        if !ok {
            bail!(
                "Enter the public host name Runewatt is reached at from the internet, like home.example.com (no https://, path or port)."
            );
        }
        Ok(host)
    }
    /// Minutes between full reads while the car is awake and busy (driving, charging, climate).
    pub fn active_interval_ms(&self) -> u64 {
        let m = if self.active_minutes == 0 { 5 } else { self.active_minutes.clamp(1, 60) };
        m * 60_000
    }
    /// The cars to show, by VIN (upper case). Empty: every car on the account.
    pub fn wanted(&self) -> Vec<String> {
        self.vehicles.iter().map(|v| v.trim().to_ascii_uppercase()).filter(|v| !v.is_empty()).collect()
    }
    /// Tokens and a started sign-in belong to this exact app and redirect address.
    pub fn binding(&self) -> String {
        format!("{:x}", Sha256::digest(json!([self.client(), self.redirect()]).to_string().as_bytes()))
    }
    /// What signing in needs: the app's ID and secret and a redirect address.
    pub fn validate(&self) -> Result<()> {
        let id = self.client();
        if id.is_empty() || id.len() > 100 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            bail!("Enter the Client ID of your Tesla developer app in Settings.");
        }
        if self.secret().is_empty() {
            bail!("Enter the Client Secret of your Tesla developer app in Settings.");
        }
        check_redirect(self.redirect())
    }
}

/// HTTPS, or plain HTTP to this computer (`localhost` or a loopback address).
pub fn check_redirect(raw: &str) -> Result<()> {
    let u = Url::parse(raw).map_err(|_| Error::msg("Enter the redirect URI registered in your Tesla app."))?;
    if !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() {
        bail!("Use a redirect URI without a user name, a query or a fragment.");
    }
    match (u.scheme(), u.host_str()) {
        ("https", Some(_)) => Ok(()),
        ("http", Some("localhost" | "127.0.0.1" | "[::1]")) => Ok(()),
        _ => bail!("The redirect URI must use HTTPS, or HTTP on localhost."),
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    pub expires: u64,
    pub binding: String,
    /// The Fleet API address of the account's region.
    pub base: String,
}

#[derive(Serialize, Deserialize)]
pub struct Pending {
    pub state: String,
    pub verifier: String,
    pub expires: u64,
    pub binding: String,
}

impl Pending {
    /// A sign-in started now, from 80 random bytes: 32 for the state, 48 for the verifier.
    pub fn new(cfg: &Cfg, random: &[u8; 80], now: u64) -> Self {
        Self {
            state: random[..32].iter().map(|b| format!("{b:02x}")).collect(),
            verifier: base64url_encode(&random[32..]),
            expires: now.saturating_add(PENDING_MS),
            binding: cfg.binding(),
        }
    }
    pub fn live(&self, cfg: &Cfg, now: u64) -> bool {
        now < self.expires && self.binding == cfg.binding()
    }
}

/// The PKCE S256 challenge for a verifier.
pub fn challenge(verifier: &str) -> String {
    base64url_encode(&Sha256::digest(verifier.as_bytes()))
}

/// Where the owner signs in to Tesla.
pub fn sign_in_url(cfg: &Cfg, pending: &Pending) -> Url {
    let mut url = Url::parse(AUTHORIZE).expect("constant URL");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", cfg.client())
        .append_pair("redirect_uri", cfg.redirect())
        .append_pair("scope", SCOPES)
        .append_pair("state", &pending.state)
        .append_pair("code_challenge", &challenge(&pending.verifier))
        .append_pair("code_challenge_method", "S256")
        .append_pair("prompt_missing_scopes", "true");
    url
}

/// The authorization code in the pasted address, once it's checked to be the answer to this
/// sign-in: the registered address, the state it was sent with, exactly one code.
pub fn callback_code(cfg: &Cfg, pending: &Pending, callback: &str, now: u64) -> Result<String> {
    if !pending.live(cfg, now) {
        bail!("Sign-in expired or the settings changed. Start sign-in again.");
    }
    let expected = Url::parse(cfg.redirect()).map_err(|_| Error::msg("The redirect URI isn't valid."))?;
    let actual = Url::parse(callback.trim())
        .map_err(|_| Error::msg("Paste the complete address from the browser into Callback URL."))?;
    if actual.scheme() != expected.scheme()
        || actual.host_str() != expected.host_str()
        || actual.port_or_known_default() != expected.port_or_known_default()
        || actual.path() != expected.path()
        || !actual.username().is_empty()
        || actual.password().is_some()
    {
        bail!("The Callback URL doesn't start with the redirect URI in Settings.");
    }
    let pairs: Vec<_> = actual.query_pairs().collect();
    let one = |key: &str| -> Option<String> {
        let mut found = pairs.iter().filter(|(k, _)| k == key);
        match (found.next(), found.next()) {
            (Some((_, v)), None) => Some(v.to_string()),
            _ => None,
        }
    };
    if one("state").as_deref() != Some(pending.state.as_str()) {
        bail!("The sign-in state doesn't match. Start sign-in again.");
    }
    if let Some(error) = one("error") {
        if error == "access_denied" {
            bail!("Access was declined on Tesla's page. Start sign-in again and allow access.");
        }
        bail!("Tesla didn't approve this sign-in. Start sign-in again.");
    }
    one("code")
        .filter(|c| !c.is_empty() && c.len() <= 4096)
        .ok_or_else(|| Error::msg("The Callback URL must contain one authorization code."))
}

/// The Fleet API region named in an access token (`ou_code`: `NA` or `EU`), when it says.
/// Only a hint for where to send requests: the token itself is never checked here.
pub fn token_region(access: &str) -> Option<&'static str> {
    let body = access.split('.').nth(1)?;
    let v: Value = serde_json::from_slice(&base64_decode(body)?).ok()?;
    match v["ou_code"].as_str()?.to_ascii_uppercase().as_str() {
        "NA" => Some(NA),
        "EU" => Some(EU),
        _ => None,
    }
}

/// One of the Fleet API addresses this plugin may use, from an answer that names one
/// (`users/region`, or a 421 "use base URL" reply). China's isn't one.
pub fn known_base(text: &str) -> Option<&'static str> {
    let t = text.to_ascii_lowercase();
    REGIONS.into_iter().find(|b| t.contains(&b[8..]))
}

/// The link that adds this app's key to a car in the Tesla app.
pub fn pairing_link(domain: &str) -> String {
    format!("https://tesla.com/_ak/{domain}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Cfg {
        Cfg {
            client_id: "3b9a2c1e-8d4f-4e1a-9c2b-5f6a7b8c9d0e".into(),
            client_secret: "ta-secret.abc".into(),
            domain: "home.example.com".into(),
            ..Cfg::default()
        }
    }

    #[test]
    fn checks_the_app_and_redirect() {
        cfg().validate().unwrap();
        assert!(Cfg { client_id: "".into(), ..cfg() }.validate().is_err());
        assert!(Cfg { client_id: "a b".into(), ..cfg() }.validate().is_err());
        assert!(Cfg { client_secret: " ".into(), ..cfg() }.validate().is_err());
        for ok in ["http://localhost:8888/callback", "http://127.0.0.1:9000/cb", "https://example.net/tesla"] {
            check_redirect(ok).unwrap();
        }
        for bad in ["http://192.168.1.5/cb", "https://e.net/cb?x=1", "https://e.net/cb#x", "ftp://localhost/cb", "nope"]
        {
            assert!(check_redirect(bad).is_err(), "{bad}");
        }
        assert_eq!(cfg().redirect(), DEFAULT_REDIRECT);
    }

    #[test]
    fn takes_the_domain_as_a_lower_case_host_name() {
        for (raw, host) in [
            ("home.example.com", "home.example.com"),
            ("https://Home.Example.com/", "home.example.com"),
            (" my-house.ts.net ", "my-house.ts.net"),
        ] {
            assert_eq!(Cfg { domain: raw.into(), ..cfg() }.domain().unwrap(), host);
        }
        for bad in [
            "",
            "localhost",
            "home.example.com:8123",
            "home.example.com/path",
            "http://home.example.com",
            "-a.example.com",
            "192.168.1.10",
            "a..b",
        ] {
            assert!(Cfg { domain: bad.into(), ..cfg() }.domain().is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_the_settings() {
        assert_eq!(Cfg::default().active_interval_ms(), 300_000);
        assert_eq!(Cfg { active_minutes: 90, ..cfg() }.active_interval_ms(), 3_600_000);
        let c = Cfg { vehicles: vec![" 5yj3e1ea7kf000001 ".into(), "".into()], ..cfg() };
        assert_eq!(c.wanted(), vec!["5YJ3E1EA7KF000001"]);
    }

    #[test]
    fn the_sign_in_link_asks_for_the_scopes_with_pkce() {
        let c = cfg();
        let p = Pending::new(&c, &[1; 80], 0);
        let url = sign_in_url(&c, &p);
        let q: std::collections::BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(url.host_str(), Some("auth.tesla.com"));
        assert_eq!(q["client_id"], c.client());
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["scope"], SCOPES);
        assert_eq!(q["state"], p.state);
        assert_eq!(q["code_challenge"], challenge(&p.verifier));
        assert_eq!(q["redirect_uri"], DEFAULT_REDIRECT);
        assert!(!q.contains_key("client_secret"));
    }

    #[test]
    fn takes_only_the_answer_to_this_sign_in() {
        let c = cfg();
        let p = Pending::new(&c, &[2; 80], 0);
        let s = &p.state;
        let at = |cb: &str| callback_code(&c, &p, cb, 10);
        assert_eq!(at(&format!("http://localhost:8888/callback?code=NA_abc&state={s}&issuer=x")).unwrap(), "NA_abc");
        for bad in [
            format!("http://localhost:8889/callback?code=abc&state={s}"),
            format!("http://localhost:8888/other?code=abc&state={s}"),
            format!("http://evil.example:8888/callback?code=abc&state={s}"),
            "http://localhost:8888/callback?code=abc&state=nope".into(),
            format!("http://localhost:8888/callback?code=abc&code=def&state={s}"),
            format!("http://localhost:8888/callback?state={s}"),
            format!("http://localhost:8888/callback?error=access_denied&state={s}"),
        ] {
            assert!(at(&bad).is_err(), "{bad}");
        }
        assert!(
            callback_code(&c, &p, &format!("http://localhost:8888/callback?code=a&state={s}"), PENDING_MS).is_err()
        );
    }

    #[test]
    fn finds_the_region() {
        let token = |claims: &str| format!("e30.{}.sig", base64url_encode(claims.as_bytes()));
        assert_eq!(token_region(&token(r#"{"ou_code":"EU"}"#)), Some(EU));
        assert_eq!(token_region(&token(r#"{"ou_code":"NA"}"#)), Some(NA));
        assert_eq!(token_region(&token(r#"{"ou_code":"CN"}"#)), None);
        assert_eq!(token_region("opaque"), None);
        assert_eq!(
            known_base("user out of region, use base URL: https://fleet-api.prd.eu.vn.cloud.tesla.com"),
            Some(EU)
        );
        assert_eq!(known_base("https://fleet-api.prd.cn.vn.cloud.tesla.cn"), None);
        assert_eq!(pairing_link("home.example.com"), "https://tesla.com/_ak/home.example.com");
    }
}
