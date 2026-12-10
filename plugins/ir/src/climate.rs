//! Air conditioners as climate entities: codes from SmartIR (see [`crate::ac`]), sent through a
//! blaster. An IR remote can't read the air conditioner back, so the state is what was last
//! sent (`assumed_state`), kept in storage.

use super::*;
use crate::ac;
use runewatt_plugin_sdk::http::Request;

pub(crate) const ACS_KEY: &str = "acs";
const CODES_PREFIX: &str = "ac-codes/";
/// Storage values may be up to 1 MiB; code files are kept in pieces this big.
const CHUNK: usize = 900_000;
/// The pause between an `on` code and the mode's code.
const ON_PAUSE: Duration = Duration::from_millis(600);
// Climate features: target temperature, fan mode, swing mode, turn off, turn on.
const TARGET: u32 = 1;
const FAN: u32 = 8;
const SWING: u32 = 32;
const OFF_ON: u32 = 128 | 256;

/// An air conditioner as kept in storage.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct SavedAc {
    /// The SmartIR file number.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blaster: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<String>,
    /// A temperature sensor in the room, shown as the current temperature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor: Option<String>,
    pub setting: ac::Setting,
}

pub(crate) struct Ac {
    pub name: String,
    pub saved: SavedAc,
    pub codes: ac::Codes,
    pub entity: Entity,
    /// The room temperature from `saved.sensor`, in the air conditioner's unit.
    pub current: Option<f64>,
}

/// A sensor state as a temperature in °C or °F (`fahrenheit`), converting when the sensor's
/// unit is the other one.
fn temperature(state: &str, attributes: &Value, fahrenheit: bool) -> Option<f64> {
    let t: f64 = state.trim().parse().ok().filter(|t: &f64| t.is_finite())?;
    let unit = attributes["unit_of_measurement"].as_str().unwrap_or_default();
    let t = match (unit.ends_with('F'), unit.ends_with('C'), fahrenheit) {
        (true, _, false) => (t - 32.0) / 1.8,
        (_, true, true) => t * 1.8 + 32.0,
        _ => t,
    };
    Some((t * 10.0).round() / 10.0)
}

fn read_sensor(sensor: &str, fahrenheit: bool) -> Option<f64> {
    match runewatt_plugin_sdk::entity::get_state(sensor) {
        Ok(Some(s)) => temperature(&s.state, &serde_json::from_str(&s.attributes).unwrap_or_default(), fahrenheit),
        Ok(None) => None,
        Err(e) => {
            warn!("can't read {sensor}: {e}");
            None
        }
    }
}

fn codes_key(id: &str, n: usize) -> String {
    format!("{CODES_PREFIX}{id}/{n}")
}

fn load_codes(id: &str) -> Result<Option<ac::Codes>> {
    let mut bytes = Vec::new();
    let mut n = 0;
    while let Some(piece) = storage::get(&codes_key(id, n))? {
        bytes.extend(piece);
        n += 1;
    }
    if n == 0 {
        return Ok(None);
    }
    let text = String::from_utf8(bytes).map_err(|_| Error::invalid("stored codes aren't text"))?;
    Ok(ac::Codes::parse(&text).ok())
}

fn save_codes(id: &str, codes: &ac::Codes) -> Result<()> {
    let text = serde_json::to_vec(codes).map_err(|e| Error::invalid(e.to_string()))?;
    let pieces: Vec<&[u8]> = text.chunks(CHUNK).collect();
    for (n, piece) in pieces.iter().enumerate() {
        storage::set(&codes_key(id, n), piece)?;
    }
    drop_codes_from(id, pieces.len())
}

/// Deletes the stored pieces from `first` on.
fn drop_codes_from(id: &str, first: usize) -> Result<()> {
    let mut n = first;
    while storage::get(&codes_key(id, n))?.is_some() {
        storage::delete(&codes_key(id, n))?;
        n += 1;
    }
    Ok(())
}

