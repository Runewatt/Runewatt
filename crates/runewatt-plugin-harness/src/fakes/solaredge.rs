//! A simulated SolarEdge inverter on Modbus TCP, laid out as SolarEdge's SunSpec technical
//! note has it: the `SunS` marker at 40000, the common model (65 registers), a three-phase
//! inverter model (103) at 40069, then for each meter a common model and a meter model (203)
//! from 40121, 174 registers apart. A StorEdge battery sits in SolarEdge's own block at
//! 0xE100, with floats and counters low word first.

use super::modbus::Server;
use runewatt_lan::{ConnInfo, FakeTcpSession};

pub const SERIAL: &str = "7E123456";
pub const BATTERY_SERIAL: &str = "T1234567890";
/// The inverter model's first register (after its id and length).
const INVERTER: u16 = 40071;
/// The first meter model's first register.
const METER: u16 = 40190;
const BATTERY: u16 = 0xE100;

#[derive(Clone)]
pub struct SolarEdge {
    pub srv: Server,
    pub unit: u8,
}

/// Registers for a string of `len` registers, two characters each.
fn string(s: &str, len: usize) -> Vec<u16> {
    let mut b = s.as_bytes().to_vec();
    b.resize(len * 2, 0);
    (0..len).map(|i| u16::from_be_bytes([b[2 * i], b[2 * i + 1]])).collect()
}

/// A common model as SolarEdge has it: 65 registers after its id and length.
fn common(maker: &str, model: &str, options: &str, version: &str, serial: &str) -> Vec<u16> {
    let mut m = vec![1u16, 65];
    m.extend(string(maker, 16));
    m.extend(string(model, 16));
    m.extend(string(options, 8));
    m.extend(string(version, 8));
    m.extend(string(serial, 16));
    m.push(1); // device address
    m
}

fn le_float(v: f32) -> [u16; 2] {
    let b = v.to_bits();
    [b as u16, (b >> 16) as u16]
}

fn le_u64(v: u64) -> [u16; 4] {
    [v as u16, (v >> 16) as u16, (v >> 32) as u16, (v >> 48) as u16]
}

impl SolarEdge {
    /// An SE10K inverter making 3 kW, its grid meter showing 1.8 kW going out.
    pub fn new() -> Self {
        Self::build(&[("Export+Import", "SE-RGMTR-1D-240C-A", "4501")])
    }

    /// A StorEdge inverter with a battery charging at 1 kW, a grid meter (500 W coming in)
    /// and a production meter.
    pub fn with_battery() -> Self {
        let s =
            Self::build(&[("Export+Import", "SE-MTR-3Y-400V-A", "4501"), ("Production", "SE-MTR-3Y-400V-A", "4502")]);
        s.ac(2500);
        s.dc(2600);
        s.grid(-500);
        s.srv.holding(1, METER + 174, &meter_regs(1200, 0, 3_400_000));
        let mut info = vec![0u16; 0x48];
        info[..16].copy_from_slice(&string("SolarEdge", 16));
        info[0x10..0x20].copy_from_slice(&string("BAT-10K1P", 16));
        info[0x20..0x30].copy_from_slice(&string("1.2.3", 16));
        info[0x30..0x40].copy_from_slice(&string(BATTERY_SERIAL, 16));
        info[0x40] = 15; // Modbus address
        info[0x41] = 803; // SunSpec id
        info[0x42..0x44].copy_from_slice(&le_float(9700.0));
        info[0x44..0x46].copy_from_slice(&le_float(5000.0));
        info[0x46..0x48].copy_from_slice(&le_float(5000.0));
        s.srv.holding(1, BATTERY, &info);
        // Up to the readings: registers the battery has but the plugin doesn't read.
        s.srv.holding(1, BATTERY + 0x48, &[0; 0x6C - 0x48]);
        let mut now = vec![0u16; 0x1C];
        now[0..2].copy_from_slice(&le_float(24.5)); // average temperature
        now[2..4].copy_from_slice(&le_float(26.0)); // highest
        now[4..6].copy_from_slice(&le_float(410.0)); // voltage
        now[6..8].copy_from_slice(&le_float(2.4)); // current
        now[10..14].copy_from_slice(&le_u64(812_345)); // lifetime discharged
        now[14..18].copy_from_slice(&le_u64(905_000)); // lifetime charged
        now[18..20].copy_from_slice(&le_float(9200.0)); // maximum energy
        now[22..24].copy_from_slice(&le_float(98.0)); // health
        s.srv.holding(1, BATTERY + 0x6C, &now);
        s.battery(1000.0, 3680.0, 40.0, 3);
        s
    }

