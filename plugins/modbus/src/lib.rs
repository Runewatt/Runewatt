//! Modbus TCP devices: solar inverters, batteries, meters, heat pumps and EV chargers.
//!
//! Two ways to describe a device. **SunSpec** inverters and meters (SMA, Fronius, SolarEdge,
//! Huawei, Kostal and many more) describe themselves: the plugin finds the `SunS` marker at
//! register 40000 (or 0, or 50000), walks the chain of models after it and shows what it
//! knows: the common model (maker, model, serial number), inverters (101–103 with scale
//! factors, 111–113 in floating point), meters (201–204), basic storage (124: battery
//! charge, voltage and whether it's charging) and battery banks (802: charge, health, voltage,
//! current, power, capacity, cycles and cell voltages). **Register maps** cover
//! everything else: each register is an entry in the settings with its table, type, word
//! order, scale and unit, and becomes a sensor, binary sensor, switch or number. Settings from
//! 0.1 put each in one line of text (`registers`), which is still read: both become a [`Reg`].
//!
//! Modbus TCP itself: a 7-byte MBAP header (transaction id, protocol 0, length, unit id) and
//! a PDU. Functions 1–4 read coils, discrete inputs, holding and input registers; 5, 6 and 16
//! write a coil, a register and several registers. One connection per address, kept open
//! between polls and opened again when it drops.
//!
//! **RTU-over-TCP gateways** (serial-to-Ethernet or Wi-Fi adapters on an RS-485 bus, such as
//! the Elfin EW11, Waveshare and USR boxes) pass Modbus RTU frames through unchanged: the
//! unit id, the PDU and a CRC-16 (polynomial 0xA001, low byte first), with no header. An
//! answer's length follows from its function code, and with no transaction id to match, a
//! late or garbled answer closes the connection so it can't be taken for the next one.

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;

const TIMEOUT: Duration = Duration::from_secs(3);
/// Polls in a row a device can miss before it shows as unavailable.
const MISSES: u32 = 3;
/// Where SunSpec devices put their `SunS` marker, in the order they're tried.
const SUNSPEC_BASES: [u16; 3] = [40000, 0, 50000];
const SUNS: [u16; 2] = [0x5375, 0x6e53];

