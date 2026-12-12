//! Bounded Azure B2C sign-in; passwords/cookies never enter entity state or logs.
use super::{Failure, Reply, app_config::CLIENT_ID};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use runewatt_plugin_sdk::{prelude::*, serde_json};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use url::Url;

pub const ORIGIN: &str = "https://login.subzero-wolf.com";
const BASE: &str = "https://login.subzero-wolf.com/SubZeroB2CPrd.onmicrosoft.com/B2C_1A_SIGNUP_SIGNIN/oauth2/v2.0";
const REDIRECT: &str = "com.szg.szgdigitalproductexperience://oauth/redirect";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36";
fn scope() -> String {
    format!("openid offline_access {CLIENT_ID}")
}
fn random(n: usize) -> Reply<String> {
    let mut bytes = vec![0; n];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Unavailable("Secure random generation failed."))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |difference, (a, b)| difference | (a ^ b)) == 0
}
fn checked_url(raw: &str) -> Reply<Url> {
    let url = Url::parse(raw).map_err(|_| Failure::Setup("The sign-in service returned an invalid address."))?;
    if url.scheme() != "https"
        || url.host_str() != Some("login.subzero-wolf.com")
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(Failure::Setup("This sign-in provider is not supported. Use a Sub-Zero email/password account."));
    }
    Ok(url)
}
fn variable(page: &str, name: &str) -> Reply<Value> {
    let tail = page
        .find(&format!("var {name}"))
        .and_then(|i| page[i..].split_once('=').map(|(_, rest)| rest.trim_start()))
        .ok_or(Failure::Setup("The Sub-Zero sign-in page changed; this integration needs an update."))?;
    let mut stream = serde_json::Deserializer::from_str(tail).into_iter::<Value>();
    let v = stream
        .next()
        .and_then(|v| v.ok())
        .filter(Value::is_object)
        .ok_or(Failure::Setup("The Sub-Zero sign-in page returned invalid settings."))?;
    if v.to_string().len() > 16384 {
        return Err(Failure::Setup("The sign-in settings exceed their size limit."));
    }
    Ok(v)
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub bearer: String,
    pub refresh: String,
    pub user: String,
    pub expires: u64,
    pub binding: String,
}
impl Tokens {
    pub fn parse(v: &Value, binding: &str, old: Option<&Tokens>, nonce: Option<&str>) -> Reply<Self> {
        let bearer = v["id_token"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 16384)
            .ok_or(Failure::Setup("Sub-Zero did not return an identity token. Sign in again."))?;
        let parts: Vec<_> = bearer.split('.').collect();
        if parts.len() != 3 {
            return Err(Failure::Setup("The identity token is invalid."));
        }
        // Tokens are read only from the pinned HTTPS token endpoint. Claims are
        // identity/expiry metadata, never a replacement for server authorization.
        let bytes = URL_SAFE_NO_PAD.decode(parts[1]).map_err(|_| Failure::Setup("The identity token is invalid."))?;
        let claims: Value =
            serde_json::from_slice(&bytes).map_err(|_| Failure::Setup("The identity token is invalid."))?;
        let user = claims["mergedId"]
            .as_str()
            .or(claims["sub"].as_str())
            .filter(|v| !v.is_empty() && v.len() <= 128 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            .ok_or(Failure::Setup("Sub-Zero did not identify the signed-in account."))?;
        if claims["aud"] != CLIENT_ID
            || nonce.is_some_and(|expected| !same(claims["nonce"].as_str().unwrap_or(""), expected))
        {
            return Err(Failure::Setup("The sign-in response did not match this request. Start sign-in again."));
        }
        if old.is_some_and(|t| !t.user.eq_ignore_ascii_case(user)) {
            return Err(Failure::Setup("The refreshed account identity changed. Sign in again."));
        }
        let refresh = v["refresh_token"]
            .as_str()
            .or_else(|| old.map(|t| t.refresh.as_str()))
            .filter(|v| !v.is_empty() && v.len() <= 16384)
            .ok_or(Failure::Setup("Sub-Zero did not return a renewable sign-in."))?;
        let now = timers::now_ms();
        let seconds = v["id_token_expires_in"]
            .as_u64()
            .or(v["expires_in"].as_u64())
            .or_else(|| claims["exp"].as_u64()?.checked_sub(now / 1000))
            .filter(|v| (60..=86400).contains(v))
            .ok_or(Failure::Setup("Sub-Zero returned an invalid token expiry."))?;
        Ok(Self {
            bearer: bearer.into(),
            refresh: refresh.into(),
            user: user.into(),
            expires: now.saturating_add(seconds * 1000),
            binding: binding.into(),
        })
    }
}
fn token(fields: &[(&str, &str)]) -> Reply<Value> {
    let r = Request::post(format!("{BASE}/token"))
        .header("User-Agent", "Dalvik/2.1.0")
        .form(fields)
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(|_| Failure::Unavailable("The Sub-Zero sign-in service could not be reached."))?;
    if r.status == 429 {
        return Err(Failure::Rate);
    }
    if matches!(r.status, 400 | 401 | 403) {
        return Err(Failure::Setup("Sub-Zero rejected or expired this sign-in. Start sign-in again."));
    }
    if r.status != 200 || r.body.len() > 65536 {
        return Err(Failure::Unavailable("The Sub-Zero token service did not return a usable response."));
    }
    r.json().map_err(|_| Failure::Setup("Sub-Zero returned invalid token data."))
}
pub fn refresh(old: &Tokens) -> Reply<Tokens> {
    let v = token(&[
        ("grant_type", "refresh_token"),
        ("client_id", CLIENT_ID),
        ("refresh_token", &old.refresh),
        ("scope", &scope()),
    ])?;
    Tokens::parse(&v, &old.binding, Some(old), None)
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Pending {
    pub binding: String,
    pub expires: u64,
    state: String,
    nonce: String,
    verifier: String,
    cookies: BTreeMap<String, String>,
    settings: Value,
    last_url: String,
    pub phone: String,
    phone_id: String,
    pub sent: bool,
    pub attempts: u8,
}
pub enum Login {
    Complete(Tokens),
    Challenge(Pending),
}
impl Pending {
    pub fn valid(&self, binding: &str) -> bool {
        self.binding == binding && self.expires > timers::now_ms() && self.attempts < 3
    }
    fn guard(&self) -> Reply<()> {
        if !self.valid(&self.binding) {
            return Err(Failure::Setup("Verification expired. Start sign-in again."));
        }
        Ok(())
    }
    fn request(&mut self, mut request: Request) -> Reply<runewatt_plugin_sdk::http::Response> {
        self.guard()?;
        checked_url(request.url())?;
        if !self.cookies.is_empty() {
            request = request.header("Cookie", self.cookies.values().cloned().collect::<Vec<_>>().join("; "));
        }
        let r = request
            .header("User-Agent", UA)
            .timeout(Duration::from_secs(30))
            .send()
            .map_err(|_| Failure::Unavailable("The Sub-Zero sign-in service could not be reached."))?;
        if r.status == 429 {
            return Err(Failure::Rate);
        }
        if r.body.len() > 262144 {
            return Err(Failure::Setup("The sign-in page exceeds its size limit."));
        }
        for (_, cookie) in r.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie")) {
            let pair = cookie.split(';').next().unwrap_or("");
            let Some((name, _)) = pair.split_once('=') else { continue };
            if pair.len() > 4096
                || name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                || pair.contains(['\r', '\n'])
            {
                return Err(Failure::Setup("The sign-in service returned an invalid session cookie."));
            }
            if cookie.to_ascii_lowercase().contains("max-age=0") {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.into(), pair.into());
            }
        }
        if self.cookies.len() > 64 || self.cookies.values().map(String::len).sum::<usize>() > 16384 {
            return Err(Failure::Setup("The sign-in session exceeds its size limit."));
        }
        Ok(r)
    }
    fn navigate(&mut self, mut url: String) -> Reply<Option<String>> {
        for _ in 0..10 {
            let parsed = Url::parse(&url).map_err(|_| Failure::Setup("Sub-Zero returned an invalid redirect."))?;
            let expected = Url::parse(REDIRECT).unwrap();
            if parsed.scheme() == expected.scheme()
                && parsed.host_str() == expected.host_str()
                && parsed.path() == expected.path()
            {
                if !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || parsed.fragment().is_some()
                    || parsed.port().is_some()
                {
                    return Err(Failure::Setup("The sign-in callback is invalid."));
                }
                let params: Vec<_> = parsed.query_pairs().collect();
                if params.iter().filter(|(k, _)| k == "state").count() != 1
                    || params.iter().filter(|(k, _)| k == "code").count() != 1
                    || params.iter().any(|(k, _)| k == "error")
                {
                    return Err(Failure::Setup("Sub-Zero did not authorize this sign-in."));
                }
                let state = params.iter().find(|(k, _)| k == "state").unwrap().1.as_ref();
                if !same(state, &self.state) {
                    return Err(Failure::Setup("The sign-in response did not match this request."));
                }
                return Ok(params
                    .iter()
                    .find(|(k, _)| k == "code")
                    .map(|(_, v)| v.to_string())
                    .filter(|v| !v.is_empty() && v.len() <= 8192));
            }
            checked_url(&url)?;
            let r = self.request(Request::get(&url))?;
            if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
                let next = r.header("Location").ok_or(Failure::Setup("The sign-in redirect has no destination."))?;
                url = parsed.join(next).map_err(|_| Failure::Setup("The sign-in redirect is invalid."))?.to_string();
                continue;
            }
            if r.status != 200 {
                return Err(Failure::Unavailable("Sub-Zero could not load the sign-in page."));
            }
            let page = r.text().map_err(|_| Failure::Setup("The sign-in page is invalid."))?;
            self.settings = variable(&page, "SETTINGS")?;
            self.last_url = url;
            if self.settings["api"] == "Phonefactor" {
                let captcha = &self.settings["config"]["enableCaptchaChallenge"];
                if captcha == true || captcha.as_str().is_some_and(|v| v.eq_ignore_ascii_case("true")) {
                    return Err(Failure::Setup(
                        "Sub-Zero requires an image CAPTCHA. Complete account verification in the Owner's App, then try sign-in again. If it persists, this integration cannot complete that challenge yet.",
                    ));
                }
                let phones = variable(&page, "UV_PHONE")?;
                let first = phones["PhoneNumbers"]
                    .as_array()
                    .and_then(|v| v.first())
                    .ok_or(Failure::Setup("No supported SMS verification method was offered."))?;
                self.phone_id = first["Id"]
                    .as_u64()
                    .map(|v| v.to_string())
                    .or_else(|| first["Id"].as_str().map(str::to_owned))
                    .filter(|v| !v.is_empty() && v.len() <= 32 && v.bytes().all(|b| b.is_ascii_alphanumeric()))
                    .ok_or(Failure::Setup("The verification method is invalid."))?;
                // Never expose even a masked phone from an unvalidated page as HTML.
                self.phone = first["MaskedNumber"]
                    .as_str()
                    .filter(|v| v.len() <= 64 && !v.chars().any(char::is_control))
                    .unwrap_or("your account phone")
                    .into();
            }
            return Ok(None);
        }
        Err(Failure::Setup("Sub-Zero returned too many sign-in redirects."))
    }
    fn ajax(&mut self, path: &str, fields: &[(&str, &str)]) -> Reply<Value> {
        let tenant = self.settings["hosts"]["tenant"]
            .as_str()
            .filter(|v| v.starts_with('/') && !v.starts_with("//") && !v.contains(['?', '#', '\\']))
            .ok_or(Failure::Setup("The sign-in tenant is invalid."))?;
        let csrf = self.settings["csrf"].as_str().ok_or(Failure::Setup("The sign-in session is invalid."))?;
        let tx = self.settings["transId"].as_str().ok_or(Failure::Setup("The sign-in session is invalid."))?;
        let policy =
            self.settings["hosts"]["policy"].as_str().ok_or(Failure::Setup("The sign-in policy is invalid."))?;
        let mut request = Request::post(format!("{ORIGIN}{tenant}/{path}"))
            .query("tx", tx)
            .query("p", policy)
            .header("X-CSRF-TOKEN", csrf)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Origin", ORIGIN)
            .header("Referer", &self.last_url)
            .header("Accept", "application/json, text/javascript, */*; q=0.01")
            .form(fields);
        if self.settings["isPageViewIdSentWithHeader"] == true
            && let Some(view) = self.settings["pageViewId"].as_str()
        {
            request = request.header("x-ms-cpim-pageviewid", view);
        }
        let r = self.request(request)?;
        if r.status != 200 {
            return Err(Failure::Unavailable("The sign-in form could not be submitted."));
        }
        let v: Value = r.json().map_err(|_| Failure::Setup("The sign-in form returned invalid data."))?;
        if v["status"] == "429" || v["status"] == 429 {
            return Err(Failure::Rate);
        }
        Ok(v)
    }
    fn confirm(&mut self) -> Reply<Option<Tokens>> {
        let tenant =
            self.settings["hosts"]["tenant"].as_str().ok_or(Failure::Setup("The sign-in tenant is invalid."))?;
        let api = self.settings["api"]
            .as_str()
            .filter(|v| matches!(*v, "CombinedSigninAndSignup" | "Phonefactor"))
            .ok_or(Failure::Setup("Sub-Zero requires an unsupported verification method."))?;
        let r = Request::get(format!("{ORIGIN}{tenant}/api/{api}/confirmed"))
            .query("rememberMe", "false")
            .query("csrf_token", self.settings["csrf"].as_str().unwrap_or(""))
            .query("tx", self.settings["transId"].as_str().unwrap_or(""))
            .query("p", self.settings["hosts"]["policy"].as_str().unwrap_or(""));
        if let Some(code) = self.navigate(r.url().into())? {
            let v = token(&[
                ("grant_type", "authorization_code"),
                ("client_id", CLIENT_ID),
                ("redirect_uri", REDIRECT),
                ("code", &code),
                ("code_verifier", &self.verifier),
                ("scope", &scope()),
            ])?;
            return Tokens::parse(&v, &self.binding, None, Some(&self.nonce)).map(Some);
        }
        if self.settings["api"] != "Phonefactor" {
            return Err(Failure::Setup("Sub-Zero requires an unsupported verification step."));
        }
        Ok(None)
    }
    pub fn send_code(&mut self) -> Reply<()> {
        if self.sent {
            return Err(Failure::Pair("A verification code was already requested. Enter it or start sign-in again."));
        }
        let id = self.phone_id.clone();
        let v = self.ajax(
            "Phonefactor/verify",
            &[("request_type", "VERIFICATION_REQUEST"), ("auth_type", "onewaysms"), ("id", &id)],
        )?;
        if v["status"] != "200" {
            return Err(Failure::Pair(
                "Sub-Zero could not send the verification code. Check the account phone and start sign-in again.",
            ));
        }
        self.sent = true;
        Ok(())
    }
    pub fn verify(&mut self, code: &str) -> Reply<Tokens> {
        self.guard()?;
        if !self.sent {
            return Err(Failure::Pair("Request an SMS code first."));
        }
        if !(4..=10).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Failure::Pair("Enter the SMS verification code in Settings, save, then verify."));
        }
        let v =
            self.ajax("Phonefactor/verify", &[("request_type", "VALIDATION_REQUEST"), ("verification_code", code)])?;
        self.attempts += 1;
        if v["status"] != "200" {
            return Err(if self.attempts >= 3 {
                Failure::Setup("Verification attempts exhausted. Start sign-in again.")
            } else {
                Failure::Pair("The verification code was not accepted. Check it and try again.")
            });
        }
        // Guard checks the next request too; the third successful attempt is allowed.
        self.attempts = self.attempts.saturating_sub(1);
        self.confirm()?.ok_or(Failure::Setup("Sub-Zero requested another unsupported verification step."))
    }
}
pub fn begin(email: &str, password: &str, binding: &str) -> Reply<Login> {
    if email.trim().is_empty() || email.len() > 254 || password.is_empty() || password.len() > 4096 {
        return Err(Failure::Setup("Enter your Owner's App email and password in Settings."));
    }
    let mut p = Pending {
        binding: binding.into(),
        expires: timers::now_ms() + 300_000,
        state: random(32)?,
        nonce: random(32)?,
        verifier: random(48)?,
        cookies: BTreeMap::new(),
        settings: Value::Null,
        last_url: String::new(),
        phone: String::new(),
        phone_id: String::new(),
        sent: false,
        attempts: 0,
    };
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(p.verifier.as_bytes()));
    let r = Request::get(format!("{BASE}/authorize"))
        .query("client_id", CLIENT_ID)
        .query("redirect_uri", REDIRECT)
        .query("response_type", "code")
        .query("scope", scope())
        .query("state", &p.state)
        .query("nonce", &p.nonce)
        .query("code_challenge", challenge)
        .query("code_challenge_method", "S256");
    p.navigate(r.url().into())?;
    if p.settings["api"] != "CombinedSigninAndSignup" {
        return Err(Failure::Setup("Sub-Zero returned an unsupported sign-in step."));
    }
    let response =
        p.ajax("SelfAsserted", &[("request_type", "RESPONSE"), ("signInName", email), ("password", password)])?;
    if response["status"] != "200" {
        return Err(Failure::Setup("Sub-Zero did not accept the account email and password."));
    }
    match p.confirm()? {
        Some(tokens) => Ok(Login::Complete(tokens)),
        None => Ok(Login::Challenge(p)),
    }
}
