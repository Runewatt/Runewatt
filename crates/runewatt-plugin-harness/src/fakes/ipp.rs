//! A simulated network printer answering IPP Get-Printer-Attributes over HTTP (port 631).

use runewatt_lan::{FakeHttp, MdnsService, Req, Resp};
use std::sync::{Arc, Mutex};

pub const PORT: u16 = 631;

/// One supply: name, level (-3 = some left), low level, color, type.
pub type Supply = (&'static str, i32, i32, &'static str, &'static str);

pub struct State {
    pub uuid: String,
    pub info: String,
    pub make_model: String,
    pub device_id: String,
    pub location: String,
    pub firmware: String,
    /// The resource path it answers at, without a leading slash.
    pub path: String,
    /// 3 idle, 4 processing, 5 stopped.
    pub state: i32,
    pub reasons: Vec<String>,
    pub message: String,
    pub supplies: Vec<Supply>,
    pub pages: Option<i32>,
    pub offline: bool,
    /// Requests answered.
    pub requests: usize,
    /// The `printer-uri` of the last request.
    pub last_uri: String,
}

#[derive(Clone)]
pub struct Printer(pub Arc<Mutex<State>>);

impl Printer {
    /// An inkjet with four cartridges, the AirPrint way.
    pub fn inkjet() -> Self {
        Self::new(State {
            uuid: "1c852a4d-b800-1f08-abcd-a0b1c2d3e4f5".into(),
            info: "HP OfficeJet Pro 9010 [D3E4F5]".into(),
            make_model: "HP OfficeJet Pro 9010 series".into(),
            device_id: "MFG:HP;MDL:OfficeJet Pro 9010 series;CMD:PCL,PJL,URF;SN:TH12345678;".into(),
            location: "Office".into(),
            firmware: "002.2117A".into(),
            path: "ipp/print".into(),
            state: 3,
            reasons: vec!["none".into()],
            message: String::new(),
            supplies: vec![
                ("black ink", 62, 10, "#000000", "ink-cartridge"),
                ("cyan ink", 8, 10, "#00FFFF", "ink-cartridge"),
                ("magenta ink", -3, 10, "#FF00FF", "ink-cartridge"),
                ("yellow ink", 41, 10, "#FFFF00", "ink-cartridge"),
            ],
            pages: None,
            offline: false,
            requests: 0,
            last_uri: String::new(),
        })
    }

    /// A mono laser with toner and a drum, counting pages.
    pub fn laser() -> Self {
        Self::new(State {
            uuid: "e3248000-80ce-11db-8000-30055c773bcf".into(),
            info: "Brother HL-L2350DW series".into(),
            make_model: "Brother HL-L2350DW series".into(),
            device_id: "MFG:Brother;CMD:PJL,PCL,PCLXL,URF;MDL:HL-L2350DW series;CLS:PRINTER;".into(),
            location: String::new(),
            firmware: "1.71".into(),
            path: "ipp/print".into(),
            state: 3,
            reasons: vec!["none".into()],
            message: String::new(),
            supplies: vec![("Black Toner", 70, 10, "#000000", "toner"), ("Drum Unit", 88, 5, "none", "opc")],
            pages: Some(4821),
            offline: false,
            requests: 0,
            last_uri: String::new(),
        })
    }

    fn new(s: State) -> Self {
        Printer(Arc::new(Mutex::new(s)))
    }

    /// Shared by a print server at `/printers/<queue>` instead of `/ipp/print`.
    pub fn shared_as(self, queue: &str) -> Self {
        self.state().path = format!("printers/{queue}");
        self
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Its `_ipp._tcp` announcement at `ip` (and a link-local IPv6 address before it).
    pub fn mdns(&self, ip: &str) -> MdnsService {
        let s = self.state();
        MdnsService {
            instance_name: s.info.clone(),
            service_type: "_ipp._tcp.local.".into(),
            hostname: "printer.local.".into(),
            addresses: vec!["fe80::1234".into(), ip.into()],
            port: PORT,
            txt: vec![
                ("txtvers".into(), "1".into()),
                ("rp".into(), s.path.clone()),
                ("ty".into(), s.make_model.clone()),
                ("UUID".into(), s.uuid.clone()),
            ],
        }
    }
}

fn attr(out: &mut Vec<u8>, tag: u8, name: &str, value: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&(name.len() as u16).to_be_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&(value.len() as u16).to_be_bytes());
    out.extend_from_slice(value);
}

fn texts(out: &mut Vec<u8>, tag: u8, name: &str, values: &[&str]) {
    for (i, v) in values.iter().enumerate() {
        attr(out, tag, if i == 0 { name } else { "" }, v.as_bytes());
    }
}

fn ints(out: &mut Vec<u8>, name: &str, values: &[i32]) {
    for (i, v) in values.iter().enumerate() {
        attr(out, 0x21, if i == 0 { name } else { "" }, &v.to_be_bytes());
    }
}

/// The text value of attribute `name` in a request.
fn request_text(b: &[u8], name: &str) -> Option<String> {
    let mut at = 9; // version, operation, request id, the operation-group tag
    while at + 3 <= b.len() {
        let tag = b[at];
        if tag < 0x10 {
            at += 1;
            continue;
        }
        let n = u16::from_be_bytes([b[at + 1], b[at + 2]]) as usize;
        let k = b.get(at + 3..at + 3 + n)?;
        at += 3 + n;
        let m = u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]) as usize;
        let v = b.get(at + 2..at + 2 + m)?;
        at += 2 + m;
        if k == name.as_bytes() {
            return Some(String::from_utf8_lossy(v).into_owned());
        }
    }
    None
}

