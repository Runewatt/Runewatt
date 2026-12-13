//! Official OAuth endpoints and state-checked setup handoff. No response bodies are logged.
use super::*;
use runewatt_plugin_sdk::util::base64_encode;
use sha2::{Digest, Sha256};
use url::Url;

const OAUTH: &str = "https://api.smartthings.com/oauth";
#[derive(Serialize, Deserialize)]
struct Pending {
    state: String,
    binding: String,
    expires: u64,
}

impl Cfg {
    pub(super) fn binding(&self) -> String {
        format!(
            "{:x}",
            Sha256::digest(json!([self.client_id, self.client_secret, self.redirect_uri]).to_string().as_bytes())
        )
    }
    fn seed(&self) -> String {
        format!("{:x}", Sha256::digest(json!([self.binding(), self.refresh_token]).to_string().as_bytes()))
    }
    fn credentials(&self) -> Result<()> {
        if self.client_id.trim().is_empty() || self.client_secret.is_empty() {
            bail!("Enter your SmartThings client ID and secret in Settings.");
        }
        Ok(())
    }
    fn redirect(&self) -> Result<Url> {
        self.credentials()?;
        let u = Url::parse(&self.redirect_uri)
            .map_err(|_| Error::msg("Enter your own registered redirect URL in Settings."))?;
        if !(u.scheme() == "https"
            || (u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
            || u.host_str().is_none()
            || !u.username().is_empty()
            || u.password().is_some()
            || u.fragment().is_some()
            || u.query().is_some()
        {
            bail!(
                "Use a registered HTTPS redirect URL you control (or loopback HTTP), without credentials, query or fragment."
            );
        }
        Ok(u)
    }
}

impl St {
    pub(super) fn public_text(&self, text: &str, max: usize) -> String {
        let mut result = text.to_owned();
        let mut secrets = vec![self.cfg.client_secret.as_str(), self.cfg.callback_url.as_str()];
        if let Some(seed) = self.cfg.refresh_token.as_deref() {
            secrets.push(seed);
        }
        if let Some(tokens) = &self.tokens {
            secrets.extend([tokens.access.as_str(), tokens.refresh.as_str()]);
        }
        for secret in secrets.into_iter().filter(|s| !s.is_empty()) {
            result = result.replace(secret, "[redacted]");
        }
        if let Ok(callback) = Url::parse(&self.cfg.callback_url) {
            for (key, value) in callback.query_pairs() {
                if matches!(key.as_ref(), "code" | "state") && !value.is_empty() {
                    result = result.replace(value.as_ref(), "[redacted]");
                }
            }
        }
        result.chars().filter(|c| !c.is_control()).take(max).collect()
    }
    pub(super) fn status(&mut self, state: &str, detail: &str) -> Result<()> {
        self.setup.set(state, json!({"error":detail,"config_choices":{"device_ids":self.choices}}))?;
        Ok(())
    }
    pub(super) fn all_unavailable(&mut self) -> Result<()> {
        let ids: BTreeSet<_> = self.devices.values().map(|d| d.id.clone()).collect();
        for id in ids {
            self.unavailable(&id)?;
        }
        Ok(())
    }
    fn reject_auth(&mut self) -> Result<()> {
        storage::delete("tokens")?;
        storage::set_string("rejected_seed", &self.cfg.seed())?;
        self.tokens = None;
        self.choices.clear();
        self.missing_selection = false;
        self.started = false;
        self.all_unavailable()?;
        self.status("needs_setup", "SmartThings authorization expired or was revoked. Start sign-in again.")
    }
    pub(super) fn load_tokens(&mut self) -> Result<()> {
        let stored = match storage::get_json::<Tokens>("tokens") {
            Ok(tokens) => tokens,
            Err(_) => {
                // Deserialization errors can include token values. Recover with a
                // fixed message and never retry a potentially consumed seed.
                self.reject_auth()?;
                return Ok(());
            }
        };
        self.tokens = stored.filter(|t| t.binding.is_empty() || t.binding == self.cfg.binding());
        if let Some(tokens) = self.tokens.as_mut() {
            if tokens.binding.is_empty() {
                // Legacy credentials must be verified against the configured client by
                // refreshing before an unbound access token can reach any device API.
                tokens.access.clear();
                tokens.expires_at_ms = 0;
            }
        } else {
            storage::delete("tokens")?;
            if storage::get_string("rejected_seed")?.as_deref() != Some(self.cfg.seed().as_str())
                && let Some(refresh) = self.cfg.refresh_token.clone().filter(|v| !v.is_empty())
            {
                self.tokens = Some(Tokens { refresh, binding: self.cfg.binding(), ..Tokens::default() });
            }
        }
        Ok(())
    }
    fn defer(&mut self, response: &runewatt_plugin_sdk::http::Response) {
        let seconds = response.header("Retry-After").and_then(|v| v.parse::<u64>().ok()).unwrap_or(60).clamp(15, 3600);
        self.retry_at_ms = timers::now_ms().saturating_add(seconds * 1000);
    }
    pub(super) fn transient(&mut self, detail: &str) -> Result<()> {
        self.failures = self.failures.saturating_add(1);
        let delay = self.cfg.poll_seconds.clamp(30, 300).saturating_mul(1u64 << self.failures.saturating_sub(1).min(5));
        self.retry_at_ms = self.retry_at_ms.max(timers::now_ms().saturating_add(delay * 1000));
        if self.tokens.is_some() {
            self.status("unavailable", detail)?;
        }
        Ok(())
    }
    fn token_request(&mut self, fields: &[(&str, &str)]) -> Result<()> {
        self.cfg.credentials()?;
        if timers::now_ms() < self.retry_at_ms {
            bail!("SmartThings is waiting before retrying authorization.");
        }
        let basic =
            format!("Basic {}", base64_encode(format!("{}:{}", self.cfg.client_id, self.cfg.client_secret).as_bytes()));
        let r = match Request::post(format!("{OAUTH}/token"))
            .header("Authorization", basic)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(15))
            .form(fields)
            .send()
        {
            Ok(r) => r,
            Err(_) => {
                self.transient("Could not reach SmartThings authorization. Retry later.")?;
                bail!("Could not reach SmartThings authorization. Retry later.");
            }
        };
        if r.status == 429 || r.status >= 500 {
            self.defer(&r);
            self.status("unavailable", "SmartThings authorization is busy or rate limited. Retry later.")?;
            bail!("SmartThings authorization is busy or rate limited. Retry later.");
        }
        if !r.ok() {
            if matches!(r.status, 400 | 401 | 403)
                && fields.iter().any(|(key, value)| *key == "grant_type" && *value == "refresh_token")
            {
                self.reject_auth()?;
            }
            bail!("SmartThings authorization failed (HTTP {}). Check credentials and start sign-in again.", r.status);
        }
        // Refresh tokens are single-use. A malformed successful response must not
        // cause automatic reuse of the now-consumed refresh token.
        let value: Value = match r.json() {
            Ok(v) => v,
            Err(_) => {
                self.reject_auth()?;
                bail!("SmartThings returned an invalid token response. Start sign-in again.");
            }
        };
        let parsed = (
            value["access_token"].as_str().filter(|v| !v.is_empty()),
            value["refresh_token"].as_str().filter(|v| !v.is_empty()),
            value["expires_in"].as_u64().filter(|v| *v > 0),
        );
        let (Some(access), Some(refresh), Some(ttl)) = parsed else {
            self.reject_auth()?;
            bail!("SmartThings returned incomplete tokens. Start sign-in again.");
        };
        let tokens = Tokens {
            access: access.into(),
            refresh: refresh.into(),
            expires_at_ms: timers::now_ms().saturating_add(ttl.saturating_mul(1000)),
            binding: self.cfg.binding(),
            installed_app_id: value["installed_app_id"].as_str().map(str::to_owned),
        };
        storage::set_json("tokens", &tokens)?;
        storage::delete("rejected_seed")?;
        self.tokens = Some(tokens);
        self.failures = 0;
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        let refresh = self.tokens.as_ref().ok_or("Start sign-in to connect SmartThings.")?.refresh.clone();
        let client = self.cfg.client_id.clone();
        self.token_request(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &client)])
    }
    fn url(&self, pending: &Pending) -> Url {
        let mut url = Url::parse(&format!("{OAUTH}/authorize")).unwrap();
        url.query_pairs_mut()
            .append_pair("client_id", &self.cfg.client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &self.cfg.redirect_uri)
            .append_pair("scope", SCOPES)
            .append_pair("state", &pending.state);
        url
    }
    pub(super) fn present_pending(&mut self) -> Result<()> {
        if let Some(pending) = storage::get_json::<Pending>("pending")? {
            if pending.binding != self.cfg.binding() || timers::now_ms() >= pending.expires {
                storage::delete("pending")?;
                if self.tokens.is_none() {
                    self.status("needs_setup", "Sign-in expired or settings changed. Start sign-in again.")?;
                }
            } else {
                self.setup.set("needs_pairing",json!({"authorization_url":self.url(&pending).as_str(),"config_choices":{"device_ids":self.choices},
                    "error":"Open the SmartThings sign-in link. After approval, save the full redirected address in Callback URL, then choose Finish sign-in within ten minutes."}))?;
            }
        }
        Ok(())
    }
    pub(super) fn authorize(&mut self) -> Result<Value> {
        self.cfg.redirect()?;
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| Error::msg("Could not generate secure sign-in state."))?;
        let pending = Pending {
            state: bytes.iter().map(|b| format!("{b:02x}")).collect(),
            binding: self.cfg.binding(),
            expires: timers::now_ms().saturating_add(600_000),
        };
        let url = self.url(&pending);
        storage::set_json("pending", &pending)?;
        self.present_pending()?;
        Ok(
            json!({"url":url.as_str(),"then":"Save the complete redirected URL in Callback URL and choose Finish sign-in. Advanced callers using smartthings.finish must validate callback state themselves."}),
        )
    }
    pub(super) fn complete_callback(&mut self) -> Result<()> {
        let expected = self.cfg.redirect()?;
        let pending: Pending = storage::get_json("pending")?.ok_or("Start sign-in first.")?;
        if pending.binding != self.cfg.binding() || timers::now_ms() >= pending.expires {
            bail!("Sign-in expired or settings changed. Start sign-in again.");
        }
        let actual = Url::parse(&self.cfg.callback_url)
            .map_err(|_| Error::msg("Paste the complete redirected address into Callback URL."))?;
        if actual.scheme() != expected.scheme()
            || actual.host_str() != expected.host_str()
            || actual.port_or_known_default() != expected.port_or_known_default()
            || actual.path() != expected.path()
            || !actual.username().is_empty()
            || actual.password().is_some()
            || actual.fragment().is_some()
        {
            bail!("Callback URL does not match your registered redirect URL.");
        }
        let pairs: Vec<_> = actual.query_pairs().collect();
        let unique = |key| -> Option<String> {
            let matching: Vec<_> = pairs.iter().filter(|(k, _)| k == key).collect();
            (matching.len() == 1).then(|| matching[0].1.to_string())
        };
        if unique("state").as_deref() != Some(&pending.state) {
            bail!("Sign-in state does not match. Start sign-in again.");
        }
        if pairs.iter().any(|(key, _)| key == "error") {
            storage::delete("pending")?;
            self.status("needs_setup", "SmartThings sign-in was denied. Start sign-in again when ready.")?;
            bail!("SmartThings sign-in was denied.");
        }
        let code =
            unique("code").filter(|s| !s.is_empty()).ok_or("Callback URL must contain one authorization code.")?;
        self.finish_code(&code)
    }
    pub(super) fn finish_code(&mut self, code: &str) -> Result<()> {
        self.cfg.redirect()?;
        if code.is_empty() {
            bail!("Missing authorization code.");
        }
        // Advanced legacy callers own their callback/state validation. The normal
        // Setup action cannot invoke this path without a complete checked callback.
        storage::delete("pending")?;
        let (client, redirect) = (self.cfg.client_id.clone(), self.cfg.redirect_uri.clone());
        if let Err(error) = self.token_request(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &client),
            ("redirect_uri", &redirect),
        ]) {
            self.status(if self.tokens.is_none() { "needs_setup" } else { "unavailable" }, &error.to_string())?;
            return Err(error);
        }
        self.all_unavailable()?;
        self.devices.clear();
        self.choices.clear();
        self.missing_selection = false;
        self.started = false;
        self.start()
    }
    pub(super) fn api(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        if timers::now_ms() < self.retry_at_ms {
            bail!("SmartThings is waiting before retrying the API");
        }
        if self.tokens.as_ref().is_some_and(|t| timers::now_ms().saturating_add(300_000) >= t.expires_at_ms) {
            self.refresh()?;
        }
        for attempt in 0..2 {
            let token = &self.tokens.as_ref().ok_or("Start sign-in to connect SmartThings.")?.access;
            let url = if path.starts_with("https://api.smartthings.com/v1/") {
                path.into()
            } else if path.starts_with('/') && !path.starts_with("//") {
                format!("{API}{path}")
            } else {
                bail!("SmartThings returned an invalid API page URL");
            };
            let mut request = Request::new(method, url)
                .bearer(token)
                .header("Accept", "application/json")
                .timeout(Duration::from_secs(15));
            if let Some(body) = body {
                request = request.json(body)?;
            }
            let response = request
                .send()
                .map_err(|_| Error::msg("Could not reach SmartThings. Monitoring will retry automatically."))?;
            if response.status == 401 && attempt == 0 {
                self.refresh()?;
                continue;
            }
            if response.status == 401 {
                self.reject_auth()?;
                bail!("SmartThings access was rejected. Start sign-in again.");
            }
            if response.status == 429 {
                self.defer(&response);
                bail!("SmartThings rate limit hit; waiting before retrying");
            }
            if !response.ok() {
                bail!(
                    "SmartThings request failed (HTTP {}). Check access permissions or retry later.",
                    response.status
                );
            }
            if response.body.len() > 2_097_152 {
                bail!("SmartThings response exceeds the supported size");
            }
            return response.json().map_err(|_| Error::msg("SmartThings returned invalid JSON."));
        }
        unreachable!()
    }
}
