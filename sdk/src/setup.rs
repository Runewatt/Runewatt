//! What a plugin's setup status entity says to the shared setup panel (docs/plugin-setup.md),
//! and the OAuth device authorization grant (RFC 8628) behind "sign in with a code".
//!
//! The panel reads the status entity's state (`needs_pairing`, `connected`, …) and attributes.
//! While pairing, two attributes ask the person to do something:
//!
//! - [`SignIn`]: open an address on another device and enter a code there. The panel shows the
//!   code large, the address as a link and a QR code, and a countdown; the plugin keeps asking
//!   the service whether the code was entered, and the panel turns to Connected by itself.
//! - [`Prompt`]: do something at the device itself, such as pressing a link button or allowing
//!   the connection on a TV, with an optional countdown.
//!
//! Both also put plain text in `error`, which older servers show instead.
//!
//! ```ignore
//! use runewatt_plugin_sdk::setup::{device::DeviceCode, device::Poll, SignIn};
//!
//! let mut code = DeviceCode::start(DEVICE_URL, &[("client_id", ID), ("scope", SCOPE)])?;
//! status.set("needs_pairing", code.sign_in().attributes("Example"))?;
//! timers::after("sign_in", code.interval())?;
//! // ... on the "sign_in" timer:
//! match code.poll(TOKEN_URL, &[("client_id", ID)])? {
//!     Poll::Done(tokens) => { /* keep tokens["refresh_token"] */ }
//!     Poll::Pending => timers::after("sign_in", code.interval())?,
//!     Poll::Failed(why) => { /* expired or declined: start again */ }
//! }
//! ```

use crate::{Value, json, timers};
use std::time::Duration;

/// Sign in on another device: open `url` and enter `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignIn {
    /// Where to enter the code: an `https` address without credentials.
    pub url: String,
    /// The code to enter, as the service shows it (`WDJB-MJHT`).
    pub code: String,
    /// The address with the code already in it, if the service has one, for the QR code.
    /// It must be on the same host as `url`.
    pub url_complete: Option<String>,
    /// When the code runs out, in Unix milliseconds ([`timers::now_ms`]).
    pub expires_at: Option<u64>,
}

impl SignIn {
    pub fn new(url: impl Into<String>, code: impl Into<String>) -> Self {
        SignIn { url: url.into(), code: code.into(), url_complete: None, expires_at: None }
    }
    pub fn complete(mut self, url: impl Into<String>) -> Self {
        self.url_complete = Some(url.into());
        self
    }
    /// The code runs out `d` from now.
    pub fn expires_in(mut self, d: Duration) -> Self {
        self.expires_at = Some(timers::now_ms().saturating_add(d.as_millis() as u64));
        self
    }
    /// The `sign_in` attribute.
    pub fn to_value(&self) -> Value {
        let mut v = json!({ "url": self.url, "code": self.code });
        if let Some(u) = &self.url_complete {
            v["url_complete"] = json!(u);
        }
        if let Some(t) = self.expires_at {
            v["expires_at"] = json!(t);
        }
        v
    }
    /// The status entity's attributes while waiting: `sign_in`, and the same in words in
    /// `error` for servers that don't know `sign_in`. `service` names where the person signs
    /// in ("Microsoft").
    pub fn attributes(&self, service: &str) -> Value {
        let minutes = self.expires_at.map(|t| t.saturating_sub(timers::now_ms()).div_ceil(60_000));
        let within = minutes.filter(|m| *m > 0).map(|m| format!(" within {m} minutes")).unwrap_or_default();
        json!({
            "sign_in": self.to_value(),
            "error": format!("Sign in to {service}: open {} and enter the code {}{within}.", self.url, self.code),
        })
    }
}

/// Do something at the device: press its link button, allow the connection on the TV.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// What to do, in a sentence.
    pub text: String,
    /// When waiting stops, in Unix milliseconds.
    pub expires_at: Option<u64>,
}

