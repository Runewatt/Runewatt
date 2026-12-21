//! Simulated ESPHome devices speaking the native API, plaintext or Noise
//! (the Noise side uses the `snow` crate, independent of the plugin's own
//! handshake code). Fixtures: a ratgdo garage controller, a Bluetooth
//! proxy with a few sensors and actuators, and a TECHO5 Echo Show (selects,
//! text, a media player, an update, an event, actions, and the Home Assistant
//! states and actions it asks for), also as one waiting to be added.

use runewatt_lan::FakeTcpSession;
use runewatt_lan::MdnsService;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum F {
    B(bool),
    U(u64),
    X(u32), // fixed32
    F(f32),
    S(String),
    Packed(Vec<u64>),
    Rep(Vec<u64>),
    /// repeated string
    Strs(Vec<String>),
    /// repeated embedded message
    M(Vec<Fields>),
}

pub type Fields = BTreeMap<u32, F>;

fn varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

pub fn encode(fields: &Fields) -> Vec<u8> {
    let mut out = vec![];
    for (n, f) in fields {
        let tag = |out: &mut Vec<u8>, wt: u64| varint(out, ((*n as u64) << 3) | wt);
        match f {
            F::B(b) => {
                tag(&mut out, 0);
                varint(&mut out, *b as u64);
            }
            F::U(v) => {
                tag(&mut out, 0);
                varint(&mut out, *v);
            }
            F::X(v) => {
                tag(&mut out, 5);
                out.extend(v.to_le_bytes());
            }
            F::F(v) => {
                tag(&mut out, 5);
                out.extend(v.to_le_bytes());
            }
            F::S(s) => {
                tag(&mut out, 2);
                varint(&mut out, s.len() as u64);
                out.extend(s.as_bytes());
            }
            F::Packed(vs) => {
                let mut body = vec![];
                for v in vs {
                    varint(&mut body, *v);
                }
                tag(&mut out, 2);
                varint(&mut out, body.len() as u64);
                out.extend(body);
            }
            F::Rep(vs) => {
                for v in vs {
                    tag(&mut out, 0);
                    varint(&mut out, *v);
                }
            }
            F::Strs(vs) => {
                for v in vs {
                    tag(&mut out, 2);
                    varint(&mut out, v.len() as u64);
                    out.extend(v.as_bytes());
                }
            }
            F::M(ms) => {
                for m in ms {
                    let body = encode(m);
                    tag(&mut out, 2);
                    varint(&mut out, body.len() as u64);
                    out.extend(body);
                }
            }
        }
    }
    out
}

/// Decoded command: field -> raw value (varint as u64, fixed32 as f32 bits / u32, bytes), the
/// last of each field; every value of each field, in order, in `.1`.
#[derive(Debug, Clone, Default)]
pub struct Cmd(pub BTreeMap<u32, (u64, Vec<u8>)>, pub BTreeMap<u32, Vec<(u64, Vec<u8>)>>);

impl Cmd {
    fn parse(b: &[u8]) -> Cmd {
        let mut m = BTreeMap::new();
        let mut all: BTreeMap<u32, Vec<(u64, Vec<u8>)>> = BTreeMap::new();
        let mut i = 0;
        let rd = |b: &[u8], i: &mut usize| {
            let mut v = 0u64;
            let mut s = 0;
            while *i < b.len() {
                let x = b[*i];
                *i += 1;
                v |= ((x & 0x7f) as u64) << s;
                s += 7;
                if x & 0x80 == 0 {
                    break;
                }
            }
            v
        };
        while i < b.len() {
            let tag = rd(b, &mut i);
            let (n, wt) = ((tag >> 3) as u32, tag & 7);
            match wt {
                0 => {
                    let v = rd(b, &mut i);
                    m.insert(n, (v, vec![]));
                }
                5 => {
                    let v = u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
                    i += 4;
                    m.insert(n, (v as u64, vec![]));
                }
                2 => {
                    let l = rd(b, &mut i) as usize;
                    m.insert(n, (0, b[i..i + l].to_vec()));
                    i += l;
                }
                _ => break,
            }
            all.entry(n).or_default().push(m[&n].clone());
        }
        Cmd(m, all)
    }
    /// Every embedded message in field `n`, in order.
    pub fn msgs(&self, n: u32) -> Vec<Cmd> {
        self.1.get(&n).into_iter().flatten().map(|(_, b)| Cmd::parse(b)).collect()
    }
    /// Every value of a repeated varint field `n`.
    pub fn us(&self, n: u32) -> Vec<u64> {
        self.1.get(&n).into_iter().flatten().map(|(v, _)| *v).collect()
    }
    /// Every string of a repeated field `n`.
    pub fn ss(&self, n: u32) -> Vec<String> {
        self.1.get(&n).into_iter().flatten().map(|(_, b)| String::from_utf8_lossy(b).to_string()).collect()
    }
    /// Field `n` as a zigzag sint.
    pub fn sint(&self, n: u32) -> i64 {
        let v = self.u(n);
        ((v >> 1) as i64) ^ -((v & 1) as i64)
    }
    pub fn u(&self, n: u32) -> u64 {
        self.0.get(&n).map(|x| x.0).unwrap_or(0)
    }
    pub fn b(&self, n: u32) -> bool {
        self.u(n) != 0
    }
    pub fn f(&self, n: u32) -> f32 {
        f32::from_bits(self.u(n) as u32)
    }
    pub fn s(&self, n: u32) -> String {
        self.0.get(&n).map(|x| String::from_utf8_lossy(&x.1).to_string()).unwrap_or_default()
    }
}

