//! Read-only Sub-Zero/Wolf/Cove owner-cloud monitoring; withheld pending owner validation.
mod app_config;
mod auth;
mod state;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
type Reply<T> = std::result::Result<T, Failure>;
#[derive(Clone, Copy)]
enum Failure {
    Setup(&'static str),
    Pair(&'static str),
    Unavailable(&'static str),
    Rate,
}
impl Failure {
    fn detail(self) -> &'static str {
        match self {
            Self::Setup(s) | Self::Pair(s) | Self::Unavailable(s) => s,
            Self::Rate => "Sub-Zero is rate limited. Wait before trying again.",
        }
    }
    fn status(self) -> &'static str {
        match self {
            Self::Setup(_) => "needs_setup",
            Self::Pair(_) => "needs_pairing",
            _ => "unavailable",
        }
    }
}
fn local(_: Error) -> Failure {
    Failure::Unavailable("The local host could not save or publish monitoring data.")
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Cfg {
    email: String,
    password: String,
    verification_code: String,
    device_ids: Vec<String>,
    poll_seconds: u64,
}
impl Cfg {
    fn binding(&self) -> String {
        format!("{:x}", Sha256::digest(self.email.trim().to_ascii_lowercase().as_bytes()))
    }
    fn interval(&self) -> u64 {
        self.poll_seconds.clamp(60, 3600)
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    model: String,
    readings: Vec<state::Reading>,
}
struct Monitor {
    cfg: Cfg,
    tokens: Option<auth::Tokens>,
    pending: Option<auth::Pending>,
    setup: Entity,
    entities: BTreeMap<(String, String), Entity>,
    devices: Vec<Device>,
    retry_at: u64,
    failures: u32,
}
impl Monitor {
    fn status(&mut self, state: &str, detail: &str) -> Result<()> {
        self.setup.set(state, json!({"error":detail}))?;
        Ok(())
    }
    fn unavailable(&mut self) -> Result<()> {
        for e in self.entities.values_mut() {
            e.unavailable()?;
        }
        Ok(())
    }
    fn failure(&mut self, e: Failure) -> Result<()> {
        if matches!(e, Failure::Setup(_)) {
            self.tokens = None;
            self.pending = None;
            storage::delete("tokens")?;
            storage::delete("pending")?;
        }
        if matches!(e, Failure::Unavailable(_) | Failure::Rate) {
            self.failures = self.failures.saturating_add(1);
            self.retry_at = timers::now_ms().saturating_add(60_000 * (1u64 << self.failures.min(6)));
        }
        self.unavailable()?;
        self.status(e.status(), e.detail())
    }
    fn present(&mut self) -> Result<()> {
        if let Some(p) = &self.pending {
            if !p.valid(&self.cfg.binding()) {
                self.pending = None;
                storage::delete("pending")?;
                self.status("needs_setup", "Verification expired. Start sign-in again.")?;
            } else {
                let detail = if p.sent {
                    "Enter the SMS code in Verification code, save, then choose Verify code within five minutes of starting sign-in."
                } else {
                    "Choose Send SMS code, then enter the code in Settings and save before choosing Verify code."
                };
                self.setup
                    .set("needs_pairing", json!({"error":detail,"masked_phone":p.phone,"expires_at_ms":p.expires}))?;
            }
        }
        Ok(())
    }
    fn accept(&mut self, t: auth::Tokens) -> Reply<()> {
        storage::set_json("tokens", &t).map_err(local)?;
        storage::delete("pending").map_err(local)?;
        self.pending = None;
        self.tokens = Some(t);
        self.failures = 0;
        self.retry_at = 0;
        Ok(())
    }
    fn refresh(&mut self) -> Reply<()> {
        let old = self.tokens.as_ref().ok_or(Failure::Setup("Start sign-in first."))?;
        let t = auth::refresh(old)?;
        storage::set_json("tokens", &t).map_err(local)?;
        self.tokens = Some(t);
        Ok(())
    }
    fn fetch(&mut self, id: Option<&str>) -> Reply<Value> {
        if self.tokens.as_ref().is_some_and(|t| t.expires <= timers::now_ms() + 300_000) {
            self.refresh()?;
        }
        for attempt in 0..2 {
            let t = self.tokens.as_ref().ok_or(Failure::Setup("Start sign-in first."))?;
            let mut req = if let Some(id) = id {
                let encoded = runewatt_plugin_sdk::util::percent_encode(id);
                let mut b = [0u8; 16];
                getrandom::fill(&mut b).map_err(|_| Failure::Unavailable("Secure random generation failed."))?;
                b[6] = (b[6] & 15) | 64;
                b[8] = (b[8] & 63) | 128;
                let hex: String = b.iter().map(|n| format!("{n:02x}")).collect();
                let uuid = format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]);
                Request::post(format!(
                    "https://prod.iot.subzero.com/consumerapp/device/{encoded}/directmethod/executeAPICmd"
                ))
                .json(&json!({"req_id":uuid,"pload":{"cmd":"get"}}))
                .map_err(local)?
            } else {
                Request::get("https://prod.iot.subzero.com/consumerapp/user/devices")
            };
            req = req
                .bearer(&t.bearer)
                .header("Userid", &t.user)
                .header("Ocp-Apim-Subscription-Key", app_config::SUBSCRIPTION_KEY)
                .header("Accept", "application/json")
                .header("User-Agent", "Dart/3.11 (dart:io)");
            let r = req
                .timeout(Duration::from_secs(30))
                .send()
                .map_err(|_| Failure::Unavailable("Sub-Zero monitoring could not reach the cloud."))?;
            if matches!(r.status, 401 | 403) && attempt == 0 {
                self.refresh()?;
                continue;
            }
            if r.status == 401 {
                return Err(Failure::Setup("Sub-Zero rejected the refreshed sign-in. Start sign-in again."));
            }
            if r.status == 429 {
                return Err(Failure::Rate);
            }
            if r.status != 200 || r.body.len() > 1_048_576 {
                return Err(Failure::Unavailable(
                    "Sub-Zero did not return usable appliance data. Monitoring will retry.",
                ));
            }
            let mut v: Value =
                r.json().map_err(|_| Failure::Unavailable("Sub-Zero returned invalid appliance data."))?;
            for _ in 0..4 {
                if let Some(s) = v.as_str() {
                    v = runewatt_plugin_sdk::serde_json::from_str(s).map_err(|_| {
                        Failure::Unavailable("Sub-Zero returned an acknowledgement without appliance data.")
                    })?;
                } else {
                    break;
                }
            }
            return Ok(v);
        }
        unreachable!()
    }
    fn snapshot(v: Value) -> Reply<Value> {
        for x in [&v, &v["resp"], &v["pload"]] {
            if let Some(s) = x.get("status")
                && s.as_i64() != Some(0)
            {
                return Err(Failure::Unavailable("The appliance did not return a successful snapshot."));
            }
        }
        let state = if v["resp"].is_object() { v["resp"].clone() } else { v };
        if !state["appliance_model"].as_str().is_some_and(|s| !s.is_empty() && s.len() <= 128) {
            return Err(Failure::Unavailable("The appliance did not return a complete snapshot."));
        }
        Ok(state)
    }
    fn publish(&mut self, fresh: &BTreeSet<String>, remove_missing: bool) -> Reply<()> {
        let mut observed = BTreeSet::new();
        for d in &self.devices {
            let info =
                DeviceInfo::new(format!("subzero:{}", d.id), &d.name).manufacturer("Sub-Zero Group").model(&d.model);
            for r in &d.readings {
                let key = (d.id.clone(), r.key.clone());
                if !self.entities.contains_key(&key) {
                    let mut desc = EntityDescription::new(
                        if r.binary { "binary_sensor" } else { "sensor" },
                        format!("{}:{}", runewatt_plugin_sdk::util::percent_encode(&d.id), r.key),
                    )
                    .name(&r.label)
                    .device(&info);
                    if let Some(c) = &r.class {
                        desc = desc.device_class(c);
                    }
                    if let Some(u) = &r.unit {
                        desc = desc.unit(u);
                    }
                    self.entities.insert(key.clone(), Entity::register(desc, "unavailable", json!({})).map_err(local)?);
                }
                let e = self.entities.get_mut(&key).unwrap();
                if fresh.contains(&d.id) {
                    e.set(&r.value, json!({"source":"Sub-Zero owner cloud"})).map_err(local)?;
                } else {
                    e.unavailable().map_err(local)?;
                }
                observed.insert(key);
            }
        }
        let ids: BTreeSet<_> = self.devices.iter().map(|d| d.id.clone()).collect();
        let mut remove = vec![];
        for (key, e) in &mut self.entities {
            if !observed.contains(key) {
                if remove_missing && !ids.contains(&key.0) {
                    runewatt_plugin_sdk::entity::remove(&e.id).map_err(local)?;
                    remove.push(key.clone());
                } else if fresh.contains(&key.0) {
                    e.set("unknown", json!({})).map_err(local)?;
                } else {
                    e.unavailable().map_err(local)?;
                }
            }
        }
        for key in remove {
            self.entities.remove(&key);
        }
        Ok(())
    }
    fn monitor(&mut self) -> Reply<()> {
        let inventory = self.fetch(None)?;
        let list = inventory["devices"]
            .as_array()
            .filter(|a| a.len() <= 100)
            .ok_or(Failure::Unavailable("Sub-Zero returned an invalid appliance list."))?;
        let mut ids = BTreeSet::new();
        for d in list {
            let id = d["id"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                .ok_or(Failure::Unavailable("Sub-Zero returned an invalid appliance identifier."))?;
            if !ids.insert(id.to_owned()) {
                return Err(Failure::Unavailable("Sub-Zero returned duplicate appliances."));
            }
        }
        let missing = self.cfg.device_ids.iter().any(|id| !ids.contains(id));
        let mut devices = Vec::new();
        let mut fresh = BTreeSet::new();
        let mut error = None;
        for d in list {
            let id = d["id"].as_str().unwrap();
            if !self.cfg.device_ids.is_empty() && !self.cfg.device_ids.iter().any(|x| x == id) {
                continue;
            }
            match self.fetch(Some(id)).and_then(Self::snapshot) {
                Ok(v) => {
                    let name =
                        d["name"].as_str().filter(|s| !s.is_empty() && s.len() <= 128).unwrap_or("Connected appliance");
                    devices.push(Device {
                        id: id.into(),
                        name: name.into(),
                        model: v["appliance_model"].as_str().unwrap().into(),
                        readings: state::readings(&v),
                    });
                    fresh.insert(id.to_owned());
                }
                Err(e) => {
                    if matches!(e, Failure::Setup(_) | Failure::Rate) {
                        return Err(e);
                    }
                    if let Some(old) = self.devices.iter().find(|d| d.id == id) {
                        devices.push(old.clone());
                    }
                    error = Some(e);
                }
            }
        }
        self.devices = devices;
        storage::set_json("devices", &self.devices).map_err(local)?;
        self.publish(&fresh, true)?;
        if let Some(e) = error {
            return Err(e);
        }
        self.failures = 0;
        self.retry_at = 0;
        if missing || fresh.is_empty() {
            self.status(
                "needs_setup",
                "No selected appliances were returned. Pair appliances in the Owner's App and check Device IDs.",
            )
            .map_err(local)?;
        } else {
            let list = list.iter().filter_map(|d| d["id"].as_str()).collect::<Vec<_>>().join(", ");
            self.status(
                "connected",
                &format!("Available appliance IDs: {list}. Leave Device IDs empty to monitor all."),
            )
            .map_err(local)?;
        }
        Ok(())
    }
    fn poll(&mut self) -> Result<()> {
        if self.tokens.is_some()
            && timers::now_ms() >= self.retry_at
            && let Err(e) = self.monitor()
        {
            self.failure(e)?;
        }
        Ok(())
    }
    fn action(&mut self, name: &str) -> Reply<()> {
        if timers::now_ms() < self.retry_at {
            return Err(Failure::Pair("Wait for the retry delay before trying again."));
        }
        match name {
            "sign_in" => {
                self.tokens = None;
                self.pending = None;
                storage::delete("tokens").map_err(local)?;
                storage::delete("pending").map_err(local)?;
                self.unavailable().map_err(local)?;
                match auth::begin(self.cfg.email.trim(), &self.cfg.password, &self.cfg.binding())? {
                    auth::Login::Complete(t) => self.accept(t)?,
                    auth::Login::Challenge(p) => {
                        storage::set_json("pending", &p).map_err(local)?;
                        self.pending = Some(p);
                    }
                }
            }
            "send_code" | "verify_code" => {
                let p = self
                    .pending
                    .as_mut()
                    .filter(|p| p.valid(&self.cfg.binding()))
                    .ok_or(Failure::Setup("Start sign-in again; there is no active verification."))?;
                let result = if name == "send_code" {
                    p.send_code().map(|_| None)
                } else {
                    p.verify(self.cfg.verification_code.trim()).map(Some)
                };
                storage::set_json("pending", p).map_err(local)?;
                if let Some(t) = result? {
                    self.accept(t)?;
                }
            }
            "test_connection" => {
                if self.tokens.is_none() {
                    return Err(Failure::Setup("Start sign-in and complete verification first."));
                }
            }
            _ => return Err(Failure::Setup("Unknown setup action.")),
        }
        Ok(())
    }
}
impl Plugin for Monitor {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        for (name, description) in [
            ("sign_in", "Sign in using the saved account email and password."),
            ("send_code", "Send one SMS to the account phone."),
            ("verify_code", "Verify the code saved in Settings."),
            ("test_connection", "Refresh read-only monitoring."),
        ] {
            ServiceDef::new("subzero", name).description(description).response(ResponseSupport::Optional).register()?;
        }
        timers::every("poll", Duration::from_secs(cfg.interval()))?;
        let setup = Entity::register(
            EntityDescription::new("sensor", "connection").name("Sub-Zero connection").diagnostic(),
            "needs_setup",
            json!({"error":"Enter your Owner's App email and password in Settings, save, then start sign-in."}),
        )?;
        let tokens: Option<auth::Tokens> = storage::get_json("tokens")?;
        let tokens = tokens.filter(|t| t.binding == cfg.binding());
        if tokens.is_none() {
            storage::delete("tokens")?;
        }
        let pending: Option<auth::Pending> = storage::get_json("pending")?;
        let devices = storage::get_json("devices")?.unwrap_or_default();
        let mut me = Self { cfg, tokens, pending, setup, devices, entities: BTreeMap::new(), retry_at: 0, failures: 0 };
        if let Err(e) = me.publish(&BTreeSet::new(), false) {
            me.failure(e)?;
        }
        me.poll()?;
        me.present()?;
        Ok(me)
    }
    fn on_timer(&mut self, _: &str) -> Result<()> {
        self.poll()?;
        self.present()
    }
    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let cfg: Cfg = config.de()?;
        let changed = cfg.binding() != self.cfg.binding();
        self.cfg = cfg;
        timers::every("poll", Duration::from_secs(self.cfg.interval()))?;
        if changed {
            self.failure(Failure::Setup("The account changed. Start sign-in again."))?;
            self.retry_at = 0;
        }
        self.poll()?;
        self.present()
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        for name in ["sign_in", "send_code", "verify_code", "test_connection"] {
            if call.is("subzero", name) {
                if let Err(e) = self.action(name) {
                    self.failure(e)?;
                    return Err(Error::msg(e.detail()));
                }
                self.poll()?;
                self.present()?;
                return Ok(None);
            }
        }
        Err(call.unsupported())
    }
}
export_plugin!(Monitor);
