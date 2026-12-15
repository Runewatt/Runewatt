//! The Subsonic API: the server's address, signing in, one request and its answer.
//!
//! Every request signs in again, as the protocol has it. With an API key (the OpenSubsonic
//! `apiKeyAuthentication` extension) that is `apiKey`; with a password it is token sign-in:
//! `t` is the MD5 of the password and `s`, a new random salt for every request, so the password
//! itself is never sent. When the server offers the `formPost` extension the parameters go in a
//! POST body instead of the address, which keeps them out of the server's access log.
//!
//! Answers are JSON (`f=json`), read only up to a size that depends on the call, and every
//! failure is sorted into what the owner can do about it: fix the settings, wait for the
//! server, or use another server.
use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::{hex, percent_encode};
use std::net::IpAddr;
use url::Url;

/// The protocol version asked for: the first with token sign-in.
pub const VERSION: &str = "1.13.0";
/// The client name the server sees (and shows in its list of players).
pub const CLIENT: &str = "Runewatt";
/// The most bytes read from a small answer.
pub const SMALL: usize = 256 << 10;
/// The most bytes read from a library listing.
pub const LARGE: usize = 4 << 20;

/// The plugin's settings.
#[derive(Clone, serde::Deserialize)]
#[serde(default)]
pub struct Cfg {
    pub url: String,
    pub username: String,
    pub api_key: String,
    pub password: String,
    /// `auto`, `local` or `internet`.
    pub network: String,
    pub speakers: Vec<String>,
    /// `original` or `mp3`.
    pub stream_format: String,
    pub library_sensors: bool,
    pub poll_seconds: u64,
}

impl Default for Cfg {
    fn default() -> Self {
        Self {
            url: String::new(),
            username: String::new(),
            api_key: String::new(),
            password: String::new(),
            network: "auto".into(),
            speakers: vec![],
            stream_format: "original".into(),
            library_sensors: true,
            poll_seconds: 60,
        }
    }
}

impl Cfg {
    pub fn interval(&self) -> u64 {
        self.poll_seconds.clamp(15, 3600)
    }
}

/// Why a request failed, by what the owner can do about it.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// The settings need fixing: the address, the user name, the key or password, a permission.
    Setup(String),
    /// The server can't be reached or failed; it is asked again later.
    Down(String),
    /// The address answers, but not as a Subsonic server Runewatt can use.
    Unsupported(String),
    /// The album, playlist, artist or song isn't there.
    NotFound(String),
    /// The server refused this one request (the account may not do it, or the answer is too big).
    Refused(String),
}

impl Fail {
    pub fn text(&self) -> &str {
        match self {
            Fail::Setup(s) | Fail::Down(s) | Fail::Unsupported(s) | Fail::NotFound(s) | Fail::Refused(s) => s,
        }
    }
}

impl From<Fail> for Error {
    fn from(f: Fail) -> Self {
        match f {
            Fail::Down(s) => Error::unavailable(s),
            Fail::NotFound(s) => Error::not_found(s),
            Fail::Unsupported(s) => Error::unsupported(s),
            Fail::Setup(s) | Fail::Refused(s) => Error::msg(s),
        }
    }
}

/// Text from the server, safe to show: no control characters, at most `max` characters.
pub fn clip(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_owned()
}

/// Whether an address is on the local network: a private, link-local or unique-local IP, or a
/// name the LAN rules treat as local (`.local`, `.lan`, `.home.arpa`, `.internal`, no dot).
pub fn is_local(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    match bare.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => {
            let first = ip.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
        Err(_) => {
            let h = bare.trim_end_matches('.').to_ascii_lowercase();
            !h.contains('.') || [".local", ".lan", ".home.arpa", ".internal"].iter().any(|s| h.ends_with(s))
        }
    }
}