struct Sess {
    out: VecDeque<(u16, Vec<u8>)>,
    subscribed: bool,
    ble: bool,
    closed: bool,
    /// It sent SubscribeHomeassistantServices (34): it hears the device's actions and events.
    ha_services: bool,
}

pub struct State {
    pub name: String,
    pub friendly: String,
    pub mac: String,
    pub project: String,
    pub psk: Option<[u8; 32]>,
    pub password: Option<String>,
    pub ble_flags: u32,
    /// (list message type, fields)
    pub entities: Vec<(u16, Fields)>,
    /// key -> (state message type, fields)
    pub states: BTreeMap<u32, (u16, Fields)>,
    pub commands: Vec<(u16, Cmd)>,
    pub time_received: Option<u32>,
    pub pings_from_client: u32,
    pub handshake_failures: u32,
    /// Waiting to be added: it takes the all-zeros key and a new one (124), and says so over mDNS.
    pub provisioning: bool,
    /// The key text a client gave it (NoiseEncryptionSetKeyRequest).
    pub key_set: Option<String>,
    /// What it asks the client to follow: (entity, attribute, once), sent after 38.
    pub wants: Vec<(String, String, bool)>,
    /// HomeAssistantStateResponse (40) received: (entity, state, attribute).
    pub ha_states: Vec<(String, String, String)>,
    /// HomeassistantActionResponse (130) received.
    pub ha_replies: Vec<Cmd>,
    sessions: BTreeMap<u64, Sess>,
    next: u64,
}

#[derive(Clone)]
pub struct Device(pub Arc<Mutex<State>>);

fn fields(v: &[(u32, F)]) -> Fields {
    v.iter().cloned().collect()
}
fn s(x: &str) -> F {
    F::S(x.into())
}

impl Device {
    fn new(name: &str, friendly: &str, mac: &str, project: &str, psk: Option<[u8; 32]>, ble_flags: u32) -> Self {
        Device(Arc::new(Mutex::new(State {
            name: name.into(),
            friendly: friendly.into(),
            mac: mac.into(),
            project: project.into(),
            psk,
            password: None,
            ble_flags,
            entities: vec![],
            states: BTreeMap::new(),
            commands: vec![],
            time_received: None,
            pings_from_client: 0,
            handshake_failures: 0,
            provisioning: false,
            key_set: None,
            wants: vec![],
            ha_states: vec![],
            ha_replies: vec![],
            sessions: BTreeMap::new(),
            next: 0,
        })))
    }

    fn add(&self, list_ty: u16, list: Fields, state_ty: u16, state: Fields) {
        let mut st = self.0.lock().unwrap();
        let key = match list.get(&2) {
            Some(F::X(k)) => *k,
            _ => panic!("entity without key"),
        };
        st.entities.push((list_ty, list));
        if state_ty != 0 {
            let mut state = state;
            state.insert(1, F::X(key));
            st.states.insert(key, (state_ty, state));
        }
    }

