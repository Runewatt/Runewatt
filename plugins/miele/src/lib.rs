//! Read-only Miele cloud monitoring, with a state-checked browser OAuth handoff.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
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
        let u = Url::parse(&self.redirect_uri).map_err(|_| Error::msg("Enter your registered redirect URL."))?;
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
            "Use a registered redirect URL without credentials, a query or a fragment."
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
}
#[derive(Serialize, Deserialize)]
struct Pending {
    state: String,
    expires: u64,
    binding: String,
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
    let expected = Url::parse(&cfg.redirect_uri).map_err(|_| Error::msg("Invalid registered redirect URL."))?;
    let actual = Url::parse(callback).map_err(|_| Error::msg("Paste the complete redirected URL in Callback URL."))?;
    ensure!(
        actual.scheme() == expected.scheme()
            && actual.host_str() == expected.host_str()
            && actual.port_or_known_default() == expected.port_or_known_default()
            && actual.path() == expected.path()
            && actual.username().is_empty()
            && actual.password().is_none()
            && actual.fragment().is_none(),
        "Callback URL does not match the registered redirect URL."
    );
    let pairs: Vec<_> = actual.query_pairs().collect();
    let one = |key| -> Option<String> {
        let values: Vec<_> = pairs.iter().filter(|(k, _)| k == key).collect();
        (values.len() == 1).then(|| values[0].1.to_string())
    };
    ensure!(one("state").as_deref() == Some(&pending.state), "Sign-in state does not match. Start sign-in again.");
    ensure!(!pairs.iter().any(|(k, _)| k == "error"), "Miele did not approve this sign-in. Start sign-in again.");
    one("code").filter(|s| !s.is_empty()).ok_or_else(|| Error::msg("Callback URL must contain one authorization code."))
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
    fn token(&mut self, grant: &str, value: &str) -> Result<()> {
        ensure!(
            timers::now_ms() >= self.retry_at,
            "Miele is backing off after a connection or rate-limit error. Wait before retrying."
        );
        let r = self
            .request(self.cfg.endpoint(true), true)
            .form(&[
                ("grant_type", grant),
                (if grant == "refresh_token" { "refresh_token" } else { "code" }, value),
                ("client_id", &self.cfg.client_id),
                ("client_secret", &self.cfg.client_secret),
                ("redirect_uri", &self.cfg.redirect_uri),
            ])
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
        };
        storage::set_json("tokens", &tokens)?;
        self.tokens = Some(tokens);
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        self.stream = None;
        self.unavailable()?;
        let refresh = self.tokens.as_ref().ok_or("Start sign-in to connect your Miele account.")?.refresh.clone();
        self.token("refresh_token", &refresh)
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
    fn sign_in_url(&self, pending: &Pending) -> Url {
        let mut url = Url::parse(&self.cfg.endpoint(false)).unwrap();
        url.query_pairs_mut()
            .append_pair("client_id", &self.cfg.client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &self.cfg.redirect_uri)
            .append_pair("state", &pending.state);
        if self.cfg.provider != "legacy" {
            url.query_pairs_mut().append_pair("scope", "openid mcs_thirdparty_read");
        }
        url
    }
    fn present_pending(&mut self) -> Result<()> {
        if let Some(pending) = storage::get_json::<Pending>("pending")? {
            if pending.binding != self.cfg.binding() || timers::now_ms() >= pending.expires {
                storage::delete("pending")?;
                if self.tokens.is_none() {
                    self.status("needs_setup", "Sign-in expired or settings changed. Start sign-in again.")?;
                }
            } else {
                let url = self.sign_in_url(&pending);
                self.setup.set("needs_pairing", json!({"authorization_url":url.as_str(), "error":"Open the Miele sign-in link. After approval, paste the full redirected URL into Callback URL, save, and choose Finish sign-in within 10 minutes."}))?;
            }
        }
        Ok(())
    }
    fn authorize(&mut self) -> Result<Value> {
        self.cfg.validate()?;
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|_| Error::msg("Could not generate a secure sign-in state."))?;
        let pending = Pending {
            state: random.iter().map(|b| format!("{b:02x}")).collect(),
            expires: timers::now_ms().saturating_add(600_000),
            binding: self.cfg.binding(),
        };
        let url = self.sign_in_url(&pending);
        storage::set_json("pending", &pending)?;
        self.present_pending()?;
        Ok(json!({"url":url.as_str()}))
    }
    fn finish(&mut self) -> Result<()> {
        self.cfg.validate()?;
        let pending: Pending = storage::get_json("pending")?.ok_or("Start sign-in first.")?;
        let code = callback_code(&self.cfg, &pending, &self.cfg.callback_url, timers::now_ms())?;
        // Single-use handoff, including failed exchanges: never keep retrying a consumed code.
        storage::delete("pending")?;
        if let Err(error) = self.token("authorization_code", &code) {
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
        let cfg: Cfg = config.de()?;
        let tokens: Option<Tokens> = storage::get_json("tokens")?;
        let tokens = tokens.filter(|t| t.binding == cfg.binding());
        if tokens.is_none() {
            storage::delete("tokens")?;
        }
        for (service, description) in [
            ("authorize", "Start browser sign-in to Miele."),
            ("finish", "Finish sign-in using Callback URL in Settings."),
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
            json!({"error":"Enter your Miele developer credentials and registered redirect URL, then start sign-in."}),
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
        let cfg: Cfg = config.de()?;
        let changed = cfg.binding() != self.cfg.binding();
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
        self.present_pending()
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("miele", "authorize") {
            return self.authorize().map(Some);
        }
        if call.is("miele", "finish") {
            self.finish()?;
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
