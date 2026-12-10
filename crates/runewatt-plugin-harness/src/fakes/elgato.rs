//! A simulated Elgato light on port 9123: `/elgato/accessory-info`, `GET`/`PUT /elgato/lights`,
//! `POST /elgato/identify` and, for a Key Light Mini, `/elgato/battery-info`. A Light Strip
//! answers hue and saturation instead of a temperature.

use runewatt_lan::{FakeHttp, MdnsService, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    pub product: String,
    pub name: String,
    pub serial: String,
    pub on: bool,
    pub brightness: u32,
    pub temperature: u32,
    /// A Light Strip's color, (hue, saturation).
    pub hs: Option<(f64, f64)>,
    pub battery: Option<f64>,
    pub identified: usize,
    pub puts: Vec<Value>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Light(pub Arc<Mutex<State>>);

impl Light {
    pub fn key_light(name: &str, serial: &str) -> Self {
        Light(Arc::new(Mutex::new(State {
            product: "Elgato Key Light".into(),
            name: name.into(),
            serial: serial.into(),
            on: true,
            brightness: 40,
            temperature: 200,
            hs: None,
            battery: None,
            identified: 0,
            puts: vec![],
            offline: false,
        })))
    }

    pub fn mini(name: &str, serial: &str) -> Self {
        let l = Self::key_light(name, serial);
        {
            let mut s = l.state();
            s.product = "Elgato Key Light Mini".into();
            s.battery = Some(87.2);
        }
        l
    }

    pub fn strip(name: &str, serial: &str) -> Self {
        let l = Self::key_light(name, serial);
        {
            let mut s = l.state();
            s.product = "Elgato Light Strip".into();
            s.hs = Some((40.0, 77.0));
            s.brightness = 100;
        }
        l
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn mdns(&self, ip: &str) -> MdnsService {
        let s = self.state();
        MdnsService {
            instance_name: format!("{} {}", s.product, &s.serial[s.serial.len().saturating_sub(4)..]),
            service_type: "_elg._tcp.local.".into(),
            hostname: format!("elgato-{}.local.", s.serial.to_ascii_lowercase()),
            addresses: vec![ip.into()],
            port: 9123,
            txt: vec![("id".into(), "3C:6A:9D:14:22:01".into()), ("md".into(), s.product.clone())],
        }
    }
}

fn lights(s: &State) -> Value {
    let mut l = json!({ "on": if s.on { 1 } else { 0 }, "brightness": s.brightness });
    match s.hs {
        Some((h, sat)) => {
            l["hue"] = json!(h);
            l["saturation"] = json!(sat);
        }
        None => l["temperature"] = json!(s.temperature),
    }
    json!({ "numberOfLights": 1, "lights": [l] })
}

impl FakeHttp for Light {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/elgato/accessory-info") => Resp::json(
                200,
                &json!({ "productName": s.product, "hardwareBoardType": 53, "firmwareBuildNumber": 218,
                    "firmwareVersion": "1.0.3", "serialNumber": s.serial, "displayName": s.name, "features": ["lights"] }),
            ),
            ("GET", "/elgato/lights") => Resp::json(200, &lights(&s)),
            ("PUT", "/elgato/lights") => {
                let body = r.json();
                s.puts.push(body.clone());
                let l = &body["lights"][0];
                if let Some(on) = l["on"].as_u64() {
                    s.on = on != 0;
                }
                if let Some(b) = l["brightness"].as_u64() {
                    s.brightness = b.clamp(3, 100) as u32;
                }
                if let Some(t) = l["temperature"].as_u64() {
                    s.temperature = t.clamp(143, 344) as u32;
                    if s.product.contains("Strip") {
                        s.hs = None;
                    }
                }
                if let (Some(h), Some(sat)) = (l["hue"].as_f64(), l["saturation"].as_f64()) {
                    s.hs = Some((h, sat));
                }
                Resp::json(200, &lights(&s))
            }
            ("POST", "/elgato/identify") => {
                s.identified += 1;
                Resp::text(200, "")
            }
            ("GET", "/elgato/battery-info") => match s.battery {
                Some(level) => Resp::json(200, &json!({ "powerSource": 1, "level": level, "status": 2 })),
                None => Resp::not_found(),
            },
            _ => Resp::not_found(),
        }
    }
}
