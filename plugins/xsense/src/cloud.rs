//! The X-Sense cloud: the app API on api.x-sense-iot.com, Cognito sign-in, and AWS IoT
//! device shadows. README.md describes the protocol.

use crate::sigv4::{self, Credentials};
use crate::srp;
use crate::time;
use md5::{Digest, Md5};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json::Map;
use runewatt_plugin_sdk::util::{base64_decode, base64_encode};
use serde::{Deserialize, Serialize};

pub const API: &str = "https://api.x-sense-iot.com/app";
/// The one region whose Cognito host the manifest allows.
pub const COGNITO_REGION: &str = "us-east-1";
const APP_VERSION: &str = "v1.22.0_20240914.1";
const APP_CODE: &str = "1220";
const CLIENT_TYPE: &str = "1";
const SESSION_EXPIRED: [&str; 2] = ["10000008", "10000020"];
const SESSION_EXPIRED_TEXT: &str = "the X-Sense session expired";
const TIMEOUT: Duration = Duration::from_secs(15);

pub const REFUSED: &str =
    "X-Sense did not accept the email or password. Correct them in the plugin's settings and save.";

/// The X-Sense app's Cognito client, as the app API hands it out.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct AppClient {
    pub client_id: String,
    /// The usable secret (already trimmed), base64.
    pub secret: String,
    pub pool_id: String,
    pub region: String,
}

