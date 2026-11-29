//! BACnet/IP framing (ASHRAE 135 Annex J and clause 20): a BVLC header, an NPDU and an APDU.
//!
//! - **BVLC**: `0x81`, a function (`0x0a` unicast, `0x0b` broadcast, `0x04` forwarded by a
//!   BBMD with the original sender's 6-byte address after it) and the length of the whole
//!   datagram.
//! - **NPDU**: version 1 and a control byte; bit 5 adds a destination network and MAC (for
//!   devices on an MS/TP bus behind a BACnet router) and a hop count, bit 3 a source network
//!   and MAC (answers from such devices), bit 2 says an answer is expected, bit 7 marks
//!   router-to-router messages, which are ignored.
//! - **APDU**: the type in the high nibble. Confirmed requests carry an invoke id that the
//!   answer (simple or complex ack, error, reject or abort) repeats.
//!
//! Values are tagged: a tag number, a class (application or context) and a length, with
//! opening and closing tags around constructed values.

pub const PORT: u16 = 47808;

pub const ANALOG_INPUT: u16 = 0;
pub const ANALOG_OUTPUT: u16 = 1;
pub const ANALOG_VALUE: u16 = 2;
pub const BINARY_INPUT: u16 = 3;
pub const BINARY_OUTPUT: u16 = 4;
pub const BINARY_VALUE: u16 = 5;
pub const DEVICE: u16 = 8;
pub const MULTI_STATE_INPUT: u16 = 13;
pub const MULTI_STATE_OUTPUT: u16 = 14;
pub const MULTI_STATE_VALUE: u16 = 19;

pub const FIRMWARE_REVISION: u32 = 44;
pub const MAX_PRES_VALUE: u32 = 65;
pub const MIN_PRES_VALUE: u32 = 69;
pub const MODEL_NAME: u32 = 70;
pub const OBJECT_IDENTIFIER: u32 = 75;
pub const OBJECT_LIST: u32 = 76;
pub const OBJECT_NAME: u32 = 77;
pub const PRESENT_VALUE: u32 = 85;
pub const STATE_TEXT: u32 = 110;
pub const UNITS: u32 = 117;
pub const VENDOR_NAME: u32 = 121;

pub const SUBSCRIBE_COV: u8 = 5;
pub const READ_PROPERTY: u8 = 12;
pub const READ_PROPERTY_MULTIPLE: u8 = 14;
pub const WRITE_PROPERTY: u8 = 15;
pub const I_AM: u8 = 0;
pub const COV_NOTIFICATION: u8 = 2;
pub const WHO_IS: u8 = 8;

/// The device instance that means "whichever device this is", for asking a device its own.
pub const ANY_DEVICE: u32 = 0x3f_ffff;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ObjectId {
    pub kind: u16,
    pub instance: u32,
}

impl ObjectId {
    pub fn new(kind: u16, instance: u32) -> Self {
        ObjectId { kind, instance }
    }
    pub fn raw(self) -> u32 {
        ((self.kind as u32 & 0x3ff) << 22) | (self.instance & 0x3f_ffff)
    }
    pub fn from_raw(v: u32) -> Self {
        ObjectId { kind: (v >> 22) as u16, instance: v & 0x3f_ffff }
    }
}

/// How to reach a device past its IP address: a BACnet network number and MAC for devices
/// behind a router, or the default (network 0) for devices on BACnet/IP themselves.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Route {
    pub net: u16,
    pub mac: Vec<u8>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Unsigned(u64),
    Signed(i64),
    Real(f32),
    Double(f64),
    Text(String),
    Enumerated(u32),
    Object(ObjectId),
    /// Octet and bit strings, dates and times: kept as their tag number.
    Other(u8),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Value::Bool(b) => Some(b as u8 as f64),
            Value::Unsigned(v) => Some(v as f64),
            Value::Signed(v) => Some(v as f64),
            Value::Real(v) => Some(v as f64).filter(|v| v.is_finite()),
            Value::Double(v) => Some(v).filter(|v| v.is_finite()),
            Value::Enumerated(v) => Some(v as f64),
            _ => None,
        }
    }

    /// Application-tagged.
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Value::Null => out.push(0x00),
            Value::Bool(b) => out.push(0x10 | *b as u8),
            Value::Unsigned(v) => data(out, 2, false, &minimal(*v)),
            Value::Signed(v) => data(out, 3, false, &signed(*v)),
            Value::Real(v) => data(out, 4, false, &v.to_be_bytes()),
            Value::Double(v) => data(out, 5, false, &v.to_be_bytes()),
            Value::Text(s) => {
                let mut b = vec![0u8]; // UTF-8
                b.extend_from_slice(s.as_bytes());
                data(out, 7, false, &b)
            }
            Value::Enumerated(v) => data(out, 9, false, &minimal(*v as u64)),
            Value::Object(o) => data(out, 12, false, &o.raw().to_be_bytes()),
            Value::Other(_) => out.push(0x00),
        }
    }
}