fn fetch(model: &ac::Model) -> Result<ac::Codes> {
    let r = Request::get(model.url()).timeout(Duration::from_secs(20)).send().map_err(|e| {
        Error::unavailable(format!("couldn't fetch the codes for {} from {}: {e}", model.title(), ac::HOST))
    })?;
    if !r.ok() {
        return Err(Error::unavailable(format!(
            "{} answered {} for the codes of {}",
            ac::HOST,
            r.status,
            model.title()
        )));
    }
    if r.body.len() > ac::MAX_FILE {
        return Err(Error::invalid("that code file is too big"));
    }
    ac::Codes::parse(&r.text()?).map_err(Error::invalid)
}

fn model_of(call: &ServiceCall) -> Result<ac::Model> {
    let id = call.str("id").filter(|s| !s.trim().is_empty()).ok_or_else(|| Error::invalid("needs `id`"))?;
    ac::get(id).ok_or_else(|| Error::not_found(format!("there's no air conditioner {id} in the list")))
}

fn features(codes: &ac::Codes) -> u32 {
    let mut f = TARGET | OFF_ON;
    if !codes.fans.is_empty() {
        f |= FAN;
    }
    if !codes.swings.is_empty() {
        f |= SWING;
    }
    f
}

fn attributes(a: &Ac) -> Value {
    let (c, s) = (&a.codes, &a.saved.setting);
    let mut attrs = json!({
        "hvac_modes": c.hvac_modes(),
        "temperature": s.temperature,
        "min_temp": c.min,
        "max_temp": c.max,
        "target_temp_step": c.step,
        "temperature_unit": if c.fahrenheit() { "°F" } else { "°C" },
        "assumed_state": true,
        "smartir": a.saved.id,
    });
    if !c.fans.is_empty() {
        attrs["fan_modes"] = json!(c.fans);
        attrs["fan_mode"] = json!(s.fan);
    }
    if !c.swings.is_empty() {
        attrs["swing_modes"] = json!(c.swings);
        attrs["swing_mode"] = json!(s.swing);
    }
    if let Some(b) = &a.saved.blaster {
        attrs["blaster"] = json!(b);
    }
    if let Some(t) = a.current {
        attrs["current_temperature"] = json!(t);
    }
    if let Some(sensor) = &a.saved.sensor {
        attrs["temperature_sensor"] = json!(sensor);
    }
    attrs
}

fn register(name: &str, saved: SavedAc, codes: ac::Codes) -> Result<Ac> {
    let model = ac::get(&saved.id);
    let mut dev = DeviceInfo::new(format!("ir:{}", slug(name)), name);
    if let Some(m) = &model {
        dev = dev.manufacturer(m.manufacturer);
        if let Some(first) = m.models.first() {
            dev = dev.model(*first);
        }
    }
    let current = saved.sensor.as_deref().and_then(|s| read_sensor(s, codes.fahrenheit()));
    let mut a = Ac {
        name: name.to_string(),
        current,
        entity: Entity::register(
            EntityDescription::new("climate", format!("ir-ac-{}", slug(name)))
                .name(name)
                .device(&dev)
                .icon("mdi:air-conditioner")
                .features(features(&codes)),
            &saved.setting.mode,
            json!({}),
        )?,
        saved,
        codes,
    };
    let attrs = attributes(&a);
    let mode = a.saved.setting.mode.clone();
    a.entity.set(&mode, attrs)?;
    Ok(a)
}

fn sensor_of(call: &ServiceCall) -> Result<Option<String>> {
    match call.str("temperature_sensor").map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) if !s.starts_with("sensor.") => Err(Error::invalid(format!(
            "{s} isn't a sensor; give a sensor's entity id, like sensor.bedroom_temperature"
        ))),
        s => Ok(s.map(String::from)),
    }
}