fn is_loopback(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.eq_ignore_ascii_case("localhost") || bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// A connection to one server with one account. Its `Debug` leaves the key and password out.
#[derive(Clone)]
pub struct Server {
    /// `https://music.example.com/navidrome`: no trailing slash, no credentials, no query.
    pub base: String,
    pub host: String,
    pub local: bool,
    user: String,
    key: Option<String>,
    password: Option<String>,
    /// Sign in with the API key (else the password, by token).
    pub use_key: bool,
    /// Send parameters in a POST body (the server offers `formPost`).
    pub form_post: bool,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("base", &self.base)
            .field("local", &self.local)
            .field("user", &self.user)
            .field("use_key", &self.use_key)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// The server the settings describe, or what is missing or wrong in them.
    pub fn new(cfg: &Cfg) -> Result<Self, String> {
        let raw = cfg.url.trim();
        if raw.is_empty() {
            return Err(
                "Enter your music server's address, like http://192.168.1.20:4533 or https://music.example.com.".into(),
            );
        }
        let with_scheme = if raw.contains("://") { raw.to_owned() } else { format!("http://{raw}") };
        let url = Url::parse(&with_scheme).map_err(|_| {
            "The server address isn't a web address. Enter it like http://192.168.1.20:4533.".to_owned()
        })?;
        let host = url.host_str().unwrap_or_default().to_owned();
        if !matches!(url.scheme(), "http" | "https") || host.is_empty() || raw.len() > 2048 {
            return Err("The server address must start with http:// or https:// and name a server.".into());
        }
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
            return Err("Enter the server address alone: the user name, key or password go in their own fields, and the address has no ? part.".into());
        }
        if is_loopback(&host) {
            return Err("Runewatt doesn't let plugins reach its own computer by localhost or 127.0.0.1. Use the computer's address on your network instead, like 192.168.1.20.".into());
        }
        let local = match cfg.network.as_str() {
            "local" => true,
            "internet" => false,
            _ => is_local(&host),
        };
        if !local && url.scheme() != "https" {
            return Err("A server on the internet must use https://. If it is on your own network, set Network to Local network.".into());
        }
        let mut base = url.as_str().trim_end_matches('/').to_owned();
        // A pasted address of the API itself, or of the web player, works too.
        for tail in ["/rest", "/app", "/#"] {
            if let Some(b) = base.strip_suffix(tail) {
                base = b.to_owned();
            }
        }
        let user = cfg.username.trim().to_owned();
        let key = Some(cfg.api_key.trim().to_owned()).filter(|k| !k.is_empty());
        let password = Some(cfg.password.clone()).filter(|p| !p.is_empty());
        if key.is_none() && password.is_none() {
            return Err("Enter an API key (preferred, if your server makes them) or the account's password.".into());
        }
        if password.is_some() && user.is_empty() {
            return Err("Enter the user name that goes with the password.".into());
        }
        let bad = |s: &str, max: usize| s.len() > max || s.chars().any(char::is_control);
        if bad(&user, 256)
            || key.as_deref().is_some_and(|k| bad(k, 512))
            || password.as_deref().is_some_and(|p| bad(p, 1024))
        {
            return Err("The user name, API key or password has characters a server can't take.".into());
        }
        let use_key = key.is_some();
        Ok(Self { base, host, local, user, key, password, use_key, form_post: false })
    }

    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }
    pub fn has_password(&self) -> bool {
        self.password.is_some()
    }
    pub fn user(&self) -> &str {
        &self.user
    }

    /// The sign-in parameters for one request: a fresh salt each time.
    fn auth(&self) -> Result<Vec<(&'static str, String)>, Fail> {
        if self.use_key
            && let Some(k) = &self.key
        {
            return Ok(vec![("apiKey", k.clone())]);
        }
        let password = self.password.as_deref().ok_or_else(|| {
            Fail::Setup("This server doesn't take API keys. Enter the account's password instead.".into())
        })?;
        let salt = salt()?;
        Ok(vec![("u", self.user.clone()), ("t", token(password, &salt)), ("s", salt)])
    }

    fn common() -> Vec<(&'static str, String)> {
        vec![("v", VERSION.into()), ("c", CLIENT.into())]
    }

    /// One API call: `method` with `params`, signed in unless `open` (for the calls any client
    /// may make, like the list of extensions). The answer's `subsonic-response`, if it says ok.
    pub fn call(
        &self,
        method: &str,
        params: &[(&str, String)],
        open: bool,
        limit: usize,
        timeout: Duration,
    ) -> Result<Value, Fail> {
        let mut pairs: Vec<(&str, String)> = Self::common();
        pairs.push(("f", "json".into()));
        if !open {
            pairs.extend(self.auth()?);
        }
        pairs.extend(params.iter().cloned());
        let url = format!("{}/rest/{method}.view", self.base);
        let mut req = if self.form_post && !open {
            let form: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
            Request::post(url).form(&form)
        } else {
            pairs.iter().fold(Request::get(url), |r, (k, v)| r.query(k, v))
        };
        req = req.header("Accept", "application/json").timeout(timeout);
        let sent = if self.local { req.send_lan(Trust::TrustOnFirstUse) } else { req.send() };
        let r = sent.map_err(|e| self.transport(e, timeout))?;
        read(r.status, &r.body, limit)
    }

    /// A failed exchange, in words that never carry the request (its address holds the
    /// sign-in parameters).
    fn transport(&self, e: Error, timeout: Duration) -> Fail {
        match e {
            Error::Host(HostError::Denied(_)) => Fail::Setup(if self.local {
                "Runewatt refused the connection. Allow this plugin's local network permission for the server's address. A local HTTPS server whose certificate changed is refused too.".into()
            } else {
                "Runewatt refused the connection. Allow this plugin's internet permission for the server's address."
                    .into()
            }),
            Error::Host(HostError::Timeout(_)) => {
                Fail::Down(format!("{} didn't answer within {} seconds.", self.host, timeout.as_secs()))
            }
            Error::Host(HostError::LimitExceeded(_)) => {
                Fail::Down("Runewatt is holding back requests to the server for a moment.".into())
            }
            _ => Fail::Down(format!(
                "Could not reach the music server at {}. Check the address and that the server is running.",
                self.host
            )),
        }
    }

    /// The address a player streams one song from. It carries sign-in parameters, so it is
    /// only ever handed to Runewatt itself (see `relay`), never to a speaker or a log.
    pub fn stream_url(&self, id: &str, mp3: bool) -> Result<String, Fail> {
        let mut pairs = Self::common();
        pairs.extend(self.auth()?);
        pairs.push(("id", id.to_owned()));
        if mp3 {
            pairs.push(("format", "mp3".into()));
            pairs.push(("maxBitRate", "320".into()));
        }
        let query: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={}", percent_encode(v))).collect();
        Ok(format!("{}/rest/stream.view?{}", self.base, query.join("&")))
    }
}