// ---- Settings ------------------------------------------------------------------------

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "default_port")]
    port: u16,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
    #[serde(default = "yes")]
    sunspec: bool,
    #[serde(default = "default_units")]
    sunspec_units: Vec<u8>,
    #[serde(default)]
    register_list: Vec<RegCfg>,
    /// Settings from 0.1: one register per line. Read after `register_list`.
    #[serde(default)]
    registers: Vec<String>,
    /// Gateways that pass Modbus RTU frames through over TCP.
    #[serde(default)]
    rtu_gateways: Vec<String>,
    #[serde(default = "default_rtu_port")]
    rtu_port: u16,
}
fn default_port() -> u16 {
    502
}
fn default_rtu_port() -> u16 {
    8899
}
fn default_poll() -> u64 {
    15
}
fn yes() -> bool {
    true
}
fn default_units() -> Vec<u8> {
    vec![1]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Table {
    #[default]
    Holding,
    Input,
    Coil,
    Discrete,
}

impl Table {
    /// Coils and discrete inputs hold bits; the others 16-bit registers.
    pub fn bits(self) -> bool {
        matches!(self, Table::Coil | Table::Discrete)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DataType {
    #[default]
    Uint16,
    Int16,
    Uint32,
    Int32,
    Float32,
    Uint64,
    Int64,
    Float64,
}

impl DataType {
    pub fn words(self) -> u16 {
        match self {
            DataType::Uint16 | DataType::Int16 => 1,
            DataType::Uint32 | DataType::Int32 | DataType::Float32 => 2,
            _ => 4,
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "uint16" => DataType::Uint16,
            "int16" => DataType::Int16,
            "uint32" => DataType::Uint32,
            "int32" => DataType::Int32,
            "float32" => DataType::Float32,
            "uint64" => DataType::Uint64,
            "int64" => DataType::Int64,
            "float64" => DataType::Float64,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WordOrder {
    /// The most significant word first (the Modbus convention).
    #[default]
    Big,
    Little,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Sensor,
    BinarySensor,
    Switch,
    Number,
}

/// One register (or coil) from a `registers` line.
#[derive(Clone, Debug, PartialEq)]
pub struct Reg {
    pub host: String,
    pub unit: u8,
    pub kind: Kind,
    pub name: String,
    pub table: Table,
    pub address: u16,
    pub data_type: DataType,
    pub word_order: WordOrder,
    pub scale: f64,
    pub offset: f64,
    pub precision: Option<u32>,
    pub unit_of_measurement: String,
    pub device_class: String,
    pub state_class: String,
    /// For a switch on a holding register: the values written for on and off.
    pub on_value: f64,
    pub off_value: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
}

/// One entry of `register_list`: each option of a 0.1 line as a field of its own.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct RegCfg {
    pub entity: String,
    pub name: String,
    pub address: String,
    pub unit_id: u8,
    pub table: String,
    pub register: Option<u16>,
    pub data_type: String,
    pub low_word_first: bool,
    pub scale: f64,
    pub offset: f64,
    pub precision: Option<u32>,
    pub unit_of_measurement: String,
    pub device_class: String,
    pub state_class: String,
    pub on_value: f64,
    pub off_value: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
}

impl Default for RegCfg {
    fn default() -> Self {
        RegCfg {
            entity: String::new(),
            name: String::new(),
            address: String::new(),
            unit_id: 1,
            table: "holding".into(),
            register: None,
            data_type: "uint16".into(),
            low_word_first: false,
            scale: 1.0,
            offset: 0.0,
            precision: None,
            unit_of_measurement: String::new(),
            device_class: String::new(),
            state_class: String::new(),
            on_value: 1.0,
            off_value: 0.0,
            min: None,
            max: None,
            step: None,
        }
    }
}

impl RegCfg {
    /// The entry as a register, checked as a 0.1 line with the same options is.
    pub fn parse(&self) -> std::result::Result<Reg, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("needs a name".into());
        }
        let host = self.address.trim();
        if host.is_empty() {
            return Err("needs the device's address".into());
        }
        if host.contains('/') {
            return Err(format!("\"{host}\": put the unit id under Unit id, not after the address"));
        }
        let data_type = match self.data_type.trim() {
            "" => DataType::Uint16,
            t => DataType::parse(t).ok_or_else(|| {
                format!("unknown data type \"{t}\" (uint16, int16, uint32, int32, float32, uint64, int64 or float64)")
            })?,
        };
        let r = Reg {
            host: host.to_string(),
            unit: self.unit_id,
            kind: parse_kind(self.entity.trim())?,
            name: name.to_string(),
            table: parse_table(self.table.trim())?,
            address: self.register.ok_or("needs its register number")?,
            data_type,
            word_order: if self.low_word_first { WordOrder::Little } else { WordOrder::Big },
            scale: self.scale,
            offset: self.offset,
            precision: self.precision,
            unit_of_measurement: self.unit_of_measurement.trim().to_string(),
            device_class: self.device_class.trim().to_string(),
            state_class: self.state_class.trim().to_string(),
            on_value: self.on_value,
            off_value: self.off_value,
            min: self.min,
            max: self.max,
            step: self.step,
        };
        r.check()?;
        Ok(r)
    }
}

fn parse_kind(k: &str) -> std::result::Result<Kind, String> {
    Ok(match k {
        "sensor" => Kind::Sensor,
        "binary_sensor" => Kind::BinarySensor,
        "switch" => Kind::Switch,
        "number" => Kind::Number,
        k => return Err(format!("unknown entity type \"{k}\" (sensor, binary_sensor, switch or number)")),
    })
}

fn parse_table(t: &str) -> std::result::Result<Table, String> {
    Ok(match t {
        "holding" => Table::Holding,
        "input" => Table::Input,
        "coil" => Table::Coil,
        "discrete" => Table::Discrete,
        _ => return Err(format!("unknown table \"{t}\" (holding, input, coil or discrete)")),
    })
}

/// Reads a 0.1 `registers` line:
/// `entity | name | address[/unit] | table register | options`, for example
/// `sensor | Flow temperature | 192.168.1.60/1 | holding 100 | int16 scale=0.1 unit=°C class=temperature`.
pub fn parse_line(line: &str) -> std::result::Result<Reg, String> {
    let parts: Vec<&str> = line.split('|').map(str::trim).collect();
    if parts.len() < 4 {
        return Err("needs at least entity | name | address | table register".into());
    }
    let kind = parse_kind(parts[0])?;
    let name = parts[1].to_string();
    if name.is_empty() {
        return Err("needs a name".into());
    }
    let (host, unit) = match parts[2].split_once('/') {
        Some((h, u)) => (h.trim(), u.trim().parse::<u8>().map_err(|_| format!("bad unit id \"{u}\""))?),
        None => (parts[2], 1),
    };
    if host.is_empty() {
        return Err("needs the device's address".into());
    }
    let mut reg_words = parts[3].split_whitespace();
    let (table, address) = match (reg_words.next(), reg_words.next()) {
        (Some(t), Some(a)) => {
            let table = parse_table(t)?;
            let address = match a.strip_prefix("0x") {
                Some(h) => u16::from_str_radix(h, 16),
                None => a.parse(),
            }
            .map_err(|_| format!("bad register number \"{a}\""))?;
            (table, address)
        }
        _ => return Err("the fourth part is the table and register number, like \"holding 100\"".into()),
    };
    let mut r = Reg {
        host: host.to_string(),
        unit,
        kind,
        name,
        table,
        address,
        data_type: DataType::Uint16,
        word_order: WordOrder::Big,
        scale: 1.0,
        offset: 0.0,
        precision: None,
        unit_of_measurement: String::new(),
        device_class: String::new(),
        state_class: String::new(),
        on_value: 1.0,
        off_value: 0.0,
        min: None,
        max: None,
        step: None,
    };
    let num = |k: &str, v: &str| v.parse::<f64>().map_err(|_| format!("{k}={v} isn't a number"));
    for opt in parts.get(4).map(|o| o.split_whitespace().collect::<Vec<_>>()).unwrap_or_default() {
        if let Some(t) = DataType::parse(opt) {
            r.data_type = t;
            continue;
        }
        match opt.split_once('=') {
            None if opt == "little" => r.word_order = WordOrder::Little,
            None if opt == "big" => r.word_order = WordOrder::Big,
            Some(("scale", v)) => r.scale = num("scale", v)?,
            Some(("offset", v)) => r.offset = num("offset", v)?,
            Some(("precision", v)) => {
                r.precision = Some(v.parse().map_err(|_| format!("precision={v} isn't a whole number"))?)
            }
            Some(("unit", v)) => r.unit_of_measurement = v.to_string(),
            Some(("class", v)) => r.device_class = v.to_string(),
            Some(("state_class", v)) => r.state_class = v.to_string(),
            Some(("on", v)) => r.on_value = num("on", v)?,
            Some(("off", v)) => r.off_value = num("off", v)?,
            Some(("min", v)) => r.min = Some(num("min", v)?),
            Some(("max", v)) => r.max = Some(num("max", v)?),
            Some(("step", v)) => r.step = Some(num("step", v)?),
            _ => return Err(format!("unknown option \"{opt}\"")),
        }
    }
    r.check()?;
    Ok(r)
}

/// Every configured register: `register_list`'s entries, then the 0.1 lines, each with its
/// address as `hosts` spells it. A line for a register an entry already has (the same entity
/// type, address, unit, table and register) is passed over, with a note to log.
pub fn configured(
    list: &[RegCfg],
    lines: &[String],
    hosts: &[String],
) -> std::result::Result<(Vec<Reg>, Vec<String>), String> {
    let known = |r: Reg, which: &str| match hosts.iter().find(|h| h.eq_ignore_ascii_case(&r.host)) {
        Some(h) => Ok(Reg { host: h.clone(), ..r }),
        None => Err(format!("{which}: {} isn't in the device addresses or RTU gateways; add it there too", r.host)),
    };
    let mut out: Vec<Reg> = vec![];
    for (i, e) in list.iter().enumerate() {
        let name = e.name.trim();
        let which =
            if name.is_empty() { format!("register {}", i + 1) } else { format!("register {} ({name})", i + 1) };
        let r = e.parse().map_err(|err| format!("{which}: {err}"))?;
        out.push(known(r, &which)?);
    }
    let entered = out.len();
    let mut notes = vec![];
    for (i, line) in lines.iter().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let which = format!("register line {}", i + 1);
        let r = known(parse_line(line).map_err(|e| format!("{which}: {e}"))?, &which)?;
        let same =
            |o: &Reg| (o.kind, &o.host, o.unit, o.table, o.address) == (r.kind, &r.host, r.unit, r.table, r.address);
        if out[..entered].iter().any(same) {
            notes.push(format!("{which} ({}) is also in the register list; the entry there is used", r.name));
            continue;
        }
        out.push(r);
    }
    Ok((out, notes))
}

impl Reg {
    /// What's wrong with this register's settings, if anything.
    pub fn check(&self) -> std::result::Result<(), String> {
        let bits = matches!(self.table, Table::Coil | Table::Discrete);
        let writable = matches!(self.table, Table::Coil | Table::Holding);
        match self.kind {
            Kind::Switch | Kind::Number if !writable => Err(format!(
                "\"{}\": a {:?} table can't be written; use a holding register or a coil",
                self.name, self.table
            )),
            Kind::Number | Kind::Sensor if bits => Err(format!(
                "\"{}\": coils and discrete inputs are on or off; make it a binary_sensor or a switch",
                self.name
            )),
            _ if self.scale == 0.0 => Err(format!("\"{}\": scale can't be 0", self.name)),
            _ => Ok(()),
        }
    }

    /// The register's raw words as the value to show.
    pub fn value(&self, words: &[u16]) -> f64 {
        decode(words, self.data_type, self.word_order) * self.scale + self.offset
    }

    /// The words to write for `v`.
    pub fn raw(&self, v: f64) -> Vec<u16> {
        encode((v - self.offset) / self.scale, self.data_type, self.word_order)
    }
}

// ---- Values --------------------------------------------------------------------------

/// A number from registers, the most significant word first unless `order` says otherwise.
pub fn decode(words: &[u16], t: DataType, order: WordOrder) -> f64 {
    let mut w: Vec<u16> = words.iter().copied().take(t.words() as usize).collect();
    if order == WordOrder::Little {
        w.reverse();
    }
    let bits = w.iter().fold(0u64, |acc, x| (acc << 16) | *x as u64);
    match t {
        DataType::Uint16 | DataType::Uint32 | DataType::Uint64 => bits as f64,
        DataType::Int16 => bits as u16 as i16 as f64,
        DataType::Int32 => bits as u32 as i32 as f64,
        DataType::Int64 => bits as i64 as f64,
        DataType::Float32 => f32::from_bits(bits as u32) as f64,
        DataType::Float64 => f64::from_bits(bits),
    }
}

/// The registers for `v`, rounded and clamped to what the type holds.
pub fn encode(v: f64, t: DataType, order: WordOrder) -> Vec<u16> {
    let r = v.round();
    let bits: u64 = match t {
        DataType::Uint16 => r.clamp(0.0, u16::MAX as f64) as u64,
        DataType::Int16 => r.clamp(i16::MIN as f64, i16::MAX as f64) as i16 as u16 as u64,
        DataType::Uint32 => r.clamp(0.0, u32::MAX as f64) as u64,
        DataType::Int32 => r.clamp(i32::MIN as f64, i32::MAX as f64) as i32 as u32 as u64,
        DataType::Uint64 => r.max(0.0) as u64,
        DataType::Int64 => r as i64 as u64,
        DataType::Float32 => (v as f32).to_bits() as u64,
        DataType::Float64 => v.to_bits(),
    };
    let n = t.words() as usize;
    let mut w: Vec<u16> = (0..n).rev().map(|i| (bits >> (16 * i)) as u16).collect();
    if order == WordOrder::Little {
        w.reverse();
    }
    w
}

/// A number with `decimals` places, without trailing zeros past the point.
pub fn number(v: f64, decimals: u32) -> String {
    let s = format!("{v:.*}", decimals as usize);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

// ---- Modbus TCP ----------------------------------------------------------------------

pub fn exception(code: u8) -> &'static str {
    match code {
        1 => "illegal function",
        2 => "illegal data address",
        3 => "illegal data value",
        4 => "device failure",
        5 => "acknowledged, still working",
        6 => "device busy",
        0x0a => "gateway path unavailable",
        0x0b => "no answer from the device behind the gateway",
        _ => "error",
    }
}

/// A request frame: MBAP header and PDU.
pub fn frame(tid: u16, unit: u8, pdu: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(7 + pdu.len());
    f.extend_from_slice(&tid.to_be_bytes());
    f.extend_from_slice(&[0, 0]);
    f.extend_from_slice(&((pdu.len() + 1) as u16).to_be_bytes());
    f.push(unit);
    f.extend_from_slice(pdu);
    f
}

/// Modbus RTU's CRC-16: polynomial 0xA001 (reflected 0x8005), starting at 0xFFFF.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xffffu16;
    for b in data {
        crc ^= *b as u16;
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xa001 } else { crc >> 1 };
        }
    }
    crc
}

