//! Settings and the browser sign-in: authorization code with PKCE, handed over by pasting
//! the address the browser was sent back to. Nothing here talks to the network.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::base64url_encode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

pub const AUTHORIZE: &str = "https://accounts.spotify.com/authorize";
pub const TOKEN: &str = "https://accounts.spotify.com/api/token";
/// What the plugin asks for: read and control playback, and read the account's playlists.
pub const SCOPES: &str =
    "user-read-playback-state user-modify-playback-state playlist-read-private playlist-read-collaborative";
/// A loopback address nobody needs to serve: the page doesn't have to load, only its
/// address is copied back.
pub const DEFAULT_REDIRECT: &str = "http://127.0.0.1:8888/callback";
/// How long a started sign-in may be finished in.
pub const PENDING_MS: u64 = 600_000;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Cfg {
    pub client_id: String,
    pub redirect_uri: String,
    pub callback_url: String,
    pub default_device: String,
    pub poll_seconds: u64,
}

impl Cfg {
    pub fn client(&self) -> &str {
        self.client_id.trim()
    }
    pub fn redirect(&self) -> &str {
        match self.redirect_uri.trim() {
            "" => DEFAULT_REDIRECT,
            r => r,
        }
    }
    /// Seconds between refreshes while something plays.
    pub fn interval(&self) -> u64 {
        if self.poll_seconds == 0 { 10 } else { self.poll_seconds.clamp(5, 120) }
    }
    /// Tokens and a started sign-in belong to this exact app and redirect address.
    pub fn binding(&self) -> String {
        format!("{:x}", Sha256::digest(json!([self.client(), self.redirect()]).to_string().as_bytes()))
    }
    pub fn validate(&self) -> Result<()> {
        let id = self.client();
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("Enter the Client ID of your own Spotify app (32 letters and digits) in Settings.");
        }
        check_redirect(self.redirect())
    }
}

/// Spotify takes HTTPS redirect addresses, or plain HTTP to a loopback address written as
/// an IP (`localhost` is refused) with its port.
pub fn check_redirect(raw: &str) -> Result<()> {
    let u = Url::parse(raw).map_err(|_| Error::msg("Enter the redirect URI registered in your Spotify app."))?;
    if !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() {
        bail!("Use a redirect URI without a user name, a query or a fragment.");
    }
    match (u.scheme(), u.host_str()) {
        ("https", Some(_)) => Ok(()),
        ("http", Some("localhost")) => {
            bail!("Spotify doesn't accept localhost. Use http://127.0.0.1:8888/callback (and register that).")
        }
        ("http", Some("127.0.0.1" | "[::1]")) if u.port().is_some() => Ok(()),
        ("http", Some("127.0.0.1" | "[::1]")) => bail!("Give the loopback redirect URI a port, like 127.0.0.1:8888."),
        _ => bail!("The redirect URI must use HTTPS, or HTTP on 127.0.0.1 or [::1]."),
    }
}

#[derive(Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    pub expires: u64,
    pub binding: String,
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

/// Where the user signs in.
pub fn sign_in_url(cfg: &Cfg, pending: &Pending) -> Url {
    let mut url = Url::parse(AUTHORIZE).expect("constant URL");
    url.query_pairs_mut()
        .append_pair("client_id", cfg.client())
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", cfg.redirect())
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", &challenge(&pending.verifier))
        .append_pair("scope", SCOPES)
        .append_pair("state", &pending.state);
    url
}