    /// ratgdo v2.5i with the ESPHome firmware, API encryption on.
    pub fn ratgdo(psk: [u8; 32]) -> Self {
        let d = Device::new("ratgdov25i-1a2b3c", "Garage Door", "AA:BB:CC:1A:2B:3C", "ratgdo.esphome", Some(psk), 0);
        d.add(
            13,
            fields(&[
                (1, s("door")),
                (2, F::X(0x1001)),
                (3, s("Door")),
                (6, F::B(true)),
                (8, s("garage")),
                (12, F::B(true)),
            ]),
            22,
            fields(&[(3, F::F(0.0)), (5, F::U(0))]),
        );
        d.add(
            15,
            fields(&[(1, s("light")), (2, F::X(0x1002)), (3, s("Light")), (12, F::Rep(vec![1]))]),
            24,
            fields(&[(2, F::B(false))]),
        );
        d.add(
            58,
            fields(&[(1, s("lock_remotes")), (2, F::X(0x1003)), (3, s("Lock remotes"))]),
            59,
            fields(&[(2, F::U(2))]),
        );
        d.add(
            12,
            fields(&[(1, s("obstruction")), (2, F::X(0x1004)), (3, s("Obstruction")), (5, s("problem"))]),
            21,
            fields(&[(2, F::B(false))]),
        );
        d.add(
            12,
            fields(&[(1, s("motion")), (2, F::X(0x1005)), (3, s("Motion")), (5, s("motion"))]),
            21,
            fields(&[(2, F::B(false))]),
        );
        d.add(
            16,
            fields(&[
                (1, s("openings")),
                (2, F::X(0x1006)),
                (3, s("Openings")),
                (6, s("openings")),
                (7, F::U(0)),
                (10, F::U(2)),
            ]),
            25,
            fields(&[(2, F::F(1234.0))]),
        );
        d.add(61, fields(&[(1, s("sync")), (2, F::X(0x1007)), (3, s("Sync")), (7, F::U(1))]), 0, Fields::new());
        d.add(
            49,
            fields(&[
                (1, s("opening_duration")),
                (2, F::X(0x1008)),
                (3, s("Opening duration")),
                (6, F::F(0.0)),
                (7, F::F(60.0)),
                (8, F::F(0.1)),
                (10, F::U(1)),
                (11, s("s")),
            ]),
            50,
            fields(&[(2, F::F(14.5))]),
        );
        d
    }

    /// An ESP32 Bluetooth proxy that also has a few things wired to it (plaintext API).
    pub fn proxy() -> Self {
        let d = Device::new("living-room-proxy", "Living Room Proxy", "11:22:33:44:55:66", "", None, 1 | 32);
        d.add(
            16,
            fields(&[
                (1, s("temperature")),
                (2, F::X(0x2001)),
                (3, s("Temperature")),
                (6, s("°C")),
                (7, F::U(1)),
                (9, s("temperature")),
                (10, F::U(1)),
            ]),
            25,
            fields(&[(2, F::F(21.37))]),
        );
        d.add(
            15,
            fields(&[
                (1, s("lamp")),
                (2, F::X(0x2002)),
                (3, s("Lamp")),
                (9, F::F(153.0)),
                (10, F::F(500.0)),
                (12, F::Packed(vec![11, 35])),
            ]),
            24,
            fields(&[(2, F::B(true)), (3, F::F(0.5)), (8, F::F(250.0)), (11, F::U(11))]),
        );
        d.add(17, fields(&[(1, s("relay")), (2, F::X(0x2003)), (3, s("Relay"))]), 26, fields(&[(2, F::B(false))]));
        d.add(
            46,
            fields(&[
                (1, s("heat_pump")),
                (2, F::X(0x2004)),
                (3, s("Heat pump")),
                (5, F::B(true)),
                (7, F::Rep(vec![0, 3, 2, 6])),
                (8, F::F(16.0)),
                (9, F::F(30.0)),
                (10, F::F(0.5)),
                (12, F::B(true)),
            ]),
            47,
            fields(&[(2, F::U(3)), (3, F::F(20.5)), (4, F::F(22.0)), (8, F::U(3))]),
        );
        d.add(
            14,
            fields(&[(1, s("fan")), (2, F::X(0x2005)), (3, s("Fan")), (6, F::B(true)), (8, F::U(3))]),
            23,
            fields(&[(2, F::B(true)), (6, F::U(2))]),
        );
        d.add(
            18,
            fields(&[(1, s("ip")), (2, F::X(0x2006)), (3, s("IP address")), (7, F::U(2))]),
            27,
            fields(&[(2, s("192.168.1.81"))]),
        );
        d
    }

