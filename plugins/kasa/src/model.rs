//! What a Kasa or Tapo device says about itself, in one shape for both JSON dialects, and the
//! commands that change it.
//!
//! IOT (`{"system": {"get_sysinfo": {}}}`): plugs and switches have `relay_state`, dimmers add
//! `brightness`, power strips list `children` (each its own relay), bulbs and light strips
//! carry `light_state`; `emeter.get_realtime` gives power and energy where `feature` has
//! `ENE`. SMART (`get_device_info`): `device_on`, and for lights `brightness`, `color_temp`
//! and `hue`/`saturation`; `get_energy_usage` gives power and today's energy.

use runewatt_kasa::base64_text;
use runewatt_plugin_sdk::serde_json::{Value, json};

/// Kelvin range when a bulb doesn't say.
pub const KELVIN: (u32, u32) = (2500, 6500);

/// What a light can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    pub dimmable: bool,
    pub temp: Option<(u32, u32)>,
    pub color: bool,
}

impl Caps {
    pub fn modes(self) -> Vec<&'static str> {
        let mut m = vec![];
        if self.temp.is_some() {
            m.push("color_temp");
        }
        if self.color {
            m.push("hs");
        }
        if m.is_empty() {
            m.push(if self.dimmable { "brightness" } else { "onoff" });
        }
        m
    }
}

/// A light's state now.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Light {
    /// 1–100.
    pub brightness: Option<u8>,
    /// 0 when it's showing a color.
    pub kelvin: Option<u32>,
    pub hs: Option<(u16, u8)>,
}

/// How a light is driven over IOT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IotLight {
    /// A dimmer switch: `smartlife.iot.dimmer`, on/off by relay.
    Dimmer,
    /// `smartlife.iot.smartbulb.lightingservice`.
    Bulb,
    /// `smartlife.iot.lightStrip`.
    Strip,
}

/// One thing that turns on and off: the device itself, or one outlet of a power strip.
#[derive(Debug, Clone, PartialEq)]
pub struct Outlet {
    /// Empty for the device itself; a power strip's outlet id otherwise.
    pub child: String,
    pub name: String,
    pub on: bool,
    pub light: Option<(Caps, Light)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Energy {
    pub watts: Option<f64>,
    /// Since it was made (IOT).
    pub total_kwh: Option<f64>,
    /// Since midnight (SMART).
    pub today_kwh: Option<f64>,
    pub volts: Option<f64>,
    pub amps: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub name: String,
    pub model: String,
    pub firmware: Option<String>,
    pub device_id: String,
    pub outlets: Vec<Outlet>,
    pub iot_light: Option<IotLight>,
    /// It meters energy (asked for every poll).
    pub meters: bool,
    pub energy: Option<Energy>,
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}
fn n(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64)
}
fn pct(v: &Value, k: &str) -> Option<u8> {
    n(v, k).map(|b| b.round().clamp(0.0, 100.0) as u8)
}

/// The model without its region: `HS110(US)` -> `HS110`.
pub fn bare_model(m: &str) -> &str {
    m.split('(').next().unwrap_or(m).trim()
}

/// Kelvin range of an IOT bulb, by model.
fn iot_kelvin(model: &str) -> (u32, u32) {
    let m = bare_model(model);
    if ["KL130", "LB130", "KB130", "KL135", "LB230"].iter().any(|p| m.starts_with(p)) {
        (2500, 9000)
    } else if m.starts_with("LB120") || m.starts_with("KL120") {
        (2700, 6500)
    } else {
        KELVIN
    }
}

