//! Simulated game consoles and Steam machines answering their discovery requests: a
//! PlayStation (DDP on 987 and 9302), an Xbox (SmartGlass on 5050, with a certificate naming
//! its Live ID, and the power-on request) and Steam (in-home streaming on 27036). Register
//! each with `FakeNet::udp(ip, port, console.device())` for every port in [`Console::ports`].

use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    PlayStation,
    Xbox,
    SteamDeck,
    SteamPc,
}

#[derive(Debug, Clone)]
pub struct State {
    pub kind: Kind,
    pub name: String,
    /// PlayStation host id, Xbox Live ID.
    pub id: String,
    /// `on`, `standby` (PlayStation rest mode, Xbox instant-on) or `off`.
    pub power: &'static str,
    /// The game running.
    pub playing: Option<String>,
    /// Power-on requests it got (the Live ID in each).
    pub power_ons: Vec<String>,
    /// Steam: the MAC addresses it reports, as Windows spells them.
    pub macs: Vec<String>,
}

#[derive(Clone)]
pub struct Console(pub Arc<Mutex<State>>);

impl Console {
    fn new(kind: Kind, name: &str, id: &str) -> Self {
        Console(Arc::new(Mutex::new(State {
            kind,
            name: name.into(),
            id: id.into(),
            power: "on",
            playing: None,
            power_ons: vec![],
            macs: vec![],
        })))
    }
    pub fn playstation(name: &str, host_id: &str) -> Self {
        Self::new(Kind::PlayStation, name, host_id)
    }
    pub fn xbox(name: &str, live_id: &str) -> Self {
        Self::new(Kind::Xbox, name, live_id)
    }
    pub fn steam_deck(name: &str) -> Self {
        Self::new(Kind::SteamDeck, name, "")
    }
    /// A PC running Steam, with one network card and a virtual adapter of all zeros.
    pub fn steam_pc(name: &str) -> Self {
        let c = Self::new(Kind::SteamPc, name, "");
        c.0.lock().unwrap().macs = vec!["D8-BB-C1-0A-0B-0C".into(), "00-00-00-00-00-00".into()];
        c
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set_power(&self, power: &'static str) {
        self.0.lock().unwrap().power = power;
    }
    pub fn play(&self, game: Option<&str>) {
        self.0.lock().unwrap().playing = game.map(str::to_owned);
    }
    /// The ports it answers on.
    pub fn ports(&self) -> Vec<u16> {
        match self.state().kind {
            Kind::PlayStation => vec![987, 9302],
            Kind::Xbox => vec![5050],
            Kind::SteamDeck | Kind::SteamPc => vec![27036],
        }
    }

    /// The responder for `FakeNet::udp`.
    pub fn device(&self) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        move |d: &[u8]| me.answer(d).into_iter().collect()
    }

    fn answer(&self, d: &[u8]) -> Option<Vec<u8>> {
        let mut s = self.0.lock().unwrap();
        match s.kind {
            Kind::PlayStation if d.starts_with(b"SRCH") => {
                let status = match s.power {
                    "on" => "200 Ok",
                    "standby" => "620 Server Standby",
                    _ => return None,
                };
                let mut a = format!(
                    "HTTP/1.1 {status}\nhost-id:{}\nhost-type:PS5\nhost-name:{}\nsystem-version:09400004\n",
                    s.id, s.name
                );
                if let Some(g) = s.playing.as_ref().filter(|_| s.power == "on") {
                    a.push_str(&format!("running-app-name:{g}\nrunning-app-titleid:PPSA00001\n"));
                }
                Some(a.into_bytes())
            }
            Kind::Xbox if d.starts_with(&[0xDD, 0x02]) => {
                let n = u16::from_be_bytes([*d.get(6)?, *d.get(7)?]) as usize;
                let id = String::from_utf8_lossy(d.get(8..8 + n)?).into_owned();
                s.power_ons.push(id.clone());
                if s.power == "standby" && id == s.id {
                    s.power = "on";
                }
                None
            }
            Kind::Xbox if d.starts_with(&[0xDD, 0x00]) && s.power == "on" => {
                let mut a = vec![0xDD, 0x01, 0, 0, 0, 2, 0, 0, 0, 0, 0, 1];
                for t in [s.name.as_str(), "DE7A1L5-0000"] {
                    a.extend((t.len() as u16).to_be_bytes());
                    a.extend(t.as_bytes());
                    a.push(0);
                }
                a.extend([0, 0, 0, 0]);
                let cert = certificate(&s.id);
                a.extend((cert.len() as u16).to_be_bytes());
                a.extend(cert);
                Some(a)
            }
            Kind::SteamDeck | Kind::SteamPc if d.starts_with(&STEAM_MAGIC) && s.power == "on" => {
                let mut header = Vec::new();
                varint_field(&mut header, 1, 99);
                varint_field(&mut header, 2, 1);
                varint_field(&mut header, 3, 0x5eed);
                let mut body = Vec::new();
                bytes_field(&mut body, 4, s.name.as_bytes());
                varint_field(&mut body, 7, if s.kind == Kind::SteamDeck { (-203i64) as u64 } else { 20 });
                bytes_field(&mut body, 9, &[9, 1, 2, 3, 4, 5, 6, 7, 8]);
                varint_field(&mut body, 14, u64::from(s.playing.is_some()));
                for m in &s.macs {
                    bytes_field(&mut body, 15, m.as_bytes());
                }
                varint_field(&mut body, 24, u64::from(s.kind == Kind::SteamDeck));
                let mut p = STEAM_MAGIC.to_vec();
                p.extend((header.len() as u32).to_le_bytes());
                p.extend(header);
                p.extend((body.len() as u32).to_le_bytes());
                p.extend(body);
                Some(p)
            }
            _ => None,
        }
    }
}

const STEAM_MAGIC: [u8; 8] = [0xFF, 0xFF, 0xFF, 0xFF, 0x21, 0x4C, 0x5F, 0xA0];

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn varint_field(out: &mut Vec<u8>, field: u64, v: u64) {
    put_varint(out, field << 3);
    put_varint(out, v);
}

fn bytes_field(out: &mut Vec<u8>, field: u64, b: &[u8]) {
    put_varint(out, (field << 3) | 2);
    put_varint(out, b.len() as u64);
    out.extend(b);
}

fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    if content.len() < 0x80 {
        out.push(content.len() as u8);
    } else {
        out.push(0x82);
        out.extend((content.len() as u16).to_be_bytes());
    }
    out.extend(content);
    out
}

/// Just enough of a certificate for its subject's common name to be `cn`: version, serial,
/// algorithm, an issuer named "Xbox Device CA", validity, subject.
fn certificate(cn: &str) -> Vec<u8> {
    let name = |cn: &str| {
        let pair = [der(0x06, &[0x55, 0x04, 0x03]), der(0x0c, cn.as_bytes())].concat();
        der(0x30, &der(0x31, &der(0x30, &pair)))
    };
    let tbs = [
        der(0xA0, &der(0x02, &[2])),
        der(0x02, &[1]),
        der(0x30, &der(0x06, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02])),
        name("Xbox Device CA"),
        der(0x30, &[]),
        name(cn),
    ]
    .concat();
    der(0x30, &der(0x30, &tbs))
}