/// An RTU frame: unit id, PDU and CRC, low byte first.
pub fn rtu_frame(unit: u8, pdu: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(3 + pdu.len());
    f.push(unit);
    f.extend_from_slice(pdu);
    f.extend_from_slice(&crc16(&f).to_le_bytes());
    f
}

/// How many bytes follow the unit id and function code of an RTU answer, CRC included,
/// given the byte after the function code (`next`).
pub fn rtu_rest(fc: u8, next: u8) -> Option<usize> {
    match fc {
        f if f & 0x80 != 0 => Some(3),
        1..=4 => Some(1 + next as usize + 2),
        5 | 6 | 15 | 16 => Some(6),
        _ => None,
    }
}

struct Client {
    host: String,
    port: u16,
    conn: Option<TcpConn>,
    tid: u16,
    /// An RTU-over-TCP gateway rather than a Modbus TCP device.
    rtu: bool,
    /// The exception code of the last request, if the device refused it.
    last_exception: Option<u8>,
}

impl Client {
    fn exchange(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        if self.conn.is_none() {
            self.conn = Some(TcpConn::connect(&self.host, self.port, TIMEOUT)?);
        }
        if self.rtu {
            return self.exchange_rtu(unit, pdu);
        }
        self.tid = self.tid.wrapping_add(1);
        let c = self.conn.as_ref().expect("connected");
        c.write(&frame(self.tid, unit, pdu))?;
        loop {
            let h = c.read_exact(7, TIMEOUT)?;
            let tid = u16::from_be_bytes([h[0], h[1]]);
            let len = u16::from_be_bytes([h[4], h[5]]) as usize;
            if !(2..=254).contains(&len) {
                bail!("{} sent a frame that isn't Modbus TCP", self.host);
            }
            let body = c.read_exact(len - 1, TIMEOUT)?;
            // An answer to an earlier request that timed out: skip it.
            if tid == self.tid {
                return Ok(body);
            }
        }
    }

    fn exchange_rtu(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        let c = self.conn.as_ref().expect("connected");
        c.write(&rtu_frame(unit, pdu))?;
        let mut f = match c.read_exact(3, TIMEOUT) {
            Ok(f) => f,
            Err(e) => bail!(
                "{}: no answer from unit {unit} ({e}); check its unit id and the gateway's serial settings",
                self.host
            ),
        };
        let Some(rest) = rtu_rest(f[1], f[2]) else {
            bail!("{} sent a frame that isn't Modbus RTU", self.host);
        };
        f.extend(c.read_exact(rest - 1, TIMEOUT)?);
        let n = f.len() - 2;
        if crc16(&f[..n]).to_le_bytes() != [f[n], f[n + 1]] {
            bail!("{} sent a frame with a bad checksum (noise on the RS-485 wires?)", self.host);
        }
        if f[0] != unit {
            bail!("{} answered for unit {} instead of {unit}", self.host, f[0]);
        }
        Ok(f[1..n].to_vec())
    }

    /// Sends `pdu` and gives back the answer's PDU, or the device's exception as an error.
    fn call(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
        self.last_exception = None;
        let had = self.conn.is_some();
        let r = match self.exchange(unit, pdu) {
            Ok(r) => r,
            Err(e) => {
                self.conn = None;
                if !had {
                    return Err(e);
                }
                // The connection kept from the last poll may have been closed by the device.
                self.exchange(unit, pdu).inspect_err(|_| self.conn = None)?
            }
        };
        match r.first() {
            Some(f) if *f == pdu[0] | 0x80 => {
                let code = r.get(1).copied().unwrap_or(0);
                self.last_exception = Some(code);
                bail!("{} unit {unit}: {}", self.host, exception(code))
            }
            Some(f) if *f == pdu[0] => Ok(r),
            _ => bail!("{} answered a different request", self.host),
        }
    }