impl Ir {
    /// Asks to hear about the air conditioners' room sensors changing (or stops).
    pub(crate) fn follow_sensors(&self) {
        let sensors: Vec<&str> = self.acs.iter().filter_map(|a| a.saved.sensor.as_deref()).collect();
        let r = if sensors.is_empty() {
            events::unsubscribe("state_changed")
        } else {
            events::subscribe_entities("state_changed", &sensors)
        };
        if let Err(e) = r {
            warn!("room temperatures won't update: {e}");
        }
    }

    /// A room sensor changed: show its temperature on the air conditioners that use it.
    pub(crate) fn sensor_changed(&mut self, event: &Event) -> Result<()> {
        if event.event_type != "state_changed" {
            return Ok(());
        }
        let Some(id) = event.data["entity_id"].as_str() else { return Ok(()) };
        let new = &event.data["new_state"];
        for a in self.acs.iter_mut().filter(|a| a.saved.sensor.as_deref() == Some(id)) {
            a.current = new["state"].as_str().and_then(|s| temperature(s, &new["attributes"], a.codes.fahrenheit()));
            let attrs = attributes(a);
            let mode = a.saved.setting.mode.clone();
            a.entity.set(&mode, attrs)?;
        }
        Ok(())
    }

    /// Sets (or, with none given, clears) an air conditioner's room temperature sensor.
    pub(crate) fn set_ac_sensor(&mut self, call: &ServiceCall) -> Result<()> {
        let device =
            call.str("device").filter(|d| !d.trim().is_empty()).ok_or_else(|| Error::invalid("needs `device`"))?;
        let sensor = sensor_of(call)?;
        let a = self
            .acs
            .iter_mut()
            .find(|a| same(&a.name, device) || a.entity.id == device.trim())
            .ok_or_else(|| Error::not_found(format!("no air conditioner called {device}")))?;
        a.current = sensor.as_deref().and_then(|s| read_sensor(s, a.codes.fahrenheit()));
        a.saved.sensor = sensor;
        let attrs = attributes(a);
        let mode = a.saved.setting.mode.clone();
        a.entity.set(&mode, attrs)?;
        self.save_acs()?;
        self.follow_sensors();
        Ok(())
    }

    pub(crate) fn save_acs(&self) -> Result<()> {
        let map: BTreeMap<&str, &SavedAc> = self.acs.iter().map(|a| (a.name.as_str(), &a.saved)).collect();
        storage::set_json(ACS_KEY, &map)
    }

    /// Brings back the air conditioners added before, fetching codes that went missing.
    pub(crate) fn load_acs(&mut self) -> Result<()> {
        let saved: BTreeMap<String, SavedAc> = storage::get_json(ACS_KEY)?.unwrap_or_default();
        for (name, s) in saved {
            let codes = match load_codes(&s.id)? {
                Some(c) => c,
                None => {
                    match ac::get(&s.id).ok_or("unknown air conditioner").map_err(Error::from).and_then(|m| fetch(&m)) {
                        Ok(c) => {
                            save_codes(&s.id, &c)?;
                            c
                        }
                        Err(e) => {
                            warn!("{name}: {e}");
                            continue;
                        }
                    }
                }
            };
            let a = register(&name, s, codes)?;
            self.acs.push(a);
        }
        Ok(())
    }

    /// A file's codes: from an air conditioner that has them, the last one tried, storage or
    /// SmartIR, in that order.
    fn codes_for(&mut self, model: &ac::Model) -> Result<ac::Codes> {
        if let Some(a) = self.acs.iter().find(|a| a.saved.id == model.id) {
            return Ok(a.codes.clone());
        }
        if let Some((id, c)) = &self.fetched
            && id == model.id
        {
            return Ok(c.clone());
        }
        let codes = match load_codes(model.id)? {
            Some(c) => c,
            None => fetch(model)?,
        };
        self.fetched = Some((model.id.to_string(), codes.clone()));
        Ok(codes)
    }