    /// A TECHO5 Echo Show 5 (plaintext API): its settings as selects and text, its speaker, its
    /// firmware, its action button, two actions, and the states it follows.
    pub fn techo5() -> Self {
        let d = Device::new("kitchen-show", "Kitchen Show", "AA:BB:CC:00:11:22", "TECHO5.echo-show-5", None, 0);
        d.add(
            52,
            fields(&[
                (1, s("screen_timeout")),
                (2, F::X(0x5001)),
                (3, s("Screen timeout")),
                (6, F::Strs(vec!["30 s".into(), "1 min".into(), "5 min".into()])),
                (8, F::U(1)),
            ]),
            53,
            fields(&[(2, s("1 min"))]),
        );
        d.add(
            97,
            fields(&[(1, s("greeting")), (2, F::X(0x5002)), (3, s("Greeting")), (8, F::U(1)), (9, F::U(32))]),
            98,
            fields(&[(2, s("Hello"))]),
        );
        d.add(
            63,
            fields(&[
                (1, s("speaker")),
                (2, F::X(0x5003)),
                (3, s("Speaker")),
                (8, F::B(true)),
                // pause, volume set/mute/step, play media, stop, play, announce
                (11, F::U(1 | 4 | 8 | 512 | 1024 | 4096 | 16384 | 1048576)),
            ]),
            64,
            fields(&[(2, F::U(1)), (3, F::F(0.5))]),
        );
        d.add(
            116,
            fields(&[(1, s("firmware")), (2, F::X(0x5004)), (3, s("Firmware")), (8, s("firmware"))]),
            117,
            fields(&[(6, s("v1.6.20")), (7, s("v1.6.21")), (8, s("TECHO5"))]),
        );
        d.add(
            107,
            fields(&[
                (1, s("action_button")),
                (2, F::X(0x5005)),
                (3, s("Action button")),
                (8, s("button")),
                (9, F::Strs(vec!["press".into(), "double_press".into()])),
            ]),
            0,
            Fields::new(),
        );
        let arg = |name: &str, ty: u64, optional: bool| fields(&[(1, s(name)), (2, F::U(ty)), (5, F::B(optional))]);
        d.add(
            41,
            fields(&[
                (1, s("alarm_set")),
                (2, F::X(0x5006)),
                (
                    3,
                    F::M(vec![
                        arg("time", 3, false),
                        arg("repeat", 0, true),
                        arg("volume", 2, true),
                        arg("days", 5, true),
                    ]),
                ),
                (4, F::U(100)),
                (5, s("Sets an alarm.")),
            ]),
            0,
            Fields::new(),
        );
        d.add(41, fields(&[(1, s("status")), (2, F::X(0x5007)), (4, F::U(2))]), 0, Fields::new());
        d.add(41, fields(&[(1, s("chime")), (2, F::X(0x5008))]), 0, Fields::new());
        {
            let mut st = d.0.lock().unwrap();
            st.wants = vec![
                ("weather.home".into(), String::new(), false),
                ("weather.home".into(), "temperature".into(), false),
                ("input_select.scene".into(), "options".into(), false),
                ("sun.sun".into(), String::new(), true),
            ];
        }
        d
    }

    /// The same, newly installed and waiting to be added (TXT api_provisioning=zero-psk).
    pub fn techo5_waiting() -> Self {
        let d = Device::techo5();
        {
            let mut st = d.0.lock().unwrap();
            st.psk = Some([0; 32]);
            st.provisioning = true;
        }
        d
    }

    /// The event entity fires.
    pub fn fire_event(&self, key: u32, event_type: &str) {
        let mut st = self.0.lock().unwrap();
        let bytes = encode(&fields(&[(1, F::X(key)), (2, s(event_type))]));
        for sess in st.sessions.values_mut().filter(|s| s.subscribed && !s.closed) {
            sess.out.push_back((108, bytes.clone()));
        }
    }

    /// The device asks the client to run an action (or fire an event), as it would of Home Assistant.
    pub fn ha_action(&self, request: Fields) {
        let mut st = self.0.lock().unwrap();
        let bytes = encode(&request);
        for sess in st.sessions.values_mut().filter(|s| s.ha_services && !s.closed) {
            sess.out.push_back((35, bytes.clone()));
        }
    }

    pub fn ha_states(&self) -> Vec<(String, String, String)> {
        self.0.lock().unwrap().ha_states.clone()
    }
    pub fn ha_replies(&self) -> Vec<Cmd> {
        self.0.lock().unwrap().ha_replies.clone()
    }

