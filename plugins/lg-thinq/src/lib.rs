//! Read-only official ThinQ Connect laundry monitoring.
mod country;
mod protocol;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use protocol::Device;
use runewatt_plugin_sdk::{prelude::*, services::ServiceDef};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

// Public application identifier from LG Electronics Inc.'s Apache-2.0 SDK
// (Copyright 2024 LG Electronics Inc.), not a user credential.
// See pkg/licenses/LG-THINQ-NOTICE.txt for source and license attribution.
const API_KEY: &str = "v6GFvkweNo7DK7yD3ylIZ9w52aKBU0eJ7wLXkSR3";
#[derive(Default, Deserialize)]
#[serde(default)]
struct Cfg {
    token: String,
    country: String,
    device_ids: Vec<String>,
    poll_seconds: u64,
}
impl Cfg {
    fn binding(&self) -> String {
        format!("{:x}", Sha256::digest(json!([self.token, self.country]).to_string().as_bytes()))
    }
    fn interval(&self) -> u64 {
        self.poll_seconds.clamp(60, 3600) * 1000
    }
    fn validate(&self) -> Result<&'static str> {
        if self.token.is_empty()
            || self.token.len() > 4096
            || self.token.chars().any(char::is_whitespace)
            || self.token.chars().any(char::is_control)
        {
            bail!(
                "Create a personal access token at connect-pat.lgthinq.com with device-list and device-status read permissions, then save it in Settings."
            );
        }
        if self.device_ids.len() > 24 || self.device_ids.iter().any(|id| !protocol::valid_id(id)) {
            bail!("Choose up to 24 valid device IDs from the connected laundry list.");
        }
        country::host(&self.country)
            .ok_or_else(|| Error::msg("Choose the two-letter country code used by your LG ThinQ account."))
    }
    fn selected(&self, id: &str) -> bool {
        self.device_ids.is_empty() || self.device_ids.iter().any(|v| v == id)
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    binding: String,
    client_id: String,
    devices: Vec<Device>,
    retry_at: u64,
    blocked: bool,
    reason: String,
}
enum Task {
    Profile(String),
    State(String),
}
struct Monitor {
    cfg: Cfg,
    saved: Saved,
    connection: Entity,
    entities: BTreeMap<String, Entity>,
    queue: VecDeque<Task>,
    next_inventory: u64,
    next_sweep: u64,
    failures: u32,
}
fn random() -> Result<[u8; 16]> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::msg("Could not create a secure ThinQ client identifier."))?;
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    Ok(bytes)
}
fn client_id() -> Result<String> {
    let s = random()?.iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok(format!("thinq-open-{}-{}-{}-{}-{}", &s[..8], &s[8..12], &s[12..16], &s[16..20], &s[20..]))
}
impl Monitor {
    fn save(&self) -> Result<()> {
        storage::set_json("monitor", &self.saved)
    }
    fn status(&mut self, state: &str, reason: &str) -> Result<()> {
        let missing = self.cfg.device_ids.iter().any(|id| !self.saved.devices.iter().any(|d| &d.id == id));
        let (state, reason) = if state == "connected" && missing {
            ("needs_setup", "A selected laundry device was not returned. Check Device IDs and your ThinQ account.")
        } else {
            (state, reason)
        };
        let devices: Vec<_> = self
            .saved
            .devices
            .iter()
            .map(|d| json!({"id":d.id,"name":d.alias,"model":d.model,"selected":self.cfg.selected(&d.id)}))
            .collect();
        self.connection
            .set(state, json!({"error":reason,"devices":devices,"updates":"polling","retry_at":self.saved.retry_at}))?;
        Ok(())
    }
    fn unavailable(&mut self, id: Option<&str>) -> Result<()> {
        for (key, entity) in &mut self.entities {
            if id.is_none_or(|id| key.starts_with(&format!("{id}/"))) {
                entity.unavailable()?;
            }
        }
        Ok(())
    }
    fn block(&mut self, reason: &str) -> Result<()> {
        self.saved.blocked = true;
        self.saved.reason = reason.into();
        self.queue.clear();
        self.saved.retry_at = timers::now_ms().saturating_add(60_000);
        self.unavailable(None)?;
        self.save()?;
        self.status("needs_setup", reason)
    }
    fn request(&mut self, path: &str) -> Result<Value> {
        let host = self.cfg.validate()?;
        let response = Request::get(format!("https://{host}/{path}"))
            .bearer(&self.cfg.token)
            .header("x-country", &self.cfg.country)
            .header("x-message-id", URL_SAFE_NO_PAD.encode(random()?))
            .header("x-client-id", &self.saved.client_id)
            .header("x-api-key", API_KEY)
            .header("x-service-phase", "OP")
            .header("User-Agent", "Runewatt-ThinQ/0.1")
            .timeout(Duration::from_secs(10))
            .send();
        let response = match response {
            Ok(response) => response,
            Err(e) if e.is_denied() => {
                self.block("Allow the ThinQ network permission, then test the connection.")?;
                bail!("Allow the ThinQ network permission, then test the connection.");
            }
            Err(_) => bail!("Cannot reach LG ThinQ. Monitoring will retry automatically."),
        };
        // Error gateways may return empty/plain-text bodies. HTTP auth and retry
        // signals must still take effect before successful-response JSON validation.
        let payload: Option<Value> = (response.body.len() <= 1_048_576).then(|| response.json().ok()).flatten();
        let code = payload.as_ref().and_then(|p| p.pointer("/error/code")).and_then(Value::as_str).unwrap_or("");
        if response.status == 429 || code == "1306" {
            let wait =
                response.header("Retry-After").and_then(|s| s.parse::<u64>().ok()).unwrap_or(900).clamp(60, 86400);
            self.saved.retry_at = timers::now_ms().saturating_add(wait * 1000);
            self.save()?;
            bail!("ThinQ rate limit reached. Monitoring will resume after the retry delay.");
        }
        let reason = match code {
            "1103" | "1218" | "1302" => Some(
                "Your ThinQ token expired or was revoked. Create a new personal access token and save it in Settings.",
            ),
            "1307" | "1310" => {
                Some("LG rejected the account country. Match Country to the country in your ThinQ account.")
            }
            "1304" => Some("Accept the ThinQ Connect terms on LG's token website, then test the connection."),
            "1305" | "1309" => Some(
                "Your ThinQ token needs permission to view devices and device statuses. Update it on LG's token website, then test again.",
            ),
            _ if matches!(response.status, 401 | 403) => {
                Some("LG rejected your token or its permissions. Check the token and account country in Settings.")
            }
            _ => None,
        };
        if let Some(reason) = reason {
            self.block(reason)?;
            bail!("{reason}");
        }
        if !response.ok() || payload.as_ref().is_some_and(|p| p.get("error").is_some_and(|e| !e.is_null())) {
            if code == "1222" {
                bail!("This appliance is offline in LG ThinQ.");
            }
            bail!("ThinQ could not read this resource. Monitoring will retry automatically.");
        }
        let payload = payload.ok_or_else(|| Error::msg("ThinQ returned an unreadable or oversized response."))?;
        payload.get("response").cloned().ok_or_else(|| Error::msg("ThinQ returned no response data."))
    }
    fn publish(&mut self, device: &Device, state: Option<&Value>) -> Result<()> {
        let Some(profile) = &device.profile else {
            return Ok(());
        };
        let parts = protocol::parts(device, profile, state.unwrap_or(&Value::Null))?;
        let mut observed = BTreeSet::new();
        for part in parts {
            // Object profiles use "main", while location arrays report "MAIN".
            // Match the registered identity for both the cache and stale-field cleanup.
            let location = part.key.to_ascii_lowercase();
            let info = DeviceInfo::new(format!("lg_thinq:{}", device.id), &device.alias)
                .manufacturer("LG")
                .model(&device.model);
            for reading in protocol::readings(&part) {
                let key = format!("{}/{}/{}", device.id, location, reading.key);
                let unique = format!(
                    "{}_{}_{}",
                    device.id.bytes().map(|b| format!("{b:02x}")).collect::<String>(),
                    location,
                    reading.key
                );
                if !self.entities.contains_key(&key) {
                    let name =
                        if part.key == "main" { reading.name.into() } else { format!("{} {}", part.key, reading.name) };
                    let mut desc = EntityDescription::new("sensor", unique).name(name).device(&info);
                    if reading.minutes {
                        desc = desc.device_class("duration").unit("min");
                    } else if !reading.options.is_empty() {
                        desc = desc.device_class("enum");
                    }
                    self.entities.insert(key.clone(), Entity::register(desc, "unavailable", json!({}))?);
                }
                let entity = self.entities.get_mut(&key).unwrap();
                if state.is_some() {
                    entity.set(
                        reading.value.as_deref().unwrap_or("unknown"),
                        json!({"device_id":device.id,"location":part.key,
                        "options":reading.options,"source":"LG ThinQ","observed_at":timers::now_ms()}),
                    )?;
                }
                observed.insert(key);
            }
        }
        for (key, entity) in &mut self.entities {
            if key.starts_with(&format!("{}/", device.id)) && !observed.contains(key) {
                entity.unavailable()?;
            }
        }
        Ok(())
    }
    fn inventory(&mut self) -> Result<()> {
        let value = self.request("devices")?;
        let mut devices = protocol::inventory(&value)?;
        for device in &mut devices {
            device.profile = self
                .saved
                .devices
                .iter()
                .find(|old| old.id == device.id && old.model == device.model && old.kind == device.kind)
                .and_then(|old| old.profile.clone());
        }
        self.queue.clear();
        let absent: Vec<_> = self
            .saved
            .devices
            .iter()
            .filter(|d| !devices.iter().any(|n| n.id == d.id) || !self.cfg.selected(&d.id))
            .map(|d| d.id.clone())
            .collect();
        for id in absent {
            self.unavailable(Some(&id))?;
        }
        self.saved.devices = devices;
        for device in &self.saved.devices {
            if self.cfg.selected(&device.id) {
                self.queue.push_back(Task::Profile(device.id.clone()));
            }
        }
        self.next_inventory = timers::now_ms().saturating_add(900_000);
        self.next_sweep = timers::now_ms().saturating_add(self.cfg.interval());
        self.save()?;
        let missing = self.cfg.device_ids.iter().any(|id| !self.saved.devices.iter().any(|d| &d.id == id));
        self.status(
            if missing { "needs_setup" } else { "connected" },
            if missing {
                "A selected laundry device was not returned. Check Device IDs and your ThinQ account."
            } else if self.saved.devices.is_empty() {
                "No supported laundry devices were returned. Add them to the ThinQ app using the same account."
            } else {
                "Reading laundry devices. Leave Device IDs empty for all, or select IDs from the list in Settings."
            },
        )
    }
    fn step(&mut self) -> Result<()> {
        if let Err(error) = self.cfg.validate() {
            self.unavailable(None)?;
            return self.status("needs_setup", &error.to_string());
        }
        if self.saved.blocked || timers::now_ms() < self.saved.retry_at {
            return Ok(());
        }
        let now = timers::now_ms();
        let mut device_id = None;
        let result = if now >= self.next_inventory {
            self.inventory()
        } else {
            if self.queue.is_empty() && now >= self.next_sweep {
                for d in &self.saved.devices {
                    if self.cfg.selected(&d.id) {
                        self.queue.push_back(if d.profile.is_some() {
                            Task::State(d.id.clone())
                        } else {
                            Task::Profile(d.id.clone())
                        });
                    }
                }
                self.next_sweep = now.saturating_add(self.cfg.interval());
            }
            let Some(task) = self.queue.pop_front() else {
                return Ok(());
            };
            let (id, profile) = match task {
                Task::Profile(id) => (id, true),
                Task::State(id) => (id, false),
            };
            device_id = Some(id.clone());
            let result = self.request(&format!("devices/{id}/{}", if profile { "profile" } else { "state" }));
            match result {
                Ok(value) => {
                    let index = self.saved.devices.iter().position(|d| d.id == id).unwrap();
                    let mut device = self.saved.devices[index].clone();
                    if profile {
                        // Validate before replacing the known model profile.
                        // 24 cached profiles plus identity metadata fit within the 1 MiB storage quota.
                        if value.to_string().len() > 16_384 {
                            Err(Error::msg("ThinQ profile exceeded the size limit."))
                        } else {
                            match protocol::parts(&device, &value, &Value::Null) {
                                Ok(_) => {
                                    device.profile = Some(value);
                                    self.publish(&device, None)?;
                                    self.saved.devices[index] = device;
                                    self.save()?;
                                    self.queue.push_front(Task::State(id));
                                    Ok(())
                                }
                                Err(e) => Err(e),
                            }
                        }
                    } else if !value.is_object() && !value.is_array() {
                        Err(Error::msg("ThinQ returned invalid laundry state."))
                    } else {
                        self.publish(&device, Some(&value))
                    }
                }
                Err(e) => Err(e),
            }
        };
        match result {
            Ok(()) => {
                self.failures = 0;
                self.saved.retry_at = 0;
                self.save()?;
                if device_id.is_some() {
                    self.status("connected", "")?;
                }
            }
            Err(e) => {
                if self.saved.blocked {
                    return Ok(());
                }
                if device_id.is_some() && e.to_string() == "This appliance is offline in LG ThinQ." {
                    self.unavailable(device_id.as_deref())?;
                    self.status(
                        "connected",
                        "An appliance is offline in LG ThinQ; its readings will resume when it reconnects.",
                    )?;
                    return Ok(());
                }
                self.unavailable(None)?;
                self.failures = self.failures.saturating_add(1);
                self.saved.retry_at =
                    self.saved.retry_at.max(now.saturating_add((30_000u64 << self.failures.min(6)).min(1_800_000)));
                if device_id.is_none() {
                    self.next_inventory = 0;
                }
                self.save()?;
                self.status("unavailable", &e.to_string())?;
            }
        }
        Ok(())
    }
}
impl Plugin for Monitor {
    fn init(config: Config) -> Result<Self> {
        let mut cfg: Cfg = config.de()?;
        cfg.country = cfg.country.trim().to_ascii_uppercase();
        let stored: Option<Saved> = storage::get_json("monitor")?;
        let mut saved = stored.filter(|s| s.binding == cfg.binding()).unwrap_or_default();
        if saved.client_id.is_empty() {
            saved.client_id = client_id()?;
        }
        saved.binding = cfg.binding();
        let connection = Entity::register(
            EntityDescription::new("sensor", "connection").name("LG ThinQ connection").diagnostic(),
            "needs_setup",
            json!({}),
        )?;
        ServiceDef::new("lg_thinq", "test_connection")
            .description("Test your token and refresh the laundry device list.")
            .register()?;
        timers::every("poll", Duration::from_secs(1))?;
        let mut me = Self {
            cfg,
            saved,
            connection,
            entities: BTreeMap::new(),
            queue: VecDeque::new(),
            next_inventory: 0,
            next_sweep: 0,
            failures: 0,
        };
        for d in me.saved.devices.clone() {
            if me.cfg.selected(&d.id) {
                me.publish(&d, None)?;
            }
        }
        me.save()?;
        if me.saved.blocked {
            me.status("needs_setup", &me.saved.reason.clone())?;
        } else if timers::now_ms() < me.saved.retry_at {
            me.status("unavailable", "Waiting for ThinQ's retry delay.")?;
        }
        me.step()?;
        Ok(me)
    }
    fn on_timer(&mut self, _: &str) -> Result<()> {
        self.step()
    }
    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let mut cfg: Cfg = config.de()?;
        cfg.country = cfg.country.trim().to_ascii_uppercase();
        self.unavailable(None)?;
        if cfg.binding() != self.cfg.binding() {
            self.saved = Saved { binding: cfg.binding(), client_id: client_id()?, ..Default::default() };
        }
        self.cfg = cfg;
        self.queue.clear();
        self.next_inventory = 0;
        self.next_sweep = 0;
        self.failures = 0;
        self.save()?;
        self.step()
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if !call.is("lg_thinq", "test_connection") {
            return Err(call.unsupported());
        }
        self.cfg.validate()?;
        if timers::now_ms() < self.saved.retry_at {
            bail!("ThinQ is waiting before retrying. Please wait for the retry delay.");
        }
        self.saved.blocked = false;
        self.saved.reason.clear();
        self.next_inventory = 0;
        self.queue.clear();
        self.save()?;
        self.step()?;
        Ok(None)
    }
}
export_plugin!(Monitor);
