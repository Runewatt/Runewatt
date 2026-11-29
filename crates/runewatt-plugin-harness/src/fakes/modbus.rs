//! A simulated Modbus TCP device (or gateway): holding and input registers, coils and
//! discrete inputs per unit id, functions 1–6 and 16, and a SunSpec chain to build on it.

use runewatt_lan::{ConnInfo, FakeTcpSession};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Unit {
    pub holding: BTreeMap<u16, u16>,
    pub input: BTreeMap<u16, u16>,
    pub coils: BTreeMap<u16, bool>,
    pub discrete: BTreeMap<u16, bool>,
}

#[derive(Default)]
pub struct State {
    pub units: BTreeMap<u8, Unit>,
    /// Every write: (unit, function, address, values).
    pub writes: Vec<(u8, u8, u16, Vec<u16>)>,
    /// Connections refused, and open ones closed.
    pub offline: bool,
    /// The next request closes its connection instead of being answered.
    pub hang_up: bool,
    pub connections: u32,
    /// Requests answered (exceptions included).
    pub requests: u32,
}

#[derive(Clone, Default)]
pub struct Server(pub Arc<Mutex<State>>);

impl Server {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn holding(&self, unit: u8, at: u16, values: &[u16]) {
        let mut s = self.state();
        let u = s.units.entry(unit).or_default();
        for (i, v) in values.iter().enumerate() {
            u.holding.insert(at + i as u16, *v);
        }
    }

    pub fn input(&self, unit: u8, at: u16, values: &[u16]) {
        let mut s = self.state();
        let u = s.units.entry(unit).or_default();
        for (i, v) in values.iter().enumerate() {
            u.input.insert(at + i as u16, *v);
        }
    }

    pub fn coil(&self, unit: u8, at: u16, on: bool) {
        self.state().units.entry(unit).or_default().coils.insert(at, on);
    }

    pub fn discrete(&self, unit: u8, at: u16, on: bool) {
        self.state().units.entry(unit).or_default().discrete.insert(at, on);
    }

    /// A Fronius inverter (SunSpec 103, integers with scale factors) with a battery (124)
    /// and its meter (203) at `unit`, from register 40000.
    pub fn fronius(unit: u8) -> Self {
        let s = Server::new();
        let mut regs: Vec<u16> = vec![0x5375, 0x6e53];
        regs.extend(common("Fronius", "Symo 10.0-3-M", "1.2.3", "34119102"));
        let mut inv = vec![0u16; 50];
        inv[0] = 1234; // A
        inv[4] = (-2i16) as u16; // A_SF
        inv[8] = 2301; // PhVphA
        inv[11] = (-1i16) as u16; // V_SF
        inv[12] = 3210; // W
        inv[13] = 0; // W_SF
        inv[14] = 5000; // Hz
        inv[15] = (-2i16) as u16; // Hz_SF
        inv[22] = 0x00bc;
        inv[23] = 0x614e; // WH = 12345678
        inv[24] = 0; // WH_SF
        inv[25] = 850; // DCA
        inv[26] = (-2i16) as u16; // DCA_SF
        inv[27] = 3800; // DCV
        inv[28] = (-1i16) as u16; // DCV_SF
        inv[29] = 3300; // DCW
        inv[30] = 0; // DCW_SF
        inv[31] = 452; // TmpCab
        inv[35] = (-1i16) as u16; // Tmp_SF
        inv[36] = 4; // St: producing
        regs.extend([103, 50]);
        regs.extend(inv);
        let mut st = vec![0u16; 24];
        st[0] = 5000; // WChaMax
        st[5] = 100; // MinRsvPct
        st[6] = 7650; // ChaState
        st[7] = 0xffff; // StorAval: not implemented
        st[8] = 5124; // InBatV
        st[9] = 4; // ChaSt: charging
        st[16] = 0; // WChaMax_SF
        st[19] = (-1i16) as u16; // MinRsvPct_SF
        st[20] = (-2i16) as u16; // ChaState_SF
        st[22] = (-2i16) as u16; // InBatV_SF
        regs.extend([124, 24]);
        regs.extend(st);
        regs.extend(common("Fronius", "Smart Meter 63A", "", "M1"));
        let mut m = vec![0u16; 105];
        m[0] = 520; // A
        m[4] = (-2i16) as u16; // A_SF
        m[5] = 2300; // PhV
        m[13] = (-1i16) as u16; // V_SF
        m[14] = 5000; // Hz
        m[15] = (-2i16) as u16; // Hz_SF
        m[16] = (-1500i16) as u16; // W: exporting
        m[20] = 0; // W_SF
        m[36] = 0x001e;
        m[37] = 0x8480; // TotWhExp = 2000000
        m[44] = 0x004c;
        m[45] = 0x4b40; // TotWhImp = 5000000
        m[52] = 0; // TotWh_SF
        regs.extend([203, 105]);
        regs.extend(m);
        regs.extend([0xffff, 0]);
        s.holding(unit, 40000, &regs);
        s
    }