/// An IOT `get_sysinfo` (and `emeter.get_realtime`, if it meters).
pub fn iot(info: &Value, emeter: Option<&Value>) -> Option<Snapshot> {
    let model = s(info, "model")?.to_string();
    let name = s(info, "alias").filter(|a| !a.trim().is_empty()).unwrap_or(&model).to_string();
    let device_id = s(info, "deviceId").unwrap_or_default().to_string();
    let kind = s(info, "mic_type").or_else(|| s(info, "type")).unwrap_or_default().to_ascii_uppercase();
    let mut outlets = vec![];
    let mut iot_light = None;
    if let Some(ls) = info
        .get("light_state")
        .filter(|_| kind.contains("BULB") || kind.contains("LIGHT") || info.get("is_dimmable").is_some())
    {
        let yes = |k: &str| info.get(k).and_then(Value::as_u64).unwrap_or(0) == 1;
        let caps = Caps {
            dimmable: yes("is_dimmable"),
            temp: yes("is_variable_color_temp").then(|| iot_kelvin(&model)),
            color: yes("is_color"),
        };
        let on = ls.get("on_off").and_then(Value::as_u64) == Some(1);
        let light = if on {
            Light {
                brightness: pct(ls, "brightness").filter(|_| caps.dimmable),
                kelvin: n(ls, "color_temp").map(|k| k as u32).filter(|_| caps.temp.is_some()),
                hs: match (n(ls, "hue"), n(ls, "saturation")) {
                    (Some(h), Some(sat)) if caps.color => {
                        Some((h.clamp(0.0, 360.0) as u16, sat.clamp(0.0, 100.0) as u8))
                    }
                    _ => None,
                },
            }
        } else {
            Light::default()
        };
        iot_light = Some(if info.get("length").is_some() { IotLight::Strip } else { IotLight::Bulb });
        outlets.push(Outlet { child: String::new(), name: name.clone(), on, light: Some((caps, light)) });
    } else if let Some(children) = info.get("children").and_then(Value::as_array).filter(|c| !c.is_empty()) {
        for (i, c) in children.iter().take(16).enumerate() {
            let Some(id) = s(c, "id") else { continue };
            let child = if id.starts_with(&device_id) { id.to_string() } else { format!("{device_id}{id}") };
            let alias = s(c, "alias").filter(|a| !a.trim().is_empty());
            outlets.push(Outlet {
                child,
                name: alias.map_or_else(|| format!("{name} outlet {}", i + 1), str::to_owned),
                on: c.get("state").and_then(Value::as_u64) == Some(1),
                light: None,
            });
        }
    } else {
        let on = info.get("relay_state").and_then(Value::as_u64) == Some(1);
        let light = info.get("brightness").and_then(Value::as_f64).map(|_| {
            iot_light = Some(IotLight::Dimmer);
            let caps = Caps { dimmable: true, temp: None, color: false };
            (caps, Light { brightness: pct(info, "brightness").filter(|_| on), ..Light::default() })
        });
        outlets.push(Outlet { child: String::new(), name: name.clone(), on, light });
    }
    let meters = s(info, "feature").is_some_and(|f| f.contains("ENE")) && outlets.len() == 1;
    let energy =
        emeter.and_then(|e| e.get("emeter")?.get("get_realtime")).filter(|r| n(r, "err_code").unwrap_or(0.0) == 0.0);
    Some(Snapshot {
        name,
        model,
        firmware: s(info, "sw_ver").map(|v| v.split_whitespace().next().unwrap_or(v).to_string()),
        device_id,
        outlets,
        iot_light,
        meters,
        energy: energy.map(iot_energy),
    })
}

fn iot_energy(r: &Value) -> Energy {
    // Newer firmware gives milli-units, older whole ones.
    let either = |milli: &str, whole: &str| n(r, milli).map(|v| v / 1000.0).or_else(|| n(r, whole));
    Energy {
        watts: either("power_mw", "power"),
        total_kwh: n(r, "total_wh").map(|v| v / 1000.0).or_else(|| n(r, "total")),
        today_kwh: None,
        volts: either("voltage_mv", "voltage"),
        amps: either("current_ma", "current"),
    }
}

/// IOT: everything polled in one request.
pub fn iot_poll(meters: bool) -> Value {
    let mut q = json!({ "system": { "get_sysinfo": {} } });
    if meters {
        q["emeter"] = json!({ "get_realtime": {} });
    }
    q
}

/// A change asked for by a service call.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Change {
    pub on: bool,
    pub brightness: Option<u8>,
    pub kelvin: Option<u32>,
    pub hs: Option<(u16, u8)>,
}

impl Change {
    fn shades(&self) -> bool {
        self.brightness.is_some() || self.kelvin.is_some() || self.hs.is_some()
    }
}

