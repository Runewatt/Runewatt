//! Signing in with a local UniFi OS account, and the parts of the console's own Protect API
//! (`/proxy/protect/api`) such a session reads. The Integration API answers only its API key, so
//! an account reads `bootstrap` (every device at once), changes cameras with `PATCH`, and
//! follows `/proxy/protect/ws/updates`, a binary stream of action and data frames.
//!
//! The sign-in is `POST /api/auth/login`, which answers with a `TOKEN` cookie (`UOS_TOKEN` on
//! some consoles) and a CSRF token that changing requests send back as `X-CSRF-Token`. The
//! console may rotate that token in `X-Updated-CSRF-Token` on any answer. A request answered
//! 401 signs in again once. A refused sign-in is remembered so polling doesn't keep sending the
//! password (a console locks an account after repeated failures); Test connection tries again.
use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;

pub const API: &str = "/proxy/protect/api";
pub const UPDATES: &str = "/proxy/protect/ws/updates";
/// The most a deflated frame may inflate to.
const MAX_FRAME: usize = 4 << 20;
const TIMEOUT: Duration = Duration::from_secs(10);
const LOGIN: &str = "UniFi Protect refused the username or password. Check them, or add a local account with a username and password in UniFi Protect > People";

pub struct Account {
    pub username: String,
    pub password: String,
    /// The session cookie, `TOKEN=…`, as it goes in a `Cookie` header.
    pub cookie: Option<String>,
    pub csrf: Option<String>,
    /// Why the console last refused the sign-in; no sign-in is tried while this is set.
    pub refused: Option<String>,
}

pub fn offline() -> Error {
    Error::msg("Cannot reach the console. Check its address, certificate trust and local-network permission")
}

/// A header value the plugin may send back: no line breaks or other control characters.
fn plain(v: &str) -> bool {
    !v.is_empty() && v.len() <= 8192 && !v.chars().any(char::is_control)
}

/// The session cookie (`TOKEN=…` or `UOS_TOKEN=…`) out of a `Set-Cookie` value, without its
/// attributes.
pub fn token_cookie(set_cookie: &str) -> Option<String> {
    set_cookie.split([';', ',']).map(str::trim).find_map(|part| {
        let (name, value) = part.split_once('=')?;
        (matches!(name, "TOKEN" | "UOS_TOKEN") && plain(value) && !value.contains(' ')).then(|| part.to_owned())
    })
}

/// What a refused sign-in tells the owner, from the code UniFi OS puts in the answer.
pub fn refusal(body: &[u8]) -> String {
    let code = serde_json::from_slice::<Value>(body).ok().and_then(|v| v["code"].as_str().map(str::to_owned));
    match code.as_deref().unwrap_or_default() {
        "MFA_AUTH_REQUIRED" => {
            "The UniFi Protect account needs two-step sign-in, which Runewatt can't do. Use a local account without it, added in UniFi Protect > People"
        }
        "AUTHENTICATION_FAILED_ACCOUNT_LOCKED" => {
            "The console locked the UniFi Protect account after failed sign-ins. Check the password, wait a while, then choose Test connection"
        }
        "AUTHENTICATION_FAILED_USER_IS_DEACTIVATED" => {
            "The UniFi Protect account is turned off. Turn it on in UniFi Protect > People, then choose Test connection"
        }
        "AUTHENTICATION_FAILED_USER_INVALID_PERMISSION" | "AUTHENTICATION_FAILED_ACCOUNT_NOT_EXIST_LOCALLY" => {
            "The account has no access to this console. Use a local account added in UniFi Protect > People, with access to Protect"
        }
        _ => LOGIN,
    }
    .to_owned()
}

impl Account {
    pub fn new(username: String, password: String) -> Self {
        Account { username, password, cookie: None, csrf: None, refused: None }
    }