    /// A battery bank (SunSpec 802, the battery base model) at `unit`, from register 40000,
    /// discharging at 1.25 kW.
    pub fn battery_bank(unit: u8) -> Self {
        let s = Server::new();
        let mut regs: Vec<u16> = vec![0x5375, 0x6e53];
        regs.extend(common("Acme Energy", "PowerStack 10", "2.0", "PS10-0042"));
        let mut b = vec![0u16; 62];
        b[1] = 10240; // WHRtg
        b[9] = 645; // SoC
        b[11] = 97; // SoH
        b[12] = 0;
        b[13] = 312; // NCyc
        b[14] = 3; // ChaSt: discharging
        b[32] = 5130; // V
        b[35] = 3215; // CellVMax
        b[38] = 3198; // CellVMin
        b[42] = 244; // A
        b[45] = 125; // W
        b[51] = 0; // WHRtg_SF
        b[54] = (-1i16) as u16; // SoC_SF
        b[56] = 0; // SoH_SF
        b[57] = (-2i16) as u16; // V_SF
        b[58] = (-3i16) as u16; // CellV_SF
        b[59] = (-1i16) as u16; // A_SF
        b[61] = 1; // W_SF
        regs.extend([802, 62]);
        regs.extend(b);
        regs.extend([0xffff, 0]);
        s.holding(unit, 40000, &regs);
        s
    }

    /// A connection to it; register with `FakeNet::tcp_with(host, 502, srv.factory())`.
    pub fn factory(&self) -> impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static {
        let srv = self.clone();
        move |_| {
            let mut s = srv.state();
            if s.offline {
                return None;
            }
            s.connections += 1;
            Some(Box::new(Session { srv: srv.clone(), buf: vec![], rtu: false }) as Box<dyn FakeTcpSession>)
        }
    }

    /// The same devices on an RS-485 bus behind an RTU-over-TCP gateway: RTU frames (unit,
    /// PDU, CRC-16) with no header. Frames with a bad CRC get no answer, as on a real bus.
    pub fn rtu_factory(&self) -> impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static {
        let srv = self.clone();
        move |_| {
            let mut s = srv.state();
            if s.offline {
                return None;
            }
            s.connections += 1;
            Some(Box::new(Session { srv: srv.clone(), buf: vec![], rtu: true }) as Box<dyn FakeTcpSession>)
        }
    }
}

/// Modbus RTU's CRC-16 (polynomial 0xA001, starting at 0xFFFF).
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

/// A SunSpec common model (1): maker, model, version and serial number.
fn common(maker: &str, model: &str, version: &str, serial: &str) -> Vec<u16> {
    let mut m = vec![0u16; 66];
    let put = |m: &mut Vec<u16>, at: usize, len: usize, s: &str| {
        let mut b = s.as_bytes().to_vec();
        b.resize(len * 2, 0);
        for i in 0..len {
            m[at + i] = u16::from_be_bytes([b[2 * i], b[2 * i + 1]]);
        }
    };
    put(&mut m, 0, 16, maker);
    put(&mut m, 16, 16, model);
    put(&mut m, 40, 8, version);
    put(&mut m, 48, 16, serial);
    let mut out = vec![1, 66];
    out.extend(m);
    out
}

struct Session {
    srv: Server,
    buf: Vec<u8>,
    rtu: bool,
}

