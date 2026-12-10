//! Simulated Denon / Marantz AV receiver speaking the text control protocol on TCP 23.

use runewatt_lan::FakeTcpSession;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default)]
pub struct ZoneState {
    pub on: bool,
    pub volume: String,
    pub muted: bool,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct State {
    pub main: ZoneState,
    pub sound_mode: String,
    /// Zone 2 and 3, when the receiver has them.
    pub zones: Vec<ZoneState>,
    pub name: Option<String>,
    /// `SSFUN` names; empty on older receivers, which then don't answer `SSFUN ?`.
    pub names: Vec<(String, String)>,
    pub unused: Vec<String>,
    pub connections: u32,
    /// Every command that set something, in order.
    pub ops: Vec<String>,
}

#[derive(Clone)]
pub struct Receiver(pub Arc<Mutex<State>>);

impl Receiver {
    /// A newer receiver with Zone 2, named inputs and one input marked unused.
    pub fn avr_x() -> Self {
        Receiver(Arc::new(Mutex::new(State {
            main: ZoneState { on: true, volume: "455".into(), muted: false, source: "SAT/CBL".into() },
            sound_mode: "DOLBY ATMOS".into(),
            zones: vec![ZoneState { on: false, volume: "30".into(), muted: false, source: "TUNER".into() }],
            name: Some("Living Room".into()),
            names: vec![
                ("CD".into(), "CD".into()),
                ("SAT/CBL".into(), "Cable box".into()),
                ("GAME".into(), "PlayStation".into()),
                ("TUNER".into(), "Tuner".into()),
                ("BT".into(), "Bluetooth".into()),
            ],
            unused: vec!["CD".into()],
            connections: 0,
            ops: vec![],
        })))
    }

    /// An older receiver: main zone only, no input names, no friendly name.
    pub fn classic() -> Self {
        Receiver(Arc::new(Mutex::new(State {
            main: ZoneState { on: false, volume: "40".into(), muted: false, source: "DVD".into() },
            sound_mode: "STEREO".into(),
            zones: vec![],
            name: None,
            names: vec![],
            unused: vec![],
            connections: 0,
            ops: vec![],
        })))
    }

    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    /// Factory for `FakeNet::tcp`.
    pub fn factory(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let r = self.clone();
        move || {
            r.0.lock().unwrap().connections += 1;
            Box::new(Session { r: r.clone(), buf: vec![] })
        }
    }
}

struct Session {
    r: Receiver,
    buf: Vec<u8>,
}

fn step(volume: &str, up: bool) -> String {
    let v: f64 =
        if volume.len() == 3 { volume.parse::<f64>().unwrap_or(0.0) / 10.0 } else { volume.parse().unwrap_or(0.0) };
    let v = (v + if up { 0.5 } else { -0.5 }).clamp(0.0, 98.0);
    let half = (v * 2.0).round() as u32;
    if half.is_multiple_of(2) { format!("{:02}", half / 2) } else { format!("{:02}5", half / 2) }
}

impl Session {
    fn command(&mut self, cmd: &str) -> Vec<String> {
        let mut s = self.r.0.lock().unwrap();
        let s = &mut *s;
        let zone_lines = |p: &str, z: &ZoneState| {
            vec![
                format!("{p}{}", if z.on { "ON" } else { "OFF" }),
                format!("{p}{}", z.source),
                format!("{p}{}", z.volume),
            ]
        };
        match cmd {
            "PW?" => {
                return vec![if s.main.on || s.zones.iter().any(|z| z.on) {
                    "PWON".into()
                } else {
                    "PWSTANDBY".into()
                }];
            }
            "ZM?" => return vec![format!("ZM{}", if s.main.on { "ON" } else { "OFF" })],
            "MV?" => return vec![format!("MV{}", s.main.volume), "MVMAX 98".into()],
            "MU?" => return vec![format!("MU{}", if s.main.muted { "ON" } else { "OFF" })],
            "SI?" => return vec![format!("SI{}", s.main.source), "SVOFF".into()],
            "MS?" => return vec![format!("MS{}", s.sound_mode)],
            "NSFRN ?" => return s.name.iter().map(|n| format!("NSFRN {n}")).collect(),
            "SSFUN ?" => {
                if s.names.is_empty() {
                    return vec![];
                }
                let mut out: Vec<String> = s.names.iter().map(|(c, n)| format!("SSFUN{c} {n}")).collect();
                out.push("SSFUN END".into());
                return out;
            }
            "SSSOD ?" => {
                if s.names.is_empty() {
                    return vec![];
                }
                let mut out: Vec<String> = s
                    .names
                    .iter()
                    .map(|(c, _)| format!("SSSOD{c} {}", if s.unused.contains(c) { "DEL" } else { "USE" }))
                    .collect();
                out.push("SSSOD END".into());
                return out;
            }
            "CV?" => return vec!["CVFL 50".into(), "CVFR 50".into(), "CVEND".into()],
            _ => {}
        }
        for (i, p) in ["Z2", "Z3"].iter().enumerate() {
            let Some(rest) = cmd.strip_prefix(p) else { continue };
            if i >= s.zones.len() {
                return vec![];
            }
            if rest != "?" && rest != "MU?" {
                s.ops.push(cmd.to_string());
            }
            let z = &mut s.zones[i];
            match rest {
                "?" => return zone_lines(p, z),
                "MU?" => return vec![format!("{p}MU{}", if z.muted { "ON" } else { "OFF" })],
                "ON" => z.on = true,
                "OFF" => z.on = false,
                "MUON" => z.muted = true,
                "MUOFF" => z.muted = false,
                "UP" => z.volume = step(&z.volume, true),
                "DOWN" => z.volume = step(&z.volume, false),
                r if r.bytes().all(|b| b.is_ascii_digit()) => z.volume = r.to_string(),
                r => z.source = r.to_string(),
            }
            return zone_lines(p, z);
        }
        s.ops.push(cmd.to_string());
        let m = &mut s.main;
        if let Some(rest) = cmd.strip_prefix("ZM") {
            m.on = rest == "ON";
            return vec![cmd.to_string()];
        }
        if let Some(rest) = cmd.strip_prefix("MV") {
            m.volume = match rest {
                "UP" => step(&m.volume, true),
                "DOWN" => step(&m.volume, false),
                r => r.to_string(),
            };
            return vec![format!("MV{}", m.volume), "MVMAX 98".into()];
        }
        if let Some(rest) = cmd.strip_prefix("MU") {
            m.muted = rest == "ON";
            return vec![cmd.to_string()];
        }
        if let Some(rest) = cmd.strip_prefix("SI") {
            m.source = rest.to_string();
            return vec![cmd.to_string()];
        }
        if let Some(rest) = cmd.strip_prefix("MS") {
            // A category answers with what it picked.
            s.sound_mode = match rest {
                "MOVIE" => "DOLBY SURROUND".into(),
                "MUSIC" => "MCH STEREO".into(),
                r => r.to_string(),
            };
            return vec![format!("MS{}", s.sound_mode)];
        }
        vec![]
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\r') {
            let frame: Vec<u8> = self.buf.drain(..=pos).collect();
            let cmd = String::from_utf8_lossy(&frame[..frame.len() - 1]).to_string();
            for line in self.command(&cmd) {
                out.extend_from_slice(line.as_bytes());
                out.push(b'\r');
            }
        }
        Some(out)
    }
}
