//! A tiny built-in "demo" integration so the API is exercisable before plugins exist:
//! a dimmable light, a switch and a sun-elevation sensor, placed in a "Living Room" area.

use crate::entity_services::EntityServiceRouter;
use anyhow::Result;
use runewatt_core::registry::{DeviceInfo, EntityRegistration};
use runewatt_core::{Attributes, EntityId, Runewatt, ServiceCall, ServiceError, ServiceHandler, SetStateOptions};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

const PLATFORM: &str = "demo";

/// Register demo devices, entities and services. Returns the background task handle.
pub fn setup(h: &Runewatt, router: &Arc<EntityServiceRouter>) -> Result<tokio::task::JoinHandle<()>> {
    let area = h.registries.areas.get_or_create("Living Room")?;

    let lamp_dev = h.registries.devices.get_or_create(DeviceInfo {
        identifiers: vec![(PLATFORM.into(), "lamp-1".into())],
        name: Some("Demo Lamp".into()),
        manufacturer: Some("Runewatt".into()),
        model: Some("Virtual Dimmer".into()),
        suggested_area_id: Some(area.area_id.clone()),
        ..Default::default()
    })?;
    let coffee_dev = h.registries.devices.get_or_create(DeviceInfo {
        identifiers: vec![(PLATFORM.into(), "coffee-1".into())],
        name: Some("Coffee Maker".into()),
        manufacturer: Some("Runewatt".into()),
        model: Some("Virtual Plug".into()),
        suggested_area_id: Some(area.area_id.clone()),
        ..Default::default()
    })?;

    let light = h.register_entity(EntityRegistration {
        domain: "light".into(),
        platform: PLATFORM.into(),
        unique_id: "lamp-1-light".into(),
        original_name: Some("Living Room Lamp".into()),
        device_id: Some(lamp_dev.id),
        ..Default::default()
    })?;
    let switch = h.register_entity(EntityRegistration {
        domain: "switch".into(),
        platform: PLATFORM.into(),
        unique_id: "coffee-1-switch".into(),
        original_name: Some("Coffee Maker".into()),
        device_id: Some(coffee_dev.id),
        ..Default::default()
    })?;
    let sun = h.register_entity(EntityRegistration {
        domain: "sensor".into(),
        platform: PLATFORM.into(),
        unique_id: "sun-elevation".into(),
        original_name: Some("Sun Elevation".into()),
        unit_of_measurement: Some("°".into()),
        ..Default::default()
    })?;

    set_light(h, &light.entity_id, false, None, None)?;
    set_switch(h, &switch.entity_id, false, None)?;
    update_sun(h, &sun.entity_id)?;

    let owned: Arc<HashSet<EntityId>> = Arc::new([light.entity_id.clone(), switch.entity_id.clone()].into());
    let handler = demo_handler(h, owned);
    router.claim(light.entity_id.clone(), PLATFORM, handler.clone());
    router.claim(switch.entity_id.clone(), PLATFORM, handler);
    h.add_component(PLATFORM);

    let h2 = h.clone();
    let sun_id = sun.entity_id;
    Ok(tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.tick().await;
        loop {
            tick.tick().await;
            if let Err(e) = update_sun(&h2, &sun_id) {
                tracing::warn!(error = %e, "demo sun update failed");
            }
        }
    }))
}

fn attrs(v: Value) -> Attributes {
    v.as_object().cloned().unwrap_or_default()
}

fn set_light(h: &Runewatt, id: &EntityId, on: bool, brightness: Option<u8>, ctx: Option<&ServiceCall>) -> Result<()> {
    let brightness = on.then(|| brightness.unwrap_or(255));
    let a = attrs(json!({
        "supported_color_modes": ["brightness"],
        "color_mode": if on { json!("brightness") } else { Value::Null },
        "brightness": brightness,
        "friendly_name": "Living Room Lamp",
        "supported_features": 0,
    }));
    let opts = SetStateOptions { force_update: false, context: ctx.map(|c| c.context.clone()) };
    h.states.set(id.clone(), if on { "on" } else { "off" }, a, opts)?;
    Ok(())
}

fn set_switch(h: &Runewatt, id: &EntityId, on: bool, ctx: Option<&ServiceCall>) -> Result<()> {
    let a = attrs(json!({"friendly_name": "Coffee Maker", "icon": "mdi:coffee"}));
    let opts = SetStateOptions { force_update: false, context: ctx.map(|c| c.context.clone()) };
    h.states.set(id.clone(), if on { "on" } else { "off" }, a, opts)?;
    Ok(())
}