/// A new random salt for token sign-in: 16 hex digits.
fn salt() -> Result<String, Fail> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|_| Fail::Down("Could not make a random value for signing in.".into()))?;
    Ok(hex(&b))
}

/// Token sign-in: the MD5 of the password followed by the salt, in lowercase hex.
pub fn token(password: &str, salt: &str) -> String {
    use md5::{Digest, Md5};
    let mut h = Md5::new();
    h.update(password.as_bytes());
    h.update(salt.as_bytes());
    hex(&h.finalize())
}

/// What an answer says: its `subsonic-response` when ok, else why not.
pub fn read(status: u16, body: &[u8], limit: usize) -> Result<Value, Fail> {
    if body.len() > limit {
        return Err(Fail::Refused(format!(
            "The server's answer is larger than {} KiB, more than Runewatt reads.",
            limit >> 10
        )));
    }
    let start = body.iter().position(|b| !b.is_ascii_whitespace()).map(|i| body[i]);
    if start == Some(b'{')
        && let Ok(mut v) = runewatt_plugin_sdk::serde_json::from_slice::<Value>(body)
        && let Some(r) = v.get_mut("subsonic-response").filter(|r| r.is_object()).map(Value::take)
    {
        if r["status"] == "ok" {
            return Ok(r);
        }
        let code = r["error"]["code"].as_i64().unwrap_or(0);
        let message = r["error"]["message"].as_str().map(|m| clip(m, 200)).unwrap_or_default();
        return Err(failure(code, &message));
    }
    Err(match status {
        // A Subsonic answer in XML; any other markup (a login page) isn't a Subsonic server.
        200..=299 if start == Some(b'<') && body.windows(17).any(|w| w == b"subsonic-response") => Fail::Unsupported(
            "The server answered in XML only. Runewatt needs JSON answers (f=json), which servers have had for years: update the server.".into(),
        ),
        200..=299 | 404 => Fail::Unsupported(
            "That address answers, but not like a Subsonic server. Check the address, including any path before /rest.".into(),
        ),
        300..=399 => Fail::Setup(
            "The server address redirects to another one. Enter the address it ends up at (for example with https:// or a path).".into(),
        ),
        401 | 403 => Fail::Setup(format!("The server refused the sign-in (HTTP {status}). Check the user name and the key or password.")),
        429 | 500.. => Fail::Down(format!("The music server failed (HTTP {status}). Runewatt tries again by itself.")),
        _ => Fail::Unsupported(format!("The server answered HTTP {status}, which isn't a Subsonic answer.")),
    })
}

