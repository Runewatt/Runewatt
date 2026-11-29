//! A simulated Roku TV or player: the ECP subset on port 8060 (`/query/device-info`,
//! `/query/active-app`, `/query/apps`, `/query/media-player`, `POST /keypress/<key>`,
//! `POST /launch/<id>`).

use runewatt_lan::{FakeHttp, Req, Resp, SsdpResponse};
use std::sync::{Arc, Mutex};

pub struct State {
    pub name: String,
    pub serial: String,
    pub is_tv: bool,
    /// `PowerOn`, or `DisplayOff` for a TV in standby.
    pub power: String,
    /// (id, name).
    pub apps: Vec<(String, String)>,
    /// The app showing; None on the home screen.
    pub active: Option<String>,
    /// `play`, `pause`, `close` ...
    pub player: String,
    pub position_ms: u64,
    /// Every key pressed, in order.
    pub keys: Vec<String>,
    pub launched: Vec<String>,
    pub volume: i32,
    pub offline: bool,
    /// Answers commands with 403, as when "Control by mobile apps" is off.
    pub locked: bool,
}

#[derive(Clone)]
pub struct Device(pub Arc<Mutex<State>>);

impl Device {
    pub fn new(name: &str, serial: &str, is_tv: bool) -> Self {
        Device(Arc::new(Mutex::new(State {
            name: name.into(),
            serial: serial.into(),
            is_tv,
            power: "PowerOn".into(),
            apps: vec![
                ("12".into(), "Netflix".into()),
                ("837".into(), "YouTube".into()),
                ("2285".into(), "Hulu & Live".into()),
            ],
            active: None,
            player: "close".into(),
            position_ms: 0,
            keys: vec![],
            launched: vec![],
            volume: 10,
            offline: false,
            locked: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Its answer to an SSDP search for `roku:ecp` from `ip`.
    pub fn ssdp(&self, ip: &str) -> SsdpResponse {
        let s = self.state();
        SsdpResponse {
            address: ip.into(),
            location: format!("http://{ip}:8060/"),
            search_target: "roku:ecp".into(),
            usn: format!("uuid:roku:ecp:{}", s.serial),
            server: Some("Roku/12.5.0 UPnP/1.0 Roku/12.5.0".into()),
            headers: vec![],
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

impl FakeHttp for Device {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        let on = s.power == "PowerOn";
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/query/device-info") => {
                let power = if s.is_tv { format!("<power-mode>{}</power-mode>", s.power) } else { String::new() };
                Resp::xml(&format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<device-info>\n<udn>29380000-0000-1000-8000-{serial}</udn>\n\
                     <serial-number>{serial}</serial-number>\n<device-id>S0A{serial}</device-id>\n<vendor-name>{vendor}</vendor-name>\n\
                     <model-name>{model}</model-name>\n<friendly-device-name>{name}</friendly-device-name>\n\
                     <user-device-name>{name}</user-device-name>\n<is-tv>{tv}</is-tv>\n<software-version>12.5.0</software-version>\n\
                     {power}\n</device-info>",
                    serial = s.serial,
                    vendor = if s.is_tv { "TCL" } else { "Roku" },
                    model = if s.is_tv { "TCL Roku TV" } else { "Roku Ultra" },
                    name = esc(&s.name),
                    tv = s.is_tv,
                ))
            }
            ("GET", "/query/apps") => {
                let apps: String = s
                    .apps
                    .iter()
                    .map(|(id, n)| format!("\t<app id=\"{id}\" type=\"appl\" version=\"1.0.0\">{}</app>\n", esc(n)))
                    .collect();
                Resp::xml(&format!("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<apps>\n{apps}</apps>"))
            }
            ("GET", "/query/active-app") => {
                let app = match s.active.as_ref().and_then(|a| s.apps.iter().find(|(id, _)| id == a)) {
                    Some((id, n)) => format!("<app id=\"{id}\" type=\"appl\" version=\"1.0.0\">{}</app>", esc(n)),
                    None => "<app>Roku</app>".into(),
                };
                Resp::xml(&format!("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<active-app>\n\t{app}\n</active-app>"))
            }
            ("GET", "/query/media-player") => Resp::xml(&format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<player error=\"false\" state=\"{}\">\n\t<plugin bandwidth=\"10 bps\" id=\"{}\" name=\"x\"/>\n\
                 \t<format audio=\"aac\" video=\"hevc\"/>\n\t<position>{} ms</position>\n\t<duration>5400000 ms</duration>\n</player>",
                s.player,
                s.active.clone().unwrap_or_default(),
                s.position_ms
            )),
            ("POST", p) if s.locked && (p.starts_with("/keypress/") || p.starts_with("/launch/")) => {
                Resp::text(403, "ECP command not allowed")
            }
            ("POST", p) if p.starts_with("/keypress/") => {
                let key = p["/keypress/".len()..].to_string();
                match key.as_str() {
                    "PowerOn" => s.power = "PowerOn".into(),
                    "PowerOff" if s.is_tv => {
                        s.power = "DisplayOff".into();
                        s.active = None;
                        s.player = "close".into();
                    }
                    "Home" if on => {
                        s.active = None;
                        s.player = "close".into();
                    }
                    "Play" if on && s.active.is_some() => {
                        s.player = if s.player == "play" { "pause".into() } else { "play".into() }
                    }
                    "VolumeUp" if s.is_tv => s.volume += 1,
                    "VolumeDown" if s.is_tv => s.volume -= 1,
                    _ => {}
                }
                s.keys.push(key);
                Resp::text(200, "")
            }
            ("POST", p) if p.starts_with("/launch/") => {
                let id = p["/launch/".len()..].to_string();
                if !s.apps.iter().any(|(a, _)| *a == id) {
                    return Resp::not_found();
                }
                s.power = "PowerOn".into();
                s.active = Some(id.clone());
                s.player = "play".into();
                s.launched.push(id);
                Resp::text(200, "")
            }
            _ => Resp::not_found(),
        }
    }
}