    fn send_text(&mut self, blaster: Option<&str>, connector: Option<&str>, code: &str) -> Result<usize> {
        let signal =
            Signal::parse(code).map_err(|e| Error::invalid(format!("a code in the file doesn't read: {e}")))?;
        let idx = self.pick(blaster)?;
        self.send(idx, &signal, connector, 1)?;
        Ok(idx)
    }

    pub(crate) fn search_ac(query: &str) -> Value {
        let (found, total) = ac::search(query, SEARCH_LIMIT);
        let items: Vec<Value> = found
            .iter()
            .map(|m| {
                let codes = if m.controller == 'E' { "ESPHome codes" } else { "Broadlink codes" };
                json!({
                    "id": m.id,
                    "title": m.title(),
                    "subtitle": format!("Air conditioner · {} · {codes}", m.manufacturer),
                    "detail": m.detail(),
                })
            })
            .collect();
        json!({ "items": items, "total": total })
    }

    /// Sends an air conditioner's code for cooling at 24° (or `off`), to see whether it's
    /// the right one.
    pub(crate) fn try_ac(&mut self, call: &ServiceCall) -> Result<Value> {
        let model = model_of(call)?;
        let codes = self.codes_for(&model)?;
        let mut s = codes.first_setting();
        if !call.bool("off").unwrap_or(false) {
            s.mode = s.last_mode.clone();
        }
        let code = codes.code(&s).ok_or_else(|| Error::not_found(format!("{} has no code for that", model.title())))?;
        let (blaster, connector) = (call.str("blaster"), call.str("connector"));
        if s.mode != "off"
            && let Some(on) = codes.on_code()
        {
            self.send_text(blaster, connector, &on)?;
            std::thread::sleep(ON_PAUSE);
        }
        let idx = self.send_text(blaster, connector, &code)?;
        let sent = if s.mode == "off" { "off".to_string() } else { format!("{} {}°", s.mode, s.temperature) };
        info!("tried {} ({sent}) through {}", model.title(), self.blasters[idx].name);
        Ok(json!({ "sent": sent, "blaster": self.blasters[idx].name }))
    }

    pub(crate) fn add_ac(&mut self, call: &ServiceCall) -> Result<Value> {
        let model = model_of(call)?;
        let name =
            call.str("name").map(str::trim).filter(|s| !s.is_empty()).map_or_else(|| model.title(), String::from);
        if let Some(a) = self.acs.iter().find(|a| same(&a.name, &name))
            && a.saved.id == model.id
        {
            return Ok(json!({ "device": name, "entity_id": a.entity.id }));
        }
        if self.name_taken(&name) {
            return Err(Error::invalid(format!(
                "there's already a device called {name}; give this one another `name`"
            )));
        }
        let blaster = call.str("blaster").map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        if let Some(b) = &blaster {
            self.pick(Some(b))?;
        }
        let connector = call.str("connector").map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let sensor = sensor_of(call)?;
        let codes = self.codes_for(&model)?;
        save_codes(model.id, &codes)?;
        let saved = SavedAc { id: model.id.to_string(), blaster, connector, sensor, setting: codes.first_setting() };
        let a = register(&name, saved, codes)?;
        let entity_id = a.entity.id.clone();
        self.acs.push(a);
        self.save_acs()?;
        self.follow_sensors();
        self.fetched = None;
        info!("added the air conditioner {name} (SmartIR {})", model.id);
        Ok(json!({ "device": name, "entity_id": entity_id }))
    }

    /// Removes an air conditioner, and its codes when no other one uses them.
    pub(crate) fn remove_ac(&mut self, device: &str) -> Result<bool> {
        let Some(i) = self.acs.iter().position(|a| same(&a.name, device)) else {
            return Ok(false);
        };
        let a = self.acs.remove(i);
        runewatt_plugin_sdk::entity::remove(&a.entity.id)?;
        if !self.acs.iter().any(|o| o.saved.id == a.saved.id) {
            drop_codes_from(&a.saved.id, 0)?;
        }
        self.save_acs()?;
        self.follow_sensors();
        Ok(true)
    }