/// Approximate solar elevation (degrees) for the configured location, NOAA-style.
fn solar_elevation(lat: f64, lon: f64, t: chrono::DateTime<chrono::Utc>) -> f64 {
    use chrono::{Datelike, Timelike};
    let day = f64::from(t.ordinal());
    let hour = f64::from(t.hour()) + f64::from(t.minute()) / 60.0 + f64::from(t.second()) / 3600.0;
    let g = 2.0 * std::f64::consts::PI / 365.0 * (day - 1.0 + (hour - 12.0) / 24.0);
    let decl = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos()
        + 0.000907 * (2.0 * g).sin()
        - 0.002697 * (3.0 * g).cos()
        + 0.00148 * (3.0 * g).sin();
    let eqtime = 229.18
        * (0.000075 + 0.001868 * g.cos()
            - 0.032077 * g.sin()
            - 0.014615 * (2.0 * g).cos()
            - 0.040849 * (2.0 * g).sin());
    let tst = hour * 60.0 + eqtime + 4.0 * lon;
    let ha = (tst / 4.0 - 180.0).to_radians();
    let lat = lat.to_radians();
    let cos_zenith = lat.sin() * decl.sin() + lat.cos() * decl.cos() * ha.cos();
    90.0 - cos_zenith.clamp(-1.0, 1.0).acos().to_degrees()
}

fn update_sun(h: &Runewatt, id: &EntityId) -> Result<()> {
    let (lat, lon) = {
        let c = h.config.read();
        (c.latitude, c.longitude)
    };
    let elev = solar_elevation(lat, lon, chrono::Utc::now());
    let a = attrs(json!({
        "unit_of_measurement": "°",
        "state_class": "measurement",
        "friendly_name": "Sun Elevation",
        "icon": if elev > 0.0 { "mdi:weather-sunny" } else { "mdi:weather-night" },
    }));
    h.states.set(id.clone(), format!("{elev:.1}"), a, Default::default())?;
    Ok(())
}

fn brightness_from(data: &serde_json::Map<String, Value>) -> Result<Option<u8>, ServiceError> {
    if let Some(b) = data.get("brightness") {
        let b = b
            .as_u64()
            .filter(|b| *b <= 255)
            .ok_or_else(|| ServiceError::Validation("brightness must be 0-255".into()))?;
        return Ok(Some(b as u8));
    }
    if let Some(p) = data.get("brightness_pct") {
        let p = p
            .as_f64()
            .filter(|p| (0.0..=100.0).contains(p))
            .ok_or_else(|| ServiceError::Validation("brightness_pct must be 0-100".into()))?;
        return Ok(Some((p * 255.0 / 100.0).round() as u8));
    }
    Ok(None)
}

/// turn_on / turn_off / toggle for the demo light and switch. The entity-service router hands
/// us only our own entities.
fn demo_handler(h: &Runewatt, owned: Arc<HashSet<EntityId>>) -> ServiceHandler {
    let hh = h.clone();
    Arc::new(move |call: ServiceCall| {
        let h = hh.clone();
        let owned = owned.clone();
        Box::pin(async move {
            let brightness = brightness_from(&call.data)?;
            for id in call.targets().iter().filter(|e| owned.contains(e) && e.domain() == call.domain) {
                let is_on = h.states.get(id).is_some_and(|s| s.state == "on");
                let on = match call.service.as_str() {
                    "turn_on" => true,
                    "turn_off" => false,
                    "toggle" => !is_on,
                    other => return Err(ServiceError::Validation(format!("{other} is not supported by the demo"))),
                };
                let r = if call.domain == "light" {
                    set_light(&h, id, on, brightness, Some(&call))
                } else {
                    set_switch(&h, id, on, Some(&call))
                };
                r.map_err(|e| ServiceError::Failed(e.to_string()))?;
            }
            Ok(None)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn sun_is_up_at_noon_in_summer() {
        let t = chrono::Utc.with_ymd_and_hms(2024, 6, 21, 12, 0, 0).unwrap();
        let e = solar_elevation(52.37, 4.89, t);
        assert!((55.0..65.0).contains(&e), "{e}");
        let night = chrono::Utc.with_ymd_and_hms(2024, 6, 21, 0, 0, 0).unwrap();
        assert!(solar_elevation(52.37, 4.89, night) < 0.0);
    }
}