/// The authorization code in the pasted address, once it's checked to be the answer to
/// this sign-in: the registered address, the state it was sent with, exactly one code.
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
        || actual.fragment().is_some()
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
            bail!("Access was declined on Spotify's page. Start sign-in again and choose Agree.");
        }
        bail!("Spotify didn't approve this sign-in. Start sign-in again.");
    }
    one("code")
        .filter(|c| !c.is_empty() && c.len() <= 2048)
        .ok_or_else(|| Error::msg("The Callback URL must contain one authorization code."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Cfg {
        Cfg { client_id: "0123456789abcdef0123456789ABCDEF".into(), ..Cfg::default() }
    }

    #[test]
    fn checks_the_client_id_and_redirect() {
        cfg().validate().unwrap();
        assert!(Cfg { client_id: "short".into(), ..Cfg::default() }.validate().is_err());
        assert!(Cfg { client_id: "0123456789abcdef0123456789abcdeg".into(), ..Cfg::default() }.validate().is_err());
        for ok in ["http://127.0.0.1:8888/callback", "http://[::1]:43000/cb", "https://home.example.net/spotify"] {
            check_redirect(ok).unwrap();
        }
        for bad in [
            "http://localhost:8888/callback",
            "http://127.0.0.1/callback",
            "http://192.168.1.5:8888/callback",
            "https://home.example.net/cb?x=1",
            "https://home.example.net/cb#x",
            "https://user:pw@home.example.net/cb",
            "ftp://127.0.0.1:21/cb",
            "not a url",
        ] {
            assert!(check_redirect(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_default_redirect_is_the_loopback_one_and_counts_for_the_binding() {
        let mut c = cfg();
        assert_eq!(c.redirect(), DEFAULT_REDIRECT);
        let before = c.binding();
        c.redirect_uri = "http://127.0.0.1:8888/callback".into();
        assert_eq!(c.binding(), before, "the default and the same address typed in are one app");
        c.redirect_uri = "http://127.0.0.1:9999/callback".into();
        assert_ne!(c.binding(), before);
        assert_eq!(Cfg::default().interval(), 10);
        assert_eq!(Cfg { poll_seconds: 1, ..Cfg::default() }.interval(), 5);
        assert_eq!(Cfg { poll_seconds: 900, ..Cfg::default() }.interval(), 120);
    }

    #[test]
    fn pkce_challenge_is_unpadded_base64url_sha256() {
        // SHA-256 of "abc" is ba7816bf…15ad, unpadded base64url here.
        assert_eq!(challenge("abc"), "ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0");
        let p = Pending::new(&cfg(), &[7; 80], 1000);
        assert_eq!(p.state.len(), 64);
        assert_eq!(p.verifier.len(), 64, "48 bytes make a 64-character verifier (43 to 128 allowed)");
        assert!(p.verifier.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_eq!(p.expires, 1000 + PENDING_MS);
    }

    #[test]
    fn the_sign_in_link_asks_for_pkce_and_the_scopes() {
        let c = cfg();
        let p = Pending::new(&c, &[1; 80], 0);
        let url = sign_in_url(&c, &p);
        let q: std::collections::BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(url.host_str(), Some("accounts.spotify.com"));
        assert_eq!(q["client_id"], c.client());
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], challenge(&p.verifier));
        assert_eq!(q["redirect_uri"], DEFAULT_REDIRECT);
        assert_eq!(q["state"], p.state);
        assert_eq!(q["scope"], SCOPES);
        assert!(!q.contains_key("code_verifier") && !q.contains_key("client_secret"));
    }

    #[test]
    fn takes_only_the_answer_to_this_sign_in() {
        let c = cfg();
        let p = Pending::new(&c, &[2; 80], 0);
        let s = &p.state;
        let at = |cb: &str| callback_code(&c, &p, cb, 10);
        assert_eq!(at(&format!("http://127.0.0.1:8888/callback?code=abc&state={s}")).unwrap(), "abc");
        assert_eq!(at(&format!(" http://127.0.0.1:8888/callback?state={s}&code=a%2Fb ")).unwrap(), "a/b");
        for bad in [
            format!("http://127.0.0.1:8889/callback?code=abc&state={s}"),
            format!("http://127.0.0.1:8888/other?code=abc&state={s}"),
            format!("https://127.0.0.1:8888/callback?code=abc&state={s}"),
            format!("http://evil.example:8888/callback?code=abc&state={s}"),
            "http://127.0.0.1:8888/callback?code=abc&state=nope".into(),
            format!("http://127.0.0.1:8888/callback?code=abc&code=def&state={s}"),
            format!("http://127.0.0.1:8888/callback?code=abc&state={s}&state={s}"),
            format!("http://127.0.0.1:8888/callback?state={s}"),
            format!("http://127.0.0.1:8888/callback?code=&state={s}"),
            format!("http://127.0.0.1:8888/callback?error=access_denied&state={s}"),
            format!("http://127.0.0.1:8888/callback?code=abc&state={s}#frag"),
        ] {
            assert!(at(&bad).is_err(), "{bad}");
        }
        assert!(
            callback_code(&c, &p, &format!("http://127.0.0.1:8888/callback?code=a&state={s}"), PENDING_MS).is_err()
        );
        let other = Cfg { redirect_uri: "http://127.0.0.1:9000/callback".into(), ..cfg() };
        assert!(callback_code(&other, &p, &format!("http://127.0.0.1:9000/callback?code=a&state={s}"), 10).is_err());
    }
}