    fn read_regs(&mut self, unit: u8, table: Table, addr: u16, count: u16) -> Result<Vec<u16>> {
        let fc = if table == Table::Input { 4 } else { 3 };
        let [ah, al] = addr.to_be_bytes();
        let [ch, cl] = count.to_be_bytes();
        let r = self.call(unit, &[fc, ah, al, ch, cl])?;
        if r.len() < 2 || r[1] as usize != count as usize * 2 || r.len() < 2 + r[1] as usize {
            bail!("{} sent the wrong number of registers", self.host);
        }
        Ok(r[2..2 + count as usize * 2].chunks(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect())
    }

    fn read_bits(&mut self, unit: u8, table: Table, addr: u16, count: u16) -> Result<Vec<bool>> {
        let fc = if table == Table::Discrete { 2 } else { 1 };
        let [ah, al] = addr.to_be_bytes();
        let [ch, cl] = count.to_be_bytes();
        let r = self.call(unit, &[fc, ah, al, ch, cl])?;
        let n = count as usize;
        if r.len() < 2 || r[1] as usize != n.div_ceil(8) || r.len() < 2 + r[1] as usize {
            bail!("{} sent the wrong number of coils", self.host);
        }
        Ok((0..n).map(|i| r[2 + i / 8] >> (i % 8) & 1 == 1).collect())
    }

    fn read_bit(&mut self, unit: u8, table: Table, addr: u16) -> Result<bool> {
        let fc = if table == Table::Discrete { 2 } else { 1 };
        let [ah, al] = addr.to_be_bytes();
        let r = self.call(unit, &[fc, ah, al, 0, 1])?;
        if r.len() < 3 {
            bail!("{} sent no coil state", self.host);
        }
        Ok(r[2] & 1 == 1)
    }

    fn write_coil(&mut self, unit: u8, addr: u16, on: bool) -> Result<()> {
        let [ah, al] = addr.to_be_bytes();
        self.call(unit, &[5, ah, al, if on { 0xff } else { 0 }, 0])?;
        Ok(())
    }

    fn write_regs(&mut self, unit: u8, addr: u16, words: &[u16]) -> Result<()> {
        let [ah, al] = addr.to_be_bytes();
        if let [w] = words {
            let [vh, vl] = w.to_be_bytes();
            self.call(unit, &[6, ah, al, vh, vl])?;
        } else {
            let [ch, cl] = (words.len() as u16).to_be_bytes();
            let mut pdu = vec![16, ah, al, ch, cl, (words.len() * 2) as u8];
            for w in words {
                pdu.extend_from_slice(&w.to_be_bytes());
            }
            self.call(unit, &pdu)?;
        }
        Ok(())
    }
}

// ---- SunSpec -------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Int16,
    Uint16,
    Uint32,
    Acc32,
    Float32,
}

/// A SunSpec point: (key, label, offset into the model, type, scale factor offset, device
/// class, unit, state class, factor).
pub type Point = (&'static str, &'static str, u16, Field, Option<u16>, &'static str, &'static str, &'static str, f64);

const INVERTER_INT: &[Point] = &[
    ("power", "AC power", 12, Field::Int16, Some(13), "power", "W", "measurement", 1.0),
    ("energy", "Energy", 22, Field::Acc32, Some(24), "energy", "kWh", "total_increasing", 0.001),
    ("current", "AC current", 0, Field::Uint16, Some(4), "current", "A", "measurement", 1.0),
    ("voltage", "AC voltage", 8, Field::Uint16, Some(11), "voltage", "V", "measurement", 1.0),
    ("frequency", "Frequency", 14, Field::Uint16, Some(15), "frequency", "Hz", "measurement", 1.0),
    ("dc_power", "DC power", 29, Field::Int16, Some(30), "power", "W", "measurement", 1.0),
    ("dc_voltage", "DC voltage", 27, Field::Uint16, Some(28), "voltage", "V", "measurement", 1.0),
    ("dc_current", "DC current", 25, Field::Uint16, Some(26), "current", "A", "measurement", 1.0),
    ("temperature", "Cabinet temperature", 31, Field::Int16, Some(35), "temperature", "°C", "measurement", 1.0),
];
const INVERTER_INT_STATE: u16 = 36;

const INVERTER_FLOAT: &[Point] = &[
    ("power", "AC power", 20, Field::Float32, None, "power", "W", "measurement", 1.0),
    ("energy", "Energy", 30, Field::Float32, None, "energy", "kWh", "total_increasing", 0.001),
    ("current", "AC current", 0, Field::Float32, None, "current", "A", "measurement", 1.0),
    ("voltage", "AC voltage", 14, Field::Float32, None, "voltage", "V", "measurement", 1.0),
    ("frequency", "Frequency", 22, Field::Float32, None, "frequency", "Hz", "measurement", 1.0),
    ("dc_power", "DC power", 36, Field::Float32, None, "power", "W", "measurement", 1.0),
    ("dc_voltage", "DC voltage", 34, Field::Float32, None, "voltage", "V", "measurement", 1.0),
    ("dc_current", "DC current", 32, Field::Float32, None, "current", "A", "measurement", 1.0),
    ("temperature", "Cabinet temperature", 38, Field::Float32, None, "temperature", "°C", "measurement", 1.0),
];
const INVERTER_FLOAT_STATE: u16 = 46;

const METER_INT: &[Point] = &[
    ("power", "Power", 16, Field::Int16, Some(20), "power", "W", "measurement", 1.0),
    ("energy_imported", "Energy imported", 44, Field::Acc32, Some(52), "energy", "kWh", "total_increasing", 0.001),
    ("energy_exported", "Energy exported", 36, Field::Acc32, Some(52), "energy", "kWh", "total_increasing", 0.001),
    ("current", "Current", 0, Field::Int16, Some(4), "current", "A", "measurement", 1.0),
    ("voltage", "Voltage", 5, Field::Int16, Some(13), "voltage", "V", "measurement", 1.0),
    ("frequency", "Frequency", 14, Field::Int16, Some(15), "frequency", "Hz", "measurement", 1.0),
];

/// Basic storage controls (124), as SunSpec's model file lays them out; the scale factors
/// sit at the end (WChaMax_SF 16, MinRsvPct_SF 19, ChaState_SF 20, StorAval_SF 21,
/// InBatV_SF 22). Only what it reports is read; its controls aren't written.
const STORAGE: &[Point] = &[
    ("battery", "Battery", 6, Field::Uint16, Some(20), "battery", "%", "measurement", 1.0),
    ("battery_voltage", "Battery voltage", 8, Field::Uint16, Some(22), "voltage", "V", "measurement", 1.0),
    ("stored_charge", "Stored charge", 7, Field::Uint16, Some(21), "", "Ah", "measurement", 1.0),
    ("max_charge_power", "Maximum charge power", 0, Field::Uint16, Some(16), "power", "W", "measurement", 1.0),
    ("reserve", "Minimum reserve", 5, Field::Uint16, Some(19), "", "%", "measurement", 1.0),
];
/// Where storage keeps its charge status (`ChaSt`).
const STORAGE_STATE: u16 = 9;

/// The battery base model (802), as SunSpec's model file lays it out (offsets after ID and
/// L); the scale factors sit at the end (WHRtg_SF 51, SoC_SF 54, SoH_SF 56, V_SF 57,
/// CellV_SF 58, A_SF 59, W_SF 61). Current and power keep the battery's own sign, which
/// SunSpec leaves to the maker.
const BATTERY: &[Point] = &[
    ("battery", "Battery", 9, Field::Uint16, Some(54), "battery", "%", "measurement", 1.0),
    ("health", "Battery health", 11, Field::Uint16, Some(56), "", "%", "measurement", 1.0),
    ("battery_voltage", "Battery voltage", 32, Field::Uint16, Some(57), "voltage", "V", "measurement", 1.0),
    ("battery_current", "Battery current", 42, Field::Int16, Some(59), "current", "A", "measurement", 1.0),
    ("battery_power", "Battery power", 45, Field::Int16, Some(61), "power", "W", "measurement", 1.0),
    ("capacity", "Battery capacity", 1, Field::Uint16, Some(51), "energy_storage", "kWh", "measurement", 0.001),
    ("cycles", "Battery cycles", 12, Field::Uint32, None, "", "", "total_increasing", 1.0),
    ("cell_voltage_max", "Highest cell voltage", 35, Field::Uint16, Some(58), "voltage", "V", "measurement", 1.0),
    ("cell_voltage_min", "Lowest cell voltage", 38, Field::Uint16, Some(58), "voltage", "V", "measurement", 1.0),
];
/// Where the battery base model keeps its charge status (`ChaSt`, the same values as 124's).
const BATTERY_STATE: u16 = 14;

/// The operating states of SunSpec inverters (`St`), from 1.
pub const INVERTER_STATES: &[&str] =
    &["off", "sleeping", "starting", "producing", "throttled", "shutting_down", "fault", "standby"];
/// The charge states of SunSpec storage (`ChaSt`), from 1.
pub const STORAGE_STATES: &[&str] = &["off", "empty", "discharging", "charging", "full", "holding", "testing"];

/// Where a model keeps an operating state: its register, the names of its values (from 1)
/// and an icon.
pub type State = (u16, &'static [&'static str], &'static str);

/// The points a model has, and its operating state.
pub fn points(model: u16) -> Option<(&'static [Point], Option<State>)> {
    match model {
        101..=103 => Some((INVERTER_INT, Some((INVERTER_INT_STATE, INVERTER_STATES, "mdi:solar-power")))),
        111..=113 => Some((INVERTER_FLOAT, Some((INVERTER_FLOAT_STATE, INVERTER_STATES, "mdi:solar-power")))),
        124 => Some((STORAGE, Some((STORAGE_STATE, STORAGE_STATES, "mdi:home-battery")))),
        802 => Some((BATTERY, Some((BATTERY_STATE, STORAGE_STATES, "mdi:home-battery")))),
        201..=204 => Some((METER_INT, None)),
        _ => None,
    }
}

/// A point's value from a model's registers, or None where the device doesn't have it.
pub fn point(regs: &[u16], p: &Point) -> Option<f64> {
    let (_, _, off, field, sf, ..) = *p;
    let at = |i: u16| regs.get(i as usize).copied();
    let raw = match field {
        Field::Int16 => Some(at(off)?).filter(|v| *v != 0x8000).map(|v| v as i16 as f64),
        Field::Uint16 => Some(at(off)?).filter(|v| *v != 0xffff).map(|v| v as f64),
        Field::Uint32 => {
            Some(((at(off)? as u32) << 16) | at(off + 1)? as u32).filter(|v| *v != u32::MAX).map(|v| v as f64)
        }
        // An accumulator of 0 means "not implemented" in SunSpec.
        Field::Acc32 => Some(((at(off)? as u32) << 16) | at(off + 1)? as u32).filter(|v| *v != 0).map(|v| v as f64),
        Field::Float32 => {
            Some(f32::from_bits(((at(off)? as u32) << 16) | at(off + 1)? as u32) as f64).filter(|v| v.is_finite())
        }
    }?;
    let scale = match sf {
        Some(s) => {
            let s = at(s)?;
            if s == 0x8000 {
                return None;
            }
            10f64.powi((s as i16).clamp(-10, 10) as i32)
        }
        None => 1.0,
    };
    Some(raw * scale * p.8)
}

/// Text from SunSpec string registers (two characters each).
pub fn text(regs: &[u16]) -> String {
    let bytes: Vec<u8> = regs.iter().flat_map(|w| w.to_be_bytes()).collect();
    String::from_utf8_lossy(&bytes).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()
}

/// Model (id, start of its points, length) along a SunSpec chain.
type Model = (u16, u16, u16);

/// A device in a SunSpec chain: its common model and the models that follow it.
#[derive(Debug, Clone, PartialEq)]
pub struct SunDevice {
    pub maker: String,
    pub model: String,
    pub version: String,
    pub serial: String,
    pub models: Vec<(u16, u16, u16)>,
}

/// Splits a chain of models into devices: each common model (1) starts one.
pub fn group(chain: &[(Model, Vec<u16>)]) -> Vec<SunDevice> {
    let mut out: Vec<SunDevice> = vec![];
    for ((id, start, len), regs) in chain {
        if *id == 1 {
            let s = |a: usize, b: usize| text(regs.get(a..b.min(regs.len())).unwrap_or(&[]));
            out.push(SunDevice {
                maker: s(0, 16),
                model: s(16, 32),
                version: s(40, 48),
                serial: s(48, 64),
                models: vec![],
            });
        } else if points(*id).is_some()
            && let Some(d) = out.last_mut()
        {
            d.models.push((*id, *start, *len));
        }
    }
    out.retain(|d| !d.models.is_empty());
    out
}

fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    s.trim_matches('_').to_string()
}

