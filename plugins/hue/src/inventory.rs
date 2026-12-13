//! Validate a complete CLIP resource snapshot before changing the entity inventory.
use super::*;

pub struct Snapshot {
    pub bridge: String,
    pub resources: BTreeMap<String, Value>,
    pub lights: Vec<Light>,
    pub scenes: Vec<Value>,
    pub sensors: Vec<String>,
    pub actions: Vec<String>,
}

pub fn id(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| {
            !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .ok_or_else(|| Error::invalid("The bridge returned an invalid resource ID"))
}

impl Snapshot {
    pub fn parse(values: Vec<Value>) -> Result<Self> {
        if values.len() > 4096 {
            bail!("The bridge resource inventory exceeds 4096 entries");
        }
        let mut resources = BTreeMap::new();
        for v in values {
            let rid = id(&v["id"])?.to_owned();
            id(&v["type"])?;
            if let Some(name) = v.pointer("/metadata/name")
                && name.as_str().is_none_or(|s| s.trim().is_empty() || s.len() > 255 || s.chars().any(char::is_control))
            {
                bail!("The bridge returned invalid resource metadata");
            }
            if resources.insert(rid, v).is_some() {
                bail!("The bridge returned duplicate resource IDs");
            }
        }
        let bridges: Vec<_> = resources.values().filter(|v| v["type"] == "bridge").collect();
        if bridges.len() != 1 {
            bail!("Expected one Hue Bridge in the resource inventory");
        }
        let bridge = id(&bridges[0]["bridge_id"])?.to_owned();
        let mut lights = Vec::new();
        let mut scenes = Vec::new();
        let mut sensors = Vec::new();
        let mut actions = Vec::new();
        for v in resources.values() {
            match v["type"].as_str().unwrap_or("") {
                "light" | "grouped_light" => {
                    let mut normalized = v.clone();
                    let owner = id(&v["owner"]["rid"])?;
                    if !resources.contains_key(owner) {
                        bail!("The bridge returned a light without its owning resource");
                    }
                    if v["type"] == "grouped_light" {
                        // Group capabilities can be empty objects; do not invent an xy or CT value.
                        normalized["metadata"] = json!({"name":resources[owner].pointer("/metadata/name").and_then(Value::as_str).unwrap_or("All Hue lights")});
                        if v.get("on").is_none() {
                            continue;
                        } // An empty group has no on control.
                    }
                    let l: Light = runewatt_plugin_sdk::serde_json::from_value(normalized)?;
                    if l.metadata.name.trim().is_empty() || l.metadata.name.len() > 255 {
                        bail!("The bridge returned an invalid light name");
                    }
                    if l.dimming
                        .as_ref()
                        .is_some_and(|d| !d.brightness.is_finite() || !(0.0..=100.0).contains(&d.brightness))
                    {
                        bail!("The bridge returned invalid brightness");
                    }
                    if l.color_temperature
                        .as_ref()
                        .and_then(|c| c.mirek_schema.as_ref())
                        .is_some_and(|s| s.mirek_minimum == 0 || s.mirek_maximum < s.mirek_minimum)
                    {
                        bail!("The bridge returned an invalid color temperature range");
                    }
                    lights.push(l);
                }
                "scene" => {
                    let name = v.pointer("/metadata/name").and_then(Value::as_str).unwrap_or("");
                    if name.trim().is_empty() || name.len() > 255 {
                        bail!("The bridge returned an invalid scene name");
                    }
                    id(&v["group"]["rid"])?;
                    scenes.push(v.clone());
                }
                kind if motion_areas::supported(kind) => {
                    // Some firmware returns a motion service before its area, or omits
                    // the service from the area's list. Reconcile it without losing lights.
                    sensors.push(id(&v["id"])?.to_owned());
                }
                kind if sensors::supported(kind) => {
                    let owner = id(&v["owner"]["rid"])?;
                    if !resources.contains_key(owner) {
                        bail!("The bridge returned a sensor without its owning resource");
                    }
                    sensors.push(id(&v["id"])?.to_owned());
                }
                kind if actions::supported(kind) => {
                    let owner = id(&v["owner"]["rid"])?;
                    if !resources.contains_key(owner) {
                        bail!("Hue action has no owning device");
                    }
                    actions::definition(v)?;
                    actions.push(id(&v["id"])?.to_owned());
                }
                _ => {}
            }
        }
        Ok(Self { bridge, resources, lights, scenes, sensors, actions })
    }

    pub fn description(&self, resource: &Value, fallback: &str) -> Value {
        if motion_areas::supported(resource["type"].as_str().unwrap_or("")) {
            return motion_areas::description(self, resource);
        }
        let owner = resource
            .pointer("/owner/rid")
            .or_else(|| resource.pointer("/group/rid"))
            .and_then(Value::as_str)
            .unwrap_or(&self.bridge);
        let device = self.resources.get(owner);
        let name = device.and_then(|d| d.pointer("/metadata/name")).and_then(Value::as_str).unwrap_or(fallback);
        let room = device
            .filter(|d| d["type"] == "room")
            .and_then(|d| d.pointer("/metadata/name"))
            .and_then(Value::as_str)
            .or_else(|| {
                self.resources
                    .values()
                    .find(|r| {
                        r["type"] == "room"
                            && r["children"].as_array().is_some_and(|cs| cs.iter().any(|c| c["rid"] == owner))
                    })
                    .and_then(|r| r.pointer("/metadata/name"))
                    .and_then(Value::as_str)
            });
        json!({"identifier":format!("hue:{owner}"), "name":name,
            "manufacturer":device.and_then(|d| d.pointer("/product_data/manufacturer_name")).and_then(Value::as_str).unwrap_or("Signify"),
            "model":device.and_then(|d| d.pointer("/product_data/model_id")),
            "software":device.and_then(|d| d.pointer("/product_data/software_version")),
            "area":room, "bridge":format!("hue:{}",self.bridge)})
    }

    pub fn reachable(&self, l: &Light) -> bool {
        self.owner_reachable(l.owner.as_ref().map(|o| o.rid.as_str()))
    }

    pub fn owner_reachable(&self, owner: Option<&str>) -> bool {
        let Some(owner) = owner else { return true };
        !self.resources.values().any(|r| {
            r["type"] == "zigbee_connectivity"
                && r.pointer("/owner/rid").and_then(Value::as_str) == Some(owner)
                && r["status"].as_str().is_some_and(|s| s != "connected")
        })
    }
}

pub(super) fn device(value: &Value) -> DeviceInfo {
    let mut d = DeviceInfo::new(value["identifier"].as_str().unwrap(), value["name"].as_str().unwrap())
        .manufacturer(value["manufacturer"].as_str().unwrap())
        .via(value["bridge"].as_str().unwrap());
    if let Some(v) = value["model"].as_str() {
        d = d.model(v);
    }
    if let Some(v) = value["software"].as_str() {
        d = d.sw_version(v);
    }
    if let Some(v) = value["area"].as_str() {
        d = d.area(v);
    }
    d
}

impl Hue {
    pub fn apply_snapshot(&mut self, snapshot: &Snapshot, offline: bool) -> Result<()> {
        if self.bridge_id.as_deref() != Some(&snapshot.bridge) {
            self.status = Entity::register(
                EntityDescription::new("sensor", "connection").name("Hue connection").diagnostic().device(
                    &DeviceInfo::new(format!("hue:{}", snapshot.bridge), "Hue Bridge")
                        .manufacturer("Signify")
                        .address(&self.host),
                ),
                "connecting",
                json!({}),
            )?;
            self.bridge_id = Some(snapshot.bridge.clone());
        }
        let mut live = BTreeSet::new();
        for l in &snapshot.lights {
            live.insert(l.id.clone());
            let raw = &snapshot.resources[&l.id];
            let description = snapshot.description(raw, &l.metadata.name);
            let fingerprint = json!([description, l.metadata.name, l.kind]);
            let (state, mut attrs) = Self::attrs(l);
            attrs["hue_resource_type"] = json!(l.kind);
            if l.kind == "grouped_light" {
                attrs["is_hue_group"] = json!(true);
            }
            let state = if offline || !snapshot.reachable(l) { "unavailable" } else { &state };
            if self.descriptions.get(&l.id) != Some(&fingerprint) || !self.lights.contains_key(&l.id) {
                let e = Entity::register(
                    EntityDescription::new("light", &l.id)
                        .name(&l.metadata.name)
                        .features(TRANSITION)
                        .device(&device(&description)),
                    state,
                    attrs,
                )?;
                self.lights.insert(l.id.clone(), (e, l.clone()));
                self.descriptions.insert(l.id.clone(), fingerprint);
            } else if let Some((e, cached)) = self.lights.get_mut(&l.id) {
                e.set(state, attrs)?;
                *cached = l.clone();
            }
        }
        let removed: Vec<_> = self.lights.keys().filter(|id| !live.contains(*id)).cloned().collect();
        for id in removed {
            if let Some((e, _)) = self.lights.remove(&id) {
                runewatt_plugin_sdk::entity::remove(&e.id)?;
            }
            self.descriptions.remove(&id);
        }
        let mut live = BTreeSet::new();
        for s in &snapshot.scenes {
            let id = s["id"].as_str().unwrap();
            live.insert(id.to_owned());
            let name = s["metadata"]["name"].as_str().unwrap();
            let group = s["group"]["rid"].as_str().unwrap();
            let group_name =
                snapshot.resources.get(group).and_then(|r| r.pointer("/metadata/name")).and_then(Value::as_str);
            let name = group_name.map(|g| format!("{g} {name}")).unwrap_or_else(|| name.to_owned());
            let description = snapshot.description(s, &name);
            let fingerprint = json!([description, name]);
            let attrs = json!({"hue_group_id":group,"hue_group_name":group_name,"active":s.pointer("/status/active"),"friendly_name":name});
            let state = if offline {
                "unavailable"
            } else {
                s.pointer("/status/last_recall").and_then(Value::as_str).unwrap_or("unknown")
            };
            if self.descriptions.get(id) != Some(&fingerprint) || !self.scenes.contains_key(id) {
                let e = Entity::register(
                    EntityDescription::new("scene", id).name(&name).device(&device(&description)),
                    state,
                    attrs,
                )?;
                self.scenes.insert(id.to_owned(), (e, s.clone()));
                self.descriptions.insert(id.to_owned(), fingerprint);
            } else if let Some((e, cached)) = self.scenes.get_mut(id) {
                e.set(state, attrs)?;
                *cached = s.clone();
            }
        }
        let removed: Vec<_> = self.scenes.keys().filter(|id| !live.contains(*id)).cloned().collect();
        for id in removed {
            if let Some((e, _)) = self.scenes.remove(&id) {
                runewatt_plugin_sdk::entity::remove(&e.id)?;
            }
            self.descriptions.remove(&id);
        }
        self.apply_sensors(snapshot, offline)?;
        self.apply_sensor_controls(snapshot, offline)?;
        self.apply_actions(snapshot, offline)
    }
}
