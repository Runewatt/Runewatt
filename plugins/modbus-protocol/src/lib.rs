//! Modbus TCP and SunSpec, shared by the plugins that talk to Modbus devices: `modbus`
//! (any device, by register map or SunSpec chain) and `solaredge` (SolarEdge inverters,
//! meters and batteries). A library, not a plugin: build.sh doesn't pack it.
//!
//! Modbus TCP: a 7-byte MBAP header (transaction id, protocol 0, length, unit id) and a PDU.
//! RTU-over-TCP gateways pass Modbus RTU frames through instead: the unit id, the PDU and a
//! CRC-16, with no header. SunSpec devices put a `SunS` marker at register 40000 (or 0, or
//! 50000) followed by a chain of models, each an id, a length and its points.

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;

/// How long a connection or an answer may take.
pub const TIMEOUT: Duration = Duration::from_secs(3);
/// Where SunSpec devices put their `SunS` marker, in the order they're tried.
pub const SUNSPEC_BASES: [u16; 3] = [40000, 0, 50000];
pub const SUNS: [u16; 2] = [0x5375, 0x6e53];

// ---- Registers -----------------------------------------------------------------------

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

    pub fn parse(s: &str) -> Option<Self> {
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

/// A connection to one address, kept open between requests and opened again when it drops.
pub struct Client {
    pub host: String,
    pub port: u16,
    conn: Option<TcpConn>,
    tid: u16,
    /// An RTU-over-TCP gateway rather than a Modbus TCP device.
    pub rtu: bool,
    /// The exception code of the last request, if the device refused it.
    pub last_exception: Option<u8>,
}

impl Client {
    pub fn new(host: impl Into<String>, port: u16, rtu: bool) -> Self {
        Client { host: host.into(), port, conn: None, tid: 0, rtu, last_exception: None }
    }

    /// Closes the connection; the next request opens a new one.
    pub fn close(&mut self) {
        self.conn = None;
    }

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
    pub fn call(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>> {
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

    pub fn read_regs(&mut self, unit: u8, table: Table, addr: u16, count: u16) -> Result<Vec<u16>> {
        let fc = if table == Table::Input { 4 } else { 3 };
        let [ah, al] = addr.to_be_bytes();
        let [ch, cl] = count.to_be_bytes();
        let r = self.call(unit, &[fc, ah, al, ch, cl])?;
        if r.len() < 2 || r[1] as usize != count as usize * 2 || r.len() < 2 + r[1] as usize {
            bail!("{} sent the wrong number of registers", self.host);
        }
        Ok(r[2..2 + count as usize * 2].chunks(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect())
    }

    pub fn read_bits(&mut self, unit: u8, table: Table, addr: u16, count: u16) -> Result<Vec<bool>> {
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

    pub fn read_bit(&mut self, unit: u8, table: Table, addr: u16) -> Result<bool> {
        let fc = if table == Table::Discrete { 2 } else { 1 };
        let [ah, al] = addr.to_be_bytes();
        let r = self.call(unit, &[fc, ah, al, 0, 1])?;
        if r.len() < 3 {
            bail!("{} sent no coil state", self.host);
        }
        Ok(r[2] & 1 == 1)
    }

    pub fn write_coil(&mut self, unit: u8, addr: u16, on: bool) -> Result<()> {
        let [ah, al] = addr.to_be_bytes();
        self.call(unit, &[5, ah, al, if on { 0xff } else { 0 }, 0])?;
        Ok(())
    }

    pub fn write_regs(&mut self, unit: u8, addr: u16, words: &[u16]) -> Result<()> {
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

pub const INVERTER_INT: &[Point] = &[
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
pub const INVERTER_INT_STATE: u16 = 36;

pub const INVERTER_FLOAT: &[Point] = &[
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
pub const INVERTER_FLOAT_STATE: u16 = 46;

pub const METER_INT: &[Point] = &[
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
pub const STORAGE: &[Point] = &[
    ("battery", "Battery", 6, Field::Uint16, Some(20), "battery", "%", "measurement", 1.0),
    ("battery_voltage", "Battery voltage", 8, Field::Uint16, Some(22), "voltage", "V", "measurement", 1.0),
    ("stored_charge", "Stored charge", 7, Field::Uint16, Some(21), "", "Ah", "measurement", 1.0),
    ("max_charge_power", "Maximum charge power", 0, Field::Uint16, Some(16), "power", "W", "measurement", 1.0),
    ("reserve", "Minimum reserve", 5, Field::Uint16, Some(19), "", "%", "measurement", 1.0),
];
/// Where storage keeps its charge status (`ChaSt`).
pub const STORAGE_STATE: u16 = 9;

/// The battery base model (802), as SunSpec's model file lays it out (offsets after ID and
/// L); the scale factors sit at the end (WHRtg_SF 51, SoC_SF 54, SoH_SF 56, V_SF 57,
/// CellV_SF 58, A_SF 59, W_SF 61). Current and power keep the battery's own sign, which
/// SunSpec leaves to the maker.
pub const BATTERY: &[Point] = &[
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
pub const BATTERY_STATE: u16 = 14;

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
pub type Model = (u16, u16, u16);

/// A device in a SunSpec chain: its common model and the models that follow it.
#[derive(Debug, Clone, PartialEq)]
pub struct SunDevice {
    pub maker: String,
    pub model: String,
    /// What the maker says the device is for (`Opt`): SolarEdge meters say where they sit,
    /// such as "Export+Import" for the one at the grid connection.
    pub options: String,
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
                options: s(32, 40),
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

/// Looks for a SunSpec chain at `unit` and reads it.
pub fn sunspec(c: &mut Client, unit: u8) -> Result<Vec<SunDevice>> {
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
