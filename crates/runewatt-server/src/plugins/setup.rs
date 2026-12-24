//! Admin-only setup on the current, verified package, with unchanged network grants.
use super::replies::{ConfigChoice, SetupPrompt, SetupSignIn, SetupState, SetupStatus};
use super::*;
use runewatt_pkg::config_schema::secret_values;
use std::collections::BTreeMap;

/// Where a browser sign-in comes back to Runewatt ([`runewatt_pkg::setup::SetupOAuth`]).
pub const OAUTH_CALLBACK: &str = "/api/runewatt/oauth/callback";
/// How long a started sign-in waits for its callback.
const OAUTH_TTL_MS: u64 = 10 * 60 * 1000;

/// A started browser sign-in, by its state: whose it is, and where it comes back to.
struct SignInPending {
    plugin: String,
    finish: String,
    redirect_uri: String,
    expires: u64,
    context: runewatt_core::Context,
}

/// Started sign-ins. A state works once; a plugin has at most one waiting, the newest.
static SIGN_INS: std::sync::LazyLock<Mutex<HashMap<String, SignInPending>>> =
    std::sync::LazyLock::new(Default::default);

/// The callback address for the address the browser is using (`https://home.example:8123`),
/// or `None` if `origin` is not a bare http(s) origin.
pub fn oauth_redirect(origin: &str) -> Option<String> {
    if origin.len() > 255 {
        return None;
    }
    let url = url::Url::parse(origin).ok()?;
    let bare = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && !origin.ends_with('/');
    bare.then(|| format!("{}{OAUTH_CALLBACK}", url.origin().ascii_serialization()))
}

/// What the callback page says: the plugin to go back to, or why it can't.
pub enum OAuthOutcome {
    Done { plugin: String },
    Failed { plugin: Option<String>, message: String },
}

fn escape_html(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#39;".into(),
            c => c.to_string(),
        })
        .collect()
}

/// The page a failed callback shows, with a way back to the plugin's settings.
pub fn oauth_failure_page(plugin: Option<&str>, message: &str) -> String {
    let back = plugin.map_or_else(|| "/plugins".to_owned(), |id| format!("/plugins?plugin={}", url_escape(id)));
    format!(
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">\
         <title>Sign-in failed</title><body style=\"font:16px system-ui;max-width:32rem;margin:3rem auto;padding:0 1rem\">\
         <h1 style=\"font-size:1.3rem\">Sign-in didn't finish</h1><p>{}</p><p><a href=\"{}\">Back to Runewatt</a></p>",
        escape_html(message),
        escape_html(&back)
    )
}

fn url_escape(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

/// Only browser authorization URLs belong in this handoff, never bearer credentials.
fn authorization_url(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    if text.len() > 4096 || text.chars().any(char::is_control) {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query_pairs().any(|(key, _)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "access_token" | "refresh_token" | "id_token" | "client_secret" | "password" | "code" | "token"
            )
        })
    {
        return None;
    }
    Some(url.to_string())
}

/// Plain text a person reads in the panel: no control characters, at most `max` bytes.
fn plain(value: &Value, max: usize) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && text.len() <= max && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

/// Seconds from now until `expires_at` (Unix ms), by the server's clock, so a browser's clock
/// can be wrong without the countdown being wrong.
fn expires_in(value: &Value, now_ms: u64) -> Option<u64> {
    value.as_u64().map(|at| at.saturating_sub(now_ms).div_ceil(1000))
}

/// "Sign in on another device": an address to open, the code to enter there, and maybe the
/// address with the code in it (for a QR code), on the same host.
fn sign_in(value: &Value, now_ms: u64) -> Option<SetupSignIn> {
    let url = authorization_url(&value["url"]).filter(|u| u.len() <= 2048)?;
    let code = plain(&value["code"], 64)?;
    let host = |u: &str| url::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase));
    let url_complete = authorization_url(&value["url_complete"]).filter(|u| u.len() <= 2048 && host(u) == host(&url));
    Some(SetupSignIn { url, code, url_complete, expires_in: expires_in(&value["expires_at"], now_ms) })
}

