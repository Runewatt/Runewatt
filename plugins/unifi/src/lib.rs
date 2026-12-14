//! Local UniFi Integration API. Failed/partial snapshots never imply absence.
mod poe;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::{
    lan::Trust,
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const OS_PATH: &str = "/proxy/network/integration/v1";
const SERVER_PATH: &str = "/integration/v1";
const MAX_ITEMS: usize = 1000;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    api_key: String,
    #[serde(default)]
    site: String,
    #[serde(default = "default_mode")]
    controller_type: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
    #[serde(default)]
    tracked_macs: Vec<String>,
}
fn default_mode() -> String {
    "auto".into()
}
fn default_poll() -> u64 {
    30
}

#[derive(Deserialize, Serialize, Clone)]
struct Site {
    id: String,
    name: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Client {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    mac_address: Option<String>,
    #[serde(default)]
    ip_address: Option<String>,
    #[serde(default)]
    uplink_device_id: Option<String>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Device {
    id: String,
    name: String,
    model: String,
    state: String,
    mac_address: String,
    ip_address: String,
    supported: bool,
    #[serde(default)]
    firmware_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    data: Vec<Value>,
    count: usize,
    offset: usize,
    total_count: usize,
}

#[derive(Deserialize, Serialize, Default)]
struct SavedClients {
    scope: String,
    clients: BTreeMap<String, Client>,
    #[serde(default)]
    devices: Vec<Device>,
}

struct DeviceEntities {
    sensor: Entity,
    restart: Option<Entity>,
    device: Device,
}
struct Unifi {
    cfg: Cfg,
    origin: String,
    base: Option<String>,
    site: Option<Site>,
    sites: Vec<Site>,
    status: Entity,
    devices: BTreeMap<String, DeviceEntities>,
    clients: BTreeMap<String, (Entity, Client)>,
    saved: SavedClients,
    poe: poe::Ports,
}

fn mac(s: &str) -> Result<String> {
    let compact: String = s.chars().filter(|c| !matches!(c, ':' | '-')).collect();
    if compact.len() != 12 || !compact.bytes().all(|c| c.is_ascii_hexdigit()) {
        bail!("Expected a six-byte MAC address");
    }
    Ok(compact.as_bytes().chunks(2).map(|p| String::from_utf8_lossy(p).to_lowercase()).collect::<Vec<_>>().join(":"))
}
fn identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
fn status_error(status: u16) -> Error {
    if matches!(status, 401 | 403) {
        return Error::needs_setup(
            "UniFi rejected access. Check the local Network API key and its permissions in settings",
        );
    }
    Error::msg(match status {
        404 => "UniFi API not found. Check the controller type, address and Network version",
        429 => "UniFi rate limited requests. Increase the polling interval",
        300..=399 => "UniFi redirected the request. Enter the controller's direct address; redirects are not followed",
        _ => "UniFi could not complete the request. Check the controller and try again",
    })
}
fn client_key(c: &Client, tracked: &[String]) -> Option<String> {
    let m = c.mac_address.as_deref().and_then(|m| mac(m).ok());
    if !tracked.is_empty() && !m.as_ref().is_some_and(|m| tracked.contains(m)) {
        return None;
    }
    Some(m.unwrap_or_else(|| c.id.clone()))
}

impl Unifi {
    fn send(&self, request: Request) -> Result<runewatt_plugin_sdk::http::Response> {
        request
            .header("X-API-Key", &self.cfg.api_key)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(10))
            .send_lan(Trust::TrustOnFirstUse)
            .map_err(|_| {
                Error::msg("Cannot reach UniFi. Check its address, certificate trust and local-network permission")
            })
    }
    fn list(&self, base: &str, path: &str) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        let mut total = None;
        let mut ids = BTreeSet::new();
        loop {
            let response = self.send(
                Request::get(format!("{}{base}{path}", self.origin))
                    .query("offset", rows.len().to_string())
                    .query("limit", "200"),
            )?;
            if response.status != 200 {
                return Err(status_error(response.status));
            }
            let page: Page = response.json().map_err(|_| Error::msg("UniFi returned an invalid list response"))?;
            if page.offset != rows.len()
                || page.count != page.data.len()
                || page.total_count > MAX_ITEMS
                || total.is_some_and(|n| n != page.total_count)
                || rows.len() + page.count > page.total_count
                || (page.count == 0 && rows.len() < page.total_count)
            {
                bail!(
                    "UniFi returned an incomplete or changing list (maximum 1000 entries); no presence changes applied"
                );
            }
            total = Some(page.total_count);
            for row in page.data {
                let id = row
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| identifier(s))
                    .ok_or("UniFi returned an invalid resource ID")?;
                if !ids.insert(id.to_owned()) {
                    bail!("UniFi returned duplicate list entries; no presence changes applied");
                }
                rows.push(row);
            }
            if rows.len() == page.total_count {
                return Ok(rows);
            }
        }
    }
    fn discover_sites(&mut self) -> Result<()> {
        if self.base.is_none() {
            let candidates: &[&str] = match self.cfg.controller_type.as_str() {
                "auto" => &[OS_PATH, SERVER_PATH],
                "unifi_os" => &[OS_PATH],
                "network_server" => &[SERVER_PATH],
                _ => bail!("Choose Auto, UniFi OS or Network Server"),
            };
            for base in candidates {
                // Fall back only for a missing route, never rejected credentials.
                let r = self.send(Request::get(format!("{}{base}/sites", self.origin)).query("limit", "1"))?;
                if r.status == 404 && self.cfg.controller_type == "auto" {
                    continue;
                }
                if r.status != 200 {
                    return Err(status_error(r.status));
                }
                self.base = Some((*base).to_owned());
                break;
            }
        }
        let base = self.base.as_deref().ok_or_else(|| status_error(404))?;
        self.sites = self
            .list(base, "/sites")?
            .into_iter()
            .map(|s| serde_json::from_value(s).map_err(|_| Error::msg("UniFi returned invalid site details")))
            .collect::<Result<_>>()?;
        Ok(())
    }
    fn select_site(&mut self) -> Result<()> {
        self.discover_sites()?;
        let matches: Vec<_> = self
            .sites
            .iter()
            .filter(|s| self.cfg.site.is_empty() || s.id == self.cfg.site || s.name == self.cfg.site)
            .cloned()
            .collect();
        self.site = Some(match matches.as_slice() {
            [site] => site.clone(),
            [] => bail!(
                "No matching UniFi site. Check Site in settings; available sites are shown on the connection sensor"
            ),
            _ => bail!("Choose a UniFi site in settings. Available names and IDs are shown on the connection sensor"),
        });
        Ok(())
    }
    fn scope(&self) -> String {
        format!("{}:{}", self.origin, self.site.as_ref().expect("site selected").id)
    }
    fn client_entity(&self, key: &str, c: &Client) -> Result<Entity> {
        Self::scoped_client_entity(&self.scope(), key, c)
    }
    fn scoped_client_entity(scope: &str, key: &str, c: &Client) -> Result<Entity> {
        let unique = format!("{scope}:client:{key}");
        let mut info = DeviceInfo::new(&unique, &c.name);
        if let Some(m) = c.mac_address.as_deref().and_then(|m| mac(m).ok()) {
            info = info.mac(m);
        }
        Entity::register(
            EntityDescription::new("device_tracker", unique).name(&c.name).device(&info),
            "unknown",
            Self::client_attrs(c),
        )
    }
    fn client_attrs(c: &Client) -> Value {
        json!({"source_type":"router", "mac":c.mac_address, "ip":c.ip_address,
            "client_id":c.id,"connection_type":c.kind,"uplink_device_id":c.uplink_device_id})
    }
    fn device_info(scope: &str, d: &Device) -> DeviceInfo {
        let info = DeviceInfo::new(format!("{scope}:device:{}", d.id), &d.name)
            .manufacturer("Ubiquiti")
            .model(&d.model)
            .mac(&d.mac_address);
        if let Some(v) = &d.firmware_version { info.sw_version(v) } else { info }
    }
    // Reattach the prior inventory before fetching. The registry outlives the plugin;
    // its resources must be owned again before they can be removed after reconciliation.
    fn restore_inventory(&mut self) -> Result<()> {
        if self.saved.scope.is_empty() {
            return Ok(());
        }
        for (key, client) in &self.saved.clients {
            let mut entity = Self::scoped_client_entity(&self.saved.scope, key, client)?;
            entity.unavailable()?;
            self.clients.insert(key.clone(), (entity, client.clone()));
        }
        for device in &self.saved.devices {
            let info = Self::device_info(&self.saved.scope, device);
            let sensor = Entity::register(
                EntityDescription::new("sensor", format!("{}:device:{}", self.saved.scope, device.id))
                    .name("Status")
                    .device(&info)
                    .diagnostic(),
                "unavailable",
                json!({}),
            )?;
            let restart = if device.supported {
                Some(Entity::register(
                    EntityDescription::new("button", format!("{}:restart:{}", self.saved.scope, device.id))
                        .name("Restart")
                        .device(&info)
                        .device_class("restart")
                        .entity_category("config"),
                    "unavailable",
                    json!({}),
                )?)
            } else {
                None
            };
            self.devices.insert(device.id.clone(), DeviceEntities { sensor, restart, device: device.clone() });
        }
        Ok(())
    }
    fn sync(&mut self) -> Result<Value> {
        if self.site.is_none() {
            self.select_site()?;
        }
        let site = self.site.as_ref().expect("site selected").clone();
        let base = self.base.as_deref().expect("route selected");
        let mut devices: Vec<Device> = self
            .list(base, &format!("/sites/{}/devices", site.id))?
            .into_iter()
            .map(|v| serde_json::from_value(v).map_err(|_| Error::msg("UniFi returned invalid device details")))
            .collect::<Result<_>>()?;
        let clients: Vec<Client> = self
            .list(base, &format!("/sites/{}/clients", site.id))?
            .into_iter()
            .map(|v| serde_json::from_value(v).map_err(|_| Error::msg("UniFi returned invalid client details")))
            .collect::<Result<_>>()?;
        // Validate everything before publishing any presence or removal changes.
        for d in &mut devices {
            d.mac_address = mac(&d.mac_address)?;
        }
        let mut connected = BTreeMap::new();
        for mut c in clients {
            if let Some(m) = &c.mac_address {
                c.mac_address = Some(mac(m)?);
            }
            if let Some(key) = client_key(&c, &self.cfg.tracked_macs)
                && connected.insert(key, c).is_some()
            {
                bail!("UniFi returned duplicate client MACs; no presence changes applied");
            }
        }
        let scope = self.scope();
        if self.saved.scope != scope {
            self.clear_ports()?;
            for (entity, _) in self.clients.values() {
                runewatt_plugin_sdk::entity::remove(&entity.id)?;
            }
            for entries in self.devices.values() {
                runewatt_plugin_sdk::entity::remove(&entries.sensor.id)?;
                if let Some(button) = &entries.restart {
                    runewatt_plugin_sdk::entity::remove(&button.id)?;
                }
            }
            self.clients.clear();
            self.devices.clear();
            self.saved = SavedClients { scope: scope.clone(), ..Default::default() };
        }
        self.saved.clients.retain(|_, c| client_key(c, &self.cfg.tracked_macs).is_some());
        let mut known = self.saved.clients.clone();
        known.extend(connected.clone());
        if known.len() > MAX_ITEMS {
            bail!("UniFi client history reached 1000 entries. Set Tracked MAC addresses to limit presence tracking");
        }
        let excluded: Vec<_> = self.clients.keys().filter(|key| !known.contains_key(*key)).cloned().collect();
        for key in excluded {
            if let Some((entity, _)) = self.clients.remove(&key) {
                runewatt_plugin_sdk::entity::remove(&entity.id)?;
            }
        }
        for (key, c) in &known {
            if !self.clients.contains_key(key) {
                let e = self.client_entity(key, c)?;
                self.clients.insert(key.clone(), (e, c.clone()));
            }
        }
        for (key, (entity, c)) in &mut self.clients {
            if let Some(current) = connected.get(key) {
                *c = current.clone();
            }
            entity.set(if connected.contains_key(key) { "home" } else { "not_home" }, Self::client_attrs(c))?;
        }
        let present: BTreeSet<_> = devices.iter().map(|d| d.id.clone()).collect();
        let removed: Vec<_> = self.devices.keys().filter(|id| !present.contains(*id)).cloned().collect();
        for id in removed {
            self.remove_ports(&id)?;
            if let Some(old) = self.devices.remove(&id) {
                runewatt_plugin_sdk::entity::remove(&old.sensor.id)?;
                if let Some(button) = old.restart {
                    runewatt_plugin_sdk::entity::remove(&button.id)?;
                }
            }
        }
        for d in devices {
            let info = Self::device_info(&scope, &d);
            let attrs = json!({"device_id":d.id,"ip_address":d.ip_address,"mac_address":d.mac_address,
                "model":d.model,"firmware_version":d.firmware_version,"site_id":site.id});
            let state = d.state.to_lowercase();
            if !self.devices.contains_key(&d.id) {
                let sensor = Entity::register(
                    EntityDescription::new("sensor", format!("{scope}:device:{}", d.id))
                        .name("Status")
                        .device(&info)
                        .diagnostic(),
                    &state,
                    attrs.clone(),
                )?;
                self.devices.insert(d.id.clone(), DeviceEntities { sensor, restart: None, device: d.clone() });
            }
            let entries = self.devices.get_mut(&d.id).expect("registered");
            entries.sensor.set(&state, attrs)?;
            if d.supported && entries.restart.is_none() {
                entries.restart = Some(Entity::register(
                    EntityDescription::new("button", format!("{scope}:restart:{}", d.id))
                        .name("Restart")
                        .device(&info)
                        .device_class("restart")
                        .entity_category("config"),
                    "unknown",
                    json!({}),
                )?);
            } else if !d.supported
                && let Some(button) = entries.restart.take()
            {
                runewatt_plugin_sdk::entity::remove(&button.id)?;
            }
            if let Some(button) = &mut entries.restart {
                button.set(if d.state == "ONLINE" { "unknown" } else { "unavailable" }, json!({}))?;
            }
            entries.device = d;
        }
        self.queue_ports()?;
        self.saved.clients = known;
        self.saved.devices = self.devices.values().map(|e| e.device.clone()).collect();
        storage::set_json("known-clients", &self.saved)?;
        let mut keep = vec![self.status.id.clone()];
        keep.extend(self.clients.values().map(|(e, _)| e.id.clone()));
        for entries in self.devices.values() {
            keep.push(entries.sensor.id.clone());
            if let Some(button) = &entries.restart {
                keep.push(button.id.clone());
            }
        }
        keep.extend(self.poe.buttons.values().map(|e| e.id.clone()));
        runewatt_plugin_sdk::inventory::reconcile(&keep)?;
        let result = json!({"site":site,"controller_type":if self.base.as_deref() == Some(OS_PATH) {"unifi_os"} else {"network_server"},"devices":self.devices.len(),"connected_clients":connected.len()});
        self.status.set("connected", result.clone())?;
        Ok(result)
    }
    fn refresh(&mut self) -> Result<Value> {
        match self.sync() {
            Ok(value) => Ok(value),
            Err(e) => {
                self.invalidate_ports()?;
                for (ent, _) in self.clients.values_mut() {
                    ent.unavailable()?;
                }
                for entries in self.devices.values_mut() {
                    entries.sensor.unavailable()?;
                    if let Some(button) = &mut entries.restart {
                        button.unavailable()?;
                    }
                }
                let (state, error) = match e.setup_reason() {
                    Some(why) => ("needs_setup", why.to_string()),
                    None => ("unavailable", e.to_string()),
                };
                self.status.set(state, json!({"error":error,"sites":self.sites}))?;
                Err(e)
            }
        }
    }
}