    pub fn mdns(&self, host: &str) -> MdnsService {
        let st = self.0.lock().unwrap();
        let mut txt = vec![
            ("version".into(), "2025.11.0".into()),
            ("mac".into(), st.mac.replace(':', "").to_lowercase()),
            ("platform".into(), "ESP32".into()),
        ];
        if st.provisioning {
            txt.push(("api_encryption_supported".into(), "Noise_NNpsk0_25519_ChaChaPoly_SHA256".into()));
            txt.push(("api_provisioning".into(), "zero-psk".into()));
        } else if st.psk.is_some() {
            txt.push(("api_encryption".into(), "Noise_NNpsk0_25519_ChaChaPoly_SHA256".into()));
        }
        MdnsService {
            instance_name: format!("{}._esphomelib._tcp.local.", st.name),
            service_type: "_esphomelib._tcp.local.".into(),
            hostname: format!("{}.local.", st.name),
            addresses: vec![host.into()],
            port: 6053,
            txt,
        }
    }

    pub fn state(&self, key: u32) -> Fields {
        self.0.lock().unwrap().states[&key].1.clone()
    }
    pub fn last_command(&self, ty: u16) -> Option<Cmd> {
        self.0.lock().unwrap().commands.iter().rev().find(|(t, _)| *t == ty).map(|(_, c)| c.clone())
    }

    /// A change on the device side; pushed to subscribed clients.
    pub fn set(&self, key: u32, field: u32, v: F) {
        let mut st = self.0.lock().unwrap();
        st.states.get_mut(&key).unwrap().1.insert(field, v);
        st.push_state(key);
    }

    pub fn advertise(&self, addr: u64, rssi: i64, data: &[u8]) {
        let mut st = self.0.lock().unwrap();
        let mut adv = vec![];
        let put = |n: u64, wt: u64, out: &mut Vec<u8>| varint(out, (n << 3) | wt);
        put(1, 0, &mut adv);
        varint(&mut adv, addr);
        put(2, 0, &mut adv);
        varint(&mut adv, ((rssi << 1) ^ (rssi >> 63)) as u64);
        put(4, 2, &mut adv);
        varint(&mut adv, data.len() as u64);
        adv.extend(data);
        let mut msg = vec![];
        varint(&mut msg, (1 << 3) | 2);
        varint(&mut msg, adv.len() as u64);
        msg.extend(adv);
        for sess in st.sessions.values_mut().filter(|s| s.ble && !s.closed) {
            sess.out.push_back((93, msg.clone()));
        }
    }

    /// The device pings the client (it does this to detect dead clients).
    pub fn ping_client(&self) {
        for sess in self.0.lock().unwrap().sessions.values_mut() {
            sess.out.push_back((7, vec![]));
        }
    }

    pub fn kick(&self) {
        for sess in self.0.lock().unwrap().sessions.values_mut() {
            sess.closed = true;
        }
    }

    pub fn session(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let me = self.clone();
        move || {
            let id = {
                let mut st = me.0.lock().unwrap();
                st.next += 1;
                let id = st.next;
                st.sessions.insert(
                    id,
                    Sess { out: VecDeque::new(), subscribed: false, ble: false, closed: false, ha_services: false },
                );
                id
            };
            Box::new(Session { dev: me.clone(), id, buf: vec![], transport: None, hello_seen: false })
        }
    }
}

impl State {
    fn push_state(&mut self, key: u32) {
        let (ty, f) = self.states[&key].clone();
        let bytes = encode(&f);
        for sess in self.sessions.values_mut().filter(|s| s.subscribed && !s.closed) {
            sess.out.push_back((ty, bytes.clone()));
        }
    }

    fn set_and_push(&mut self, key: u32, changes: &[(u32, F)]) {
        if let Some((_, f)) = self.states.get_mut(&key) {
            for (n, v) in changes {
                f.insert(*n, v.clone());
            }
        }
        self.push_state(key);
    }