/// A Subsonic error code, in words.
pub fn failure(code: i64, message: &str) -> Fail {
    let said = if message.is_empty() { String::new() } else { format!(" The server says: {message}") };
    match code {
        40 => Fail::Setup(format!("Wrong user name or password.{said}")),
        41 => Fail::Setup(format!(
            "This account can't sign in by token (accounts from a directory such as LDAP can't). Use an API key if the server makes them.{said}"
        )),
        42 => Fail::Setup(format!(
            "The server doesn't accept this way of signing in. Try the account's password instead of an API key, or the other way round.{said}"
        )),
        43 => Fail::Setup(format!("The server got two kinds of sign-in at once.{said}")),
        44 => Fail::Setup(format!("The server doesn't accept this API key. Make a new one and enter it.{said}")),
        50 => Fail::Refused(format!("This account isn't allowed to do that.{said}")),
        20 => Fail::Unsupported(format!("The server wants a newer protocol than Runewatt speaks.{said}")),
        30 => Fail::Unsupported(format!(
            "The server speaks a protocol older than Subsonic {VERSION}, which Runewatt needs for signing in without sending the password. Update the server.{said}"
        )),
        60 => Fail::Unsupported(format!("The server's trial period is over.{said}")),
        70 => Fail::NotFound(format!("The server doesn't have that (any more).{said}")),
        _ => Fail::Refused(format!("The server refused the request (error {code}).{said}")),
    }
}

/// What a `subsonic-response` says about the server itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct About {
    /// `navidrome`, `gonic`, ... (OpenSubsonic servers say).
    pub kind: Option<String>,
    pub version: Option<String>,
    pub api: Option<String>,
    pub open: bool,
}

impl About {
    pub fn of(r: &Value) -> Self {
        let s = |k: &str| r[k].as_str().map(|v| clip(v, 40)).filter(|v| !v.is_empty());
        Self { kind: s("type"), version: s("serverVersion"), api: s("version"), open: r["openSubsonic"] == true }
    }

    /// "Navidrome 0.53.3", or "a Subsonic server (API 1.16.1)".
    pub fn name(&self) -> String {
        let kind = self.kind.as_deref().map(|k| {
            let mut c = k.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        });
        match (kind, &self.version, &self.api) {
            (Some(k), Some(v), _) => format!("{k} {v}"),
            (Some(k), None, _) => k,
            (None, _, Some(api)) => format!("a Subsonic server (API {api})"),
            (None, _, None) => "a Subsonic server".into(),
        }
    }
}

