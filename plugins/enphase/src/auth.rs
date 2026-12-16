//! Tokens for IQ Gateways on firmware 7 and later.
//!
//! The gateway takes a JWT made by Enphase's Entrez service for the Enlighten account that owns
//! it. Getting one with the account is two calls: `POST enlighten.enphaseenergy.com/login/login.json`
//! with the email and password gives a `session_id`, and `POST entrez.enphaseenergy.com/tokens`
//! with that session, the gateway's serial number and the email gives the token as plain text.
//! A homeowner's token lasts about a year. The gateway itself checks it at `/auth/check_jwt`,
//! which also sets a session cookie.
//!
//! The token's claims are read without checking its signature (only the gateway can): they say
//! when it expires and which gateway it is for, so a stale or mismatched one is caught early.

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::base64_decode;

pub const LOGIN_URL: &str = "https://enlighten.enphaseenergy.com/login/login.json?";
pub const TOKEN_URL: &str = "https://entrez.enphaseenergy.com/tokens";
const TIMEOUT: Duration = Duration::from_secs(20);

/// Why the account couldn't give a token.
#[derive(Debug, Clone, PartialEq)]
pub enum CloudFail {
    /// Wrong email or password, or the account can't make a token for this gateway: trying
    /// again won't help until the settings change.
    Refused(String),
    /// Enlighten couldn't be reached or failed; worth trying again later.
    Down(String),
}

/// A JWT's claims, unverified. `None` when it isn't a JWT.
pub fn claims(token: &str) -> Option<Value> {
    let mut parts = token.trim().split('.');
    let (_, payload, _) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let bytes = base64_decode(payload)?;
    runewatt_plugin_sdk::serde_json::from_slice::<Value>(&bytes).ok().filter(Value::is_object)
}

/// When the token expires, in seconds since the epoch.
pub fn expiry(claims: &Value) -> Option<u64> {
    claims["exp"].as_u64().or_else(|| claims["exp"].as_f64().filter(|f| *f > 0.0).map(|f| f as u64))
}

/// The gateway serial a token is for (its `aud` claim), when it says.
pub fn audience(claims: &Value) -> Option<&str> {
    claims["aud"].as_str().filter(|s| !s.is_empty())
}

/// The cookies a response sets, as one `Cookie` header value (`name=value; name2=value2`).
pub fn cookies(r: &Response) -> Option<String> {
    let all: Vec<&str> = r
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, v)| v.split(';').next().map(str::trim))
        .filter(|c| c.contains('=') && !c.starts_with('='))
        .collect();
    (!all.is_empty()).then(|| all.join("; "))
}

fn cloud_error(e: Error) -> CloudFail {
    if e.is_denied() {
        CloudFail::Refused(
            "Runewatt may not reach Enlighten: allow the plugin's internet permission, or paste a token instead".into(),
        )
    } else {
        CloudFail::Down(format!("Enlighten didn't answer: {e}"))
    }
}

/// A new token for gateway `serial`, from the Enlighten account.
pub fn fetch(email: &str, password: &str, serial: &str) -> Result<String, CloudFail> {
    let r = Request::post(LOGIN_URL)
        .form(&[("user[email]", email), ("user[password]", password)])
        .timeout(TIMEOUT)
        .send()
        .map_err(cloud_error)?;
    match r.status {
        200..=299 => {}
        401 | 403 => return Err(CloudFail::Refused("Enlighten didn't accept the email and password".into())),
        429 => return Err(CloudFail::Down("Enlighten asks to slow down; trying again later".into())),
        s => return Err(CloudFail::Down(format!("Enlighten's sign-in answered HTTP {s}"))),
    }
    let login: Value = r.json().unwrap_or(Value::Null);
    let Some(session) = login["session_id"].as_str().filter(|s| !s.is_empty()) else {
        return Err(CloudFail::Refused(
            "Enlighten didn't sign in: check the email and password. An account with two-step sign-in can't be used here; paste a token instead".into(),
        ));
    };
    let r = Request::post(TOKEN_URL)
        .json(&json!({ "session_id": session, "serial_num": serial, "username": email }))
        .map_err(|e| CloudFail::Down(e.to_string()))?
        .timeout(TIMEOUT)
        .send()
        .map_err(cloud_error)?;
    match r.status {
        200..=299 => {}
        400..=499 => {
            return Err(CloudFail::Refused(format!(
                "Enlighten won't make a token for gateway {serial} (HTTP {}): is it on this account?",
                r.status
            )));
        }
        s => return Err(CloudFail::Down(format!("Enlighten's token service answered HTTP {s}"))),
    }
    let token = r.text().unwrap_or_default().trim().to_string();
    if claims(&token).is_none() {
        return Err(CloudFail::Down("Enlighten's token service didn't answer with a token".into()));
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::util::base64url_encode;

    fn jwt(claims: &Value) -> String {
        format!("{}.{}.sig", base64url_encode(br#"{"alg":"ES256"}"#), base64url_encode(claims.to_string().as_bytes()))
    }

    #[test]
    fn reads_claims() {
        let t =
            jwt(&json!({ "aud": "122302045678", "iss": "Entrez", "enphaseUser": "owner", "exp": 1_798_761_600u64 }));
        let c = claims(&t).unwrap();
        assert_eq!(expiry(&c), Some(1_798_761_600));
        assert_eq!(audience(&c), Some("122302045678"));
        assert_eq!(claims("not a token"), None);
        assert_eq!(claims("a.b.c.d"), None);
        assert_eq!(claims(&format!("x.{}.y", base64url_encode(b"[1]"))), None);
    }

    #[test]
    fn collects_cookies() {
        let r = Response {
            status: 200,
            headers: vec![
                ("Set-Cookie".into(), "sessionId=abc123; Path=/; HttpOnly; Secure".into()),
                ("content-type".into(), "text/html".into()),
                ("set-cookie".into(), "other=1".into()),
            ],
            body: vec![],
        };
        assert_eq!(cookies(&r).as_deref(), Some("sessionId=abc123; other=1"));
        assert_eq!(cookies(&Response { status: 200, headers: vec![], body: vec![] }), None);
    }
}
