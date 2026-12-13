//! Complete bounded inventories and explicit named device selection.
use super::*;
impl St {
    pub(super) fn discover(&mut self) -> Result<()> {
        // Collect a complete bounded inventory before registering anything. Failed or
        // cyclic pages must not partially replace an otherwise working inventory.
        let mut next = Some("/devices".to_string());
        let mut visited = BTreeSet::new();
        let mut inventory = vec![];
        let mut inventory_bytes = 0usize;
        while let Some(path) = next.take() {
            if !(path == "/devices"
                || path.starts_with("/devices?")
                || path.starts_with("https://api.smartthings.com/v1/devices?"))
            {
                bail!("SmartThings returned an invalid API page URL");
            }
            if !visited.insert(path.clone()) || visited.len() > 32 {
                bail!("SmartThings device pages are repeated or exceed the limit");
            }
            let page = self.api("GET", &path, None)?;
            let items = page["items"].as_array().ok_or("SmartThings device inventory is invalid")?;
            inventory_bytes = inventory_bytes.saturating_add(page["items"].to_string().len());
            if inventory_bytes > 2_097_152 {
                bail!("SmartThings complete inventory exceeds the supported size");
            }
            inventory.extend(items.iter().cloned());
            if inventory.len() > 1024 {
                bail!("SmartThings device inventory exceeds the limit");
            }
            next = match page.pointer("/_links/next").filter(|v| !v.is_null()) {
                None => None,
                Some(link) => Some(
                    link["href"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 2048)
                        .ok_or("SmartThings returned an invalid pagination link")?
                        .to_owned(),
                ),
            };
        }
        // Validate the whole snapshot before changing entities or pruning old IDs.
        let mut identities = BTreeSet::new();
        let mut entity_keys = BTreeSet::from([("sensor", "connection".to_owned())]);
        for d in &inventory {
            let Some(id) = d["deviceId"].as_str().filter(|v| valid_id(v)) else {
                bail!("SmartThings returned an invalid device identifier");
            };
            if !identities.insert(id) || self.public_text(id, 128) != id {
                bail!("SmartThings returned ambiguous device identifiers");
            }
            let components = d["components"]
                .as_array()
                .filter(|c| !c.is_empty() && c.len() <= 64)
                .ok_or("SmartThings returned invalid device components")?;
            let mut component_ids = BTreeSet::new();
            for component in components {
                let id = component["id"]
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
                    .ok_or("SmartThings returned an invalid component identifier")?;
                if !component_ids.insert(id) || self.public_text(id, 128) != id {
                    bail!("SmartThings returned ambiguous component identifiers");
                }
                let caps = component["capabilities"]
                    .as_array()
                    .filter(|c| c.len() <= 128)
                    .ok_or("SmartThings returned invalid component capabilities")?;
                let mut names = BTreeSet::new();
                for cap in caps {
                    let name = cap["id"]
                        .as_str()
                        .filter(|v| {
                            valid_id(v)
                                || (!v.is_empty()
                                    && v.len() <= 128
                                    && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
                        })
                        .ok_or("SmartThings returned an invalid capability identifier")?;
                    if !names.insert(name) {
                        bail!("SmartThings returned duplicate capabilities");
                    }
                }
                let caps = capabilities(component);
                if let Some((kind, domain, ..)) = classify(
                    &caps,
                    if id == "main" { d.pointer("/ocf/deviceType").and_then(Value::as_str) } else { None },
                ) && (id == "main" || matches!(kind, Kind::Appliance(_)))
                {
                    let key = component_key(d["deviceId"].as_str().unwrap(), id);
                    if !entity_keys.insert((domain, key.clone())) {
                        bail!("SmartThings returned colliding entity identifiers");
                    }
                    for (cap, attr) in [
                        ("battery", "battery"),
                        ("powerMeter", "power"),
                        ("energyMeter", "energy"),
                        ("relativeHumidityMeasurement", "humidity"),
                    ] {
                        if has(&caps, cap) {
                            let extra =
                                if id == "main" { format!("{key}-{attr}") } else { format!("{key}:attribute:{attr}") };
                            if !entity_keys.insert(("sensor", extra)) {
                                bail!("SmartThings returned colliding entity identifiers");
                            }
                        }
                    }
                }
            }
        }
        let supported: BTreeSet<_> = inventory
            .iter()
            .filter(|d| {
                d["components"].as_array().unwrap().iter().any(|c| {
                    let caps = capabilities(c);
                    classify(
                        &caps,
                        if c["id"] == "main" { d.pointer("/ocf/deviceType").and_then(Value::as_str) } else { None },
                    )
                    .is_some_and(|(kind, ..)| c["id"] == "main" || matches!(kind, Kind::Appliance(_)))
                })
            })
            .map(|d| d["deviceId"].as_str().unwrap().to_owned())
            .collect();
        let mut choices = vec![];
        let mut bytes = 2;
        for d in inventory.iter().filter(|d| supported.contains(d["deviceId"].as_str().unwrap())).take(64) {
            let id = d["deviceId"].as_str().unwrap();
            let mut label = self.public_text(d["label"].as_str().or(d["name"].as_str()).unwrap_or(id), 160);
            if label.trim().is_empty() {
                label = id.into();
            }
            let model = d["deviceModel"]
                .as_str()
                .or_else(|| d.pointer("/ocf/modelNumber").and_then(Value::as_str))
                .or(d["manufacturerName"].as_str())
                .unwrap_or("SmartThings device");
            let choice = json!({"value":id,"label":label,"description":self.public_text(model,160)});
            bytes += choice.to_string().len() + 1;
            if bytes > 8192 {
                break;
            }
            choices.push(choice);
        }
        self.choices = choices;
        self.missing_selection = self.cfg.device_ids.iter().any(|id| !supported.contains(id));
        let mut seen = BTreeSet::new();
        for d in inventory {
            let id = d["deviceId"].as_str().unwrap();
            if !self.cfg.device_ids.is_empty() && !self.cfg.device_ids.iter().any(|want| want == id) {
                continue;
            }
            let label =
                self.public_text(d["label"].as_str().or(d["name"].as_str()).unwrap_or("SmartThings device"), 160);
            let mut dev = DeviceInfo::new(format!("smartthings:{id}"), &label)
                .manufacturer(self.public_text(d["manufacturerName"].as_str().unwrap_or("SmartThings"), 160));
            if let Some(model) =
                d["deviceModel"].as_str().or_else(|| d.pointer("/ocf/modelNumber").and_then(Value::as_str))
            {
                dev = dev.model(self.public_text(model, 160));
            }
            for component in d["components"].as_array().into_iter().flatten().take(64) {
                let Some(component_id) = component["id"]
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
                else {
                    continue;
                };
                // Main IDs stay byte-for-byte compatible with existing automations.
                // Named IDs use a reserved prefix and escaped fields, so component
                // separators cannot collide with a main device or another component.
                let key = component_key(id, component_id);
                let caps = capabilities(component);
                let Some((kind, domain, features, class)) = classify(
                    &caps,
                    if component_id == "main" { d.pointer("/ocf/deviceType").and_then(Value::as_str) } else { None },
                ) else {
                    continue;
                };
                if component_id != "main" && !matches!(kind, Kind::Appliance(_)) {
                    continue;
                }
                seen.insert(key.clone());
                let inventory = json!([
                    label,
                    d["manufacturerName"],
                    d["deviceModel"],
                    d.pointer("/ocf/modelNumber"),
                    d.pointer("/ocf/deviceType"),
                    component
                ]);
                if self.devices.get(&key).is_some_and(|device| device.inventory == inventory) {
                    continue;
                }
                let name = if component_id == "main" {
                    label.to_string()
                } else {
                    format!(
                        "{label} {}",
                        self.public_text(
                            component["label"].as_str().filter(|v| !v.is_empty()).unwrap_or(component_id),
                            160
                        )
                    )
                };
                let mut desc = EntityDescription::new(domain, &key).name(&name).features(features).device(&dev);
                if let Some(c) = class {
                    desc = desc.device_class(c);
                }
                let entity = Entity::register(desc, "unavailable", json!({}))?;
                let mut extras: Vec<(&'static str, &'static str, Entity)> = vec![];
                for (cap, attr, suffix, class, unit) in [
                    ("battery", "battery", "Battery", "battery", "%"),
                    ("powerMeter", "power", "Power", "power", "W"),
                    ("energyMeter", "energy", "Energy", "energy", "kWh"),
                    ("relativeHumidityMeasurement", "humidity", "Humidity", "humidity", "%"),
                ] {
                    if has(&caps, cap) {
                        let registered = Entity::register(
                            EntityDescription::new(
                                "sensor",
                                if component_id == "main" {
                                    format!("{key}-{attr}")
                                } else {
                                    format!("{key}:attribute:{attr}")
                                },
                            )
                            .name(format!("{name} {suffix}"))
                            .device_class(class)
                            .unit(unit)
                            .device(&dev),
                            "unavailable",
                            json!({}),
                        );
                        let e = match registered {
                            Ok(entity) => entity,
                            Err(error) => {
                                // Registration can update an existing stable ID. Remove only
                                // genuinely new entities on failure, keeping old registry identity.
                                let old: BTreeSet<_> = self
                                    .devices
                                    .values()
                                    .flat_map(|d| {
                                        std::iter::once(&d.entity.id).chain(d.extras.iter().map(|(_, _, e)| &e.id))
                                    })
                                    .collect();
                                if !old.contains(&entity.id) {
                                    let _ = runewatt_plugin_sdk::entity::remove(&entity.id);
                                }
                                for (_, _, extra) in &extras {
                                    if !old.contains(&extra.id) {
                                        let _ = runewatt_plugin_sdk::entity::remove(&extra.id);
                                    }
                                }
                                return Err(error);
                            }
                        };
                        extras.push((cap, attr, e));
                    }
                }
                self.devices.insert(
                    key,
                    Device {
                        id: id.into(),
                        component: component_id.into(),
                        caps,
                        kind,
                        entity,
                        extras,
                        status: Value::Null,
                        inventory,
                    },
                );
            }
        }
        let mut keep = vec![self.setup.id.clone()];
        for (key, device) in &self.devices {
            if seen.contains(key) {
                keep.push(device.entity.id.clone());
                keep.extend(device.extras.iter().map(|(_, _, e)| e.id.clone()));
            }
        }
        runewatt_plugin_sdk::inventory::reconcile(&keep)?;
        self.devices.retain(|key, _| seen.contains(key));
        self.inventory_at_ms = timers::now_ms().saturating_add(300_000);
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn capabilities(component: &Value) -> Vec<String> {
    component["capabilities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["id"].as_str().map(String::from))
        .collect()
}

fn component_key(id: &str, component: &str) -> String {
    if component == "main" {
        id.to_owned()
    } else {
        format!("component:{}:{}", percent_encode(id), percent_encode(component))
    }
}