fn minimal(v: u64) -> Vec<u8> {
    let b = v.to_be_bytes();
    let skip = b.iter().take(7).take_while(|x| **x == 0).count();
    b[skip..].to_vec()
}

fn signed(v: i64) -> Vec<u8> {
    let b = v.to_be_bytes();
    let mut skip = 0;
    while skip < 7 {
        let (x, next) = (b[skip], b[skip + 1]);
        if (x == 0 && next & 0x80 == 0) || (x == 0xff && next & 0x80 != 0) {
            skip += 1;
        } else {
            break;
        }
    }
    b[skip..].to_vec()
}

/// A tag header for `len` bytes of data.
fn header(out: &mut Vec<u8>, number: u8, context: bool, lvt: u8) {
    let class = if context { 0x08 } else { 0 };
    if number <= 14 {
        out.push((number << 4) | class | lvt);
    } else {
        out.push(0xf0 | class | lvt);
        out.push(number);
    }
}

fn data(out: &mut Vec<u8>, number: u8, context: bool, bytes: &[u8]) {
    let n = bytes.len();
    if n <= 4 {
        header(out, number, context, n as u8);
    } else {
        header(out, number, context, 5);
        if n < 254 {
            out.push(n as u8);
        } else if n <= 0xffff {
            out.push(254);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            out.push(255);
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
    }
    out.extend_from_slice(bytes);
}

fn context_unsigned(out: &mut Vec<u8>, number: u8, v: u64) {
    data(out, number, true, &minimal(v));
}

/// A tag as read: its number, class, and opening, closing or data with a length (for an
/// application boolean, the length is its value and no data follows).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Open,
    Close,
    Data(usize),
}

pub struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Reader { b, pos: 0 }
    }

    fn byte(&mut self) -> Option<u8> {
        let v = *self.b.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(s)
    }

    /// The next tag's header, without moving past it.
    fn peek(&mut self) -> Option<(u8, bool, Kind)> {
        let at = self.pos;
        let t = self.header();
        self.pos = at;
        t
    }

    fn header(&mut self) -> Option<(u8, bool, Kind)> {
        let first = self.byte()?;
        let context = first & 0x08 != 0;
        let mut number = first >> 4;
        if number == 15 {
            number = self.byte()?;
        }
        let lvt = first & 0x07;
        let kind = match lvt {
            6 if context => Kind::Open,
            7 if context => Kind::Close,
            5 => {
                let n = self.byte()?;
                let len = match n {
                    254 => u16::from_be_bytes(self.take(2)?.try_into().ok()?) as usize,
                    255 => u32::from_be_bytes(self.take(4)?.try_into().ok()?) as usize,
                    n => n as usize,
                };
                Kind::Data(len)
            }
            n => Kind::Data(n as usize),
        };
        Some((number, context, kind))
    }

    /// The next value if it's application-tagged.
    pub fn value(&mut self) -> Option<Value> {
        let (number, context, kind) = self.header()?;
        let Kind::Data(len) = kind else { return None };
        if context {
            return None;
        }
        if number == 1 {
            return Some(Value::Bool(len != 0));
        }
        let d = self.take(len)?;
        let uint = |d: &[u8]| d.iter().take(8).fold(0u64, |a, b| (a << 8) | *b as u64);
        Some(match number {
            0 => Value::Null,
            2 => Value::Unsigned(uint(d)),
            3 => {
                let v = uint(d);
                let bits = (d.len().min(8) * 8) as u32;
                Value::Signed(if bits == 0 || bits == 64 {
                    v as i64
                } else {
                    ((v << (64 - bits)) as i64) >> (64 - bits)
                })
            }
            4 => Value::Real(f32::from_be_bytes(d.try_into().ok()?)),
            5 => Value::Double(f64::from_be_bytes(d.try_into().ok()?)),
            7 => {
                let (enc, text) = d.split_first()?;
                Value::Text(match enc {
                    // ISO 10646 UCS-2 (big-endian).
                    4 => String::from_utf16_lossy(
                        &text
                            .chunks(2)
                            .map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]))
                            .collect::<Vec<_>>(),
                    ),
                    // ISO 8859-1.
                    5 => text.iter().map(|b| *b as char).collect(),
                    _ => String::from_utf8_lossy(text).into_owned(),
                })
            }
            9 => Value::Enumerated(uint(d) as u32),
            12 => Value::Object(ObjectId::from_raw(u32::from_be_bytes(d.try_into().ok()?))),
            n => Value::Other(n),
        })
    }

    /// A context-tagged unsigned number with tag `number`.
    fn context(&mut self, number: u8) -> Option<u64> {
        match self.header()? {
            (n, true, Kind::Data(len)) if n == number => {
                Some(self.take(len)?.iter().take(8).fold(0u64, |a, b| (a << 8) | *b as u64))
            }
            _ => None,
        }
    }

    /// A context-tagged object identifier with tag `number`.
    fn context_object(&mut self, number: u8) -> Option<ObjectId> {
        match self.header()? {
            (n, true, Kind::Data(4)) if n == number => {
                Some(ObjectId::from_raw(u32::from_be_bytes(self.take(4)?.try_into().ok()?)))
            }
            _ => None,
        }
    }

    fn opening(&mut self, number: u8) -> Option<()> {
        matches!(self.header()?, (n, true, Kind::Open) if n == number).then_some(())
    }

    fn closing(&mut self, number: u8) -> Option<()> {
        matches!(self.header()?, (n, true, Kind::Close) if n == number).then_some(())
    }
}