/// IOT: the request that makes `outlet` match `c`.
pub fn iot_command(outlet: &Outlet, iot_light: Option<IotLight>, c: &Change) -> Value {
    let relay = json!({ "set_relay_state": { "state": u8::from(c.on) } });
    let mut q = match (iot_light, c.on && c.shades()) {
        (Some(IotLight::Bulb | IotLight::Strip), _) => {
            let mut st = json!({ "on_off": u8::from(c.on), "transition_period": 0 });
            // Turning on plainly brings back its last setting.
            st["ignore_default"] = json!(u8::from(c.shades()));
            if let Some(b) = c.brightness {
                st["brightness"] = json!(b.max(1));
            }
            if let Some(k) = c.kelvin {
                st["color_temp"] = json!(k);
            }
            if let Some((h, sat)) = c.hs {
                st["hue"] = json!(h);
                st["saturation"] = json!(sat);
                st["color_temp"] = json!(0);
            }
            if iot_light == Some(IotLight::Strip) {
                json!({ "smartlife.iot.lightStrip": { "set_light_state": st } })
            } else {
                json!({ "smartlife.iot.smartbulb.lightingservice": { "transition_light_state": st } })
            }
        }
        (Some(IotLight::Dimmer), true) => json!({
            "system": relay,
            "smartlife.iot.dimmer": { "set_brightness": { "brightness": c.brightness.unwrap_or(100).max(1) } },
        }),
        _ => json!({ "system": relay }),
    };
    if !outlet.child.is_empty() {
        q["context"] = json!({ "child_ids": [outlet.child] });
    }
    q
}

/// SMART `get_device_info` (and `get_energy_usage`, if it meters).
pub fn smart(info: &Value, energy: Option<&Value>) -> Option<Snapshot> {
    let model = s(info, "model")?.to_string();
    let name =
        s(info, "nickname").and_then(base64_text).filter(|a| !a.trim().is_empty()).unwrap_or_else(|| model.clone());
    let on = info.get("device_on").and_then(Value::as_bool).unwrap_or(false);
    let light = info.get("brightness").and_then(Value::as_f64).map(|_| {
        let range = info.get("color_temp_range").and_then(Value::as_array).and_then(|r| {
            let (lo, hi) = (r.first()?.as_u64()? as u32, r.get(1)?.as_u64()? as u32);
            (lo > 0 && hi > lo).then_some((lo, hi))
        });
        let caps = Caps {
            dimmable: true,
            temp: info.get("color_temp").map(|_| range.unwrap_or(KELVIN)),
            color: info.get("hue").is_some() && info.get("saturation").is_some(),
        };
        let light = if on {
            Light {
                brightness: pct(info, "brightness"),
                kelvin: n(info, "color_temp").map(|k| k as u32).filter(|_| caps.temp.is_some()),
                hs: match (n(info, "hue"), n(info, "saturation")) {
                    (Some(h), Some(sat)) if caps.color => {
                        Some((h.clamp(0.0, 360.0) as u16, sat.clamp(0.0, 100.0) as u8))
                    }
                    _ => None,
                },
            }
        } else {
            Light::default()
        };
        (caps, light)
    });
    let energy = energy.map(|e| Energy {
        watts: n(e, "current_power").map(|mw| mw / 1000.0),
        today_kwh: n(e, "today_energy").map(|wh| wh / 1000.0),
        ..Energy::default()
    });
    Some(Snapshot {
        outlets: vec![Outlet { child: String::new(), name: name.clone(), on, light }],
        name,
        model,
        firmware: s(info, "fw_ver").map(|v| v.split_whitespace().next().unwrap_or(v).to_string()),
        device_id: s(info, "device_id").unwrap_or_default().to_string(),
        iot_light: None,
        meters: energy.is_some(),
        energy,
    })
}

pub fn smart_request(method: &str, params: Option<Value>) -> Value {
    let mut q = json!({ "method": method });
    if let Some(p) = params {
        q["params"] = p;
    }
    q
}

/// SMART: `set_device_info` that makes the device match `c`.
pub fn smart_command(c: &Change) -> Value {
    let mut p = json!({ "device_on": c.on });
    if c.on {
        if let Some(b) = c.brightness {
            p["brightness"] = json!(b.max(1));
        }
        if let Some(k) = c.kelvin {
            p["color_temp"] = json!(k);
        }
        if let Some((h, sat)) = c.hs {
            p["hue"] = json!(h);
            p["saturation"] = json!(sat);
            p["color_temp"] = json!(0);
        }
    }
    smart_request("set_device_info", Some(p))
}