    /// `climate.*` calls for the air conditioners named.
    pub(crate) fn climate_call(&mut self, call: &ServiceCall) -> Result<()> {
        for eid in &call.entity_ids {
            let Some(i) = self.acs.iter().position(|a| a.entity.id == *eid) else {
                continue;
            };
            let a = &self.acs[i];
            let mut s = a.saved.setting.clone();
            let pick = |key: &str, from: &[String]| -> Result<String> {
                let want = call.str(key).ok_or_else(|| Error::invalid(format!("needs `{key}`")))?;
                from.iter().find(|m| same(m, want)).cloned().ok_or_else(|| {
                    Error::invalid(format!("{} has no {key} {want}; it has {}", a.name, from.join(", ")))
                })
            };
            match call.service.as_str() {
                "set_hvac_mode" => s.mode = pick("hvac_mode", &a.codes.hvac_modes())?,
                "set_temperature" => {
                    if call.data.get("hvac_mode").is_some() {
                        s.mode = pick("hvac_mode", &a.codes.hvac_modes())?;
                    }
                    if let Some(t) = call.f64("temperature") {
                        s.temperature = a.codes.clamp(t);
                    }
                }
                "set_fan_mode" => s.fan = Some(pick("fan_mode", &a.codes.fans)?),
                "set_swing_mode" => s.swing = Some(pick("swing_mode", &a.codes.swings)?),
                "turn_on" => s.mode = s.last_mode.clone(),
                "turn_off" => s.mode = "off".into(),
                "toggle" => s.mode = if s.mode == "off" { s.last_mode.clone() } else { "off".into() },
                _ => return Err(call.unsupported()),
            }
            if s.mode != "off" {
                s.last_mode = s.mode.clone();
            }
            self.apply(i, s)?;
        }
        Ok(())
    }

    /// Sends what it takes to go from the current setting to `s`, then shows it. Changes made
    /// while it's off are only remembered, for when it's turned on.
    fn apply(&mut self, i: usize, s: ac::Setting) -> Result<()> {
        let a = &self.acs[i];
        let was_off = a.saved.setting.mode == "off";
        if !(was_off && s.mode == "off") {
            let code = a.codes.code(&s).ok_or_else(|| {
                Error::not_found(format!("{} has no code for {} with that fan and temperature", a.name, s.mode))
            })?;
            let on = if was_off { a.codes.on_code() } else { None };
            let (blaster, connector) = (a.saved.blaster.clone(), a.saved.connector.clone());
            if let Some(on) = on {
                self.send_text(blaster.as_deref(), connector.as_deref(), &on)?;
                std::thread::sleep(ON_PAUSE);
            }
            self.send_text(blaster.as_deref(), connector.as_deref(), &code)?;
        }
        let a = &mut self.acs[i];
        a.saved.setting = s;
        let attrs = attributes(a);
        let mode = a.saved.setting.mode.clone();
        a.entity.set(&mode, attrs)?;
        self.save_acs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_temperatures_come_in_the_air_conditioners_unit() {
        let c = json!({ "unit_of_measurement": "°C" });
        let f = json!({ "unit_of_measurement": "°F" });
        assert_eq!(temperature("21.04", &c, false), Some(21.0));
        assert_eq!(temperature("21", &c, true), Some(69.8));
        assert_eq!(temperature("70", &f, false), Some(21.1));
        assert_eq!(temperature("70", &f, true), Some(70.0));
        assert_eq!(temperature("22", &json!({}), false), Some(22.0));
        assert_eq!(temperature("unavailable", &c, false), None);
        assert_eq!(temperature("NaN", &c, false), None);
    }
}