/// The OpenSubsonic extensions a `getOpenSubsonicExtensions` answer lists.
pub fn extensions(r: &Value) -> Vec<String> {
    crate::library::list(&r["openSubsonicExtensions"])
        .into_iter()
        .filter_map(|e| e["name"].as_str().map(|n| clip(n, 64)))
        .filter(|n| !n.is_empty())
        .take(64)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(url: &str) -> Cfg {
        Cfg { url: url.into(), username: "nick".into(), password: "sesame".into(), ..Cfg::default() }
    }

    #[test]
    fn token_is_md5_of_password_and_salt() {
        // The example in the Subsonic API documentation.
        assert_eq!(token("sesame", "c19b2d"), "26719a1196d2a940705a59634eb18eab");
    }

    #[test]
    fn reads_addresses() {
        let s = Server::new(&cfg("192.168.1.20:4533")).unwrap();
        assert_eq!(s.base, "http://192.168.1.20:4533");
        assert!(s.local);
        let s = Server::new(&cfg("https://music.example.com/navidrome/rest/")).unwrap();
        assert_eq!(s.base, "https://music.example.com/navidrome");
        assert!(!s.local);
        let s = Server::new(&cfg("http://nas.lan:4747/")).unwrap();
        assert!(s.local);
        assert_eq!(s.base, "http://nas.lan:4747");
        let s = Server::new(&cfg("https://[fd00::20]:4533")).unwrap();
        assert!(s.local);
        assert!(Server::new(&cfg("http://music.example.com")).unwrap_err().contains("https://"));
        let mut c = cfg("http://music.example.com");
        c.network = "local".into();
        assert!(Server::new(&c).unwrap().local, "split-horizon names can be marked local");
        assert!(Server::new(&cfg("http://localhost:4533")).unwrap_err().contains("localhost"));
        assert!(Server::new(&cfg("https://nick:pw@music.example.com")).is_err());
        assert!(Server::new(&cfg("https://music.example.com/?u=nick")).is_err());
        assert!(Server::new(&cfg("")).is_err());
        assert!(Server::new(&cfg("ftp://music.example.com")).is_err());
    }

    #[test]
    fn needs_a_key_or_a_password_with_a_user() {
        let mut c = cfg("http://192.168.1.20:4533");
        c.password.clear();
        assert!(Server::new(&c).unwrap_err().contains("API key"));
        c.api_key = "k".into();
        c.username.clear();
        assert!(Server::new(&c).unwrap().use_key, "a key needs no user name");
        let mut c = cfg("http://192.168.1.20:4533");
        c.username.clear();
        assert!(Server::new(&c).unwrap_err().contains("user name"));
    }

    #[test]
    fn debug_leaves_secrets_out() {
        let mut c = cfg("http://192.168.1.20:4533");
        c.api_key = "very-secret-key".into();
        let s = format!("{:?}", Server::new(&c).unwrap());
        assert!(!s.contains("sesame") && !s.contains("very-secret-key"), "{s}");
    }

    #[test]
    fn stream_addresses_never_hold_the_password() {
        let s = Server::new(&cfg("http://192.168.1.20:4533")).unwrap();
        let a = s.stream_url("so-1", true).unwrap();
        let b = s.stream_url("so-1", true).unwrap();
        assert!(a.starts_with("http://192.168.1.20:4533/rest/stream.view?v=1.13.0&c=Runewatt&u=nick&t="), "{a}");
        assert!(a.ends_with("&id=so-1&format=mp3&maxBitRate=320"), "{a}");
        assert!(!a.contains("sesame") && !a.contains("p="), "{a}");
        assert_ne!(a, b, "every request gets its own salt");
    }

    #[test]
    fn sorts_failures() {
        let ok = br#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.53.3","openSubsonic":true}}"#;
        let r = read(200, ok, SMALL).unwrap();
        let about = About::of(&r);
        assert_eq!(about.name(), "Navidrome 0.53.3");
        assert!(about.open);
        let wrong = br#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":40,"message":"Wrong username or password"}}}"#;
        assert!(matches!(read(200, wrong, SMALL), Err(Fail::Setup(m)) if m.contains("Wrong user name")));
        // Some servers send the error with HTTP 401.
        assert!(matches!(read(401, wrong, SMALL), Err(Fail::Setup(_))));
        assert!(
            matches!(read(200, b"<subsonic-response status=\"ok\"/>", SMALL), Err(Fail::Unsupported(m)) if m.contains("XML"))
        );
        assert!(
            matches!(read(200, b"<html>login</html>", SMALL), Err(Fail::Unsupported(m)) if m.contains("not like a Subsonic server"))
        );
        assert!(matches!(read(404, b"not found", SMALL), Err(Fail::Unsupported(_))));
        assert!(matches!(read(302, b"", SMALL), Err(Fail::Setup(_))));
        assert!(matches!(read(502, b"bad gateway", SMALL), Err(Fail::Down(_))));
        assert!(matches!(read(200, br#"{"other":1}"#, SMALL), Err(Fail::Unsupported(_))));
        assert!(matches!(read(200, &vec![b' '; SMALL + 1], SMALL), Err(Fail::Refused(_))));
        assert!(matches!(failure(70, ""), Fail::NotFound(_)));
        assert!(matches!(failure(44, "no"), Fail::Setup(m) if m.ends_with("The server says: no")));
        assert_eq!(About::default().name(), "a Subsonic server");
    }

    #[test]
    fn local_names() {
        for h in
            ["192.168.0.5", "10.1.2.3", "172.16.0.9", "169.254.1.1", "nas", "music.local", "x.home.arpa", "[fe80::1]"]
        {
            assert!(is_local(h), "{h}");
        }
        for h in ["8.8.8.8", "music.example.com", "172.32.0.1", "[2001:db8::1]"] {
            assert!(!is_local(h), "{h}");
        }
    }

    #[test]
    fn lists_extensions() {
        let r = runewatt_plugin_sdk::json!({"openSubsonicExtensions":[{"name":"formPost","versions":[1]},{"name":"apiKeyAuthentication","versions":[1]},{"x":1}]});
        assert_eq!(extensions(&r), ["formPost", "apiKeyAuthentication"]);
        let single = runewatt_plugin_sdk::json!({"openSubsonicExtensions":{"name":"formPost"}});
        assert_eq!(extensions(&single), ["formPost"]);
    }
}