impl Prompt {
    pub fn new(text: impl Into<String>) -> Self {
        Prompt { text: text.into(), expires_at: None }
    }
    /// Waiting stops `d` from now.
    pub fn expires_in(mut self, d: Duration) -> Self {
        self.expires_at = Some(timers::now_ms().saturating_add(d.as_millis() as u64));
        self
    }
    /// The status entity's attributes while waiting: `prompt`, and its text in `error`.
    pub fn attributes(&self) -> Value {
        let mut prompt = json!({ "text": self.text });
        if let Some(t) = self.expires_at {
            prompt["expires_at"] = json!(t);
        }
        json!({ "prompt": prompt, "error": self.text })
    }
}

/// A sign-in in the browser (the OAuth 2.0 authorization code grant) that comes back to Runewatt.
///
/// Declare it in the manifest's setup: `"oauth": {"start": "<domain>.sign_in", "finish":
/// "<domain>.finish"}`, with `start` among the setup actions. When the panel runs `start`,
/// Runewatt passes a [`Redirect`]: its own callback address and a one-time state, which go in
/// the authorization address the plugin shows (`authorization_url` while `needs_pairing`). The
/// panel sends the browser there; the provider sends it back to Runewatt, which calls `finish`
/// with the address it came back to ([`callback_url`]) and returns the browser to the plugin's
/// settings. Check the state in it against the one you started with, then exchange the code.
///
/// ```ignore
/// use runewatt_plugin_sdk::setup::redirect::{self, Pkce, Redirect};
///
/// // start: Runewatt's redirect and state, or the plugin's own when there are none.
/// let r = Redirect::from_call(&call).unwrap_or_else(|| Redirect::new(MY_REDIRECT)?);
/// let pkce = Pkce::new()?;
/// let url = r.authorization_url(AUTH_URL, &[("client_id", ID), ("scope", SCOPE)], Some(&pkce))?;
/// // keep r and pkce.verifier; set needs_pairing with {"authorization_url": url}
///
/// // finish: the code, once the state matches.
/// let code = r.code(&redirect::callback_url(&call).ok_or("No callback")?)?;
/// // POST grant_type=authorization_code, code, redirect_uri=r.redirect_uri, code_verifier
/// ```
pub mod redirect {
    use crate::{Error, Result, ServiceCall};
    use serde::{Deserialize, Serialize};
    use sha2::{Digest, Sha256};