impl AppClient {
    fn secret_bytes(&self) -> Vec<u8> {
        base64_decode(&self.secret).unwrap_or_default()
    }
    fn pool_name(&self) -> &str {
        self.pool_id.split_once('_').map_or(self.pool_id.as_str(), |(_, name)| name)
    }
    fn cognito_url(&self) -> String {
        format!("https://cognito-idp.{}.amazonaws.com/", self.region)
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Tokens {
    pub access: String,
    pub id: String,
    pub refresh: String,
    pub expires_at_ms: u64,
    /// Cognito's user name for the account (a UUID), from the SRP challenge.
    pub user: String,
}

/// What is kept between starts: the app client and the sign-in, tied to the account settings.
#[derive(Serialize, Deserialize, Default)]
pub struct Saved {
    pub binding: String,
    pub client: Option<AppClient>,
    pub tokens: Option<Tokens>,
}

struct Aws {
    key: String,
    secret: String,
    token: String,
    expires_at_ms: u64,
}

pub struct Cloud {
    email: String,
    password: String,
    pub saved: Saved,
    aws: Option<Aws>,
}

enum Cognito {
    Ok(Value),
    Refused { kind: String, message: String },
}

fn reach(e: Error) -> Error {
    if e.is_denied() {
        Error::needs_setup("Allow the plugin's network permission for the X-Sense cloud, then save the settings.")
    } else {
        Error::msg(format!("Cannot reach the X-Sense cloud: {e}"))
    }
}

/// `md5(values in order ‖ secret)`: how the app API checks a request's parameters.
pub fn mac(params: &[(&str, Value)], secret: &[u8]) -> String {
    let mut h = Md5::new();
    for (_, v) in params {
        match v {
            Value::String(s) => h.update(s.as_bytes()),
            Value::Array(items) if items.iter().all(Value::is_string) => {
                for s in items.iter().filter_map(Value::as_str) {
                    h.update(s.as_bytes());
                }
            }
            Value::Null => h.update(b"null"),
            other => h.update(other.to_string().as_bytes()),
        }
    }
    h.update(secret);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// A claim from a JWT's payload, without checking the signature (the token came straight
/// from Cognito over TLS; this only reads the account's numeric id).
fn jwt_claim(token: &str, claim: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64_decode(payload)?;
    let v: Value = runewatt_plugin_sdk::serde_json::from_slice(&bytes).ok()?;
    text(&v, claim)
}

/// A host label for an AWS region the cloud named, such as `us-east-1`.
pub fn valid_region(r: &str) -> bool {
    (4..=32).contains(&r.len())
        && r.starts_with(|c: char| c.is_ascii_lowercase())
        && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !r.ends_with('-')
}

impl Cloud {
    pub fn new(email: &str, password: &str, saved: Saved) -> Self {
        Self { email: email.to_string(), password: password.to_string(), saved, aws: None }
    }

    fn save(&self) -> Result<()> {
        storage::set_json("session", &self.saved)
    }

    /// The account id commands carry: the `user_id_code` claim, or Cognito's user name.
    pub fn command_user(&self) -> String {
        let Some(t) = &self.saved.tokens else { return String::new() };
        [&t.id, &t.access].into_iter().find_map(|tok| jwt_claim(tok, "user_id_code")).unwrap_or_else(|| t.user.clone())
    }

    // ---- app API -------------------------------------------------------------------------

    fn post_app(&self, biz: &str, params: &[(&str, Value)], secret: &[u8], token: Option<&str>) -> Result<Value> {
        let mut body = Map::new();
        for (k, v) in params {
            body.insert((*k).to_string(), v.clone());
        }
        body.insert("clientType".into(), json!(CLIENT_TYPE));
        let signature = if token.is_some() { mac(params, secret) } else { "abcdefg".to_string() };
        body.insert("mac".into(), json!(signature));
        body.insert("appVersion".into(), json!(APP_VERSION));
        body.insert("bizCode".into(), json!(biz));
        body.insert("appCode".into(), json!(APP_CODE));
        let mut req = Request::post(API).json(&Value::Object(body))?.timeout(TIMEOUT);
        if let Some(t) = token {
            req = req.header("Authorization", t);
        }
        let r = req.send().map_err(reach)?;
        let v: Value = r.json().unwrap_or(Value::Null);
        let err = text(&v, "errCode").unwrap_or_default();
        if r.status == 401 || SESSION_EXPIRED.contains(&err.as_str()) {
            return Err(Error::unavailable(SESSION_EXPIRED_TEXT));
        }
        if text(&v, "reCode").as_deref() == Some("200") {
            return Ok(v.get("reData").cloned().unwrap_or(Value::Null));
        }
        let msg = text(&v, "reMsg").unwrap_or_default();
        bail!("X-Sense answered request {biz} with HTTP {}, error {err} {msg}", r.status)
    }

    fn app_client(&mut self) -> Result<AppClient> {
        if let Some(c) = &self.saved.client {
            return Ok(c.clone());
        }
        let d = self.post_app("101001", &[], &[], None)?;
        let field = |k: &str| text(&d, k).filter(|s| !s.is_empty());
        let (Some(client_id), Some(encoded), Some(pool_id)) =
            (field("clientId"), field("clientSecret"), field("userPoolId"))
        else {
            bail!("X-Sense did not describe its sign-in service");
        };
        let region = field("cgtRegion")
            .or_else(|| pool_id.split_once('_').map(|(r, _)| r.to_string()))
            .unwrap_or_else(|| COGNITO_REGION.into());
        if region != COGNITO_REGION {
            bail!(
                "X-Sense moved sign-in to the {region} region, which this plugin version may not reach. Update the plugin."
            );
        }
        // The usable secret is the decoded value without its first four bytes and last byte.
        let raw = base64_decode(&encoded).ok_or("X-Sense sent an unreadable client secret")?;
        if raw.len() < 6 {
            bail!("X-Sense sent a client secret that is too short");
        }
        let client = AppClient { client_id, secret: base64_encode(&raw[4..raw.len() - 1]), pool_id, region };
        self.saved.client = Some(client.clone());
        self.save()?;
        Ok(client)
    }

    /// An app API call, signing in first if needed and once more if the session expired.
    pub fn call(&mut self, biz: &str, params: &[(&str, Value)]) -> Result<Value> {
        for attempt in 0..2 {
            let token = self.access_token(attempt > 0)?;
            let client = self.app_client()?;
            match self.post_app(biz, params, &client.secret_bytes(), Some(&token)) {
                Err(e) if attempt == 0 && e.to_string().contains(SESSION_EXPIRED_TEXT) => {
                    debug!("X-Sense session expired; refreshing");
                }
                other => return other,
            }
        }
        unreachable!()
    }

    // ---- Cognito -------------------------------------------------------------------------

    fn cognito(&self, client: &AppClient, target: &str, body: Value) -> Result<Cognito> {
        let r = Request::post(client.cognito_url())
            .header("Content-Type", "application/x-amz-json-1.1")
            .header("X-Amz-Target", format!("AWSCognitoIdentityProviderService.{target}"))
            .body(body.to_string())
            .timeout(TIMEOUT)
            .send()
            .map_err(reach)?;
        let v: Value = r.json().unwrap_or(Value::Null);
        if r.ok() {
            return Ok(Cognito::Ok(v));
        }
        let kind = text(&v, "__type").unwrap_or_default();
        let kind = kind.rsplit('#').next().unwrap_or("").to_string();
        let message = text(&v, "message").or_else(|| text(&v, "Message")).unwrap_or_default();
        match kind.as_str() {
            "NotAuthorizedException"
            | "UserNotFoundException"
            | "UserNotConfirmedException"
            | "PasswordResetRequiredException" => Ok(Cognito::Refused { kind, message }),
            _ => bail!("X-Sense sign-in failed (HTTP {}): {kind} {message}", r.status),
        }
    }

    fn refused(kind: &str, message: &str) -> Error {
        match kind {
            "UserNotConfirmedException" => {
                Error::needs_setup("This X-Sense account isn't confirmed yet. Finish creating it in the X-Sense app.")
            }
            "PasswordResetRequiredException" => Error::needs_setup(
                "X-Sense wants this account's password reset. Reset it in the X-Sense app, then save the new password here.",
            ),
            _ if message.to_ascii_lowercase().contains("attempts exceeded") => Error::needs_setup(
                "X-Sense paused sign-in after too many wrong passwords. Check the password, wait a while, then save the settings.",
            ),
            _ => Error::needs_setup(REFUSED),
        }
    }

    fn signed_in(&mut self, result: &Value, user: String, old_refresh: Option<String>) -> Result<()> {
        let field = |k: &str| text(result, k).filter(|s| !s.is_empty());
        let access = field("AccessToken").ok_or("X-Sense sign-in returned no access token")?;
        let refresh = field("RefreshToken").or(old_refresh).ok_or("X-Sense sign-in returned no refresh token")?;
        let expires_in = result.get("ExpiresIn").and_then(Value::as_u64).unwrap_or(3600).clamp(60, 86_400);
        self.saved.tokens = Some(Tokens {
            access,
            id: field("IdToken").unwrap_or_default(),
            refresh,
            expires_at_ms: timers::now_ms() + expires_in * 1000,
            user,
        });
        self.save()
    }

    /// A full SRP sign-in with the email and password.
    pub fn sign_in(&mut self) -> Result<()> {
        let client = self.app_client()?;
        let secret = client.secret_bytes();
        let email = self.email.trim().to_string();
        let srp = srp::Client::new()?;
        let start = self.cognito(
            &client,
            "InitiateAuth",
            json!({
                "AuthFlow": "USER_SRP_AUTH",
                "ClientId": client.client_id,
                "AuthParameters": {
                    "USERNAME": email,
                    "SRP_A": srp.public_hex(),
                    "SECRET_HASH": srp::secret_hash(&secret, &email, &client.client_id),
                },
                "ClientMetadata": {},
            }),
        )?;
        let challenge = match start {
            Cognito::Ok(v) => v,
            Cognito::Refused { kind, message } => return Err(Self::refused(&kind, &message)),
        };
        if challenge.get("ChallengeName").and_then(Value::as_str) != Some("PASSWORD_VERIFIER") {
            bail!("X-Sense sign-in started an unexpected step");
        }
        let p = challenge.get("ChallengeParameters").cloned().unwrap_or(Value::Null);
        let param = |k: &str| text(&p, k).ok_or_else(|| Error::msg(format!("X-Sense sign-in sent no {k}")));
        let user_id = param("USER_ID_FOR_SRP")?;
        let username = text(&p, "USERNAME").unwrap_or_else(|| user_id.clone());
        let secret_block = param("SECRET_BLOCK")?;
        let timestamp = time::utc(timers::now_ms()).cognito();
        // The X-Sense app trims the password and uses at most its first 50 characters.
        let password: String = self.password.trim().chars().take(50).collect();
        let signature = srp.signature(
            client.pool_name(),
            &user_id,
            &password,
            &param("SALT")?,
            &param("SRP_B")?,
            &secret_block,
            &timestamp,
        )?;
        let answer = self.cognito(
            &client,
            "RespondToAuthChallenge",
            json!({
                "ChallengeName": "PASSWORD_VERIFIER",
                "ClientId": client.client_id,
                "ChallengeResponses": {
                    "USERNAME": username,
                    "TIMESTAMP": timestamp,
                    "PASSWORD_CLAIM_SECRET_BLOCK": secret_block,
                    "PASSWORD_CLAIM_SIGNATURE": signature,
                    "SECRET_HASH": srp::secret_hash(&secret, &username, &client.client_id),
                },
                "ClientMetadata": {},
            }),
        )?;
        let v = match answer {
            Cognito::Ok(v) => v,
            Cognito::Refused { kind, message } => return Err(Self::refused(&kind, &message)),
        };
        if let Some(next) = v.get("ChallengeName").and_then(Value::as_str) {
            return Err(Error::needs_setup(format!(
                "X-Sense asked for another sign-in step ({next}) that this plugin can't answer. Sign in once in the X-Sense app, or use an account without that step."
            )));
        }
        let result = v.get("AuthenticationResult").ok_or("X-Sense sign-in returned no tokens")?;
        self.signed_in(result, username, None)?;
        self.aws = None;
        info!("signed in to X-Sense");
        Ok(())
    }

    /// Renew the access token with the refresh token; a full sign-in if Cognito refuses it.
    fn refresh(&mut self) -> Result<()> {
        let Some(tokens) = self.saved.tokens.clone() else { return self.sign_in() };
        let client = self.app_client()?;
        let secret = client.secret_bytes();
        // Cognito's documented secret hash first; the X-Sense app has also been seen sending
        // the client secret itself here, so that is the second try.
        let hashes =
            [srp::secret_hash(&secret, &tokens.user, &client.client_id), String::from_utf8_lossy(&secret).into_owned()];
        for hash in hashes {
            let reply = self.cognito(
                &client,
                "InitiateAuth",
                json!({
                    "AuthFlow": "REFRESH_TOKEN_AUTH",
                    "ClientId": client.client_id,
                    "AuthParameters": { "REFRESH_TOKEN": tokens.refresh, "SECRET_HASH": hash },
                }),
            )?;
            if let Cognito::Ok(v) = reply {
                let result = v.get("AuthenticationResult").ok_or("X-Sense refresh returned no tokens")?;
                self.signed_in(result, tokens.user, Some(tokens.refresh))?;
                debug!("X-Sense access token refreshed");
                return Ok(());
            }
        }
        info!("X-Sense no longer accepts the saved sign-in; signing in again");
        self.saved.tokens = None;
        self.sign_in()
    }

    fn access_token(&mut self, force_refresh: bool) -> Result<String> {
        match &self.saved.tokens {
            None => self.sign_in()?,
            Some(t) if force_refresh || timers::now_ms() + 60_000 >= t.expires_at_ms => self.refresh()?,
            Some(_) => {}
        }
        Ok(self.saved.tokens.as_ref().map(|t| t.access.clone()).unwrap_or_default())
    }

    // ---- AWS IoT shadows -----------------------------------------------------------------

    fn aws(&mut self) -> Result<&Aws> {
        let fresh = self.aws.as_ref().is_some_and(|a| timers::now_ms() + 120_000 < a.expires_at_ms);
        if !fresh {
            let email = self.email.trim().to_string();
            let d = self.call("101003", &[("userName", json!(email))])?;
            let field = |k: &str| text(&d, k).filter(|s| !s.is_empty());
            let (Some(key), Some(secret), Some(token)) =
                (field("accessKeyId"), field("secretAccessKey"), field("sessionToken"))
            else {
                bail!("X-Sense gave no device access keys");
            };
            let expires_at_ms = field("expiration")
                .and_then(|e| time::parse_expiration(&e))
                .unwrap_or_else(|| timers::now_ms() + 30 * 60_000);
            self.aws = Some(Aws { key, secret, token, expires_at_ms });
        }
        Ok(self.aws.as_ref().unwrap())
    }

    fn shadow(&mut self, region: &str, thing: &str, name: &str, body: Option<&Value>) -> Result<Option<Value>> {
        if !valid_region(region) {
            bail!("X-Sense named an unexpected device region {region:?}");
        }
        let host = format!("{region}.x-sense-iot.com");
        let path = format!("/things/{thing}/shadow");
        let query = format!("name={name}");
        let payload = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let method = if body.is_some() { "POST" } else { "GET" };
        for attempt in 0..2 {
            let aws = self.aws()?;
            let creds = Credentials { access_key: &aws.key, secret_key: &aws.secret, session_token: &aws.token };
            let headers =
                sigv4::sign(method, &host, &path, &query, &payload, region, &creds, &time::utc(timers::now_ms()));
            let mut req = Request::new(method, format!("https://{host}{path}?{query}")).timeout(TIMEOUT);
            for (k, v) in headers {
                req = req.header(&k, v);
            }
            if body.is_some() {
                req = req.body(payload.clone());
            }
            let r = req.send().map_err(reach)?;
            match r.status {
                200..=299 => return Ok(Some(r.json()?)),
                404 => return Ok(None),
                401 | 403 if attempt == 0 => {
                    debug!("X-Sense device keys refused; fetching new ones");
                    self.aws = None;
                }
                s => bail!("X-Sense device service answered HTTP {s} for {name}"),
            }
        }
        unreachable!()
    }

    /// A presigned MQTT WebSocket URL for `host` in `region`, and when its keys end. `renew`
    /// fetches new temporary keys first (before they end, or after the server refused them).
    pub fn mqtt_url(&mut self, host: &str, region: &str, renew: bool) -> Result<(String, u64)> {
        if !valid_region(region) {
            bail!("X-Sense named an unexpected device region {region:?}");
        }
        if renew {
            self.aws = None;
        }
        let aws = self.aws()?;
        let creds = Credentials { access_key: &aws.key, secret_key: &aws.secret, session_token: &aws.token };
        Ok((sigv4::presign_mqtt(host, region, &creds, &time::utc(timers::now_ms())), aws.expires_at_ms))
    }

    /// A named shadow's `state.reported`, or None if the shadow doesn't exist.
    pub fn reported(&mut self, region: &str, thing: &str, name: &str) -> Result<Option<Value>> {
        Ok(self
            .shadow(region, thing, name, None)?
            .map(|v| v.pointer("/state/reported").cloned().unwrap_or_else(|| json!({}))))
    }

    /// Ask a station to do something by setting `desired` on one of its shadows.
    pub fn desire(&mut self, region: &str, thing: &str, name: &str, desired: Value) -> Result<()> {
        self.shadow(region, thing, name, Some(&json!({ "state": { "desired": desired } })))?
            .ok_or_else(|| Error::msg(format!("X-Sense has no {name} channel for this base station")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_joins_values_then_secret() {
        // md5("abc"), the RFC 1321 test vector.
        assert_eq!(mac(&[("a", json!("ab")), ("b", json!(["c"]))], b""), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(mac(&[("a", json!("a"))], b"bc"), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn regions_are_plain_host_labels() {
        assert!(valid_region("us-east-1"));
        assert!(valid_region("eu-central-1"));
        assert!(!valid_region("evil.example.com"));
        assert!(!valid_region("US-EAST-1"));
        assert!(!valid_region("us-east-"));
    }

    #[test]
    fn reads_a_jwt_claim() {
        let payload = base64_encode(br#"{"user_id_code":"12345"}"#);
        let token = format!("x.{}.y", payload.trim_end_matches('='));
        assert_eq!(jwt_claim(&token, "user_id_code").as_deref(), Some("12345"));
        assert_eq!(jwt_claim("garbage", "user_id_code"), None);
    }
}