impl Plugin for Unifi {
    fn init(config: Config) -> Result<Self> {
        let mut cfg: Cfg = config.de()?;
        cfg.host = cfg.host.trim().to_lowercase();
        if cfg.host.is_empty() || cfg.host.chars().any(|c| c.is_whitespace() || "/\\?#@".contains(c) || c.is_control())
        {
            bail!("Enter the controller hostname or IP, with an optional port, without a URL path");
        }
        let url = url::Url::parse(&format!("https://{}/", cfg.host))
            .map_err(|_| Error::invalid("Enter a valid controller address"))?;
        if url.host_str().is_none() {
            bail!("Enter a valid controller address");
        }
        if cfg.api_key.is_empty() {
            return Err(Error::needs_setup("Enter the local Network API key from UniFi Network > Integrations"));
        }
        if cfg.api_key.len() > 8192 || cfg.api_key.bytes().any(|b| !b.is_ascii_graphic()) {
            bail!("Enter the local Network API key from UniFi Network > Integrations");
        }
        if !matches!(cfg.controller_type.as_str(), "auto" | "unifi_os" | "network_server") {
            bail!("Choose a supported controller type");
        }
        if !(10..=3600).contains(&cfg.poll_seconds) {
            bail!("Polling interval must be between 10 and 3600 seconds");
        }
        cfg.site = cfg.site.trim().to_owned();
        cfg.tracked_macs = cfg.tracked_macs.iter().map(|s| mac(s)).collect::<Result<_>>()?;
        ServiceDef::new("unifi_network", "test_connection")
            .name("Test connection")
            .description("Check authentication and refresh devices and presence. Does not restart devices.")
            .response(ResponseSupport::Optional)
            .register()?;
        ServiceDef::new("unifi_network", "list_sites")
            .name("List sites")
            .description("Return accessible site names and IDs for the Site setting.")
            .response(ResponseSupport::Optional)
            .register()?;
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("UniFi connection").diagnostic(),
            "connecting",
            json!({}),
        )?;
        let saved = storage::get_json::<SavedClients>("known-clients")?.unwrap_or_default();
        let mut me = Self {
            cfg,
            origin: url.origin().ascii_serialization(),
            base: None,
            site: None,
            sites: vec![],
            status,
            devices: BTreeMap::new(),
            clients: BTreeMap::new(),
            saved,
            poe: poe::Ports::default(),
        };
        me.restore_inventory()?;
        me.restore_ports()?;
        if let Err(e) = me.refresh() {
            warn!("{e}");
        }
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds))?;
        timers::every("ports", Duration::from_secs(1))?;
        Ok(me)
    }
    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "ports" { self.poll_ports() } else { self.refresh().map(|_| ()) }
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("unifi_network", "list_sites") {
            self.discover_sites()?;
            return Ok(Some(json!({"sites":self.sites})));
        }
        if call.is("unifi_network", "test_connection") {
            return self.refresh().map(Some);
        }
        if !call.is("button", "press") {
            return Err(call.unsupported());
        }
        if call.entity_ids.len() != 1 {
            bail!("Select one UniFi action button");
        }
        if let Some((device, port)) =
            self.poe.buttons.iter().find_map(|(key, e)| (e.id == call.entity_ids[0]).then(|| key.clone()))
        {
            return self.cycle_port(&device, port).map(|_| None);
        }
        let entry = self
            .devices
            .values()
            .find(|e| e.restart.as_ref().is_some_and(|b| b.id == call.entity_ids[0]))
            .ok_or("Select a UniFi restart button belonging to this controller")?;
        if entry.device.state != "ONLINE" || entry.restart.as_ref().is_some_and(|b| b.state() == Some("unavailable")) {
            bail!("The UniFi device is unavailable; refresh the connection before restarting");
        }
        let site = self.site.as_ref().ok_or("Choose a site first")?;
        let response = self.send(
            Request::post(format!(
                "{}{}/sites/{}/devices/{}/actions",
                self.origin,
                self.base.as_deref().ok_or("Connect first")?,
                site.id,
                entry.device.id
            ))
            .json(&json!({"action":"RESTART"}))?,
        )?;
        if response.status != 200 {
            return Err(status_error(response.status));
        }
        // Acknowledgment is not proof of restart completion. Never retry a mutation.
        Ok(None)
    }
}
export_plugin!(Unifi);
