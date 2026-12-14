//! ecobee web login (Auth0 universal login + PKCE), done inside the sandbox.
//!
//! The v0.1 host never follows redirects, so this module walks the 302
//! chain itself and keeps a tiny cookie jar for auth.ecobee.com. When the
//! chain is about to leave auth.ecobee.com (the authCallback on
//! www.ecobee.com) the `code` is read from the Location header instead.

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::base64url_encode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const AUTH: &str = "https://auth.ecobee.com";
pub const CLIENT_ID: &str = "183eORFPlXyz9BbDZwqexHPBQoVjgadh";
pub const REDIRECT_URI: &str = "https://www.ecobee.com/home/authCallback";
const AUDIENCE: &str = "https://prod.ecobee.com/api/v1";
const SCOPE: &str = "openid offline_access smartWrite piiWrite piiRead smartRead deleteGrants";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_ms: u64,
}

/// Saved between `login` and `submit_mfa`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MfaChallenge {
    pub url: String,
    pub state: String,
    pub cookies: BTreeMap<String, String>,
    pub verifier: String,
    pub kind: String,
}

pub enum LoginOutcome {
    Tokens(Tokens),
    Mfa(MfaChallenge),
}

#[derive(Default)]
struct Jar(BTreeMap<String, String>);

impl Jar {
    fn absorb(&mut self, r: &Response) {
        for (k, v) in &r.headers {
            if k.eq_ignore_ascii_case("set-cookie")
                && let Some((name, rest)) = v.split_once('=')
            {
                let val = rest.split(';').next().unwrap_or("").to_string();
                self.0.insert(name.trim().to_string(), val);
            }
        }
    }
    fn header(&self) -> String {
        self.0.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
    }
}

fn param(url: &str, name: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    q.split('&').find_map(|kv| kv.strip_prefix(&format!("{name}=")).map(String::from))
}

fn absolute(base: &str, loc: &str) -> String {
    if loc.starts_with("http://") || loc.starts_with("https://") {
        loc.to_string()
    } else if loc.starts_with('/') {
        format!("{AUTH}{loc}")
    } else {
        let dir = base.rsplit_once('/').map(|x| x.0).unwrap_or(AUTH);
        format!("{dir}/{loc}")
    }
}

fn is_redirect(r: &Response) -> bool {
    matches!(r.status, 301 | 302 | 303 | 307 | 308)
}

fn send(jar: &mut Jar, req: Request) -> Result<Response> {
    let req = if jar.0.is_empty() { req } else { req.header("Cookie", jar.header()) };
    let r = req.header("User-Agent", "runewatt-ecobee/0.1").send()?;
    jar.absorb(&r);
    Ok(r)
}

/// Follow redirects within auth.ecobee.com; return the terminal URL. The URL
/// that leaves the domain is returned without being fetched.
fn walk(jar: &mut Jar, mut url: String, mut r: Response) -> Result<String> {
    for _ in 0..10 {
        if !is_redirect(&r) {
            return Ok(url);
        }
        let loc = r.header("location").ok_or("redirect without Location")?.to_string();
        let next = absolute(&url, &loc);
        if !next.starts_with(AUTH) {
            return Ok(next);
        }
        r = send(jar, Request::get(&next))?;
        url = next;
    }
    bail!("Auth0 redirect chain exceeded 10 hops")
}

fn pkce() -> Result<(String, String)> {
    let mut raw = [0u8; 48];
    getrandom::fill(&mut raw).map_err(|e| Error::msg(format!("random: {e}")))?;
    let verifier = base64url_encode(&raw);
    let challenge = base64url_encode(&Sha256::digest(verifier.as_bytes()));
    Ok((verifier, challenge))
}

fn classify(jar: &Jar, landed: &str, verifier: &str) -> Result<LoginOutcome> {
    for (path, kind) in [("/u/mfa-otp-challenge", "otp"), ("/u/mfa-sms-challenge", "sms")] {
        if landed.contains(path) {
            return Ok(LoginOutcome::Mfa(MfaChallenge {
                url: landed.to_string(),
                state: param(landed, "state").unwrap_or_default(),
                cookies: jar.0.clone(),
                verifier: verifier.to_string(),
                kind: kind.into(),
            }));
        }
    }
    if landed.contains("/u/mfa-") {
        bail!("ecobee asked for an MFA method other than an authenticator app or SMS; not supported yet");
    }
    if landed.contains("/u/login/password") {
        return Err(Error::needs_setup("ecobee rejected the password: correct it in the plugin's settings"));
    }
    if landed.contains("/u/custom-prompt") {
        return Err(Error::needs_setup(format!(
            "ecobee wants you to accept a prompt (e.g. new terms): sign in once at {AUTH}/u/login in a browser, then save the plugin's settings"
        )));
    }
    let code = param(landed, "code").ok_or_else(|| Error::msg(format!("unexpected end of login at {landed}")))?;
    Ok(LoginOutcome::Tokens(exchange(&code, verifier)?))
}