// ---- Devices -------------------------------------------------------------------------

struct Sensor {
    point: Point,
    entity: Entity,
}

/// A SunSpec model being polled.
struct Polled {
    start: u16,
    len: u16,
    sensors: Vec<Sensor>,
    state: Option<(State, Entity)>,
}

/// A register-map entity.
struct Mapped {
    reg: Reg,
    entity: Entity,
}

/// Registers next to each other in one table, read with one request.
#[derive(Debug, PartialEq)]
struct Batch {
    table: Table,
    start: u16,
    len: u16,
    /// Indexes into the device's `mapped`.
    members: Vec<usize>,
    /// The device refused the range: read its registers one at a time from now on.
    split: bool,
}

/// Registers this far apart or closer share a request (the ones between are read too).
const GAP: u16 = 8;
/// The most registers one request reads (the protocol allows 125 registers, 2000 bits).
const MAX_BATCH: u16 = 120;

/// Groups `(table, address, words)` by table and nearness, in address order.
fn batches(regs: &[(Table, u16, u16)]) -> Vec<Batch> {
    let mut order: Vec<usize> = (0..regs.len()).collect();
    order.sort_by_key(|&i| (regs[i].0 as u8, regs[i].1));
    let mut out: Vec<Batch> = vec![];
    for i in order {
        let (table, addr, n) = regs[i];
        let end = addr as u32 + n as u32;
        if let Some(b) = out.last_mut()
            && b.table == table
            && addr as u32 <= b.start as u32 + b.len as u32 + GAP as u32
            && end - b.start as u32 <= MAX_BATCH as u32
        {
            b.len = b.len.max((end - b.start as u32) as u16);
            b.members.push(i);
            continue;
        }
        out.push(Batch { table, start: addr, len: n, members: vec![i], split: false });
    }
    out
}

struct Device {
    unit: u8,
    name: String,
    polled: Vec<Polled>,
    mapped: Vec<Mapped>,
    batches: Vec<Batch>,
    misses: u32,
}

/// Everything at one address: its connection and the devices (unit ids) behind it.
struct Host {
    client: Client,
    devices: Vec<Device>,
}

fn sensor_attrs(class: &str, unit: &str, sc: &str) -> Value {
    let mut a = json!({});
    if !class.is_empty() {
        a["device_class"] = json!(class);
    }
    if !unit.is_empty() {
        a["unit_of_measurement"] = json!(unit);
    }
    if !sc.is_empty() {
        a["state_class"] = json!(sc);
    }
    a
}

impl Mapped {
    /// Shows what was read: the register's words, or for a coil or discrete input, 0 or 1.
    fn show(&mut self, words: &[u16]) -> Result<()> {
        let r = &self.reg;
        match r.kind {
            Kind::BinarySensor | Kind::Switch if r.table.bits() => {
                self.entity.set(if words[0] != 0 { "on" } else { "off" }, json!({}))?;
            }
            kind => {
                let v = r.value(words);
                let (state, attrs) = match kind {
                    Kind::BinarySensor => ((if v != 0.0 { "on" } else { "off" }).to_string(), json!({})),
                    Kind::Switch => {
                        let on = (v - r.on_value).abs() < 1e-9;
                        ((if on { "on" } else { "off" }).to_string(), json!({}))
                    }
                    _ => {
                        let decimals = r.precision.unwrap_or(if r.scale.fract() == 0.0 { 0 } else { 3 });
                        let mut a = sensor_attrs(&r.device_class, &r.unit_of_measurement, &r.state_class);
                        if kind == Kind::Number {
                            a["min"] = json!(r.min.unwrap_or(0.0));
                            a["max"] = json!(r.max.unwrap_or(65535.0 * r.scale + r.offset));
                            a["step"] = json!(r.step.unwrap_or(r.scale.abs()));
                            a["mode"] = json!("box");
                        }
                        (number(v, decimals), a)
                    }
                };
                self.entity.set(&state, attrs)?;
            }
        }
        Ok(())
    }
}

