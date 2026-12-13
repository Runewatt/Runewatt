//! Documented Integration API POWER_CYCLE; capability comes from device details.
use super::*;
use std::collections::VecDeque;

const MAX_PORTS: usize = 128;
const MAX_BUTTONS: usize = 256;

#[derive(Clone, Deserialize, Serialize)]
struct Port {
    idx: u32,
    poe: Poe,
}

#[derive(Clone, Deserialize, Serialize)]
struct Poe {
    enabled: bool,
    state: String,
}

#[derive(Default, Deserialize, Serialize)]
struct SavedPorts {
    scope: String,
    devices: BTreeMap<String, Vec<Port>>,
}

#[derive(Default)]
pub(super) struct Ports {
    pub buttons: BTreeMap<(String, u32), Entity>,
    saved: SavedPorts,
    pending: VecDeque<String>,
}

impl Unifi {
    fn port_button(&self, device: &Device, port: &Port) -> Result<Entity> {
        Entity::register(
            EntityDescription::new("button", format!("{}:poe:{}:{}", self.saved.scope, device.id, port.idx))
                .name(format!("Power cycle PoE port {}", port.idx))
                .device(&Self::device_info(&self.saved.scope, device))
                .device_class("restart")
                .entity_category("config"),
            "unavailable",
            json!({"port":port.idx,"poe_enabled":port.poe.enabled,"poe_state":port.poe.state}),
        )
    }

    pub(super) fn restore_ports(&mut self) -> Result<()> {
        let Ok(Some(saved)) = storage::get_json::<SavedPorts>("poe-ports") else { return Ok(()) };
        if saved.scope != self.saved.scope || saved.devices.values().map(Vec::len).sum::<usize>() > MAX_BUTTONS {
            return Ok(());
        }
        for (id, ports) in &saved.devices {
            let Some(device) = self.devices.get(id).map(|d| &d.device) else { continue };
            let mut unique = BTreeSet::new();
            if ports.len() > MAX_PORTS || ports.iter().any(|p| !valid_port(p) || !unique.insert(p.idx)) {
                continue;
            }
            for port in ports {
                let entity = self.port_button(device, port)?;
                self.poe.buttons.insert((id.clone(), port.idx), entity);
            }
        }
        self.poe.saved = saved;
        Ok(())
    }

    pub(super) fn remove_ports(&mut self, device: &str) -> Result<()> {
        let keys: Vec<_> = self.poe.buttons.keys().filter(|(d, _)| d == device).cloned().collect();
        for key in keys {
            let entity = self.poe.buttons.get(&key).expect("selected");
            runewatt_plugin_sdk::entity::remove(&entity.id)?;
            self.poe.buttons.remove(&key);
        }
        self.poe.saved.devices.remove(device);
        self.poe.pending.retain(|d| d != device);
        Ok(())
    }

    pub(super) fn clear_ports(&mut self) -> Result<()> {
        let devices: BTreeSet<_> = self.poe.buttons.keys().map(|(d, _)| d.clone()).collect();
        for device in devices {
            self.remove_ports(&device)?;
        }
        self.poe = Ports::default();
        storage::set_json("poe-ports", &self.poe.saved)
    }

    pub(super) fn invalidate_ports(&mut self) -> Result<()> {
        self.poe.pending.clear();
        for button in self.poe.buttons.values_mut() {
            button.unavailable()?;
        }
        Ok(())
    }

    pub(super) fn queue_ports(&mut self) -> Result<()> {
        for (id, entry) in &self.devices {
            if entry.device.supported && entry.device.state == "ONLINE" {
                if !self.poe.pending.contains(id) {
                    self.poe.pending.push_back(id.clone());
                }
            } else {
                self.poe.pending.retain(|d| d != id);
                for ((d, _), button) in &mut self.poe.buttons {
                    if d == id {
                        button.unavailable()?;
                    }
                }
            }
        }
        self.poe.saved.scope = self.saved.scope.clone();
        storage::set_json("poe-ports", &self.poe.saved)
    }