/// A light entity's attributes.
pub fn light_attrs(caps: Caps, l: &Light, on: bool) -> Value {
    let mut a = json!({ "supported_color_modes": caps.modes() });
    if let Some((lo, hi)) = caps.temp {
        a["min_color_temp_kelvin"] = json!(lo);
        a["max_color_temp_kelvin"] = json!(hi);
    }
    if on {
        let mode = match (l.kelvin, l.hs) {
            (Some(k), _) if k > 0 && caps.temp.is_some() => "color_temp",
            (_, Some(_)) if caps.color => "hs",
            _ if caps.temp.is_some() => "color_temp",
            _ => caps.modes()[0],
        };
        a["color_mode"] = json!(mode);
        if let Some(b) = l.brightness {
            a["brightness"] = json!(((f64::from(b) / 100.0) * 255.0).round().clamp(1.0, 255.0) as u8);
        }
        match mode {
            "color_temp" => {
                if let Some(k) = l.kelvin.filter(|&k| k > 0) {
                    a["color_temp_kelvin"] = json!(k);
                }
            }
            "hs" => {
                if let Some((h, sat)) = l.hs {
                    a["hs_color"] = json!([h, sat]);
                }
            }
            _ => {}
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugs_strips_dimmers_and_bulbs_over_iot() {
        let plug = json!({"model": "HS110(US)", "alias": "Lamp", "deviceId": "80AB", "relay_state": 1,
            "feature": "TIM:ENE", "sw_ver": "1.5.4 Build 180815 Rel.121440", "mic_type": "IOT.SMARTPLUGSWITCH"});
        let e = json!({"emeter": {"get_realtime": {"power_mw": 61200, "voltage_mv": 120100, "current_ma": 510, "total_wh": 12345, "err_code": 0}}});
        let s = iot(&plug, Some(&e)).unwrap();
        assert_eq!((s.name.as_str(), s.meters, s.firmware.as_deref()), ("Lamp", true, Some("1.5.4")));
        assert!(s.outlets[0].on && s.outlets[0].light.is_none());
        let en = s.energy.unwrap();
        assert_eq!((en.watts, en.total_kwh, en.volts, en.amps), (Some(61.2), Some(12.345), Some(120.1), Some(0.51)));
        let old = json!({"emeter": {"get_realtime": {"power": 5.5, "total": 1.25}}});
        assert_eq!(iot(&plug, Some(&old)).unwrap().energy.unwrap().watts, Some(5.5));
        assert_eq!(iot_poll(true)["emeter"], json!({"get_realtime": {}}));
        let off = Change { on: false, ..Change::default() };
        assert_eq!(iot_command(&s.outlets[0], None, &off), json!({"system": {"set_relay_state": {"state": 0}}}));

        let strip = json!({"model": "HS300(US)", "alias": "Desk", "deviceId": "80CD", "feature": "TIM:ENE",
            "children": [{"id": "00", "state": 1, "alias": "Monitor"}, {"id": "80CD01", "state": 0, "alias": ""}]});
        let s = iot(&strip, None).unwrap();
        assert_eq!(s.outlets.len(), 2);
        assert_eq!(
            (s.outlets[0].child.as_str(), s.outlets[0].name.as_str(), s.outlets[0].on),
            ("80CD00", "Monitor", true)
        );
        assert_eq!((s.outlets[1].child.as_str(), s.outlets[1].name.as_str()), ("80CD01", "Desk outlet 2"));
        assert!(!s.meters, "a strip meters each outlet, which isn't read yet");
        let on = Change { on: true, ..Change::default() };
        assert_eq!(iot_command(&s.outlets[1], None, &on)["context"], json!({"child_ids": ["80CD01"]}));

        let dimmer = json!({"model": "HS220(US)", "alias": "Hall", "relay_state": 1, "brightness": 40});
        let s = iot(&dimmer, None).unwrap();
        assert_eq!(s.iot_light, Some(IotLight::Dimmer));
        assert_eq!(s.outlets[0].light.unwrap().1.brightness, Some(40));
        let half = Change { on: true, brightness: Some(50), ..Change::default() };
        let q = iot_command(&s.outlets[0], s.iot_light, &half);
        assert_eq!(q["smartlife.iot.dimmer"]["set_brightness"]["brightness"], 50);
        assert_eq!(q["system"]["set_relay_state"]["state"], 1);

        let bulb = json!({"model": "KL130(US)", "alias": "Lamp", "mic_type": "IOT.SMARTBULB", "is_dimmable": 1,
            "is_color": 1, "is_variable_color_temp": 1,
            "light_state": {"on_off": 1, "hue": 120, "saturation": 80, "color_temp": 0, "brightness": 70}});
        let s = iot(&bulb, None).unwrap();
        let (caps, light) = s.outlets[0].light.unwrap();
        assert_eq!(caps, Caps { dimmable: true, temp: Some((2500, 9000)), color: true });
        assert_eq!(light, Light { brightness: Some(70), kelvin: Some(0), hs: Some((120, 80)) });
        let a = light_attrs(caps, &light, true);
        assert_eq!(
            (a["color_mode"].as_str(), &a["hs_color"], &a["brightness"]),
            (Some("hs"), &json!([120, 80]), &json!(179))
        );
        let warm = Change { on: true, kelvin: Some(2700), ..Change::default() };
        let st = &iot_command(&s.outlets[0], s.iot_light, &warm)["smartlife.iot.smartbulb.lightingservice"]["transition_light_state"];
        assert_eq!((st["color_temp"].as_u64(), st["ignore_default"].as_u64()), (Some(2700), Some(1)));
        let st = &iot_command(&s.outlets[0], s.iot_light, &on)["smartlife.iot.smartbulb.lightingservice"]["transition_light_state"];
        assert_eq!(st["ignore_default"], 0, "plain on brings back its last setting");

        let mut strip_light = bulb.clone();
        strip_light["length"] = json!(16);
        strip_light["light_state"] = json!({"on_off": 0, "dft_on_state": {"brightness": 10}});
        let s = iot(&strip_light, None).unwrap();
        assert_eq!(s.iot_light, Some(IotLight::Strip));
        assert!(!s.outlets[0].on);
        assert!(iot_command(&s.outlets[0], s.iot_light, &on).get("smartlife.iot.lightStrip").is_some());
    }

    #[test]
    fn plugs_and_bulbs_over_smart() {
        let plug = json!({"model": "P110", "nickname": runewatt_kasa::base64("Kettle".as_bytes()), "device_on": true,
            "device_id": "80EF", "fw_ver": "1.3.0 Build 230905 Rel.152200"});
        let s = smart(&plug, Some(&json!({"current_power": 1850000, "today_energy": 420}))).unwrap();
        assert_eq!((s.name.as_str(), s.meters, s.outlets[0].on), ("Kettle", true, true));
        assert_eq!((s.energy.unwrap().watts, s.energy.unwrap().today_kwh), (Some(1850.0), Some(0.42)));
        assert_eq!(
            smart_command(&Change::default()),
            json!({"method": "set_device_info", "params": {"device_on": false}})
        );

        let bulb = json!({"model": "L530", "nickname": "", "device_on": true, "brightness": 30, "color_temp": 2700,
            "hue": 0, "saturation": 100, "color_temp_range": [2500, 6500]});
        let s = smart(&bulb, None).unwrap();
        assert_eq!(s.name, "L530");
        let (caps, light) = s.outlets[0].light.unwrap();
        assert_eq!(caps.modes(), ["color_temp", "hs"]);
        let a = light_attrs(caps, &light, true);
        assert_eq!((a["color_mode"].as_str(), a["color_temp_kelvin"].as_u64()), (Some("color_temp"), Some(2700)));
        let red = Change { on: true, hs: Some((0, 100)), ..Change::default() };
        assert_eq!(
            smart_command(&red)["params"],
            json!({"device_on": true, "hue": 0, "saturation": 100, "color_temp": 0})
        );
        let dim_only = json!({"model": "L510", "device_on": false, "brightness": 50});
        let (caps, _) = smart(&dim_only, None).unwrap().outlets[0].light.unwrap();
        assert_eq!(caps.modes(), ["brightness"]);
        assert_eq!(light_attrs(caps, &Light::default(), false).get("color_mode"), None);
    }
}