impl Device {
    fn poll(&mut self, c: &mut Client) -> Result<()> {
        for m in &mut self.polled {
            let regs = c.read_regs(self.unit, Table::Holding, m.start, m.len.min(125))?;
            for s in &mut m.sensors {
                let (_, _, _, _, _, class, unit, sc, _) = s.point;
                match point(&regs, &s.point) {
                    Some(v) => {
                        // Cell voltages differ in millivolts.
                        let decimals = if unit == "kWh" || s.point.0.starts_with("cell_") { 3 } else { 2 };
                        s.entity.set(&number(v, decimals), sensor_attrs(class, unit, sc))?;
                    }
                    None => {
                        s.entity.set("unknown", sensor_attrs(class, unit, sc))?;
                    }
                }
            }
            if let Some(((off, names, _), e)) = m.state.as_mut() {
                let st = regs.get(*off as usize).copied().unwrap_or(0) as usize;
                let shown = st.checked_sub(1).and_then(|i| names.get(i)).copied().unwrap_or("unknown");
                e.set(shown, json!({ "device_class": "enum", "options": *names }))?;
            }
        }
        for b in &mut self.batches {
            let together = if b.split || b.members.len() < 2 {
                None
            } else {
                let got = if b.table.bits() {
                    c.read_bits(self.unit, b.table, b.start, b.len).map(|v| v.into_iter().map(u16::from).collect())
                } else {
                    c.read_regs(self.unit, b.table, b.start, b.len)
                };
                match got {
                    Ok(v) => Some(v),
                    // Some devices refuse a range with a register they don't have in it.
                    Err(e) if matches!(c.last_exception, Some(2 | 3)) => {
                        info!("{} unit {}: {e}; reading these one at a time", c.host, self.unit);
                        b.split = true;
                        None
                    }
                    Err(e) => return Err(e),
                }
            };
            for &i in &b.members {
                let m = &mut self.mapped[i];
                let r = &m.reg;
                let n = if r.table.bits() { 1 } else { r.data_type.words() };
                let words = match &together {
                    Some(v) => {
                        let at = (r.address - b.start) as usize;
                        v[at..at + n as usize].to_vec()
                    }
                    None if r.table.bits() => vec![u16::from(c.read_bit(self.unit, r.table, r.address)?)],
                    None => c.read_regs(self.unit, r.table, r.address, n)?,
                };
                m.show(&words)?;
            }
        }
        Ok(())
    }

    fn unavailable(&mut self) -> Result<()> {
        for m in &mut self.polled {
            for s in &mut m.sensors {
                s.entity.unavailable()?;
            }
            if let Some((_, e)) = m.state.as_mut() {
                e.unavailable()?;
            }
        }
        for m in &mut self.mapped {
            m.entity.unavailable()?;
        }
        Ok(())
    }
}

/// Looks for a SunSpec chain at `unit` and reads it.
fn sunspec(c: &mut Client, unit: u8) -> Result<Vec<SunDevice>> {
    let mut base = None;
    for b in SUNSPEC_BASES {
        if let Ok(w) = c.read_regs(unit, Table::Holding, b, 2)
            && w == SUNS
        {
            base = Some(b);
            break;
        }
    }
    let Some(base) = base else { return Ok(vec![]) };
    let mut chain = vec![];
    let mut at = base as u32 + 2;
    for _ in 0..64 {
        let Ok(h) = c.read_regs(unit, Table::Holding, at as u16, 2) else { break };
        let (id, len) = (h[0], h[1]);
        if id == 0xffff || len == 0 {
            break;
        }
        // The common model is read for its names; the others when polled.
        let regs = if id == 1 { c.read_regs(unit, Table::Holding, at as u16 + 2, len.min(66))? } else { vec![] };
        chain.push(((id, (at + 2) as u16, len), regs));
        at += 2 + len as u32;
        if at > u16::MAX as u32 {
            break;
        }
    }
    Ok(group(&chain))
}

struct Modbus {
    cfg: Cfg,
    /// By address as typed.
    hosts: BTreeMap<String, Host>,
}

impl Modbus {
    /// The SunSpec devices and mapped registers at one unit id behind `addr`.
    fn setup(&mut self, addr: &str, unit: u8, regs: &[Reg]) -> Result<Option<Device>> {
        let probe = self.cfg.sunspec && self.cfg.sunspec_units.contains(&unit);
        let h = self.hosts.get_mut(addr).expect("host");
        let c = &mut h.client;
        let name = if unit == 1 { format!("Modbus {addr}") } else { format!("Modbus {addr} unit {unit}") };
        let mut dev = Device { unit, name, polled: vec![], mapped: vec![], batches: vec![], misses: 0 };
        if probe {
            match sunspec(c, unit) {
                Ok(found) => {
                    for (i, sd) in found.iter().enumerate() {
                        let key = if sd.serial.is_empty() {
                            format!("{}-{unit}-{i}", slug(addr))
                        } else {
                            slug(&format!("{}-{}", sd.maker, sd.serial))
                        };
                        let title = format!("{} {}", sd.maker, sd.model).trim().to_string();
                        let name = if title.is_empty() { format!("SunSpec device {}", i + 1) } else { title };
                        let mut info = DeviceInfo::new(format!("sunspec:{key}"), &name)
                            .manufacturer(&sd.maker)
                            .model(&sd.model)
                            .sw_version(&sd.version);
                        if !sd.serial.is_empty() {
                            info = info.serial_number(&sd.serial);
                        }
                        for &(id, start, len) in &sd.models {
                            let (pts, state_at) = points(id).expect("known model");
                            let mut sensors = vec![];
                            for p in pts {
                                let (k, label, _, _, _, class, unit_s, sc, _) = *p;
                                let mut d = EntityDescription::new("sensor", format!("{key}-{id}-{k}"))
                                    .name(format!("{name} {label}"))
                                    .device(&info)
                                    .unit(unit_s)
                                    .state_class(sc);
                                if !class.is_empty() {
                                    d = d.device_class(class);
                                }
                                sensors.push(Sensor { point: *p, entity: Entity::register(d, "unknown", json!({}))? });
                            }
                            let state = match state_at {
                                Some(st @ (_, names, icon)) => {
                                    let label = if matches!(id, 124 | 802) { "Battery status" } else { "Status" };
                                    let d = EntityDescription::new("sensor", format!("{key}-{id}-state"))
                                        .name(format!("{name} {label}"))
                                        .device(&info)
                                        .device_class("enum")
                                        .icon(icon);
                                    Some((st, Entity::register(d, "unknown", json!({ "options": names }))?))
                                }
                                None => None,
                            };
                            dev.polled.push(Polled { start, len, sensors, state });
                        }
                        info!("{addr} unit {unit}: SunSpec {name} ({} models)", sd.models.len());
                    }
                }
                Err(e) => debug!("{addr} unit {unit}: no SunSpec ({e})"),
            }
        }
        if !regs.is_empty() {
            let info = DeviceInfo::new(format!("modbus:{}-{unit}", slug(addr)), &dev.name).manufacturer("Modbus");
            for r in regs {
                let domain = match r.kind {
                    Kind::Sensor => "sensor",
                    Kind::BinarySensor => "binary_sensor",
                    Kind::Switch => "switch",
                    Kind::Number => "number",
                };
                let table = format!("{:?}", r.table).to_ascii_lowercase();
                let mut d = EntityDescription::new(domain, format!("{}-{unit}-{table}-{}", slug(addr), r.address))
                    .name(&r.name)
                    .device(&info);
                if !r.device_class.is_empty() {
                    d = d.device_class(&r.device_class);
                }
                if !r.unit_of_measurement.is_empty() {
                    d = d.unit(&r.unit_of_measurement);
                }
                if !r.state_class.is_empty() {
                    d = d.state_class(&r.state_class);
                }
                dev.mapped.push(Mapped { reg: r.clone(), entity: Entity::register(d, "unknown", json!({}))? });
            }
        }
        if dev.polled.is_empty() && dev.mapped.is_empty() {
            return Ok(None);
        }
        let regs: Vec<(Table, u16, u16)> = dev
            .mapped
            .iter()
            .map(|m| (m.reg.table, m.reg.address, if m.reg.table.bits() { 1 } else { m.reg.data_type.words() }))
            .collect();
        dev.batches = batches(&regs);
        Ok(Some(dev))
    }