    /// Sign in, keeping the session cookie and CSRF token.
    pub fn login(&mut self, origin: &str) -> Result<()> {
        self.cookie = None;
        self.csrf = None;
        if let Some(why) = &self.refused {
            return Err(Error::needs_setup(why.clone()));
        }
        let body = json!({"username": self.username, "password": self.password, "rememberMe": true, "token": ""});
        let r = Request::post(format!("{origin}/api/auth/login"))
            .json(&body)?
            .header("Accept", "application/json")
            .timeout(TIMEOUT)
            .send_lan(Trust::TrustOnFirstUse)
            .map_err(|_| offline())?;
        match r.status {
            200..=299 => {}
            404 => bail!(
                "This console doesn't offer UniFi OS sign-in. Check the console address, or use a Protect API key instead"
            ),
            429 => bail!("The console is limiting sign-ins. Wait a few minutes, then choose Test connection"),
            300..=399 => {
                bail!("The console redirected the sign-in. Enter its direct address; redirects are not followed")
            }
            400..=499 => {
                let why = refusal(&r.body);
                self.refused = Some(why.clone());
                return Err(Error::needs_setup(why));
            }
            _ => bail!("The console couldn't sign in right now. Check that it is running and try again"),
        }
        let cookie =
            r.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).find_map(|(_, v)| token_cookie(v));
        let Some(cookie) = cookie else {
            bail!(
                "The console accepted the sign-in but started no session. Check that the address is a UniFi OS console"
            )
        };
        self.cookie = Some(cookie);
        self.note(&r);
        Ok(())
    }

    /// Take a rotated CSRF token from an answer.
    pub fn note(&mut self, r: &Response) {
        if let Some(t) = r.header("x-updated-csrf-token").or_else(|| r.header("x-csrf-token")).filter(|t| plain(t)) {
            self.csrf = Some(t.to_owned());
        }
    }

    /// The headers a signed-in request or WebSocket sends.
    pub fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = vec![];
        if let Some(c) = &self.cookie {
            h.push(("Cookie", c.clone()));
        }
        if let Some(t) = &self.csrf {
            h.push(("X-CSRF-Token", t.clone()));
        }
        h
    }
}

/// One frame of an updates packet: 8 header bytes (kind, format, deflated, reserved, size as a
/// big-endian u32), then the payload. Returns the payload as JSON and where the next frame starts.
fn frame(buf: &[u8], at: usize, kind: u8) -> Option<(Value, usize)> {
    let head = buf.get(at..at + 8)?;
    let size = u32::from_be_bytes(head[4..8].try_into().ok()?) as usize;
    let end = (at + 8).checked_add(size)?;
    let body = buf.get(at + 8..end)?;
    if head[0] != kind {
        return None;
    }
    let inflated;
    let body = match head[2] {
        0 => body,
        _ => {
            inflated = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(body, MAX_FRAME).ok()?;
            &inflated[..]
        }
    };
    let value = match head[1] {
        1 => serde_json::from_slice(body).ok()?,
        2 => Value::String(String::from_utf8(body.to_vec()).ok()?),
        _ => Value::Null,
    };
    Some((value, end))
}

/// An updates packet: its action frame (`action`, `modelKey`, `id`, `newUpdateId`) and its data,
/// or None for anything malformed.
pub fn decode(buf: &[u8]) -> Option<(Value, Value)> {
    let (action, next) = frame(buf, 0, 1)?;
    let (data, end) = frame(buf, next, 2)?;
    (end == buf.len() && action.is_object()).then_some((action, data))
}

/// The RTSP channel Protect numbers each quality with.
pub fn channel(quality: &str) -> u64 {
    match quality {
        "high" => 0,
        "medium" => 1,
        "low" => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame_of(kind: u8, body: &[u8], deflated: bool) -> Vec<u8> {
        let body = if deflated { miniz_oxide::deflate::compress_to_vec_zlib(body, 6) } else { body.to_vec() };
        let mut f = vec![kind, 1, deflated as u8, 0];
        f.extend_from_slice(&(body.len() as u32).to_be_bytes());
        f.extend_from_slice(&body);
        f
    }

    #[test]
    fn packets_decode_plain_and_deflated() {
        let head = br#"{"action":"update","modelKey":"camera","id":"c1","newUpdateId":"u2"}"#;
        let data = br#"{"isMotionDetected":true}"#;
        for deflated in [false, true] {
            let mut p = frame_of(1, head, deflated);
            p.extend(frame_of(2, data, !deflated));
            let (a, d) = decode(&p).unwrap();
            assert_eq!(a["newUpdateId"], "u2");
            assert_eq!(d, json!({"isMotionDetected": true}));
            // Truncated, padded or out of order: nothing.
            assert!(decode(&p[..p.len() - 1]).is_none());
            let mut padded = p.clone();
            padded.push(0);
            assert!(decode(&padded).is_none());
        }
        let mut swapped = frame_of(2, head, false);
        swapped.extend(frame_of(1, data, false));
        assert!(decode(&swapped).is_none());
    }

    #[test]
    fn session_cookies_and_refusals() {
        assert_eq!(
            token_cookie("TOKEN=abc.def; path=/; samesite=none; secure; httponly").as_deref(),
            Some("TOKEN=abc.def")
        );
        assert_eq!(
            token_cookie("UOS_TOKEN=xyz; Expires=Wed, 21 Oct 2026 07:28:00 GMT").as_deref(),
            Some("UOS_TOKEN=xyz")
        );
        assert_eq!(token_cookie("other=1; path=/"), None);
        assert_eq!(token_cookie("TOKEN=; path=/"), None);
        assert_eq!(refusal(b"not json"), LOGIN);
        assert!(refusal(br#"{"code":"MFA_AUTH_REQUIRED","message":"x"}"#).contains("two-step"));
    }
}