    fn handle(&mut self, sid: u64, ty: u16, payload: &[u8]) -> Result<Vec<(u16, Vec<u8>)>, ()> {
        let c = Cmd::parse(payload);
        let mut out = vec![];
        match ty {
            1 => out.push((
                2,
                encode(&fields(&[
                    (1, F::U(1)),
                    (2, F::U(12)),
                    (3, s("ratgdo (esphome v2025.11.0)")),
                    (4, F::S(self.name.clone())),
                ])),
            )),
            3 => {
                if let Some(pw) = &self.password
                    && c.s(1) != *pw
                {
                    out.push((4, encode(&fields(&[(1, F::B(true))]))));
                    return Ok(out);
                }
            }
            9 => out.push((
                10,
                encode(&fields(&[
                    (1, F::B(self.password.is_some())),
                    (2, F::S(self.name.clone())),
                    (3, F::S(self.mac.clone())),
                    (4, s("2025.11.0")),
                    (6, s("esp32dev")),
                    (8, F::S(self.project.clone())),
                    (13, F::S(self.friendly.clone())),
                    (15, F::U(self.ble_flags as u64)),
                    (16, s("Garage")),
                    (19, F::B(true)),
                ])),
            )),
            11 => {
                for (t, f) in &self.entities {
                    out.push((*t, encode(f)));
                }
                out.push((19, vec![]));
            }
            20 => {
                self.sessions.get_mut(&sid).unwrap().subscribed = true;
                for (t, f) in self.states.values() {
                    out.push((*t, encode(f)));
                }
                out.push((36, vec![])); // devices ask for the time once connected
            }
            37 => self.time_received = Some(c.u(1) as u32),
            7 => {
                self.pings_from_client += 1;
                out.push((8, vec![]));
            }
            8 => {}
            66 => self.sessions.get_mut(&sid).unwrap().ble = c.u(1) & 1 == 1,
            5 => return Err(()),
            34 => self.sessions.get_mut(&sid).unwrap().ha_services = true,
            38 => {
                for (e, a, once) in &self.wants {
                    out.push((39, encode(&fields(&[(1, F::S(e.clone())), (2, F::S(a.clone())), (3, F::B(*once))]))));
                }
            }
            40 => self.ha_states.push((c.s(1), c.s(2), c.s(3))),
            130 => self.ha_replies.push(c.clone()),
            124 => {
                // The new key applies to the next connection; this one keeps its cipher.
                let key = c.s(1);
                let raw = base64_decode(&key);
                let ok = self.provisioning && raw.as_ref().is_some_and(|k| k.len() == 32 && k.iter().any(|b| *b != 0));
                if ok {
                    self.psk = Some(raw.unwrap().try_into().unwrap());
                    self.provisioning = false;
                    self.key_set = Some(key);
                }
                out.push((125, encode(&fields(&[(1, F::B(ok))]))));
            }
            42 => {
                self.commands.push((ty, c.clone()));
                if c.u(3) != 0 {
                    let mut reply = fields(&[(1, F::U(c.u(3))), (2, F::B(true))]);
                    if c.b(4) {
                        reply.insert(4, F::S(format!("{{\"args\":{}}}", c.msgs(2).len())));
                    }
                    out.push((131, encode(&reply)));
                }
            }
            54 | 65 | 99 | 118 => {
                self.commands.push((ty, c.clone()));
                let key = c.u(1) as u32;
                match ty {
                    54 | 99 => self.set_and_push(key, &[(2, F::S(c.s(2)))]),
                    65 => {
                        let mut ch = vec![];
                        if c.b(4) {
                            ch.push((3, F::F(c.f(5))));
                        }
                        if c.b(2) {
                            match c.u(3) {
                                0 => ch.push((2, F::U(2))),
                                1 => ch.push((2, F::U(3))),
                                2 => ch.push((2, F::U(1))),
                                3 => ch.push((4, F::B(true))),
                                4 => ch.push((4, F::B(false))),
                                _ => {}
                            }
                        }
                        if c.b(6) && !c.b(2) {
                            ch.push((2, F::U(if c.b(9) { 4 } else { 2 })));
                        }
                        self.set_and_push(key, &ch);
                    }
                    _ => self.set_and_push(key, &[(3, F::B(true)), (4, F::B(true)), (5, F::F(0.0))]),
                }
            }
            30..=33 | 48 | 51 | 60 | 62 => {
                self.commands.push((ty, c.clone()));
                let key = c.u(1) as u32;
                match ty {
                    30 => {
                        if c.b(8) {
                            self.set_and_push(key, &[(5, F::U(0))]);
                        } else if c.b(4) {
                            let cur = match self.states[&key].1.get(&3) {
                                Some(F::F(p)) => *p,
                                _ => 0.0,
                            };
                            let target = c.f(5);
                            self.set_and_push(key, &[(5, F::U(if target > cur { 1 } else { 2 }))]);
                            self.set_and_push(key, &[(3, F::F(target)), (5, F::U(0))]);
                        }
                    }
                    31 => {
                        let mut ch = vec![];
                        if c.b(2) {
                            ch.push((2, F::B(c.b(3))));
                        }
                        if c.b(10) {
                            ch.push((6, F::U(c.u(11))));
                        }
                        self.set_and_push(key, &ch);
                    }
                    32 => {
                        let mut ch = vec![];
                        if c.b(2) {
                            ch.push((2, F::B(c.b(3))));
                        }
                        if c.b(4) {
                            ch.push((3, F::F(c.f(5))));
                        }
                        if c.b(12) {
                            ch.push((8, F::F(c.f(13))));
                            ch.push((11, F::U(11)));
                        }
                        if c.b(6) {
                            ch.extend([(4, F::F(c.f(7))), (5, F::F(c.f(8))), (6, F::F(c.f(9))), (11, F::U(35))]);
                        }
                        self.set_and_push(key, &ch);
                    }
                    33 => self.set_and_push(key, &[(2, F::B(c.b(2)))]),
                    48 => {
                        let mut ch = vec![];
                        if c.b(2) {
                            ch.push((2, F::U(c.u(3))));
                        }
                        if c.b(4) {
                            ch.push((4, F::F(c.f(5))));
                        }
                        self.set_and_push(key, &ch);
                    }
                    51 => self.set_and_push(key, &[(2, F::F(c.f(2)))]),
                    60 => {
                        let to = if c.u(2) == 1 { 1 } else { 2 };
                        self.set_and_push(key, &[(2, F::U(if to == 1 { 4 } else { 5 }))]);
                        self.set_and_push(key, &[(2, F::U(to))]);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(out)
    }
}

struct Session {
    dev: Device,
    id: u64,
    buf: Vec<u8>,
    transport: Option<snow::TransportState>,
    hello_seen: bool,
}

fn noise_frame(body: &[u8]) -> Vec<u8> {
    let mut f = vec![0x01, (body.len() >> 8) as u8, body.len() as u8];
    f.extend(body);
    f
}

impl Session {
    fn frame_out(&mut self, ty: u16, payload: &[u8]) -> Vec<u8> {
        match &mut self.transport {
            Some(t) => {
                let mut plain = vec![(ty >> 8) as u8, ty as u8, (payload.len() >> 8) as u8, payload.len() as u8];
                plain.extend(payload);
                let mut c = vec![0u8; plain.len() + 16];
                let n = t.write_message(&plain, &mut c).unwrap();
                noise_frame(&c[..n])
            }
            None => {
                let mut f = vec![0x00];
                varint(&mut f, payload.len() as u64);
                varint(&mut f, ty as u64);
                f.extend(payload);
                f
            }
        }
    }

    /// Next complete inbound message, if any.
    fn next_msg(&mut self) -> Option<Result<(u16, Vec<u8>), ()>> {
        let encrypted = self.dev.0.lock().unwrap().psk.is_some();
        if encrypted {
            if self.buf.len() < 3 {
                return None;
            }
            if self.buf[0] != 0x01 {
                return Some(Err(()));
            }
            let len = ((self.buf[1] as usize) << 8) | self.buf[2] as usize;
            if self.buf.len() < 3 + len {
                return None;
            }
            let body: Vec<u8> = self.buf[3..3 + len].to_vec();
            self.buf.drain(..3 + len);
            let t = self.transport.as_mut()?;
            let mut p = vec![0u8; body.len()];
            let Ok(n) = t.read_message(&body, &mut p) else { return Some(Err(())) };
            let ty = u16::from_be_bytes([p[0], p[1]]);
            let l = u16::from_be_bytes([p[2], p[3]]) as usize;
            Some(Ok((ty, p[4..(4 + l).min(n)].to_vec())))
        } else {
            if self.buf.is_empty() {
                return None;
            }
            if self.buf[0] != 0x00 {
                return Some(Err(()));
            }
            let mut i = 1;
            let mut rd = || {
                let mut v = 0u64;
                let mut sh = 0;
                loop {
                    let x = *self.buf.get(i)?;
                    i += 1;
                    v |= ((x & 0x7f) as u64) << sh;
                    sh += 7;
                    if x & 0x80 == 0 {
                        return Some(v);
                    }
                }
            };
            let len = rd()? as usize;
            let ty = rd()? as u16;
            if self.buf.len() < i + len {
                return None;
            }
            let p = self.buf[i..i + len].to_vec();
            self.buf.drain(..i + len);
            Some(Ok((ty, p)))
        }
    }

    /// Handle the Noise handshake frames. Returns bytes to send, or None to hang up.
    fn handshake(&mut self) -> Option<Vec<u8>> {
        let mut out = vec![];
        while self.transport.is_none() {
            if self.buf.is_empty() {
                break;
            }
            if self.buf[0] != 0x01 {
                // Plaintext client talking to an encrypted device: answer with a noise frame and hang up.
                out.extend(noise_frame(b"\x01"));
                return Some(out);
            }
            if self.buf.len() < 3 {
                break;
            }
            let len = ((self.buf[1] as usize) << 8) | self.buf[2] as usize;
            if self.buf.len() < 3 + len {
                break;
            }
            let body: Vec<u8> = self.buf[3..3 + len].to_vec();
            self.buf.drain(..3 + len);
            if !self.hello_seen {
                self.hello_seen = true; // empty client hello
                continue;
            }
            let (name, mac, psk) = {
                let st = self.dev.0.lock().unwrap();
                (st.name.clone(), st.mac.clone(), st.psk.unwrap())
            };
            let mut hello = vec![0x01];
            hello.extend(name.as_bytes());
            hello.push(0);
            hello.extend(mac.as_bytes());
            hello.push(0);
            out.extend(noise_frame(&hello));
            let mut hs = snow::Builder::new("Noise_NNpsk0_25519_ChaChaPoly_SHA256".parse().unwrap())
                .psk(0, &psk)
                .prologue(b"NoiseAPIInit\x00\x00")
                .build_responder()
                .unwrap();
            let mut tmp = vec![0u8; 1024];
            if body.first() != Some(&0) || hs.read_message(&body[1..], &mut tmp).is_err() {
                self.dev.0.lock().unwrap().handshake_failures += 1;
                let mut e = vec![0x01];
                e.extend(b"Handshake MAC failure");
                out.extend(noise_frame(&e));
                self.dev.0.lock().unwrap().sessions.get_mut(&self.id).unwrap().closed = true;
                return Some(out);
            }
            let n = hs.write_message(&[], &mut tmp).unwrap();
            let mut reply = vec![0x00];
            reply.extend(&tmp[..n]);
            out.extend(noise_frame(&reply));
            self.transport = Some(hs.into_transport_mode().unwrap());
        }
        Some(out)
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.is_closed() {
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        let encrypted = self.dev.0.lock().unwrap().psk.is_some();
        if encrypted && self.transport.is_none() {
            out.extend(self.handshake()?);
            if self.transport.is_none() {
                return Some(out);
            }
        }
        if !encrypted && self.buf.first() == Some(&0x01) {
            out.extend([0x00, 0x00, 0x00]); // not what an encrypting client expects
            return Some(out);
        }
        while let Some(m) = self.next_msg() {
            let Ok((ty, p)) = m else { return None };
            let replies = {
                let mut st = self.dev.0.lock().unwrap();
                match st.handle(self.id, ty, &p) {
                    Ok(r) => r,
                    Err(()) => return None,
                }
            };
            for (t, b) in replies {
                out.extend(self.frame_out(t, &b));
            }
            // queued pushes caused by this command go right after the reply
            let queued: Vec<(u16, Vec<u8>)> = self
                .dev
                .0
                .lock()
                .unwrap()
                .sessions
                .get_mut(&self.id)
                .map(|s| s.out.drain(..).collect())
                .unwrap_or_default();
            for (t, b) in queued {
                out.extend(self.frame_out(t, &b));
            }
        }
        Some(out)
    }

    fn poll(&mut self) -> Vec<u8> {
        if self.transport.is_none() && self.dev.0.lock().unwrap().psk.is_some() {
            return vec![];
        }
        let queued: Vec<(u16, Vec<u8>)> = self
            .dev
            .0
            .lock()
            .unwrap()
            .sessions
            .get_mut(&self.id)
            .map(|s| s.out.drain(..).collect())
            .unwrap_or_default();
        let mut out = vec![];
        for (t, b) in queued {
            out.extend(self.frame_out(t, &b));
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.dev.0.lock().unwrap().sessions.get(&self.id).is_none_or(|s| s.closed)
    }
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.trim().bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}