    fn build(meters: &[(&str, &str, &str)]) -> Self {
        let srv = Server::new();
        let mut regs: Vec<u16> = vec![0x5375, 0x6e53];
        regs.extend(common("SolarEdge", "SE10K", "", "0004.0019.0036", SERIAL));
        let mut inv = vec![0u16; 50];
        inv[0] = 1234; // A
        inv[4] = (-2i16) as u16; // A_SF
        inv[8] = 2301; // PhVphA
        inv[11] = (-1i16) as u16; // V_SF
        inv[13] = 0; // W_SF
        inv[14] = 5000; // Hz
        inv[15] = (-2i16) as u16; // Hz_SF
        inv[22] = 0x00bc;
        inv[23] = 0x614e; // WH = 12345678
        inv[24] = 0; // WH_SF
        inv[30] = 0; // DCW_SF
        inv[31] = 452; // TmpCab
        inv[35] = (-1i16) as u16; // Tmp_SF
        inv[36] = 4; // St: producing
        regs.extend([103, 50]);
        regs.extend(inv);
        for (n, (options, model, serial)) in meters.iter().enumerate() {
            regs.extend(common("SolarEdge", model, options, "", serial));
            regs.extend([203, 105]);
            let (exported, imported) = if n == 0 { (2_000_000, 5_000_000) } else { (0, 0) };
            regs.extend(meter_regs(0, exported, imported));
        }
        regs.extend([0xffff, 0]);
        srv.holding(1, 40000, &regs);
        let s = SolarEdge { srv, unit: 1 };
        s.ac(3000);
        s.dc(3100);
        s.grid(1800);
        s
    }

    /// A connection; register with `FakeNet::tcp_with(host, 1502, s.factory())`.
    pub fn factory(&self) -> impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static {
        self.srv.factory()
    }

    /// The inverter's AC power out (W).
    pub fn ac(&self, w: i16) {
        self.srv.holding(self.unit, INVERTER + 12, &[w as u16]);
    }

    /// DC power into the inverter (W).
    pub fn dc(&self, w: i16) {
        self.srv.holding(self.unit, INVERTER + 29, &[w as u16]);
    }

    /// The grid meter's power, as SolarEdge counts it: positive going out (W).
    pub fn grid(&self, w: i16) {
        self.srv.holding(self.unit, METER + 16, &[w as u16]);
    }

    /// The grid meter's lifetime counters (Wh).
    pub fn grid_totals(&self, exported: u32, imported: u32) {
        let r = meter_regs(0, exported, imported);
        self.srv.holding(self.unit, METER + 36, &r[36..38]);
        self.srv.holding(self.unit, METER + 44, &r[44..46]);
    }

    /// The battery's power (positive charging, W), the energy in it (Wh), its charge (%) and
    /// its status (3 charging, 4 discharging, 7 idle).
    pub fn battery(&self, w: f32, available: f32, soe: f32, status: u32) {
        self.srv.holding(self.unit, BATTERY + 0x6C + 8, &le_float(w));
        self.srv.holding(self.unit, BATTERY + 0x6C + 20, &le_float(available));
        self.srv.holding(self.unit, BATTERY + 0x6C + 24, &le_float(soe));
        self.srv.holding(self.unit, BATTERY + 0x6C + 26, &[status as u16, (status >> 16) as u16]);
    }
}

impl Default for SolarEdge {
    fn default() -> Self {
        Self::new()
    }
}

/// A meter model's 105 registers: power (positive going out) and lifetime counters in Wh.
fn meter_regs(w: i16, exported: u32, imported: u32) -> Vec<u16> {
    let mut m = vec![0u16; 105];
    m[0] = 520; // A
    m[4] = (-2i16) as u16; // A_SF
    m[5] = 2300; // PhV
    m[13] = (-1i16) as u16; // V_SF
    m[14] = 5000; // Hz
    m[15] = (-2i16) as u16; // Hz_SF
    m[16] = w as u16; // W
    m[20] = 0; // W_SF
    m[36] = (exported >> 16) as u16;
    m[37] = exported as u16; // TotWhExp
    m[44] = (imported >> 16) as u16;
    m[45] = imported as u16; // TotWhImp
    m[52] = 0; // TotWh_SF
    m
}