    /// Where the browser comes back to, and the state that must come back with it.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Redirect {
        pub redirect_uri: String,
        pub state: String,
    }

    impl Redirect {
        /// Runewatt's redirect and state from the `start` call, if it caught this sign-in.
        pub fn from_call(call: &ServiceCall) -> Option<Self> {
            let text = |k: &str| call.data[k].as_str().filter(|v| !v.is_empty() && v.len() <= 512).map(str::to_owned);
            Some(Self { redirect_uri: text("redirect_uri")?, state: text("state")? })
        }

        /// A sign-in the plugin handles itself: its own redirect and a random state.
        pub fn new(redirect_uri: &str) -> Result<Self> {
            Ok(Self { redirect_uri: redirect_uri.into(), state: hex(&random::<32>()?) })
        }

        /// The address to send the browser to: `base` with `response_type=code`, the redirect,
        /// the state, `extra` and, with `pkce`, its S256 challenge.
        pub fn authorization_url(&self, base: &str, extra: &[(&str, &str)], pkce: Option<&Pkce>) -> Result<String> {
            let mut pairs = vec![
                ("response_type", "code"),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("state", self.state.as_str()),
            ];
            pairs.extend_from_slice(extra);
            if let Some(p) = pkce {
                pairs.extend([("code_challenge", p.challenge.as_str()), ("code_challenge_method", "S256")]);
            }
            if !base.starts_with("https://") {
                return Err(Error::msg("The authorization address must be https."));
            }
            let query: Vec<String> = pairs.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect();
            let sep = if base.contains('?') { '&' } else { '?' };
            Ok(format!("{base}{sep}{}", query.join("&")))
        }

        /// The code from the address the browser came back to: the same scheme, host, port and
        /// path as the redirect, this state exactly once, no `error`, and exactly one code.
        pub fn code(&self, callback: &str) -> Result<String> {
            let (base, query) = callback.split_once('?').unwrap_or((callback, ""));
            let base = base.split('#').next().unwrap_or(base);
            if !same_address(base, &self.redirect_uri) {
                return Err(Error::msg("The sign-in came back to a different address. Start sign-in again."));
            }
            let query = query.split('#').next().unwrap_or(query);
            let pairs: Vec<(String, String)> = query
                .split('&')
                .filter(|p| !p.is_empty())
                .map(|p| {
                    let (k, v) = p.split_once('=').unwrap_or((p, ""));
                    (decode(k), decode(v))
                })
                .collect();
            let one = |key: &str| {
                let found: Vec<_> = pairs.iter().filter(|(k, _)| k == key).collect();
                (found.len() == 1).then(|| found[0].1.clone())
            };
            if one("state").as_deref() != Some(self.state.as_str()) {
                return Err(Error::msg("Sign-in state does not match. Start sign-in again."));
            }
            if pairs.iter().any(|(k, _)| k == "error") {
                return Err(Error::msg("The sign-in was not approved. Start sign-in again."));
            }
            one("code")
                .filter(|c| !c.is_empty())
                .ok_or_else(|| Error::msg("The sign-in came back without one authorization code."))
        }
    }

    /// The address Runewatt came back to, from the `finish` call, if Runewatt delivered it.
    pub fn callback_url(call: &ServiceCall) -> Option<String> {
        call.data["callback_url"].as_str().filter(|v| !v.is_empty() && v.len() <= 16_384).map(str::to_owned)
    }

    /// Proof Key for Code Exchange (RFC 7636), S256: send `challenge` with the authorization
    /// address and `verifier` (as `code_verifier`) with the code.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Pkce {
        pub verifier: String,
        pub challenge: String,
    }

    impl Pkce {
        pub fn new() -> Result<Self> {
            Ok(Self::from_verifier(hex(&random::<32>()?)))
        }
        /// The pair for a verifier: 43 to 128 unreserved characters.
        pub fn from_verifier(verifier: String) -> Self {
            let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
            Self { verifier, challenge }
        }
    }

    fn random<const N: usize>() -> Result<[u8; N]> {
        let mut b = [0u8; N];
        getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
        Ok(b)
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn base64url(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
            for i in 0..=chunk.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
        }
        out
    }

    fn encode(text: &str) -> String {
        let mut out = String::new();
        for b in text.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    fn decode(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'+' => out.push(b' '),
                b'%' if i + 2 < bytes.len() => {
                    match u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16) {
                        Ok(v) => {
                            out.push(v);
                            i += 2;
                        }
                        Err(_) => out.push(b'%'),
                    }
                }
                b => out.push(b),
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Scheme, host and port compared without case, the path exactly; no user info.
    fn same_address(a: &str, b: &str) -> bool {
        fn split(u: &str) -> Option<(String, String, &str)> {
            let (scheme, rest) = u.split_once("://")?;
            let (authority, path) = rest.find('/').map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
            if authority.contains('@') || authority.is_empty() {
                return None;
            }
            let scheme = scheme.to_ascii_lowercase();
            let mut authority = authority.to_ascii_lowercase();
            let default = if scheme == "https" {
                ":443"
            } else if scheme == "http" {
                ":80"
            } else {
                ""
            };
            if !default.is_empty() && authority.ends_with(default) {
                authority.truncate(authority.len() - default.len());
            }
            Some((scheme, authority, path))
        }
        matches!((split(a), split(b)), (Some(x), Some(y)) if x == y)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn pkce_challenge_is_unpadded_base64url_sha256() {
            // Python: urlsafe_b64encode(sha256(verifier).digest()) without the "=".
            let p = Pkce::from_verifier("dBjftJeZ4CVP-mJ92K5Zs1DIdHQ9QxEdZ8L8Cr1_4zs".into());
            assert_eq!(p.challenge, "yeVKN8TsuYJ3NKa7aXdPP_Uq1d3pOFxdk670wffcy-4");
            assert_eq!(base64url(b"ab"), "YWI");
            assert_eq!(Pkce::new().unwrap().verifier.len(), 64);
        }

        #[test]
        fn the_code_comes_back_once_with_the_state_to_the_same_address() {
            let r = Redirect {
                redirect_uri: "https://home.example/api/runewatt/oauth/callback".into(),
                state: "s1".into(),
            };
            let ok = "https://HOME.example:443/api/runewatt/oauth/callback?code=a%2Bb&state=s1";
            assert_eq!(r.code(ok).unwrap(), "a+b");
            for bad in [
                "https://home.example/api/runewatt/oauth/callback?code=x&state=s2",
                "https://home.example/api/runewatt/oauth/callback?code=x&state=s1&state=s1",
                "https://home.example/api/runewatt/oauth/callback?code=x&code=y&state=s1",
                "https://home.example/api/runewatt/oauth/callback?error=access_denied&state=s1",
                "https://home.example/api/runewatt/oauth/callback?state=s1",
                "https://evil.example/api/runewatt/oauth/callback?code=x&state=s1",
                "https://user@home.example/api/runewatt/oauth/callback?code=x&state=s1",
                "http://home.example/api/runewatt/oauth/callback?code=x&state=s1",
                "https://home.example/other?code=x&state=s1",
            ] {
                assert!(r.code(bad).is_err(), "{bad}");
            }
            let url = r.authorization_url("https://auth.example/login", &[("scope", "openid read")], None).unwrap();
            assert_eq!(
                url,
                "https://auth.example/login?response_type=code&redirect_uri=https%3A%2F%2Fhome.example%2Fapi%2Frunewatt%2Foauth%2Fcallback&state=s1&scope=openid%20read"
            );
            assert!(r.authorization_url("http://auth.example/login", &[], None).is_err());
        }
    }
}