fn bvlc(function: u8, npdu_apdu: &[u8]) -> Vec<u8> {
    let mut f = vec![0x81, function];
    f.extend_from_slice(&((npdu_apdu.len() + 4) as u16).to_be_bytes());
    f.extend_from_slice(npdu_apdu);
    f
}

/// Who-Is to every device on every network (destination network 0xFFFF), broadcast.
pub fn who_is() -> Vec<u8> {
    bvlc(0x0b, &[0x01, 0x20, 0xff, 0xff, 0x00, 0xff, 0x10, WHO_IS])
}

/// A confirmed request to the device at `route` (unicast to its IP address, or the router's).
pub fn confirmed(route: &Route, invoke: u8, service: u8, body: &[u8]) -> Vec<u8> {
    let mut p = vec![0x01];
    if route.net == 0 {
        p.push(0x04);
    } else {
        p.push(0x24);
        p.extend_from_slice(&route.net.to_be_bytes());
        p.push(route.mac.len() as u8);
        p.extend_from_slice(&route.mac);
        p.push(0xff);
    }
    // Not segmented, no segmented answers accepted, answers up to 1476 bytes.
    p.extend_from_slice(&[0x00, 0x05, invoke, service]);
    p.extend_from_slice(body);
    bvlc(0x0a, &p)
}

pub fn read_property(obj: ObjectId, prop: u32, index: Option<u32>) -> Vec<u8> {
    let mut b = vec![];
    data(&mut b, 0, true, &obj.raw().to_be_bytes());
    context_unsigned(&mut b, 1, prop as u64);
    if let Some(i) = index {
        context_unsigned(&mut b, 2, i as u64);
    }
    b
}

/// ReadPropertyMultiple: property `prop` of each of `objs`.
pub fn read_property_multiple(objs: &[ObjectId], prop: u32) -> Vec<u8> {
    let mut b = vec![];
    for obj in objs {
        data(&mut b, 0, true, &obj.raw().to_be_bytes());
        header(&mut b, 1, true, 6);
        context_unsigned(&mut b, 0, prop as u64);
        header(&mut b, 1, true, 7);
    }
    b
}