pub fn login(username: &str, password: &str) -> Result<LoginOutcome> {
    let (verifier, challenge) = pkce()?;
    let mut jar = Jar::default();
    let start = Request::get(format!("{AUTH}/authorize"))
        .query("response_type", "code")
        .query("client_id", CLIENT_ID)
        .query("redirect_uri", REDIRECT_URI)
        .query("audience", AUDIENCE)
        .query("scope", SCOPE)
        .query("code_challenge", &challenge)
        .query("code_challenge_method", "S256");
    let start_url = start.url().to_string();
    let r = send(&mut jar, start)?;
    let identifier = walk(&mut jar, start_url, r)?;
    if !identifier.contains("/u/login/identifier") {
        bail!("ecobee's login page moved (landed at {identifier})");
    }
    let state = param(&identifier, "state").unwrap_or_default();
    let r = send(&mut jar, Request::post(&identifier).form(&[("state", &state), ("username", username)]))?;
    let pw_url = walk(&mut jar, identifier.clone(), r)?;
    if !pw_url.contains("/u/login/password") {
        return Err(Error::needs_setup("ecobee did not accept the email address: correct it in the plugin's settings"));
    }
    let state = param(&pw_url, "state").unwrap_or_default();
    let r = send(
        &mut jar,
        Request::post(&pw_url).form(&[("state", &state), ("username", username), ("password", password)]),
    )?;
    let landed = walk(&mut jar, pw_url, r)?;
    classify(&jar, &landed, &verifier)
}

pub fn submit_mfa(ch: &MfaChallenge, code: &str) -> Result<Tokens> {
    let mut jar = Jar(ch.cookies.clone());
    let r = send(&mut jar, Request::post(&ch.url).form(&[("state", &ch.state), ("code", code)]))?;
    if r.status == 400 {
        bail!("ecobee did not accept the MFA code");
    }
    let landed = walk(&mut jar, ch.url.clone(), r)?;
    if landed.contains("/u/mfa-") {
        bail!("ecobee did not accept the MFA code");
    }
    match classify(&jar, &landed, &ch.verifier)? {
        LoginOutcome::Tokens(t) => Ok(t),
        LoginOutcome::Mfa(_) => bail!("ecobee asked for another MFA step"),
    }
}

#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

fn token_request(fields: &[(&str, &str)]) -> Result<TokenResp> {
    let r = Request::post(format!("{AUTH}/oauth/token")).form(fields).send()?;
    if r.status == 400 || r.status == 401 || r.status == 403 {
        let body = r.text().unwrap_or_default();
        if body.contains("invalid_grant") {
            return Err(Error::needs_setup(
                "ecobee no longer accepts the saved sign-in: save the plugin's settings, with your email and password, to sign in again",
            ));
        }
        bail!("token request failed: HTTP {} {body}", r.status);
    }
    r.error_for_status()?.json()
}

fn exchange(code: &str, verifier: &str) -> Result<Tokens> {
    let t = token_request(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", verifier),
        ("client_id", CLIENT_ID),
        ("redirect_uri", REDIRECT_URI),
    ])?;
    let refresh = t.refresh_token.ok_or("token response had no refresh_token")?;
    Ok(Tokens {
        access_token: t.access_token,
        refresh_token: refresh,
        expires_at_ms: timers::now_ms() + t.expires_in.unwrap_or(3600) * 1000,
    })
}

pub fn refresh(old: &Tokens) -> Result<Tokens> {
    let t = token_request(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", &old.refresh_token),
        ("client_id", CLIENT_ID),
    ])?;
    Ok(Tokens {
        access_token: t.access_token,
        // Auth0 may rotate the refresh token; keep the old one if it didn't.
        refresh_token: t.refresh_token.unwrap_or_else(|| old.refresh_token.clone()),
        expires_at_ms: timers::now_ms() + t.expires_in.unwrap_or(3600) * 1000,
    })
}
