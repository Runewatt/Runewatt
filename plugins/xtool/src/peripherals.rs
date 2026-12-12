use super::*;
use std::collections::BTreeSet;
use xtool_protocol::peripheral::{self, Kind, Reading};

#[derive(Default)]
pub(super) struct Poller {
    index: usize,
    next: u64,
    unsupported: BTreeSet<Kind>,
}

fn description(kind: Kind) -> (&'static str, &'static str, Option<&'static str>, Option<&'static str>) {
    match kind {
        Kind::Lid => ("lid", "Lid", None, Some("opening")),
        Kind::Baseplate => ("drawer", "Baseplate", None, Some("opening")),
        Kind::LidLock => ("lid_locked", "Lid locked", None, None),
        Kind::SafetyKey => ("safety_key", "Safety key present", None, None),
        Kind::WaterPump => ("water_pump", "Water pump", None, Some("running")),
        Kind::WaterLevel => ("water_level_ok", "Water level OK", None, None),
        Kind::WaterTemperature => ("water_temperature", "Water temperature", Some("°C"), Some("temperature")),
        Kind::WaterFlow => ("water_flow", "Water flow", Some("L/min"), Some("volume_flow_rate")),
        Kind::CoolingFan => ("cooling_fan", "Cooling fan", None, Some("running")),
        Kind::ExhaustFan => ("exhaust_fan", "Exhaust fan", None, Some("running")),
    }
}

impl Monitor {
    pub(super) fn show_alarms(&mut self, body: &Value) -> Result<()> {
        if let Ok(Some(alarms)) = xtool_protocol::alarm::snapshot(body) {
            self.entity("reported_alarms", "sensor", "Reported alarms", None, None)?
                .set(&alarms.len().to_string(), json!({"alarms":alarms}))?;
        } else if let Some(entity) = self.entities.get_mut("reported_alarms") {
            entity.set("unknown", json!({}))?;
        }
        Ok(())
    }

    pub(super) fn report_alarm(&mut self, mut alarm: Value) -> Result<()> {
        let category = alarm["category"].as_str().unwrap_or("other").to_owned();
        alarm["reported_at"] = json!(timers::now_ms());
        let entity = self.entity("last_alarm", "sensor", "Last reported alarm", None, None)?;
        entity.set(&category, alarm.clone())?;
        alarm["entity_id"] = json!(entity.id);
        alarm["serial_number"] = json!(self.saved.identity.as_ref().ok_or("Missing xTool identity")?.serial);
        events::fire("xtool_alarm", &alarm)?;
        Ok(())
    }

    pub(super) fn read_peripheral(&mut self, kind: Kind) -> Result<()> {
        if self.peripherals.unsupported.contains(&kind) {
            return Ok(());
        }
        let (key, _, _, _) = description(kind);
        let result = match self.connection.as_mut() {
            Some(Connection::Rest) => transport::rest_peripheral(&self.cfg.host, kind),
            Some(Connection::V2(v2)) => v2.peripheral(kind),
            None => return Ok(()),
        };
        let value = match result {
            Ok(Some(body)) => peripheral::parse(kind, &body),
            Ok(None) => {
                self.peripherals.unsupported.insert(kind);
                if let Some(entity) = self.entities.get_mut(key) {
                    entity.unavailable()?;
                }
                return Ok(());
            }
            Err(error) if error.is_denied() || error.to_string().contains("needs pairing") => return Err(error),
            Err(_) => {
                if let Some(entity) = self.entities.get_mut(key) {
                    entity.unavailable()?;
                }
                return Ok(());
            }
        };
        self.show_peripheral(kind, value)
    }

    pub(super) fn show_peripheral(&mut self, kind: Kind, value: Option<Reading>) -> Result<()> {
        let (key, name, unit, class) = description(kind);
        if value.is_none() && !self.entities.contains_key(key) {
            return Ok(());
        }
        let state = match value {
            Some(Reading::Binary(on)) => if on { "on" } else { "off" }.into(),
            Some(Reading::Number(value)) => value.to_string(),
            None => "unknown".into(),
        };
        let attrs = if unit.is_some() { json!({"state_class":"measurement"}) } else { json!({}) };
        self.entity(key, if unit.is_some() { "sensor" } else { "binary_sensor" }, name, unit, class)?
            .set(&state, attrs)?;
        Ok(())
    }

    /// One optional read per timer turn, separate from the job/status poll. Firmware
    /// that rejects a peripheral is not queried again until a new connection.
    pub(super) fn poll_peripheral(&mut self) -> Result<()> {
        if timers::now_ms() < self.peripherals.next {
            return Ok(());
        }
        let kinds = if matches!(self.connection, Some(Connection::Rest)) { peripheral::LEGACY } else { peripheral::V2 };
        while self.peripherals.index < kinds.len() {
            let kind = kinds[self.peripherals.index];
            self.peripherals.index += 1;
            if !self.peripherals.unsupported.contains(&kind) {
                self.peripherals.next = timers::now_ms().saturating_add(1000);
                return self.read_peripheral(kind);
            }
        }
        self.peripherals.index = 0;
        self.peripherals.next = timers::now_ms().saturating_add((self.cfg.poll_seconds * 1000).max(30_000));
        Ok(())
    }
}
