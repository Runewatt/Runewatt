//! A simulated Ecowitt gateway's local HTTP API: `/get_version`, `/get_network_info` and
//! `/get_livedata_info` with an outdoor array, rain, the indoor sensor, a WH31 thermo-hygrometer,
//! a soil sensor and a leak sensor; and its answer to the discovery broadcast with
//! [`Ecowitt::discovery`].

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::json;
use std::sync::{Arc, Mutex};

pub struct State {
    pub model: String,
    pub mac: [u8; 6],
    pub ip: [u8; 4],
    /// °C.
    pub outdoor: f64,
    /// mm.
    pub rain_today: f64,
    pub leaking: bool,
    /// The WH31's battery flag: 1 is low.
    pub wh31_battery: u8,
    pub offline: bool,
    pub requests: Vec<String>,
}

#[derive(Clone)]
pub struct Ecowitt(pub Arc<Mutex<State>>);

impl Ecowitt {
    pub fn new(ip: [u8; 4]) -> Self {
        Ecowitt(Arc::new(Mutex::new(State {
            model: "GW2000A".into(),
            mac: [0xE8, 0x68, 0xE7, 0x12, 0x8B, 0x0F],
            ip,
            outdoor: 12.3,
            rain_today: 4.8,
            leaking: false,
            wh31_battery: 0,
            offline: false,
            requests: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn mac_text(s: &State) -> String {
        s.mac.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
    }

    /// Answers `CMD_BROADCAST` in either framing the way firmware does: the size field says 0x27
    /// whatever the name's length.
    pub fn discovery(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| {
            let s = me.state();
            if s.offline || !d.starts_with(&[0xFF, 0xFF, 0x12]) {
                return vec![];
            }
            let mut a = vec![0xFF, 0xFF, 0x12, 0x00, 0x27];
            a.extend(s.mac);
            a.extend(s.ip);
            a.extend(45000u16.to_be_bytes());
            let name = format!("{}-WIFI8B0F V3.1.2", s.model);
            a.push(name.len() as u8);
            a.extend(name.as_bytes());
            let sum = a[2..].iter().fold(0u8, |c, b| c.wrapping_add(*b));
            a.push(sum);
            vec![a]
        }
    }
}

impl FakeHttp for Ecowitt {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.path.clone());
        if s.offline {
            return Resp::text(503, "offline");
        }
        match r.path.as_str() {
            "/get_version" => Resp::json(
                200,
                &json!({ "version": format!("Version: {}_V3.1.2", s.model), "newVersion": "0", "platform": "ecowitt" }),
            ),
            "/get_network_info" => Resp::json(
                200,
                &json!({ "mac": Self::mac_text(&s), "ehtIpType": "1", "ssid": "home", "wifi_pwd": "c2VjcmV0" }),
            ),
            "/get_livedata_info" => Resp::json(
                200,
                &json!({
                    "common_list": [
                        { "id": "0x02", "val": format!("{:.1}", s.outdoor), "unit": "C" },
                        { "id": "0x07", "val": "61%" },
                        { "id": "3", "val": format!("{:.1}", s.outdoor - 0.5), "unit": "C" },
                        { "id": "0x0B", "val": "3.2 m/s" },
                        { "id": "0x0C", "val": "5.1 m/s" },
                        { "id": "0x0A", "val": "245" },
                        { "id": "0x15", "val": "267.25 W/m2" },
                        { "id": "0x17", "val": "2" }
                    ],
                    "rain": [
                        { "id": "0x0E", "val": "1.2 mm/Hr" },
                        { "id": "0x10", "val": format!("{:.1} mm", s.rain_today) },
                        { "id": "0x13", "val": "612.0 mm", "battery": "4" }
                    ],
                    "wh25": [{ "intemp": "21.4", "unit": "C", "inhumi": "44%", "abs": "1001.3 hPa", "rel": "1013.2 hPa" }],
                    "ch_aisle": [{ "channel": "2", "name": "Garage", "battery": s.wh31_battery.to_string(), "temp": "8.0", "unit": "C", "humidity": "70%" }],
                    "ch_soil": [{ "channel": "1", "name": "", "battery": "5", "humidity": "31%" }],
                    "ch_leak": [{ "channel": "1", "name": "Under the sink", "battery": "4", "status": if s.leaking { "Leaking" } else { "Normal" } }]
                }),
            ),
            _ => Resp::not_found(),
        }
    }
}