impl FakeHttp for Printer {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        if r.method != "POST" || r.path.trim_start_matches('/') != s.path {
            return Resp::not_found();
        }
        if r.header("content-type") != Some("application/ipp") || r.body.len() < 9 || r.body[2..4] != [0, 0x0B] {
            return Resp::text(400, "bad request");
        }
        s.requests += 1;
        s.last_uri = request_text(&r.body, "printer-uri").unwrap_or_default();
        let mut out = vec![2, 0, 0, 0];
        out.extend_from_slice(&r.body[4..8]);
        out.push(0x01);
        attr(&mut out, 0x47, "attributes-charset", b"utf-8");
        attr(&mut out, 0x48, "attributes-natural-language", b"en");
        out.push(0x04);
        attr(&mut out, 0x23, "printer-state", &s.state.to_be_bytes());
        let reasons: Vec<&str> = s.reasons.iter().map(String::as_str).collect();
        texts(&mut out, 0x44, "printer-state-reasons", &reasons);
        attr(&mut out, 0x41, "printer-state-message", s.message.as_bytes());
        // A collection, which a status reader has to step over.
        attr(&mut out, 0x34, "media-col-ready", b"");
        attr(&mut out, 0x4A, "", b"media-size-name");
        attr(&mut out, 0x44, "", b"na_letter_8.5x11in");
        attr(&mut out, 0x37, "", b"");
        // printer-info as textWithLanguage, the way some printers send it.
        let mut info = vec![0, 2];
        info.extend_from_slice(b"en");
        info.extend_from_slice(&(s.info.len() as u16).to_be_bytes());
        info.extend_from_slice(s.info.as_bytes());
        attr(&mut out, 0x35, "printer-info", &info);
        attr(&mut out, 0x41, "printer-make-and-model", s.make_model.as_bytes());
        attr(&mut out, 0x41, "printer-device-id", s.device_id.as_bytes());
        attr(&mut out, 0x45, "printer-uuid", format!("urn:uuid:{}", s.uuid).as_bytes());
        attr(&mut out, 0x41, "printer-firmware-string-version", s.firmware.as_bytes());
        if s.location.is_empty() {
            attr(&mut out, 0x13, "printer-location", b"");
        } else {
            attr(&mut out, 0x41, "printer-location", s.location.as_bytes());
        }
        if let Some(p) = s.pages {
            attr(&mut out, 0x21, "printer-impressions-completed", &p.to_be_bytes());
        }
        let sup = &s.supplies;
        texts(&mut out, 0x41, "marker-names", &sup.iter().map(|m| m.0).collect::<Vec<_>>());
        ints(&mut out, "marker-levels", &sup.iter().map(|m| m.1).collect::<Vec<_>>());
        ints(&mut out, "marker-low-levels", &sup.iter().map(|m| m.2).collect::<Vec<_>>());
        ints(&mut out, "marker-high-levels", &sup.iter().map(|_| 100).collect::<Vec<_>>());
        texts(&mut out, 0x41, "marker-colors", &sup.iter().map(|m| m.3).collect::<Vec<_>>());
        texts(&mut out, 0x44, "marker-types", &sup.iter().map(|m| m.4).collect::<Vec<_>>());
        out.push(0x03);
        Resp { status: 200, headers: vec![("content-type".into(), "application/ipp".into())], body: out }
    }
}
