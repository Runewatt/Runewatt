//! Read-only Miele cloud monitoring, with a state-checked browser OAuth handoff.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::setup::redirect::{self, Pkce, Redirect};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

macro_rules! ensure {
    ($condition:expr, $($message:tt)*) => { if !$condition { bail!($($message)*); } };
}

mod stream;
mod updates;

const API: &str = "https://api.mcs3.miele.com/v1/devices";
const MODERN: &str = "https://auth.domestic.miele-iot.com/partner/realms/mcs/protocol/openid-connect";
/// Miele's portal registers no redirect URLs, so any address works. Runewatt normally catches
/// the redirect itself (`setup.oauth`); this one is for signing in by hand, where the page it
/// lands on doesn't have to load because the person copies its address into Callback URL.
const DEFAULT_REDIRECT: &str = "http://localhost/miele";

#[derive(Default, Deserialize)]
#[serde(default)]
struct Cfg {
    client_id: String,
    client_secret: String,
    redirect_uri: String,
    provider: String,
    callback_url: String,
    device_ids: Vec<String>,
    poll_seconds: u64,
}
impl Cfg {
    /// An empty redirect URL means the default one.
    fn load(mut self) -> Self {
        if self.redirect_uri.trim().is_empty() {
            self.redirect_uri = DEFAULT_REDIRECT.to_owned();
        }
        self
    }
    fn interval(&self) -> u64 {
        self.poll_seconds.clamp(60, 3600)
    }
    fn binding(&self) -> String {
        // Bind persisted authorization to the exact configured client, provider and redirect.
        format!(
            "{:x}",
            Sha256::digest(
                json!([self.client_id, self.client_secret, self.provider, self.redirect_uri]).to_string().as_bytes()
            )
        )
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.client_id.trim().is_empty() && !self.client_secret.is_empty(),
            "Enter your Miele developer client ID and secret in Settings."
        );
        ensure!(matches!(self.provider.as_str(), "" | "modern" | "legacy"), "Choose modern or legacy authorization.");
        Ok(())
    }
    /// The configured redirect, for signing in by hand. Runewatt's own needs no check here.
    fn validate_redirect(&self) -> Result<()> {
        let u =
            Url::parse(&self.redirect_uri).map_err(|_| Error::msg("Enter a valid redirect URL, or leave it empty."))?;
        ensure!(
            u.scheme() == "https"
                || (u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))),
            "The redirect must use HTTPS or HTTP on localhost."
        );
        ensure!(
            u.host_str().is_some()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none(),
            "Use a redirect URL without credentials, a query or a fragment."
        );
        Ok(())
    }
    fn endpoint(&self, token: bool) -> String {
        if self.provider == "legacy" {
            format!("https://api.mcs3.miele.com/thirdparty/{}", if token { "token" } else { "login" })
        } else {
            format!("{MODERN}/{}", if token { "token" } else { "auth" })
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Tokens {
    access: String,
    refresh: String,
    expires: u64,
    binding: String,
    /// The redirect of the sign-in that made these tokens, sent again when refreshing.
    #[serde(default)]
    redirect_uri: String,
}
#[derive(Serialize, Deserialize)]
struct Pending {
    state: String,
    expires: u64,
    binding: String,
    /// Where this sign-in comes back to; empty in sign-ins started before Runewatt caught them.
    #[serde(default)]
    redirect_uri: String,
    /// The PKCE verifier, for the modern provider.
    #[serde(default)]
    verifier: Option<String>,
    /// Runewatt catches the redirect and finishes by itself.
    #[serde(default)]
    caught: bool,
}
impl Pending {
    fn redirect<'a>(&'a self, cfg: &'a Cfg) -> &'a str {
        if self.redirect_uri.is_empty() { &cfg.redirect_uri } else { &self.redirect_uri }
    }
}

struct Monitor {
    cfg: Cfg,
    tokens: Option<Tokens>,
    setup: Entity,
    entities: BTreeMap<(String, &'static str), Entity>,
    inventory: BTreeMap<String, Value>,
    retry_at: u64,
    failures: u32,
    stream: Option<stream::Stream>,
    stream_retry: u64,
    stream_failures: u32,
    stream_refreshed: bool,
    last_inventory: u64,
    cycles: BTreeMap<String, i64>,
    fresh_devices: BTreeSet<String>,
}

// Null is unsupported; -32768 means no current reading. Never infer values.
fn localized(value: &Value) -> Option<String> {
    if value["value_raw"].is_null() || value["value_raw"].as_i64() == Some(-32768) {
        return None;
    }
    value["value_localized"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned)
}
fn remaining(value: &Value) -> Option<String> {
    let a = value.as_array()?;
    if a.len() != 2 {
        return None;
    }
    let (h, m) = (a[0].as_u64()?, a[1].as_u64()?);
    if m > 59 {
        return None;
    }
    h.checked_mul(60)?.checked_add(m).map(|v| v.to_string())
}
type Reading = (&'static str, &'static str, &'static str, Option<&'static str>, Option<&'static str>, String);
fn readings(state: &Value) -> Vec<Reading> {
    let mut out = vec![];
    for (key, label) in [("status", "Status"), ("ProgramID", "Program"), ("programPhase", "Phase")] {
        if let Some(value) = localized(&state[key]) {
            out.push((key, label, "sensor", None, None, value));
        }
    }
    if let Some(v) = remaining(&state["remainingTime"]) {
        out.push(("remainingTime", "Remaining time", "sensor", Some("duration"), Some("min"), v));
    }
    for (key, label, class) in [
        ("signalDoor", "Door", "door"),
        ("signalFailure", "Failure", "problem"),
        ("signalInfo", "Information", "problem"),
    ] {
        if let Some(v) = state[key].as_bool() {
            out.push((key, label, "binary_sensor", Some(class), None, if v { "on" } else { "off" }.into()));
        }
    }
    out
}
fn given_name(device: &Value) -> Option<&str> {
    device.pointer("/ident/deviceName").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}
fn kind(device: &Value) -> &str {
    device.pointer("/ident/type/value_localized").and_then(Value::as_str).unwrap_or("appliance")
}
/// The name given in the Miele app, else the appliance's type ("Miele Dishwasher"). The serial
/// number is added only when another unnamed appliance of the same type would share that name.
fn device_name(id: &str, device: &Value, inventory: &BTreeMap<String, Value>) -> String {
    if let Some(name) = given_name(device) {
        return name.to_owned();
    }
    let kind = kind(device);
    let twin = inventory.iter().any(|(other, d)| other != id && given_name(d).is_none() && self::kind(d) == kind);
    if twin { format!("Miele {kind} {id}") } else { format!("Miele {kind}") }
}
fn callback_code(cfg: &Cfg, pending: &Pending, callback: &str, now: u64) -> Result<String> {
    ensure!(
        now < pending.expires && pending.binding == cfg.binding(),
        "Sign-in expired or settings changed. Start sign-in again."
    );
    ensure!(!callback.trim().is_empty(), "Paste the complete redirected URL in Callback URL.");
    Redirect { redirect_uri: pending.redirect(cfg).to_owned(), state: pending.state.clone() }.code(callback.trim())
}

impl Monitor {
    fn status(&mut self, state: &str, detail: &str) -> Result<()> {
        self.setup.set(state, json!({"error":detail}))?;
        Ok(())
    }
    fn unavailable(&mut self) -> Result<()> {
        self.cycles.clear();
        self.fresh_devices.clear();
        for entity in self.entities.values_mut() {
            entity.unavailable()?;
        }
        Ok(())
    }
    fn auth_lost(&mut self) -> Result<()> {
        self.stream = None;
        self.tokens = None;
        storage::delete("tokens")?;
        self.unavailable()?;
        self.status("needs_setup", "Miele authorization expired or was revoked. Start sign-in again.")
    }
    fn request(&self, url: String, post: bool) -> Request {
        Request::new(if post { "POST" } else { "GET" }, url)
            .header("User-Agent", "Runewatt-Miele/0.1")
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(15))
    }
    fn defer(&mut self, response: &runewatt_plugin_sdk::http::Response) {
        let delay = response.header("Retry-After").and_then(|s| s.parse::<u64>().ok()).unwrap_or(300).clamp(60, 86400);
        self.retry_at = timers::now_ms().saturating_add(delay * 1000);
    }
    fn token(&mut self, grant: &str, value: &str, redirect_uri: &str, verifier: Option<&str>) -> Result<()> {
        ensure!(
            timers::now_ms() >= self.retry_at,
            "Miele is backing off after a connection or rate-limit error. Wait before retrying."
        );
        let mut form = vec![
            ("grant_type", grant),
            (if grant == "refresh_token" { "refresh_token" } else { "code" }, value),
            ("client_id", self.cfg.client_id.as_str()),
            ("client_secret", self.cfg.client_secret.as_str()),
            ("redirect_uri", redirect_uri),
        ];
        if let Some(v) = verifier {
            form.push(("code_verifier", v));
        }
        let r = self
            .request(self.cfg.endpoint(true), true)
            .form(&form)
            .send()
            .map_err(|_| Error::msg("Could not reach Miele authorization. Retry later."))?;
        if matches!(r.status, 429 | 503) {
            self.defer(&r);
            bail!("Miele authorization is busy or rate limited. Retry later.");
        }
        if !r.ok() {
            if matches!(r.status, 400 | 401 | 403) && grant == "refresh_token" {
                self.auth_lost()?;
            }
            bail!("Miele authorization failed (HTTP {}). Check your credentials and start sign-in again.", r.status);
        }
        let v: Value = r.json().map_err(|_| Error::msg("Miele returned an invalid token response."))?;
        let access =
            v["access_token"].as_str().filter(|s| !s.is_empty()).ok_or("Miele returned no access token.")?.to_owned();
        let refresh = v["refresh_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| if grant == "refresh_token" { self.tokens.as_ref().map(|t| t.refresh.clone()) } else { None })
            .ok_or("Miele returned no refresh token. Start sign-in again.")?;
        let ttl = v["expires_in"].as_u64().filter(|v| *v > 0).ok_or("Miele returned no token lifetime.")?;
        let tokens = Tokens {
            access,
            refresh,
            expires: timers::now_ms().saturating_add(ttl.saturating_mul(1000)),
            binding: self.cfg.binding(),
            redirect_uri: redirect_uri.to_owned(),
        };
        storage::set_json("tokens", &tokens)?;
        self.tokens = Some(tokens);
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        self.stream = None;
        self.unavailable()?;
        let tokens = self.tokens.as_ref().ok_or("Start sign-in to connect your Miele account.")?;
        let refresh = tokens.refresh.clone();
        let redirect =
            if tokens.redirect_uri.is_empty() { self.cfg.redirect_uri.clone() } else { tokens.redirect_uri.clone() };
        self.token("refresh_token", &refresh, &redirect, None)
    }
    fn fetch(&mut self) -> Result<BTreeMap<String, Value>> {
        if self.tokens.as_ref().is_some_and(|t| timers::now_ms().saturating_add(30_000) >= t.expires) {
            self.refresh()?;
        }
        for attempt in 0..2 {
            let access = &self.tokens.as_ref().ok_or("Start sign-in to connect your Miele account.")?.access;
            let r = self
                .request(API.into(), false)
                .query("language", "en")
                .bearer(access)
                .send()
                .map_err(|_| Error::msg("Could not reach Miele. Monitoring will retry automatically."))?;
            if r.status == 401 && attempt == 0 {
                self.refresh()?;
                continue;
            }
            if matches!(r.status, 401 | 403) {
                self.auth_lost()?;
                bail!("Miele access was denied. Start sign-in again.");
            }
            if matches!(r.status, 429 | 503) {
                self.defer(&r);
                bail!("Miele is busy or rate limited. Monitoring will retry automatically.");
            }
            ensure!(r.ok(), "Miele monitoring failed (HTTP {}). Monitoring will retry automatically.", r.status);
            let inventory: BTreeMap<String, Value> =
                r.json().map_err(|_| Error::msg("Miele returned an invalid appliance list."))?;
            ensure!(
                inventory.len() <= 100 && inventory.values().all(|d| d["ident"].is_object() && d["state"].is_object()),
                "Miele returned an invalid appliance list."
            );
            return Ok(inventory);
        }
        unreachable!()
    }
    fn publish(&mut self, fresh: bool) -> Result<()> {
        let mut observed = BTreeSet::new();
        for (id, device) in &self.inventory {
            if !self.cfg.device_ids.is_empty() && !self.cfg.device_ids.contains(id) {
                continue;
            }
            let state = &device["state"];
            let offline = state["status"]["value_raw"].as_i64() == Some(255);
            let name = device_name(id, device, &self.inventory);
            let mut info = DeviceInfo::new(format!("miele:{id}"), name).manufacturer("Miele").serial_number(id);
            if let Some(model) = device.pointer("/ident/deviceIdentLabel/techType").and_then(Value::as_str) {
                info = info.model(model);
            }
            for (key, label, domain, class, unit, value) in readings(state) {
                let identity = (id.clone(), key);
                if !self.entities.contains_key(&identity) {
                    let mut desc = EntityDescription::new(domain, format!("{id}_{key}")).name(label).device(&info);
                    if let Some(class) = class {
                        desc = desc.device_class(class);
                    }
                    if let Some(unit) = unit {
                        desc = desc.unit(unit);
                    }
                    self.entities.insert(identity.clone(), Entity::register(desc, "unavailable", json!({}))?);
                }
                let entity = self.entities.get_mut(&identity).unwrap();
                if fresh && self.fresh_devices.contains(id) && !offline {
                    entity.set(&value, json!({"raw_value":state[key]["value_raw"],"source":"Miele cloud"}))?;
                } else {
                    entity.unavailable()?;
                }
                observed.insert(identity);
            }
        }
        for (key, entity) in &mut self.entities {
            if !observed.contains(key) {
                // A known supported field absent from the latest response is unknown, never an old value.
                if fresh
                    && self.fresh_devices.contains(&key.0)
                    && self.inventory.contains_key(&key.0)
                    && (self.cfg.device_ids.is_empty() || self.cfg.device_ids.contains(&key.0))
                    && self.inventory[&key.0]["state"]["status"]["value_raw"].as_i64() != Some(255)
                {
                    entity.set("unknown", json!({}))?;
                } else {
                    entity.unavailable()?;
                }
            }
        }
        Ok(())
    }
    fn poll(&mut self) -> Result<()> {
        if timers::now_ms() < self.retry_at {
            return Ok(());
        }
        if self.tokens.is_none() {
            return Ok(());
        }
        // Reconciliation replaces the stream baseline. Never replay queued
        // pre-poll updates as a second completion after a newer full snapshot.
        if self.stream.take().is_some() {
            self.cycles.clear();
            self.unavailable()?;
        }
        match self.fetch() {
            Ok(inventory) => {
                self.inventory = inventory;
                self.fresh_devices = self.inventory.keys().cloned().collect();
                storage::set_json("inventory", &self.inventory)?;
                self.publish(true)?;
                let ids = self.inventory.keys().cloned().collect();
                self.record_cycles(&ids)?;
                self.last_inventory = timers::now_ms();
                self.failures = 0;
                self.retry_at = 0;
                let list = self
                    .inventory
                    .iter()
                    .map(|(id, d)| format!("{} ({id})", device_name(id, d, &self.inventory)))
                    .collect::<Vec<_>>()
                    .join(", ");
                let missing = self.cfg.device_ids.iter().any(|id| !self.inventory.contains_key(id));
                self.status(
                    if missing { "needs_setup" } else { "connected" },
                    &if missing {
                        format!(
                            "A selected device was not returned. Check Miele consent and Device IDs. Available: {list}"
                        )
                    } else if list.is_empty() {
                        "Connected, but no appliances were returned. Check the account and device consent in Miele."
                            .into()
                    } else {
                        format!(
                            "Available appliances: {list}. Leave Device IDs empty for all, or select IDs in Settings."
                        )
                    },
                )
            }
            Err(e) => {
                self.stream = None;
                self.unavailable()?;
                if self.tokens.is_some() {
                    self.failures = self.failures.saturating_add(1);
                    self.retry_at =
                        self.retry_at.max(timers::now_ms().saturating_add(60_000 * (1u64 << self.failures.min(6))));
                    self.status("unavailable", &e.to_string())?;
                }
                Ok(()) // Expected network outages do not crash the plugin or lose the refresh token.
            }
        }
    }
    fn sign_in_url(&self, pending: &Pending) -> Result<String> {
        let r = Redirect { redirect_uri: pending.redirect(&self.cfg).to_owned(), state: pending.state.clone() };
        let mut extra = vec![("client_id", self.cfg.client_id.as_str())];
        if self.cfg.provider != "legacy" {
            extra.push(("scope", "openid mcs_thirdparty_read"));
        }
        let pkce = pending.verifier.clone().map(Pkce::from_verifier);
        r.authorization_url(&self.cfg.endpoint(false), &extra, pkce.as_ref())
    }
    fn present_pending(&mut self) -> Result<()> {
        if let Some(pending) = storage::get_json::<Pending>("pending")? {
            if pending.binding != self.cfg.binding() || timers::now_ms() >= pending.expires {
                storage::delete("pending")?;
                if self.tokens.is_none() {
                    self.status("needs_setup", "Sign-in expired or settings changed. Start sign-in again.")?;
                }
            } else {
                self.show_pending(&pending, None)?;
            }
        }
        Ok(())
    }
    /// Waiting for the person at Miele's site, with what went wrong last, if anything.
    fn show_pending(&mut self, pending: &Pending, problem: Option<&str>) -> Result<()> {
        let url = self.sign_in_url(pending)?;
        let next = if pending.caught {
            "Sign in at Miele and approve your appliances. You'll come back here signed in, within 10 minutes."
        } else {
            "Open the Miele sign-in link. After approval, paste the full address you land on into Callback URL and save, within 10 minutes."
        };
        let text = problem.map_or_else(|| next.to_owned(), |p| format!("{p} {next}"));
        self.setup.set("needs_pairing", json!({"authorization_url":url, "error":text}))?;
        Ok(())
    }
    fn authorize(&mut self, call: &ServiceCall) -> Result<Value> {
        self.cfg.validate()?;
        let caught = Redirect::from_call(call);
        if caught.is_none() {
            self.cfg.validate_redirect()?;
        }
        let r = match &caught {
            Some(r) => r.clone(),
            None => Redirect::new(&self.cfg.redirect_uri)?,
        };
        // PKCE where the provider is OpenID Connect; the legacy one predates it.
        let verifier = if self.cfg.provider == "legacy" { None } else { Some(Pkce::new()?.verifier) };
        let pending = Pending {
            state: r.state,
            expires: timers::now_ms().saturating_add(600_000),
            binding: self.cfg.binding(),
            redirect_uri: r.redirect_uri,
            verifier,
            caught: caught.is_some(),
        };
        let url = self.sign_in_url(&pending)?;
        storage::set_json("pending", &pending)?;
        self.present_pending()?;
        Ok(json!({"url":url}))
    }
    /// Exchanges the code in `callback`, the address the browser came back to: from Runewatt,
    /// or pasted into Callback URL.
    fn finish(&mut self, callback: &str) -> Result<()> {
        self.cfg.validate()?;
        let pending: Pending = storage::get_json("pending")?.ok_or("Start sign-in first.")?;
        let code = callback_code(&self.cfg, &pending, callback, timers::now_ms())?;
        // Single-use handoff, including failed exchanges: never keep retrying a consumed code.
        storage::delete("pending")?;
        let redirect = pending.redirect(&self.cfg).to_owned();
        if let Err(error) = self.token("authorization_code", &code, &redirect, pending.verifier.as_deref()) {
            self.status("needs_setup", &error.to_string())?;
            return Err(error);
        }
        self.stream = None;
        self.unavailable()?;
        self.stream_retry = 0;
        self.stream_refreshed = false;
        self.retry_at = 0;
        self.poll()?;
        self.stream_tick()
    }
}

impl Plugin for Monitor {
    fn init(config: Config) -> Result<Self> {
        let cfg = Cfg::load(config.de()?);
        let tokens: Option<Tokens> = storage::get_json("tokens")?;
        let tokens = tokens.filter(|t| t.binding == cfg.binding());
        if tokens.is_none() {
            storage::delete("tokens")?;
        }
        for (service, description) in [
            ("authorize", "Start browser sign-in to Miele."),
            ("finish", "Finish sign-in with the address Miele sent the browser back to."),
            ("test_connection", "Refresh the appliance list and monitoring."),
        ] {
            ServiceDef::new("miele", service)
                .description(description)
                .response(ResponseSupport::Optional)
                .register()?;
        }
        timers::every("poll", Duration::from_secs(cfg.interval()))?;
        timers::every("stream", Duration::from_secs(1))?;
        let setup = Entity::register(
            EntityDescription::new("sensor", "connection").name("Miele connection").diagnostic(),
            "needs_setup",
            json!({"error":"Enter your Miele developer client ID and secret, then start sign-in."}),
        )?;
        let inventory = storage::get_json("inventory")?.unwrap_or_default();
        let mut me = Self {
            cfg,
            tokens,
            setup,
            entities: BTreeMap::new(),
            inventory,
            retry_at: 0,
            failures: 0,
            stream: None,
            stream_retry: 0,
            stream_failures: 0,
            stream_refreshed: false,
            last_inventory: 0,
            cycles: BTreeMap::new(),
            fresh_devices: BTreeSet::new(),
        };
        me.publish(false)?;
        me.poll()?;
        me.stream_tick()?;
        me.present_pending()?;
        Ok(me)
    }
    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "poll" && (self.stream.is_none() || timers::now_ms().saturating_sub(self.last_inventory) >= 900_000)
        {
            self.poll()?;
        }
        self.stream_tick()?;
        self.present_pending()
    }
    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        self.stream = None;
        self.stream_retry = 0;
        self.stream_failures = 0;
        self.stream_refreshed = false;
        self.cycles.clear();
        let cfg = Cfg::load(config.de()?);
        let changed = cfg.binding() != self.cfg.binding();
        let pasted = cfg.callback_url.trim() != self.cfg.callback_url.trim() && !cfg.callback_url.trim().is_empty();
        self.cfg = cfg;
        timers::every("poll", Duration::from_secs(self.cfg.interval()))?;
        if changed {
            self.auth_lost()?;
            storage::delete("pending")?;
            self.retry_at = 0;
        }
        self.publish(false)?;
        self.poll()?;
        self.stream_tick()?;
        self.present_pending()?;
        // Signing in by hand: saving a newly pasted Callback URL finishes the sign-in.
        if pasted && let Some(pending) = storage::get_json::<Pending>("pending")? {
            let callback = self.cfg.callback_url.clone();
            if let Err(e) = self.finish(&callback)
                && storage::get_json::<Pending>("pending")?.is_some()
            {
                self.show_pending(&pending, Some(&e.to_string()))?;
            }
        }
        Ok(())
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("miele", "authorize") {
            return self.authorize(&call).map(Some);
        }
        if call.is("miele", "finish") {
            let callback = redirect::callback_url(&call).unwrap_or_else(|| self.cfg.callback_url.clone());
            self.finish(&callback)?;
            return Ok(None);
        }
        if call.is("miele", "test_connection") {
            self.cfg.validate()?;
            ensure!(self.tokens.is_some(), "Start sign-in and finish it before testing the connection.");
            ensure!(
                timers::now_ms() >= self.retry_at,
                "Miele is backing off after an error. Wait before testing again."
            );
            self.poll()?;
            return Ok(None);
        }
        Err(call.unsupported())
    }
}
export_plugin!(Monitor);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appliances_are_named_without_their_serial_unless_two_would_share_a_name() {
        let unnamed = |kind: &str| json!({"ident":{"deviceName":"","type":{"value_localized":kind}}});
        let mut inventory = BTreeMap::new();
        inventory.insert("000106815338".to_owned(), unnamed("Dishwasher"));
        inventory.insert("000222".to_owned(), unnamed("Washing machine"));
        inventory.insert(
            "000333".to_owned(),
            json!({"ident":{"deviceName":" Laundry ","type":{"value_localized":"Washing machine"}}}),
        );
        assert_eq!(device_name("000106815338", &inventory["000106815338"], &inventory), "Miele Dishwasher");
        // The named washing machine is not a twin of the unnamed one.
        assert_eq!(device_name("000222", &inventory["000222"], &inventory), "Miele Washing machine");
        assert_eq!(device_name("000333", &inventory["000333"], &inventory), "Laundry");
        inventory.insert("000444".to_owned(), unnamed("Dishwasher"));
        assert_eq!(device_name("000444", &inventory["000444"], &inventory), "Miele Dishwasher 000444");
        assert_eq!(
            device_name("000106815338", &inventory["000106815338"], &inventory),
            "Miele Dishwasher 000106815338"
        );
    }
}