/// The OAuth 2.0 device authorization grant (RFC 8628).
pub mod device {
    use super::SignIn;
    use crate::entity::Entity;
    use crate::http::{Request, Response};
    use crate::{Error, Result, Value, storage, timers};
    use serde::{Deserialize, Serialize};
    use std::time::Duration;

    /// The grant type sent to the token endpoint.
    pub const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:device_code";

    /// A sign-in waiting for its code to be entered. Serializable, so it can be kept in
    /// storage across restarts.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct DeviceCode {
        pub device_code: String,
        pub user_code: String,
        pub url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub url_complete: Option<String>,
        /// Unix milliseconds.
        pub expires_at: u64,
        pub interval_ms: u64,
    }

    /// What the token endpoint said.
    #[derive(Debug, Clone, PartialEq)]
    pub enum Poll {
        /// The code hasn't been entered yet (or the service asked to slow down: the interval
        /// has grown). Ask again after [`DeviceCode::interval`].
        Pending,
        /// Signed in: the token response (`access_token`, `refresh_token`, …).
        Done(Value),
        /// The code ran out, was declined, or the service refused: start a new one. The
        /// OAuth error code, or the HTTP status.
        Failed(String),
    }

    fn oauth_error(r: &Response) -> String {
        r.json::<Value>().ok().and_then(|v| v["error"].as_str().map(str::to_owned)).unwrap_or_default()
    }

    impl DeviceCode {
        /// Send the device authorization request to `url` with `fields` (`client_id`, `scope`
        /// and whatever else the service wants) and read the answer. Accepts
        /// `verification_url` for services that use the draft's name.
        pub fn start(url: &str, fields: &[(&str, &str)]) -> Result<Self> {
            let r = Request::post(url).form(fields).header("Accept", "application/json").send()?;
            if !r.ok() {
                let why = oauth_error(&r);
                return Err(Error::invalid(format!("the sign-in couldn't start (HTTP {} {why})", r.status)));
            }
            Self::from_response(&r.json()?)
        }

        /// Read a device authorization response.
        pub fn from_response(v: &Value) -> Result<Self> {
            let text = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
            let (Some(device_code), Some(user_code)) = (text("device_code"), text("user_code")) else {
                return Err(Error::msg("the sign-in service sent no code"));
            };
            let url = text("verification_uri")
                .or_else(|| text("verification_url"))
                .ok_or_else(|| Error::msg("the sign-in service sent no address"))?;
            let expires_in = v["expires_in"].as_u64().unwrap_or(600).clamp(60, 86_400);
            let interval = v["interval"].as_u64().unwrap_or(5).clamp(1, 60);
            Ok(DeviceCode {
                device_code,
                user_code,
                url,
                url_complete: text("verification_uri_complete"),
                expires_at: timers::now_ms().saturating_add(expires_in * 1000),
                interval_ms: interval * 1000,
            })
        }

        /// What the setup panel shows.
        pub fn sign_in(&self) -> SignIn {
            SignIn {
                url: self.url.clone(),
                code: self.user_code.clone(),
                url_complete: self.url_complete.clone(),
                expires_at: Some(self.expires_at),
            }
        }

        /// How long to wait before asking again.
        pub fn interval(&self) -> Duration {
            Duration::from_millis(self.interval_ms)
        }

        pub fn expired(&self) -> bool {
            timers::now_ms() >= self.expires_at
        }

        /// Ask the token endpoint at `url` whether the code was entered. `fields` are the
        /// client's own (`client_id`, a `client_secret` if the service wants one); the grant
        /// type and device code are added.
        pub fn poll(&mut self, url: &str, fields: &[(&str, &str)]) -> Result<Poll> {
            if self.expired() {
                return Ok(Poll::Failed("expired_token".into()));
            }
            let mut form = vec![("grant_type", GRANT_TYPE), ("device_code", self.device_code.as_str())];
            form.extend_from_slice(fields);
            let r = Request::post(url).form(&form).header("Accept", "application/json").send()?;
            if r.ok() {
                return Ok(Poll::Done(r.json()?));
            }
            Ok(match oauth_error(&r).as_str() {
                "authorization_pending" => Poll::Pending,
                "slow_down" => {
                    self.interval_ms = (self.interval_ms + 5_000).min(60_000);
                    Poll::Pending
                }
                // Busy or briefly down: keep the code and ask again.
                "" if r.status == 429 || r.status >= 500 => Poll::Pending,
                "" => Poll::Failed(format!("HTTP {}", r.status)),
                other => Poll::Failed(other.into()),
            })
        }

        /// The one kept under `key`, if it is still good.
        pub fn load(key: &str) -> Result<Option<Self>> {
            Ok(storage::get_json::<Self>(key).ok().flatten().filter(|c| !c.expired()))
        }

        pub fn save(&self, key: &str) -> Result<()> {
            storage::set_json(key, self)
        }
    }

    /// A whole device sign-in for a plugin with a setup status entity: starts or resumes a
    /// code, shows it, asks on the `sign_in` timer, and starts a new code when one runs out
    /// (a few times; after that it waits for [`Flow::restart`], from a "Get a new code" setup
    /// action). The waiting code is kept in storage under `sign_in`, so a restart resumes it.
    pub struct Flow {
        service: String,
        device_url: String,
        token_url: String,
        start_fields: Vec<(String, String)>,
        poll_fields: Vec<(String, String)>,
        pending: Option<DeviceCode>,
        lapsed: u32,
    }

    /// The timer [`Flow`] uses; hand it to [`Flow::on_timer`].
    pub const TIMER: &str = "sign_in";
    const KEY: &str = "sign_in";
    /// Codes that may run out in a row before the flow stops starting new ones.
    const MAX_LAPSED: u32 = 4;

    fn owned(fields: &[(&str, &str)]) -> Vec<(String, String)> {
        fields.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }
    fn borrowed(fields: &[(String, String)]) -> Vec<(&str, &str)> {
        fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    impl Flow {
        /// `service` names where the person signs in ("Microsoft"), for the text older
        /// servers show.
        pub fn new(service: &str, device_url: &str, token_url: &str) -> Self {
            Flow {
                service: service.into(),
                device_url: device_url.into(),
                token_url: token_url.into(),
                start_fields: Vec::new(),
                poll_fields: Vec::new(),
                pending: None,
                lapsed: 0,
            }
        }
        /// Fields of the device authorization request (`client_id`, `scope`).
        pub fn start_with(mut self, fields: &[(&str, &str)]) -> Self {
            self.start_fields = owned(fields);
            self
        }
        /// Fields of each token request besides the grant (`client_id`, `client_secret`).
        pub fn poll_with(mut self, fields: &[(&str, &str)]) -> Self {
            self.poll_fields = owned(fields);
            self
        }

        /// Whether a code is out, waiting to be entered.
        pub fn waiting(&self) -> bool {
            self.pending.is_some()
        }

        /// Show the kept code if it is still good, or start a new one.
        pub fn begin(&mut self, status: &mut Entity) -> Result<()> {
            match DeviceCode::load(KEY)? {
                Some(code) => self.show(code, status),
                None => self.restart(status),
            }
        }

        /// Start a new code, whatever was waiting.
        pub fn restart(&mut self, status: &mut Entity) -> Result<()> {
            self.lapsed = 0;
            self.fresh(status)
        }

        fn fresh(&mut self, status: &mut Entity) -> Result<()> {
            let code = DeviceCode::start(&self.device_url, &borrowed(&self.start_fields))?;
            self.show(code, status)
        }

        fn show(&mut self, code: DeviceCode, status: &mut Entity) -> Result<()> {
            code.save(KEY)?;
            status.set("needs_pairing", code.sign_in().attributes(&self.service))?;
            timers::after(TIMER, code.interval())?;
            self.pending = Some(code);
            Ok(())
        }

        /// Forget the waiting code (signed in some other way, or settings changed).
        pub fn cancel(&mut self) -> Result<()> {
            self.pending = None;
            timers::cancel(TIMER)?;
            storage::delete(KEY)
        }

        /// On the [`TIMER`]: ask whether the code was entered. The token response once it
        /// has been; the plugin keeps what it needs and sets the status to connected.
        pub fn on_timer(&mut self, status: &mut Entity) -> Result<Option<Value>> {
            let Some(code) = self.pending.as_mut() else { return Ok(None) };
            let answer = match code.poll(&self.token_url, &borrowed(&self.poll_fields)) {
                Ok(a) => a,
                // Offline for a moment: ask again.
                Err(e) => {
                    crate::debug!("sign-in check failed: {e}");
                    Poll::Pending
                }
            };
            match answer {
                Poll::Pending => {
                    code.save(KEY)?;
                    timers::after(TIMER, code.interval())?;
                    Ok(None)
                }
                Poll::Done(tokens) => {
                    self.cancel()?;
                    self.lapsed = 0;
                    Ok(Some(tokens))
                }
                Poll::Failed(why) => {
                    self.cancel()?;
                    if why == "expired_token" {
                        self.lapsed += 1;
                        if self.lapsed < MAX_LAPSED {
                            return self.fresh(status).map(|()| None);
                        }
                    }
                    let error = if why == "expired_token" {
                        "The sign-in code ran out. Choose Get a new code to sign in.".to_owned()
                    } else if why == "access_denied" {
                        format!("The sign-in was declined at {}. Choose Get a new code to try again.", self.service)
                    } else {
                        format!("{} ended the sign-in ({why}). Choose Get a new code to try again.", self.service)
                    };
                    status.set("needs_pairing", crate::json!({ "error": error }))?;
                    Ok(None)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_and_prompt_attributes() {
        let s = SignIn::new("https://example.com/device", "WDJB-MJHT")
            .complete("https://example.com/device?code=WDJB-MJHT");
        let a = s.attributes("Example");
        assert_eq!(a["sign_in"]["code"], "WDJB-MJHT");
        assert_eq!(a["sign_in"]["url_complete"], "https://example.com/device?code=WDJB-MJHT");
        assert!(a["sign_in"].get("expires_at").is_none());
        assert_eq!(a["error"], "Sign in to Example: open https://example.com/device and enter the code WDJB-MJHT.");
        let p = Prompt::new("Press the link button on the hub.").attributes();
        assert_eq!(p["prompt"]["text"], "Press the link button on the hub.");
        assert_eq!(p["error"], "Press the link button on the hub.");
    }
}