/// A ReadPropertyMultiple answer: for each object, `prop`'s first value or the device's
/// error for it, in words.
pub fn read_multiple_ack(body: &[u8], prop: u32) -> Option<Vec<(ObjectId, Result<Value, String>)>> {
    let mut r = Reader::new(body);
    let mut out = vec![];
    while r.peek().is_some() {
        let obj = r.context_object(0)?;
        r.opening(1)?;
        loop {
            if matches!(r.peek()?, (1, true, Kind::Close)) {
                r.header();
                break;
            }
            let p = r.context(2)?;
            if matches!(r.peek()?, (3, true, Kind::Data(_))) {
                r.context(3)?;
            }
            let result = match r.header()? {
                (4, true, Kind::Open) => {
                    let mut first = None;
                    loop {
                        match r.peek()? {
                            (4, true, Kind::Close) => {
                                r.header();
                                break;
                            }
                            (_, true, _) => return None,
                            _ => {
                                let v = r.value()?;
                                first.get_or_insert(v);
                            }
                        }
                    }
                    first.ok_or_else(|| "no value".to_string())
                }
                (5, true, Kind::Open) => {
                    let e = match (r.value()?, r.value()?) {
                        (Value::Enumerated(class), Value::Enumerated(code)) => error_text(class, code),
                        _ => "error".to_string(),
                    };
                    r.closing(5)?;
                    Err(e)
                }
                _ => return None,
            };
            if p == prop as u64 {
                out.push((obj, result));
            }
        }
    }
    Some(out)
}

pub fn write_property(obj: ObjectId, prop: u32, value: &Value, priority: Option<u8>) -> Vec<u8> {
    let mut b = vec![];
    data(&mut b, 0, true, &obj.raw().to_be_bytes());
    context_unsigned(&mut b, 1, prop as u64);
    header(&mut b, 3, true, 6);
    value.encode(&mut b);
    header(&mut b, 3, true, 7);
    if let Some(p) = priority {
        context_unsigned(&mut b, 4, p as u64);
    }
    b
}

/// SubscribeCOV: unconfirmed notifications of `obj`'s changes for `lifetime` seconds, to
/// subscriber process `process`.
pub fn subscribe_cov(process: u32, obj: ObjectId, lifetime: u32) -> Vec<u8> {
    let mut b = vec![];
    context_unsigned(&mut b, 0, process as u64);
    data(&mut b, 1, true, &obj.raw().to_be_bytes());
    data(&mut b, 2, true, &[0]); // issueConfirmedNotifications: false
    context_unsigned(&mut b, 3, lifetime as u64);
    b
}

/// A datagram's sender past its IP address, and its APDU.
pub fn parse(d: &[u8]) -> Option<(Route, &[u8])> {
    if d.len() < 6 || d[0] != 0x81 {
        return None;
    }
    let mut at = match d[1] {
        0x0a | 0x0b => 4,
        0x04 => 10,
        _ => return None,
    };
    let len = (u16::from_be_bytes([d[2], d[3]]) as usize).min(d.len());
    let d = &d[..len];
    if *d.get(at)? != 0x01 {
        return None;
    }
    let control = *d.get(at + 1)?;
    if control & 0x80 != 0 {
        return None;
    }
    at += 2;
    if control & 0x20 != 0 {
        let dlen = *d.get(at + 2)? as usize;
        at += 3 + dlen;
    }
    let mut route = Route::default();
    if control & 0x08 != 0 {
        route.net = u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?]);
        let slen = *d.get(at + 2)? as usize;
        route.mac = d.get(at + 3..at + 3 + slen)?.to_vec();
        at += 3 + slen;
    }
    if control & 0x20 != 0 {
        at += 1; // hop count
    }
    Some((route, d.get(at..)?))
}

#[derive(Clone, PartialEq, Debug)]
pub enum Apdu<'a> {
    IAm {
        device: ObjectId,
        vendor: u32,
    },
    Ack {
        invoke: u8,
        body: &'a [u8],
    },
    Error {
        invoke: u8,
        class: u32,
        code: u32,
    },
    Reject {
        invoke: u8,
        reason: u8,
    },
    Abort {
        invoke: u8,
        reason: u8,
    },
    /// An unconfirmed COV notification: the device that sent it, the object, and its
    /// present value if the notification has one.
    Cov {
        device: u32,
        obj: ObjectId,
        value: Option<Value>,
    },
    Other,
}