fn exception(fc: u8, code: u8) -> Vec<u8> {
    vec![fc | 0x80, code]
}

impl State {
    fn answer(&mut self, unit: u8, pdu: &[u8]) -> Vec<u8> {
        self.requests += 1;
        let Some(&fc) = pdu.first() else { return exception(0, 1) };
        let word = |i: usize| pdu.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
        let (Some(addr), Some(arg)) = (word(1), word(3)) else { return exception(fc, 3) };
        if !self.units.contains_key(&unit) {
            return exception(fc, 0x0b);
        }
        let u = self.units.get_mut(&unit).unwrap();
        match fc {
            3 | 4 => {
                let table = if fc == 3 { &u.holding } else { &u.input };
                let mut out = vec![fc, (arg * 2) as u8];
                for a in addr..addr.saturating_add(arg) {
                    let Some(v) = table.get(&a) else { return exception(fc, 2) };
                    out.extend_from_slice(&v.to_be_bytes());
                }
                out
            }
            1 | 2 => {
                let table = if fc == 1 { &u.coils } else { &u.discrete };
                let n = arg as usize;
                let mut bytes = vec![0u8; n.div_ceil(8)];
                for i in 0..n {
                    let Some(on) = table.get(&(addr + i as u16)) else { return exception(fc, 2) };
                    if *on {
                        bytes[i / 8] |= 1 << (i % 8);
                    }
                }
                let mut out = vec![fc, bytes.len() as u8];
                out.extend(bytes);
                out
            }
            5 => {
                if !u.coils.contains_key(&addr) {
                    return exception(fc, 2);
                }
                u.coils.insert(addr, arg == 0xff00);
                self.writes.push((unit, 5, addr, vec![arg]));
                pdu[..5].to_vec()
            }
            6 => {
                if !u.holding.contains_key(&addr) {
                    return exception(fc, 2);
                }
                u.holding.insert(addr, arg);
                self.writes.push((unit, 6, addr, vec![arg]));
                pdu[..5].to_vec()
            }
            16 => {
                let values: Vec<u16> = (0..arg as usize).filter_map(|i| word(6 + 2 * i)).collect();
                if values.len() != arg as usize {
                    return exception(fc, 3);
                }
                for (i, v) in values.iter().enumerate() {
                    u.holding.insert(addr + i as u16, *v);
                }
                self.writes.push((unit, 16, addr, values));
                pdu[..5].to_vec()
            }
            _ => exception(fc, 1),
        }
    }
}

impl FakeTcpSession for Session {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let mut s = self.srv.state();
        if s.offline {
            return None;
        }
        if s.hang_up {
            s.hang_up = false;
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        if self.rtu {
            // Requests: unit, function, address, count or value (8 bytes with the CRC), and
            // for function 16 a byte count and the values before the CRC.
            while self.buf.len() >= 8 {
                let len = if self.buf[1] == 16 { 9 + self.buf[6] as usize } else { 8 };
                if self.buf.len() < len {
                    break;
                }
                let frame: Vec<u8> = self.buf.drain(..len).collect();
                if crc16(&frame[..len - 2]).to_le_bytes() != [frame[len - 2], frame[len - 1]] {
                    continue;
                }
                let unit = frame[0];
                // A unit that isn't on the bus doesn't answer, and the gateway says nothing.
                if !s.units.contains_key(&unit) {
                    continue;
                }
                let mut a = vec![unit];
                a.extend(s.answer(unit, &frame[1..len - 2]));
                a.extend_from_slice(&crc16(&a).to_le_bytes());
                out.extend(a);
            }
            return Some(out);
        }
        while self.buf.len() >= 7 {
            let len = u16::from_be_bytes([self.buf[4], self.buf[5]]) as usize;
            if self.buf.len() < 6 + len {
                break;
            }
            let frame: Vec<u8> = self.buf.drain(..6 + len).collect();
            let (tid, unit) = ([frame[0], frame[1]], frame[6]);
            let pdu = s.answer(unit, &frame[7..]);
            out.extend_from_slice(&tid);
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(&((pdu.len() + 1) as u16).to_be_bytes());
            out.push(unit);
            out.extend(pdu);
        }
        Some(out)
    }
}