/// "Do this at the device": press its link button, allow the connection on the TV.
fn prompt(value: &Value, now_ms: u64) -> Option<SetupPrompt> {
    let text = plain(&value["text"], 280)?;
    Some(SetupPrompt { text, expires_in: expires_in(&value["expires_at"], now_ms) })
}

/// What a plugin waiting for setup said it needs, from its last error: the text after
/// "not set up yet: ", as a sentence.
fn not_set_up_reason(error: &str) -> Option<String> {
    let marker = format!("{}: ", runewatt_plugin_host::NOT_SET_UP);
    let at = error.find(&marker)?;
    let rest = error[at + marker.len()..].trim();
    let mut chars = rest.chars();
    let first = chars.next()?;
    let sentence = first.to_uppercase().chain(chars).collect::<String>();
    Some(if sentence.ends_with(['.', '!', '?']) { sentence } else { format!("{sentence}.") })
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn summary(runtime: Status, observation: Option<Value>) -> SetupStatus {
    summary_at(runtime, observation, now_ms())
}

fn summary_at(runtime: Status, observation: Option<Value>, now_ms: u64) -> SetupStatus {
    let mut result = SetupStatus {
        state: SetupState::Installed,
        runtime,
        detail: None,
        action_error: None,
        authorization_url: None,
        sign_in: None,
        prompt: None,
        config_choices: BTreeMap::new(),
    };
    if runtime != Status::Running {
        if runtime != Status::Starting {
            result.state = SetupState::Unavailable;
        }
        return result;
    }
    let Some(observation) = observation else { return result };
    result.state = match observation["state"].as_str() {
        Some("connected") => SetupState::Connected,
        Some("needs_setup") => SetupState::NeedsSetup,
        Some("needs_pairing") => SetupState::NeedsPairing,
        Some("unavailable") => SetupState::Unavailable,
        _ => SetupState::Installed,
    };
    result.detail = observation["error"].as_str().map(str::to_owned);
    if result.state == SetupState::NeedsPairing {
        result.authorization_url = authorization_url(&observation["authorization_url"]);
    }
    // A code to enter or a button to press: pairing, or the first setup step (Plex's PIN).
    if matches!(result.state, SetupState::NeedsPairing | SetupState::NeedsSetup) {
        result.sign_in = sign_in(&observation["sign_in"], now_ms);
        result.prompt = prompt(&observation["prompt"], now_ms);
    }
    result
}

fn redact(text: &str, manifest: &Manifest, config: &Value) -> String {
    let mut text = text.to_owned();
    for secret in secret_values(manifest, config) {
        text = text.replace(&secret, "[redacted]");
    }
    text.chars().filter(|c| !c.is_control()).take(2000).collect()
}

/// Suggestions fill a draft setting; they never change config or grant access.
fn config_choices(
    runtime: Status,
    observation: Option<&Value>,
    manifest: &Manifest,
    config: &Value,
) -> BTreeMap<String, Vec<ConfigChoice>> {
    let mut result = BTreeMap::new();
    if runtime != Status::Running {
        return result;
    }
    let Some(choices) = observation.and_then(|o| o.get("config_choices")).and_then(Value::as_object) else {
        return result;
    };
    let Some(properties) = manifest.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(Value::as_object)
    else {
        return result;
    };
    let secrets = secret_fields(manifest);
    let mut bytes = 0;
    for (key, raw) in choices.iter().take(12) {
        let Some(schema) = properties.get(key) else { continue };
        if secrets.contains(key)
            || schema["readOnly"] == true
            || schema.get("enum").is_some()
            || schema.get("const").is_some()
        {
            continue;
        }
        let scalar = if schema["type"] == "array" { &schema["items"] } else { schema };
        if scalar["type"] != "string" || scalar["format"] == "password" {
            continue;
        }
        let Some(options) = raw.as_array() else { continue };
        let mut seen = std::collections::HashSet::new();
        let mut accepted = Vec::new();
        for option in options.iter().take(64) {
            let Some(value) = option["value"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
            else {
                continue;
            };
            if redact(value, manifest, config) != value || !seen.insert(value) {
                continue;
            }
            let Some(label) = option["label"].as_str().filter(|s| !s.trim().is_empty() && s.len() <= 640) else {
                continue;
            };
            let label: String = redact(label, manifest, config).chars().take(160).collect();
            let description: String = option["description"]
                .as_str()
                .filter(|s| s.len() <= 1120)
                .map(|s| redact(s, manifest, config).chars().take(280).collect())
                .unwrap_or_default();
            let item = ConfigChoice {
                value: value.to_owned(),
                label,
                description: Some(description).filter(|d| !d.is_empty()),
            };
            bytes += reply(&item).to_string().len() + key.len();
            if bytes > 16 * 1024 {
                break;
            }
            accepted.push(item);
        }
        if !accepted.is_empty() {
            result.insert(key.clone(), accepted);
        }
    }
    result
}

impl PluginSystem {
    pub fn setup_status(&self, id: &str) -> Result<Value, WsError> {
        self.setup_state(id).map(reply)
    }

    fn setup_state(&self, id: &str) -> Result<SetupStatus, WsError> {
        let entry = self.entry(id)?;
        let (_, pkg) = self.with_installer(|i| i.load(id)).map_err(pkg_err)?;
        let m = pkg.manifest();
        let setup = m.setup.as_ref().ok_or_else(|| WsError::invalid("This plugin has no shared setup flow"))?;
        let (runtime, last_error) = self.status_of(id, entry.enabled && entry.revoked.is_none());
        let observation =
            self.bridge.setup_observation(id, &setup.status_entity.domain, &setup.status_entity.unique_id);
        let config = self.config_for(m);
        let choices = config_choices(runtime, observation.as_ref(), m, &config);
        let mut result = summary(runtime, observation);
        // `init` said it waits for its owner (a token, an account): setup required, with its
        // reason as what to do, rather than a failure.
        if runtime != Status::Running
            && let Some(reason) = last_error.as_deref().and_then(not_set_up_reason)
        {
            result.state = SetupState::NeedsSetup;
            result.detail = Some(reason);
        }
        result.config_choices = choices;
        result.detail = result.detail.or(last_error);
        let secrets = secret_values(m, &config);
        // A code or address that carries a configured secret is never shown.
        let decoded = |address: &str| -> Vec<String> {
            url::Url::parse(address).map(|u| u.query_pairs().map(|(_, v)| v.into_owned()).collect()).unwrap_or_default()
        };
        let holds_secret = |text: &str| {
            let decoded = decoded(text);
            secrets.iter().any(|s| text.contains(s.as_str()) || decoded.iter().any(|v| v.contains(s.as_str())))
        };
        result.sign_in = result.sign_in.filter(|s| {
            !holds_secret(&s.url) && !holds_secret(&s.code) && !s.url_complete.as_deref().is_some_and(holds_secret)
        });
        if let Some(p) = &mut result.prompt {
            p.text = redact(&p.text, m, &config);
        }
        // Secret fields may occur URL-encoded; never expose them through a sign-in link.
        result.authorization_url = result.authorization_url.filter(|link| !holds_secret(link));
        if entry.enabled
            && entry.revoked.is_none()
            && m.config_schema.as_ref().is_some_and(|s| {
                runewatt_pkg::config_schema::fields(s).iter().any(|f| {
                    f.required
                        && config.get(&f.name).is_none_or(|v| v.is_null() || v.as_str().is_some_and(str::is_empty))
                })
            })
        {
            result.state = SetupState::NeedsSetup;
        }
        result.detail = result.detail.map(|d| redact(&d, m, &config));
        Ok(result)
    }

    /// Runs a setup action. `origin` is the address the browser is using, for a sign-in that
    /// comes back to Runewatt (`setup.oauth.start`).
    pub async fn setup_action(
        &self,
        id: &str,
        service: &str,
        origin: Option<&str>,
        context: runewatt_core::Context,
    ) -> Result<Value, WsError> {
        // Serialize with config changes, uninstall and grant revocation.
        let _guard = self.ops.lock().await;
        let entry = self.entry(id)?;
        if !entry.enabled || entry.revoked.is_some() || self.status_of(id, true).0 != Status::Running {
            return Err(WsError::invalid("Start the plugin before running setup"));
        }
        let (_, pkg) = self
            .with_installer(|i| {
                let pair = i.load(id)?;
                self.reverify(i, id, &pair.1)?;
                Ok(pair)
            })
            .map_err(pkg_err)?;
        let m = pkg.manifest();
        let setup = m.setup.as_ref().ok_or_else(|| WsError::invalid("This plugin has no shared setup flow"))?;
        if setup.test_service != service && !setup.actions.iter().any(|a| a.service == service) {
            return Err(WsError::invalid("This action is not declared for setup"));
        }
        let (domain, name) = service.split_once('.').ok_or_else(|| WsError::invalid("Invalid setup service"))?;
        if !m.domains.iter().any(|d| d == domain) || !self.bridge.owns_setup_service(id, domain, name) {
            return Err(WsError::invalid("The plugin has not registered this setup action"));
        }
        let mut data = json!({});
        if let Some(oauth) = setup.oauth.as_ref().filter(|o| o.start == service)
            && let Some(origin) = origin
        {
            let redirect_uri = oauth_redirect(origin)
                .ok_or_else(|| WsError::invalid("origin must be the browser's http(s) origin"))?;
            let state = hex::encode(rand::random::<[u8; 32]>());
            let now = now_ms();
            let mut pending = SIGN_INS.lock();
            pending.retain(|_, p| p.plugin != id && p.expires > now);
            pending.insert(
                state.clone(),
                SignInPending {
                    plugin: id.into(),
                    finish: oauth.finish.clone(),
                    redirect_uri: redirect_uri.clone(),
                    expires: now + OAUTH_TTL_MS,
                    context: context.clone(),
                },
            );
            data = json!({"redirect_uri":redirect_uri, "state":state});
        }
        let call = runewatt_plugin_host::bridge::ServiceCall {
            domain: domain.into(),
            service: name.into(),
            data,
            target_entity_ids: vec![],
            return_response: true,
            context: Some(bridge::to_ctx(&context)),
        };
        let action = self.manager.call_service(id, call).await;
        // Pairing responses may contain credentials. Never forward the service's payload.
        let mut status = self.setup_state(id)?;
        if let Err(e) = action {
            status.action_error = Some(redact(&e.to_string(), m, &self.config_for(m)));
        }
        Ok(reply(status))
    }

    /// A browser came back from a sign-in (`query` is everything after `?`): hand the address
    /// to the plugin that started it, once, if it is still waiting and still the same plugin.
    pub async fn oauth_callback(&self, query: &str) -> OAuthOutcome {
        let fail = |plugin: Option<&str>, message: &str| OAuthOutcome::Failed {
            plugin: plugin.map(str::to_owned),
            message: message.to_owned(),
        };
        let state =
            url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "state").map(|(_, v)| v.into_owned());
        let pending = state.and_then(|s| SIGN_INS.lock().remove(&s)).filter(|p| p.expires > now_ms());
        let Some(pending) = pending else {
            return fail(None, "This sign-in has expired or was already used. Start sign-in again in Runewatt.");
        };
        let id = pending.plugin.as_str();
        let _guard = self.ops.lock().await;
        let Ok(entry) = self.entry(id) else { return fail(None, "The plugin that started this sign-in is gone.") };
        if !entry.enabled || entry.revoked.is_some() || self.status_of(id, true).0 != Status::Running {
            return fail(Some(id), "The plugin isn't running. Start it and sign in again.");
        }
        let loaded = self
            .with_installer(|i| {
                let pair = i.load(id)?;
                self.reverify(i, id, &pair.1)?;
                Ok(pair)
            })
            .map_err(pkg_err);
        let Ok((_, pkg)) = loaded else { return fail(Some(id), "The plugin's package could not be verified.") };
        let m = pkg.manifest();
        let declared = m.setup.as_ref().and_then(|s| s.oauth.as_ref()).is_some_and(|o| o.finish == pending.finish);
        let Some((domain, name)) = pending.finish.split_once('.') else { return fail(Some(id), "Invalid sign-in.") };
        if !declared || !self.bridge.owns_setup_service(id, domain, name) {
            return fail(Some(id), "The plugin no longer takes this sign-in. Start sign-in again.");
        }
        let call = runewatt_plugin_host::bridge::ServiceCall {
            domain: domain.into(),
            service: name.into(),
            data: json!({"callback_url": format!("{}?{query}", pending.redirect_uri)}),
            target_entity_ids: vec![],
            return_response: false,
            context: Some(bridge::to_ctx(&pending.context)),
        };
        match self.manager.call_service(id, call).await {
            Ok(_) => OAuthOutcome::Done { plugin: id.into() },
            Err(e) => {
                let message = redact(&e.to_string(), m, &self.config_for(m));
                OAuthOutcome::Failed { plugin: Some(id.into()), message }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_host::bridge::{EntityDescription, HostBridge, StateUpdate};

    // The JSON that is sent, for a plugin status by its name.
    fn status(name: &str) -> Status {
        serde_json::from_value(json!(name)).unwrap()
    }
    fn summary(runtime: &str, observation: Option<Value>) -> Value {
        reply(super::summary(status(runtime), observation))
    }
    fn summary_at(runtime: &str, observation: Option<Value>, now_ms: u64) -> Value {
        reply(super::summary_at(status(runtime), observation, now_ms))
    }
    fn config_choices(runtime: &str, observation: Option<&Value>, manifest: &Manifest, config: &Value) -> Value {
        reply(super::config_choices(status(runtime), observation, manifest, config))
    }

    #[tokio::test]
    async fn setup_resolves_owned_registry_identity_and_masks_credentials() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let temp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw), temp.path().into()).unwrap();
        for plugin in ["runewatt.hue", "other"] {
            bridge.set_policy(plugin, PluginPolicy { entity_domains: vec!["sensor".into()], ..Default::default() });
            let state = if plugin == "other" { "connected" } else { "needs_pairing" };
            let mut desc = EntityDescription::new("sensor", "connection");
            desc.name = Some("Connection".into());
            bridge
                .register_entity(plugin, desc, StateUpdate { state: state.into(), attributes: json!({}) })
                .await
                .unwrap();
        }
        assert_eq!(bridge.setup_observation("runewatt.hue", "sensor", "connection").unwrap()["state"], "needs_pairing");
        assert!(bridge.setup_observation("runewatt.hue", "light", "connection").is_none());
        assert!(bridge.setup_observation("missing", "sensor", "connection").is_none());
        let manifest =
            Manifest::from_slice(include_bytes!("../../../../plugins/hue/pkg/runewatt-plugin.json")).unwrap();
        assert_eq!(
            redact("Rejected private-key\nTry again", &manifest, &json!({"app_key":"private-key"})),
            "Rejected [redacted]Try again"
        );
    }
    #[test]
    fn runtime_and_explicit_observations_are_required_for_connected() {
        let connected = Some(json!({"state":"connected"}));
        assert_eq!(summary("running", connected.clone())["state"], "connected");
        for runtime in ["disabled", "stopped", "retrying", "crashed", "starting"] {
            assert_ne!(summary(runtime, connected.clone())["state"], "connected");
        }
        assert_eq!(summary("running", None)["state"], "installed");
        assert_eq!(summary("running", Some(json!({"state":"on"})))["state"], "installed");
        assert_eq!(summary("running", Some(json!({"state":"needs_pairing"})))["state"], "needs_pairing");
    }

    #[test]
    fn choices_only_offer_declared_nonsecret_editable_string_fields() {
        let mut manifest =
            Manifest::from_slice(include_bytes!("../../../../plugins/hue/pkg/runewatt-plugin.json")).unwrap();
        manifest.config_schema = Some(json!({"type":"object","properties":{
            "host":{"type":"string"}, "systems":{"type":"array","items":{"type":"string"}},
            "app_key":{"type":"string","format":"password"}, "keys":{"type":"array","items":{"type":"string","format":"password"}},
            "fixed":{"type":"string","enum":["one"]}, "read":{"type":"string","readOnly":true},
            "count":{"type":"integer"}
        }}));
        let good = json!({"value":"192.168.1.25","label":"Kitchen P2S","description":"Verified model and serial"});
        let observation = json!({"config_choices":{
            "host":[good.clone(),good.clone(),{"value":"private-key","label":"Do not expose"},
                {"value":"bad\naddress","label":"Bad"},{"value":3,"label":"Bad"}],
            "systems":[{"value":"serial-1","label":"Pool private-key"}],
            "app_key":[good.clone()],"keys":[good.clone()],"fixed":[good.clone()],
            "read":[good.clone()],"count":[good.clone()],"undeclared":[good.clone()]
        }});
        let result = config_choices("running", Some(&observation), &manifest, &json!({"app_key":"private-key"}));
        assert_eq!(result.as_object().unwrap().len(), 2);
        assert_eq!(result["host"], json!([good]));
        assert_eq!(result["systems"][0]["label"], "Pool [redacted]");
        for runtime in ["disabled", "stopped", "crashed", "retrying", "starting"] {
            assert_eq!(config_choices(runtime, Some(&observation), &manifest, &json!({})), json!({}));
        }
    }

    #[test]
    fn choices_are_bounded_and_ignore_malformed_values() {
        let manifest =
            Manifest::from_slice(include_bytes!("../../../../plugins/hue/pkg/runewatt-plugin.json")).unwrap();
        let options: Vec<_> = (0..200)
            .map(|i| json!({"value":format!("host-{i}"),"label":"x".repeat(160),"description":"y".repeat(280)}))
            .collect();
        let observation = json!({"config_choices":{"host":options}});
        let result = config_choices("running", Some(&observation), &manifest, &json!({}));
        assert!(result["host"].as_array().unwrap().len() < 64);
        assert!(result.to_string().len() <= 16 * 1024 + 32);
        for invalid in [Value::Null, json!([]), json!({"host":"bad"}), json!({"host":[{"value":"x","label":null}]})] {
            assert_eq!(
                config_choices("running", Some(&json!({"config_choices":invalid})), &manifest, &json!({})),
                json!({})
            );
        }
    }

    #[test]
    fn init_saying_not_set_up_gives_its_reason() {
        assert_eq!(
            not_set_up_reason("init failed: invalid: not set up yet: sign in to Plex in the plugin's setup").as_deref(),
            Some("Sign in to Plex in the plugin's setup.")
        );
        assert_eq!(not_set_up_reason("not set up yet: Enter the address!").as_deref(), Some("Enter the address!"));
        assert_eq!(not_set_up_reason("init failed: unavailable: the hub didn't answer"), None);
        assert_eq!(not_set_up_reason("not set up yet: "), None);
    }

    #[test]
    fn sign_in_codes_and_prompts_are_checked_and_count_down_by_the_server_clock() {
        let now = 1_800_000_000_000;
        let observation = |extra: Value| {
            let mut o = json!({"state":"needs_pairing","error":"Sign in: open https://microsoft.com/devicelogin"});
            for (k, v) in extra.as_object().unwrap() {
                o[k] = v.clone();
            }
            Some(o)
        };
        let good = json!({"url":"https://microsoft.com/devicelogin","code":"WXYZ-1234",
            "url_complete":"https://microsoft.com/devicelogin?user_code=WXYZ-1234","expires_at":now + 899_001});
        let shown = summary_at("running", observation(json!({"sign_in":good})), now);
        assert_eq!(
            shown["sign_in"],
            json!({"url":"https://microsoft.com/devicelogin","code":"WXYZ-1234",
                "url_complete":"https://microsoft.com/devicelogin?user_code=WXYZ-1234","expires_in":900})
        );
        assert!(shown["detail"].is_string(), "older clients still read the code in words");
        // Run out: zero, not gone, so the panel can say a new code is on its way.
        let late = summary_at("running", observation(json!({"sign_in":good})), now + 10_000_000);
        assert_eq!(late["sign_in"]["expires_in"], 0);
        // Only while pairing or setting up, and only on a running plugin.
        let setting_up = json!({"state":"needs_setup","sign_in":good});
        assert_eq!(summary_at("running", Some(setting_up), now)["sign_in"]["code"], "WXYZ-1234");
        let connected = json!({"state":"connected","sign_in":good});
        assert!(summary_at("running", Some(connected), now)["sign_in"].is_null());
        assert!(summary_at("stopped", observation(json!({"sign_in":good})), now)["sign_in"].is_null());
        // A complete address elsewhere is dropped; the rest stays.
        let mut elsewhere = good.clone();
        elsewhere["url_complete"] = json!("https://evil.example/devicelogin?user_code=WXYZ-1234");
        let shown = summary_at("running", observation(json!({"sign_in":elsewhere})), now);
        assert!(shown["sign_in"]["url_complete"].is_null());
        assert_eq!(shown["sign_in"]["code"], "WXYZ-1234");
        for bad in [
            json!({"url":"http://microsoft.com/devicelogin","code":"WXYZ"}),
            json!({"url":"https://user:pw@microsoft.com/","code":"WXYZ"}),
            json!({"url":"https://microsoft.com/devicelogin","code":""}),
            json!({"url":"https://microsoft.com/devicelogin","code":"x".repeat(65)}),
            json!({"url":"https://microsoft.com/devicelogin","code":"a\nb"}),
            json!({"url":"https://microsoft.com/devicelogin"}),
            json!("https://microsoft.com/devicelogin"),
        ] {
            assert!(summary_at("running", observation(json!({"sign_in":bad})), now)["sign_in"].is_null(), "{bad}");
        }
        let press = json!({"text":"Press the link button on the bridge.","expires_at":now + 30_000});
        let shown = summary_at("running", observation(json!({"prompt":press})), now);
        assert_eq!(shown["prompt"], json!({"text":"Press the link button on the bridge.","expires_in":30}));
        for bad in [json!({"text":""}), json!({"text":"x".repeat(281)}), json!({"text":"a\u{7}b"}), json!("Press")] {
            assert!(summary_at("running", observation(json!({"prompt":bad})), now)["prompt"].is_null(), "{bad}");
        }
    }

    #[test]
    fn authorization_handoff_accepts_only_https_without_embedded_credentials() {
        let valid = json!("https://auth.example/authorize?client_id=public&state=random&scope=read");
        assert!(authorization_url(&valid).is_some());
        for bad in [
            "javascript:alert(1)",
            "http://auth.example/login",
            "https://user:password@auth.example/login",
            "https://auth.example/login#access_token=private",
            "https://auth.example/login?client_secret=private",
            "https://auth.example/login?%61ccess_token=private",
            "https://auth.example/login?code=private",
        ] {
            assert!(authorization_url(&json!(bad)).is_none(), "{bad}");
        }
        assert!(authorization_url(&json!(format!("https://auth.example/{}", "x".repeat(4096)))).is_none());
        let observation = json!({"state":"needs_pairing","authorization_url":valid});
        assert_eq!(summary("running", Some(observation.clone()))["authorization_url"], valid);
        assert!(summary("disabled", Some(observation))["authorization_url"].is_null());
        assert!(
            summary("running", Some(json!({"state":"connected","authorization_url":valid})))["authorization_url"]
                .is_null()
        );
    }
}
