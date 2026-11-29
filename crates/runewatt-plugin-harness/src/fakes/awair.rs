//! A simulated Awair monitor with the Local API: `GET /air-data/latest` and
//! `GET /settings/config/data`.

use runewatt_lan::{FakeHttp, MdnsService, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    pub uuid: String,
    pub mac: String,
    /// What `/air-data/latest` answers.
    pub data: Value,
    /// The Local API is off: everything 404s.
    pub no_local_api: bool,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Monitor(pub Arc<Mutex<State>>);

impl Monitor {
    /// An Element (`awair-element_<n>`).
    pub fn element(n: u32) -> Self {
        Self::new(
            &format!("awair-element_{n}"),
            json!({ "timestamp": "2026-11-28T20:15:00.000Z", "score": 88, "dew_point": 9.81, "temp": 21.62, "humid": 51.43,
                    "abs_humid": 9.81, "co2": 612, "co2_est": 512, "voc": 145, "voc_baseline": 2537, "voc_h2_raw": 26,
                    "voc_ethanol_raw": 37, "pm25": 4, "pm10_est": 5 }),
        )
    }

    /// An Omni, which also has light and sound.
    pub fn omni(n: u32) -> Self {
        Self::new(
            &format!("awair-omni_{n}"),
            json!({ "timestamp": "2026-11-28T20:15:00.000Z", "score": 92, "dew_point": 8.2, "temp": 20.1, "humid": 48.0,
                    "abs_humid": 8.4, "co2": 540, "voc": 90, "pm25": 2, "pm10_est": 3, "lux": 220.5, "spl_a": 41.2 }),
        )
    }

    fn new(uuid: &str, data: Value) -> Self {
        let n: u32 = uuid.rsplit('_').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        Monitor(Arc::new(Mutex::new(State {
            uuid: uuid.into(),
            mac: format!("70:88:6B:14:{:02X}:{:02X}", (n >> 8) & 0xff, n & 0xff),
            data,
            no_local_api: false,
            offline: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Its mDNS announcement at `ip`.
    pub fn mdns(&self, ip: &str) -> MdnsService {
        let s = self.state();
        let kind = if s.uuid.starts_with("awair-omni") { "OMNI" } else { "ELEM" };
        let tail: String = s.mac.replace(':', "")[6..].to_string();
        MdnsService {
            instance_name: format!("AWAIR-{kind}-{tail}"),
            service_type: "_http._tcp.local.".into(),
            hostname: format!("awair-{}.local.", tail.to_ascii_lowercase()),
            addresses: vec![ip.into()],
            port: 80,
            txt: vec![],
        }
    }
}

/// Some other HTTP service on the network (a printer, say).
pub fn printer(ip: &str) -> MdnsService {
    MdnsService {
        instance_name: "Office Printer".into(),
        service_type: "_http._tcp.local.".into(),
        hostname: "printer.local.".into(),
        addresses: vec![ip.into()],
        port: 80,
        txt: vec![],
    }
}

impl FakeHttp for Monitor {
    fn handle(&mut self, r: &Req) -> Resp {
        let s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if s.no_local_api {
            return Resp::not_found();
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/settings/config/data") => Resp::json(
                200,
                &json!({ "device_uuid": s.uuid, "wifi_mac": s.mac, "ssid": "home", "ip": "", "netmask": "255.255.255.0",
                         "gateway": "", "fw_version": "1.4.0", "timezone": "America/Chicago", "display": "score",
                         "led": { "mode": "auto", "brightness": 179 }, "voc_feature_set": 34 }),
            ),
            ("GET", "/air-data/latest") => Resp::json(200, &s.data),
            _ => Resp::not_found(),
        }
    }
}
