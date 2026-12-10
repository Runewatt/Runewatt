//! A simulated Network UPS Tools server (upsd, TCP 3493) with UPSes whose variables tests
//! change, users allowed to run instant commands, and the commands it ran. Register it with
//! `FakeNet::tcp(ip, PORT, server.factory())`.

use runewatt_lan::FakeTcpSession;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 3493;

#[derive(Debug, Clone, Default)]
pub struct Unit {
    pub description: String,
    pub vars: BTreeMap<String, String>,
    pub commands: Vec<String>,
    /// Answer `ERR DATA-STALE` for its variables.
    pub stale: bool,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub units: BTreeMap<String, Unit>,
    /// (user, password) allowed to run commands.
    pub users: Vec<(String, String)>,
    /// (ups, command) run.
    pub ran: Vec<(String, String)>,
    /// Refuse connections.
    pub down: bool,
    pub connections: u32,
}

#[derive(Clone, Default)]
pub struct Server(pub Arc<Mutex<State>>);

impl Server {
    pub fn new() -> Self {
        Self::default()
    }

    /// An APC Back-UPS on mains with the variables usbhid-ups reports, and a user `monuser`.
    pub fn with_apc(self, name: &str) -> Self {
        let vars = [
            ("battery.charge", "100"),
            ("battery.runtime", "1830"),
            ("battery.voltage", "13.6"),
            ("device.mfr", "American Power Conversion"),
            ("device.model", "Back-UPS RS 1500G"),
            ("device.serial", "3B1925X12345"),
            ("input.voltage", "121.0"),
            ("ups.load", "23"),
            ("ups.realpower.nominal", "865"),
            ("ups.status", "OL"),
            ("ups.firmware", "865.L8 .D"),
            ("ups.beeper.status", "enabled"),
        ];
        let commands = ["beeper.disable", "beeper.enable", "beeper.mute", "load.off", "test.battery.start.quick"];
        self.set(|s| {
            s.units.insert(
                name.into(),
                Unit {
                    description: "Description unavailable".into(),
                    vars: vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                    commands: commands.iter().map(ToString::to_string).collect(),
                    stale: false,
                },
            );
            s.users.push(("monuser".into(), "secret \"pw\"".into()));
        });
        self
    }

    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    pub fn set_var(&self, ups: &str, var: &str, value: &str) {
        self.set(|s| {
            s.units.get_mut(ups).expect("ups").vars.insert(var.into(), value.into());
        });
    }
    pub fn remove_var(&self, ups: &str, var: &str) {
        self.set(|s| {
            s.units.get_mut(ups).expect("ups").vars.remove(var);
        });
    }

    /// The factory for `FakeNet::tcp`.
    pub fn factory(&self) -> impl FnMut() -> Box<dyn FakeTcpSession> + Send + 'static {
        let s = self.clone();
        move || {
            s.0.lock().unwrap().connections += 1;
            Box::new(Session { s: s.clone(), buf: vec![], user: None, authed: false, closed: false })
        }
    }
}

struct Session {
    s: Server,
    buf: Vec<u8>,
    user: Option<String>,
    authed: bool,
    closed: bool,
}

/// The words of a request line, quotes and escapes undone.
fn words(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut esc, mut started) = (vec![], String::new(), false, false, false);
    for c in line.chars() {
        match c {
            _ if esc => {
                cur.push(c);
                esc = false;
            }
            '\\' if quoted => esc = true,
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ' ' if !quoted => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            _ => {
                cur.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(cur);
    }
    out
}

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Session {
    fn answer(&mut self, w: &[String]) -> String {
        let mut st = self.s.0.lock().unwrap();
        let a = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
        match (a(0), a(1)) {
            ("LIST", "UPS") => {
                let mut out = "BEGIN LIST UPS\n".to_string();
                for (name, u) in &st.units {
                    out += &format!("UPS {name} {}\n", q(&u.description));
                }
                out + "END LIST UPS\n"
            }
            ("LIST", kind @ ("VAR" | "CMD")) => {
                let name = a(2);
                let Some(u) = st.units.get(name) else { return "ERR UNKNOWN-UPS\n".into() };
                if u.stale && kind == "VAR" {
                    return "ERR DATA-STALE\n".into();
                }
                let mut out = format!("BEGIN LIST {kind} {name}\n");
                if kind == "VAR" {
                    for (k, v) in &u.vars {
                        out += &format!("VAR {name} {k} {}\n", q(v));
                    }
                } else {
                    for c in &u.commands {
                        out += &format!("CMD {name} {c}\n");
                    }
                }
                out + &format!("END LIST {kind} {name}\n")
            }
            ("USERNAME", user) => {
                self.user = Some(user.to_string());
                "OK\n".into()
            }
            ("PASSWORD", pw) => {
                let Some(user) = &self.user else { return "ERR USERNAME-REQUIRED\n".into() };
                // upsd accepts any password here and refuses at the first privileged command.
                self.authed = st.users.iter().any(|(u, p)| u == user && p == pw);
                "OK\n".into()
            }
            ("INSTCMD", name) => {
                if !self.authed {
                    return "ERR ACCESS-DENIED\n".into();
                }
                let cmd = a(2).to_string();
                let Some(u) = st.units.get(name) else { return "ERR UNKNOWN-UPS\n".into() };
                if !u.commands.contains(&cmd) {
                    return "ERR CMD-NOT-SUPPORTED\n".into();
                }
                st.ran.push((name.to_string(), cmd));
                "OK\n".into()
            }
            ("LOGOUT", _) => {
                self.closed = true;
                "OK Goodbye\n".into()
            }
            _ => "ERR UNKNOWN-COMMAND\n".into(),
        }
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.s.0.lock().unwrap().down {
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = String::new();
        while let Some(i) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            let w = words(String::from_utf8_lossy(&line).trim_end());
            if !w.is_empty() {
                out += &self.answer(&w);
            }
        }
        Some(out.into_bytes())
    }
    fn is_closed(&self) -> bool {
        self.closed
    }
}