pub fn apdu(b: &[u8]) -> Apdu<'_> {
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    match at(0) >> 4 {
        1 if at(1) == I_AM => {
            let mut r = Reader::new(&b[2..]);
            let Some(Value::Object(device)) = r.value() else { return Apdu::Other };
            let _max_apdu = r.value();
            let _segmentation = r.value();
            let vendor = match r.value() {
                Some(Value::Unsigned(v)) => v as u32,
                _ => 0,
            };
            Apdu::IAm { device, vendor }
        }
        1 if at(1) == COV_NOTIFICATION => cov(&b[2..]).unwrap_or(Apdu::Other),
        2 if b.len() >= 3 => Apdu::Ack { invoke: at(1), body: &[] },
        // Segmented answers aren't asked for; one that comes anyway is skipped.
        3 if at(0) & 0x08 == 0 && b.len() >= 3 => Apdu::Ack { invoke: at(1), body: &b[3..] },
        5 if b.len() >= 3 => {
            let mut r = Reader::new(&b[3..]);
            if matches!(r.peek(), Some((_, true, Kind::Open))) {
                r.header();
            }
            match (r.value(), r.value()) {
                (Some(Value::Enumerated(class)), Some(Value::Enumerated(code))) => {
                    Apdu::Error { invoke: at(1), class, code }
                }
                _ => Apdu::Error { invoke: at(1), class: u32::MAX, code: u32::MAX },
            }
        }
        6 if b.len() >= 3 => Apdu::Reject { invoke: at(1), reason: at(2) },
        7 if b.len() >= 3 => Apdu::Abort { invoke: at(1), reason: at(2) },
        _ => Apdu::Other,
    }
}

fn cov(b: &[u8]) -> Option<Apdu<'_>> {
    let mut r = Reader::new(b);
    r.context(0)?; // subscriber process
    let device = r.context_object(1)?;
    let obj = r.context_object(2)?;
    r.context(3)?; // time remaining
    r.opening(4)?;
    let mut value = None;
    loop {
        if matches!(r.peek()?, (4, true, Kind::Close)) {
            break;
        }
        let prop = r.context(0)?;
        if matches!(r.peek()?, (1, true, Kind::Data(_))) {
            r.context(1)?;
        }
        r.opening(2)?;
        let mut first = None;
        loop {
            match r.peek()? {
                (2, true, Kind::Close) => {
                    r.header();
                    break;
                }
                (_, true, Kind::Open) => {
                    // A constructed value (status flags are a bit string, so this is rare):
                    // skip to its end.
                    let mut depth = 0;
                    loop {
                        match r.header()? {
                            (_, _, Kind::Open) => depth += 1,
                            (_, _, Kind::Close) => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            (_, _, Kind::Data(len)) => {
                                r.take(len)?;
                            }
                        }
                    }
                }
                (_, true, Kind::Data(len)) => {
                    r.header();
                    r.take(len)?;
                }
                _ => {
                    let v = r.value()?;
                    first.get_or_insert(v);
                }
            }
        }
        if matches!(r.peek(), Some((3, true, Kind::Data(_)))) {
            r.context(3)?;
        }
        if prop == PRESENT_VALUE as u64 {
            value = first;
        }
    }
    Some(Apdu::Cov { device: device.instance, obj, value })
}

/// The values in a ReadProperty answer.
pub fn read_ack(body: &[u8]) -> Option<Vec<Value>> {
    let mut r = Reader::new(body);
    r.header()?; // object identifier (context 0)
    r.take(4)?;
    r.context(1)?;
    if matches!(r.peek()?, (2, true, Kind::Data(_))) {
        r.context(2)?;
    }
    r.opening(3)?;
    let mut out = vec![];
    loop {
        match r.peek()? {
            (3, true, Kind::Close) => return Some(out),
            (_, true, _) => return None,
            _ => out.push(r.value()?),
        }
    }
}

pub fn error_text(class: u32, code: u32) -> String {
    match code {
        31 => "no such object".into(),
        32 => "no such property".into(),
        37 => "value out of range".into(),
        40 => "it can't be written".into(),
        _ => format!("error (class {class}, code {code})"),
    }
}

pub fn reject_text(reason: u8) -> &'static str {
    match reason {
        2 => "inconsistent parameters",
        3 => "invalid parameter data type",
        4 => "invalid tag",
        5 => "missing required parameter",
        6 => "parameter out of range",
        9 => "unrecognized service",
        _ => "request refused",
    }
}