    fn poll(&mut self) -> Result<()> {
        for (addr, h) in &mut self.hosts {
            for d in &mut h.devices {
                match d.poll(&mut h.client) {
                    Ok(()) => d.misses = 0,
                    Err(e) => {
                        d.misses += 1;
                        if d.misses == MISSES {
                            warn!("{addr} unit {}: {e}", d.unit);
                        }
                        if d.misses >= MISSES {
                            d.unavailable()?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn command(&mut self, eid: &str, call: &ServiceCall) -> Result<bool> {
        for h in self.hosts.values_mut() {
            for d in &mut h.devices {
                let Some(i) = d.mapped.iter().position(|m| m.entity.id == eid) else { continue };
                let r = d.mapped[i].reg.clone();
                let c = &mut h.client;
                match (r.kind, call.domain.as_str(), call.service.as_str()) {
                    (Kind::Switch, "switch", s @ ("turn_on" | "turn_off" | "toggle")) => {
                        let on = match s {
                            "turn_on" => true,
                            "turn_off" => false,
                            _ => d.mapped[i].entity.state() != Some("on"),
                        };
                        if r.table == Table::Coil {
                            c.write_coil(d.unit, r.address, on)?;
                        } else {
                            c.write_regs(d.unit, r.address, &r.raw(if on { r.on_value } else { r.off_value }))?;
                        }
                    }
                    (Kind::Number, "number", "set_value") => {
                        let v = call.f64("value").ok_or_else(|| Error::invalid("set_value needs `value`"))?;
                        if r.min.is_some_and(|m| v < m) || r.max.is_some_and(|m| v > m) {
                            return Err(Error::invalid(format!(
                                "{v} is outside {} to {}",
                                r.min.map_or("any".into(), |m| m.to_string()),
                                r.max.map_or("any".into(), |m| m.to_string())
                            )));
                        }
                        c.write_regs(d.unit, r.address, &r.raw(v))?;
                    }
                    _ => return Err(call.unsupported()),
                }
                d.poll(c)?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Plugin for Modbus {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let clean = |l: &[String]| -> Vec<String> {
            l.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect()
        };
        let rtu = clean(&cfg.rtu_gateways);
        let mut hosts = clean(&cfg.hosts);
        if let Some(h) = rtu.iter().find(|g| hosts.iter().any(|h| h.eq_ignore_ascii_case(g))) {
            bail!("{h} is both a device address and an RTU gateway; keep it in one of the two");
        }
        hosts.extend(rtu.iter().cloned());
        if hosts.is_empty() {
            bail!("no device addresses are set: add the address of each Modbus TCP device or RTU gateway");
        }
        let (regs, notes) = configured(&cfg.register_list, &cfg.registers, &hosts).map_err(Error::invalid)?;
        for note in notes {
            info!("{note}");
        }
        let mut me = Modbus { cfg, hosts: BTreeMap::new() };
        for addr in &hosts {
            let is_rtu = rtu.contains(addr);
            let port = if is_rtu { me.cfg.rtu_port } else { me.cfg.port };
            let client = Client { host: addr.clone(), port, conn: None, tid: 0, rtu: is_rtu, last_exception: None };
            me.hosts.insert(addr.clone(), Host { client, devices: vec![] });
            let mut units: Vec<u8> = if me.cfg.sunspec { me.cfg.sunspec_units.clone() } else { vec![] };
            units.extend(regs.iter().filter(|r| r.host == *addr).map(|r| r.unit));
            units.sort_unstable();
            units.dedup();
            for unit in units {
                let mine: Vec<Reg> = regs.iter().filter(|r| r.host == *addr && r.unit == unit).cloned().collect();
                match me.setup(addr, unit, &mine) {
                    Ok(Some(dev)) => me.hosts.get_mut(addr).expect("host").devices.push(dev),
                    Ok(None) => {
                        warn!("{addr} unit {unit}: no SunSpec device found; add its registers in the settings")
                    }
                    Err(e) => warn!("{addr} unit {unit}: {e}"),
                }
            }
        }
        me.poll()?;
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        for eid in &call.entity_ids {
            self.command(eid, &call)?;
        }
        Ok(None)
    }
}

export_plugin!(Modbus);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_encodes() {
        assert_eq!(decode(&[0xffff], DataType::Int16, WordOrder::Big), -1.0);
        assert_eq!(decode(&[0x0001, 0x0002], DataType::Uint32, WordOrder::Big), 65538.0);
        assert_eq!(decode(&[0x0002, 0x0001], DataType::Uint32, WordOrder::Little), 65538.0);
        assert_eq!(decode(&[0x4148, 0x0000], DataType::Float32, WordOrder::Big), 12.5);
        assert_eq!(encode(-2.0, DataType::Int16, WordOrder::Big), vec![0xfffe]);
        assert_eq!(encode(65538.0, DataType::Uint32, WordOrder::Little), vec![0x0002, 0x0001]);
        assert_eq!(encode(12.5, DataType::Float32, WordOrder::Big), vec![0x4148, 0x0000]);
    }

    #[test]
    fn reads_register_lines() {
        let r = parse_line(
            "number | Flow set point | 192.168.1.60/3 | holding 0x10 | int16 scale=0.1 unit=°C min=20 max=60",
        )
        .unwrap();
        assert_eq!(
            (r.host.as_str(), r.unit, r.kind, r.table, r.address),
            ("192.168.1.60", 3, Kind::Number, Table::Holding, 16)
        );
        assert_eq!((r.data_type, r.scale, r.unit_of_measurement.as_str()), (DataType::Int16, 0.1, "°C"));
        assert_eq!(r.raw(21.5), vec![215]);
        assert_eq!(r.value(&[215]), 21.5);
        let e = parse_line("sensor | Energy | 192.168.1.60 | input 30 | uint32 little scale=0.001 unit=kWh class=energy state_class=total_increasing").unwrap();
        assert_eq!((e.unit, e.word_order, e.data_type), (1, WordOrder::Little, DataType::Uint32));
        assert!(parse_line("switch | Run | 192.168.1.60 | discrete 3").unwrap_err().contains("can't be written"));
        assert!(parse_line("sensor | Run | 192.168.1.60 | coil 3").unwrap_err().contains("on or off"));
        assert!(parse_line("light | Run | 192.168.1.60 | coil 3").unwrap_err().contains("unknown entity type"));
        assert!(
            parse_line("sensor | X | 192.168.1.60 | holding 1 | flavor=red").unwrap_err().contains("unknown option")
        );
    }

    fn entries(v: Value) -> Vec<RegCfg> {
        runewatt_plugin_sdk::serde_json::from_value(v).unwrap()
    }

    #[test]
    fn entries_read_as_the_lines_they_replace() {
        let list = entries(json!([
            {"entity": "number", "name": "Flow set point", "address": "192.168.1.60", "unit_id": 3, "register": 16,
             "data_type": "int16", "scale": 0.1, "unit_of_measurement": "°C", "min": 20, "max": 60},
            {"entity": "sensor", "name": "Energy", "address": "192.168.1.60", "table": "input", "register": 30,
             "data_type": "uint32", "low_word_first": true, "scale": 0.001, "offset": 0, "precision": 2,
             "unit_of_measurement": "kWh", "device_class": "energy", "state_class": "total_increasing"},
            {"entity": "switch", "name": "Heating", "address": "192.168.1.60", "register": 200, "on_value": 2,
             "off_value": 0, "device_class": "", "state_class": ""},
            {"entity": "binary_sensor", "name": "Defrosting", "address": "192.168.1.60", "table": "discrete", "register": 5}
        ]));
        let lines: Vec<String> = [
            "number | Flow set point | 192.168.1.60/3 | holding 0x10 | int16 scale=0.1 unit=°C min=20 max=60",
            "sensor | Energy | 192.168.1.60 | input 30 | uint32 little scale=0.001 precision=2 unit=kWh class=energy state_class=total_increasing",
            "switch | Heating | 192.168.1.60 | holding 200 | on=2 off=0",
            "binary_sensor | Defrosting | 192.168.1.60 | discrete 5",
        ]
        .map(String::from)
        .to_vec();
        let hosts = vec!["192.168.1.60".to_string()];
        let from_lines = configured(&[], &lines, &hosts).unwrap().0;
        let (from_entries, notes) = configured(&list, &[], &hosts).unwrap();
        assert_eq!(from_entries, from_lines);
        assert!(notes.is_empty());

        // Both at once: an older line for a register an entry has is passed over.
        let mut older = lines[2..].to_vec();
        older.push("sensor | Outdoor | 192.168.1.60 | input 31".into());
        let (both, notes) = configured(&list[..3], &older, &hosts).unwrap();
        assert_eq!(
            both.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["Flow set point", "Energy", "Heating", "Defrosting", "Outdoor"]
        );
        assert_eq!(notes, ["register line 1 (Heating) is also in the register list; the entry there is used"]);

        let bad = |e: Value| configured(&entries(json!([e])), &[], &hosts).unwrap_err();
        let e = bad(
            json!({"entity": "switch", "name": "Alarm", "address": "192.168.1.60", "table": "discrete", "register": 3}),
        );
        assert!(e.contains("register 1 (Alarm)") && e.contains("can't be written"), "{e}");
        assert!(
            bad(json!({"entity": "sensor", "name": "Flow", "address": "192.168.1.60"})).contains("register number")
        );
        assert!(
            bad(json!({"entity": "sensor", "name": "F", "address": "192.168.1.61", "register": 1}))
                .contains("isn't in the device addresses")
        );
        assert!(
            bad(json!({"entity": "sensor", "name": "F", "address": "192.168.1.60/2", "register": 1}))
                .contains("Unit id")
        );
        assert!(
            bad(json!({"entity": "sensor", "name": "F", "address": "192.168.1.60", "register": 1, "scale": 0}))
                .contains("can't be 0")
        );
        assert!(bad(json!({"entity": "sensor", "address": "192.168.1.60", "register": 1})).contains("needs a name"));
    }

    #[test]
    fn frames_requests() {
        assert_eq!(frame(1, 1, &[3, 0x9c, 0x40, 0, 2]), vec![0, 1, 0, 0, 0, 6, 1, 3, 0x9c, 0x40, 0, 2]);
        // The read-holding-registers example from the Modbus serial line guide.
        assert_eq!(rtu_frame(1, &[3, 0, 0, 0, 0x0a]), vec![1, 3, 0, 0, 0, 0x0a, 0xc5, 0xcd]);
        assert_eq!(crc16(b"123456789"), 0x4b37);
        assert_eq!(rtu_rest(3, 4), Some(7));
        assert_eq!(rtu_rest(0x83, 2), Some(3));
        assert_eq!(rtu_rest(6, 0), Some(6));
        assert_eq!(rtu_rest(0x2b, 0), None);
    }

    #[test]
    fn batches_neighbors() {
        use Table::*;
        let b = batches(&[
            (Holding, 10, 1),
            (Coil, 0, 1),
            (Holding, 0, 2),
            (Holding, 3, 1),
            (Holding, 30, 4),
            (Coil, 1, 1),
        ]);
        let got: Vec<(Table, u16, u16, Vec<usize>)> =
            b.into_iter().map(|b| (b.table, b.start, b.len, b.members)).collect();
        assert_eq!(got, vec![(Holding, 0, 11, vec![2, 3, 0]), (Holding, 30, 4, vec![4]), (Coil, 0, 2, vec![1, 5])]);
        // A batch stops short of the request limit.
        let far: Vec<(Table, u16, u16)> = (0..40).map(|i| (Input, i * 4, 2)).collect();
        let b = batches(&far);
        assert_eq!(b.iter().map(|b| (b.start, b.len)).collect::<Vec<_>>(), vec![(0, 118), (120, 38)]);
    }

    #[test]
    fn reads_sunspec_points() {
        let mut regs = vec![0u16; 50];
        regs[12] = 32100; // W
        regs[13] = (-1i16) as u16; // W_SF
        regs[22] = 0x00bc;
        regs[23] = 0x614e; // WH = 12345678
        regs[24] = 0; // WH_SF
        regs[0] = 0xffff; // A not implemented
        assert_eq!(point(&regs, &INVERTER_INT[0]), Some(3210.0));
        assert_eq!(point(&regs, &INVERTER_INT[1]), Some(12345.678));
        assert_eq!(point(&regs, &INVERTER_INT[2]), None);
        assert_eq!(text(&[0x4672, 0x6f6e, 0x6975, 0x7300, 0]), "Fronius");
        let mut st = vec![0u16; 24];
        st[6] = 8150; // ChaState
        st[20] = (-2i16) as u16; // ChaState_SF
        st[8] = 5120; // InBatV
        st[22] = (-2i16) as u16;
        st[7] = 0xffff; // StorAval not implemented
        assert_eq!(point(&st, &STORAGE[0]), Some(81.5));
        assert_eq!(point(&st, &STORAGE[1]), Some(51.2));
        assert_eq!(point(&st, &STORAGE[2]), None);
        let mut b = vec![0u16; 62];
        b[9] = 645; // SoC
        b[54] = (-1i16) as u16; // SoC_SF
        b[45] = (-125i16) as u16; // W
        b[61] = 1; // W_SF
        b[12] = 1;
        b[13] = 2; // NCyc = 65538
        b[1] = 10240; // WHRtg
        assert_eq!(point(&b, &BATTERY[0]), Some(64.5));
        assert_eq!(point(&b, &BATTERY[4]), Some(-1250.0));
        assert_eq!(point(&b, &BATTERY[5]), Some(10.24));
        assert_eq!(point(&b, &BATTERY[6]), Some(65538.0));
    }
}