    fn read_ports(&self, id: &str) -> Result<Vec<Port>> {
        let device = &self.devices.get(id).ok_or("UniFi device was removed")?.device;
        if !device.supported || device.state != "ONLINE" || self.status.state() != Some("connected") {
            bail!("The UniFi device is unavailable; refresh the connection first");
        }
        let site = self.site.as_ref().ok_or("Connect to a UniFi site first")?;
        let response = self.send(Request::get(format!(
            "{}{}/sites/{}/devices/{id}",
            self.origin,
            self.base.as_deref().ok_or("Connect first")?,
            site.id
        )))?;
        if response.status != 200 {
            return Err(status_error(response.status));
        }
        let details: Value = response.json().map_err(|_| Error::msg("UniFi returned invalid port details"))?;
        if details["id"].as_str() != Some(id)
            || details["macAddress"].as_str().and_then(|s| mac(s).ok()).as_deref() != Some(device.mac_address.as_str())
            || details["supported"] != true
            || details["state"] != "ONLINE"
        {
            bail!("UniFi device identity or availability changed; refresh the connection first");
        }
        let interfaces = details["interfaces"].as_object().ok_or("UniFi did not report interfaces")?;
        let empty = Vec::new();
        let rows = match interfaces.get("ports") {
            None | Some(Value::Null) => &empty,
            Some(Value::Array(rows)) => rows,
            _ => bail!("UniFi returned an invalid port inventory"),
        };
        if rows.len() > MAX_PORTS {
            bail!("UniFi port inventory exceeds 128 ports per device");
        }
        let mut seen = BTreeSet::new();
        let mut ports = Vec::new();
        for row in rows {
            let idx = row["idx"]
                .as_u64()
                .filter(|n| *n > 0 && *n <= i32::MAX as u64)
                .ok_or("UniFi returned an invalid port index")? as u32;
            if !seen.insert(idx) {
                bail!("UniFi returned duplicate port indices");
            }
            if row.get("poe").is_none_or(Value::is_null) {
                continue;
            }
            let port: Port = serde_json::from_value(row.clone())
                .map_err(|_| Error::msg("UniFi returned invalid PoE capabilities"))?;
            if !valid_port(&port) {
                bail!("UniFi returned unknown PoE capabilities");
            }
            ports.push(port);
        }
        Ok(ports)
    }

    fn apply_ports(&mut self, id: &str, ports: Vec<Port>) -> Result<()> {
        let other = self.poe.buttons.keys().filter(|(d, _)| d != id).count();
        if other + ports.len() > MAX_BUTTONS {
            bail!("UniFi reached the limit of 256 PoE controls");
        }
        let present: BTreeSet<_> = ports.iter().map(|p| p.idx).collect();
        let removed: Vec<_> =
            self.poe.buttons.keys().filter(|(d, p)| d == id && !present.contains(p)).cloned().collect();
        for key in removed {
            runewatt_plugin_sdk::entity::remove(&self.poe.buttons[&key].id)?;
            self.poe.buttons.remove(&key);
        }
        let device = &self.devices.get(id).ok_or("UniFi device was removed")?.device;
        for port in &ports {
            let key = (id.to_owned(), port.idx);
            if !self.poe.buttons.contains_key(&key) {
                let button = self.port_button(device, port)?;
                self.poe.buttons.insert(key.clone(), button);
            }
            self.poe.buttons.get_mut(&key).expect("registered").set(
                if port.poe.enabled && port.poe.state != "UNKNOWN" { "unknown" } else { "unavailable" },
                json!({"port":port.idx,"poe_enabled":port.poe.enabled,"poe_state":port.poe.state}),
            )?;
        }
        self.poe.saved.devices.insert(id.to_owned(), ports);
        storage::set_json("poe-ports", &self.poe.saved)
    }

    fn port_error(&mut self, id: &str, error: &Error) -> Result<()> {
        for ((d, _), button) in &mut self.poe.buttons {
            if d == id {
                button.set("unavailable", json!({"error":error.to_string()}))?;
            }
        }
        Ok(())
    }

    pub(super) fn poll_ports(&mut self) -> Result<()> {
        let Some(id) = self.poe.pending.pop_front() else { return Ok(()) };
        // At most one read per callback; device/presence refresh never waits on
        // every switch's port details and an older API can still track clients.
        let result = self.read_ports(&id).and_then(|ports| self.apply_ports(&id, ports));
        if let Err(ref error) = result {
            self.port_error(&id, error)?;
        }
        result
    }

    pub(super) fn cycle_port(&mut self, id: &str, idx: u32) -> Result<()> {
        // Always revalidate current device identity and PoE state before a
        // mutation. Cached controls and an old ONLINE snapshot aren't evidence.
        let result = (|| {
            let ports = self.read_ports(id)?;
            let eligible = ports.iter().any(|p| p.idx == idx && p.poe.enabled && p.poe.state != "UNKNOWN");
            self.apply_ports(id, ports)?;
            if !eligible {
                bail!("This port no longer has enabled, known PoE capability");
            }
            let site = self.site.as_ref().ok_or("Connect first")?;
            let response = self.send(
                Request::post(format!(
                    "{}{}/sites/{}/devices/{id}/interfaces/ports/{idx}/actions",
                    self.origin,
                    self.base.as_deref().ok_or("Connect first")?,
                    site.id
                ))
                .json(&json!({"action":"POWER_CYCLE"}))?,
            )?;
            if response.status != 200 {
                return Err(status_error(response.status));
            }
            // Acceptance does not prove the attached device restarted. Never
            // retry or replay a power-cycle during polling or recovery.
            Ok(())
        })();
        if let Err(ref error) = result {
            self.port_error(id, error)?;
        }
        result
    }
}

fn valid_port(port: &Port) -> bool {
    port.idx > 0
        && port.idx <= i32::MAX as u32
        && matches!(port.poe.state.as_str(), "UP" | "DOWN" | "LIMITED" | "UNKNOWN")
}