pub fn abort_text(reason: u8) -> &'static str {
    match reason {
        4 => "segmentation not supported (the answer is too big)",
        5 => "security error",
        9 => "out of resources",
        11 => "the answer is too big",
        _ => "aborted",
    }
}

/// A BACnet engineering unit as a unit of measurement, a device class and whether it
/// counts up (energy).
pub fn unit(u: u32) -> (&'static str, &'static str, bool) {
    match u {
        2 => ("mA", "current", false),
        3 => ("A", "current", false),
        5 => ("V", "voltage", false),
        6 => ("kV", "voltage", false),
        8 => ("VA", "apparent_power", false),
        11 => ("var", "reactive_power", false),
        15 => ("", "power_factor", false),
        18 => ("Wh", "energy", true),
        19 => ("kWh", "energy", true),
        146 => ("MWh", "energy", true),
        27 => ("Hz", "frequency", false),
        29 => ("%", "humidity", false),
        37 => ("lx", "illuminance", false),
        47 => ("W", "power", false),
        48 => ("kW", "power", false),
        49 => ("MW", "power", false),
        53 => ("Pa", "pressure", false),
        54 => ("kPa", "pressure", false),
        55 => ("bar", "pressure", false),
        56 => ("psi", "pressure", false),
        62 => ("°C", "temperature", false),
        63 => ("K", "temperature", false),
        64 => ("°F", "temperature", false),
        71 => ("h", "duration", false),
        72 => ("min", "duration", false),
        73 => ("s", "duration", false),
        74 => ("m/s", "speed", false),
        80 => ("m³", "volume", false),
        82 => ("L", "volume", false),
        83 => ("gal", "volume", false),
        84 => ("ft³/min", "volume_flow_rate", false),
        87 => ("L/s", "volume_flow_rate", false),
        88 => ("L/min", "volume_flow_rate", false),
        135 => ("m³/h", "volume_flow_rate", false),
        96 => ("ppm", "", false),
        97 => ("ppb", "", false),
        98 => ("%", "", false),
        219 => ("µg/m³", "", false),
        232 => ("dBA", "sound_pressure", false),
        _ => ("", "", false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames() {
        assert_eq!(who_is(), vec![0x81, 0x0b, 0, 12, 1, 0x20, 0xff, 0xff, 0, 0xff, 0x10, 0x08]);
        // ReadProperty analog-input 1, present-value, invoke id 1.
        let f = confirmed(&Route::default(), 1, READ_PROPERTY, &read_property(ObjectId::new(0, 1), 85, None));
        assert_eq!(f, vec![0x81, 0x0a, 0, 17, 1, 4, 0, 5, 1, 12, 0x0c, 0, 0, 0, 1, 0x19, 0x55]);
        // To an MS/TP device (network 5, MAC 0x12) behind a router.
        let f = confirmed(&Route { net: 5, mac: vec![0x12] }, 2, READ_PROPERTY, &[]);
        assert_eq!(&f[4..], &[1, 0x24, 0, 5, 1, 0x12, 0xff, 0, 5, 2, 12]);
        // WriteProperty binary-output 3, present-value active, priority 8.
        let b = write_property(ObjectId::new(4, 3), 85, &Value::Enumerated(1), Some(8));
        assert_eq!(b, vec![0x0c, 0x01, 0, 0, 3, 0x19, 0x55, 0x3e, 0x91, 1, 0x3f, 0x49, 8]);
        let mut v = vec![];
        Value::Real(21.5).encode(&mut v);
        Value::Signed(-2).encode(&mut v);
        Value::Unsigned(300).encode(&mut v);
        assert_eq!(v, vec![0x44, 0x41, 0xac, 0, 0, 0x31, 0xfe, 0x22, 1, 0x2c]);
    }

    #[test]
    fn answers() {
        // An I-Am from device 1234, vendor 260, relayed by a router from network 5.
        let d = [
            0x81, 0x0b, 0, 25, 1, 0x08, 0, 5, 1, 0x12, 0x10, 0, 0xc4, 0x02, 0, 0x04, 0xd2, 0x22, 0x01, 0xe0, 0x91, 3,
            0x22, 0x01, 0x04,
        ];
        let (route, a) = parse(&d).unwrap();
        assert_eq!(route, Route { net: 5, mac: vec![0x12] });
        assert_eq!(apdu(a), Apdu::IAm { device: ObjectId::new(DEVICE, 1234), vendor: 260 });

        // ReadProperty ack: analog-input 1, present-value, 21.5.
        let ack = [0x30, 7, 12, 0x0c, 0, 0, 0, 1, 0x19, 0x55, 0x3e, 0x44, 0x41, 0xac, 0, 0, 0x3f];
        let Apdu::Ack { invoke: 7, body } = apdu(&ack) else { panic!() };
        assert_eq!(read_ack(body), Some(vec![Value::Real(21.5)]));
        // An object list, by index 0 (its length) and whole.
        let ack = [0x0c, 2, 0, 0, 1, 0x19, 76, 0x29, 0, 0x3e, 0x21, 3, 0x3f];
        assert_eq!(read_ack(&ack), Some(vec![Value::Unsigned(3)]));
        let ack = [0x0c, 2, 0, 0, 1, 0x19, 76, 0x3e, 0xc4, 0, 0, 0, 1, 0xc4, 0x00, 0xc0, 0, 2, 0x3f];
        assert_eq!(read_ack(&ack), Some(vec![Value::Object(ObjectId::new(0, 1)), Value::Object(ObjectId::new(3, 2))]));
        // A name in UTF-8 with an extended length.
        let mut ack = vec![0x0c, 0, 0, 0, 1, 0x19, 77, 0x3e, 0x75, 7, 0];
        ack.extend_from_slice(b"Room 1");
        ack.push(0x3f);
        assert_eq!(read_ack(&ack), Some(vec![Value::Text("Room 1".into())]));

        assert_eq!(apdu(&[0x50, 9, 15, 0x91, 2, 0x91, 40]), Apdu::Error { invoke: 9, class: 2, code: 40 });
        assert_eq!(apdu(&[0x20, 9, 15]), Apdu::Ack { invoke: 9, body: &[] });
        assert_eq!(apdu(&[0x71, 9, 4]), Apdu::Abort { invoke: 9, reason: 4 });
        // ReadPropertyMultiple of two present values, the second refused.
        let objs = [ObjectId::new(0, 1), ObjectId::new(3, 2)];
        assert_eq!(
            read_property_multiple(&objs, PRESENT_VALUE),
            vec![0x0c, 0, 0, 0, 1, 0x1e, 0x09, 0x55, 0x1f, 0x0c, 0, 0xc0, 0, 2, 0x1e, 0x09, 0x55, 0x1f]
        );
        let ack = [
            0x0c, 0, 0, 0, 1, 0x1e, 0x29, 0x55, 0x4e, 0x44, 0x41, 0xac, 0, 0, 0x4f, 0x1f, 0x0c, 0, 0xc0, 0, 2, 0x1e,
            0x29, 0x55, 0x5e, 0x91, 1, 0x91, 31, 0x5f, 0x1f,
        ];
        assert_eq!(
            read_multiple_ack(&ack, PRESENT_VALUE),
            Some(vec![(objs[0], Ok(Value::Real(21.5))), (objs[1], Err("no such object".to_string()))])
        );
        // A COV notification from device 1234: analog-input 1 is 21.5, with its status flags.
        let n = [
            0x10, 0x02, 0x09, 0x01, 0x1c, 0x02, 0x00, 0x04, 0xd2, 0x2c, 0, 0, 0, 1, 0x39, 0x78, 0x4e, 0x09, 0x55, 0x2e,
            0x44, 0x41, 0xac, 0, 0, 0x2f, 0x09, 0x6f, 0x2e, 0x82, 0x04, 0x00, 0x2f, 0x4f,
        ];
        assert_eq!(apdu(&n), Apdu::Cov { device: 1234, obj: ObjectId::new(0, 1), value: Some(Value::Real(21.5)) });
        assert_eq!(
            subscribe_cov(1, ObjectId::new(0, 1), 600),
            vec![0x09, 1, 0x1c, 0, 0, 0, 1, 0x29, 0, 0x3a, 0x02, 0x58]
        );
        let mut r = Reader::new(&[0x31, 0xfe, 0x32, 0xff, 0x7f]);
        assert_eq!((r.value(), r.value()), (Some(Value::Signed(-2)), Some(Value::Signed(-129))));
    }
}
