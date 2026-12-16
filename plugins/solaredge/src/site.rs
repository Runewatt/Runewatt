//! Reading SolarEdge registers: the SunSpec inverter and meter models, the batteries'
//! SolarEdge-specific block at 0xE100, and the site's flows and totals made from them.
//!
//! Register layouts are from SolarEdge's "SunSpec Implementation" technical note (inverter
//! and meters) and its StorEdge battery register map. The batteries' block keeps 32-bit floats
//! and 64-bit counters with the low word first.

use modbus_protocol::{DataType, WordOrder, decode, point, points};
use serde::{Deserialize, Serialize};

/// Where the first and second battery's block starts.
pub const BATTERY_BASES: [u16; 2] = [0xE100, 0xE200];
/// A battery's names and ratings, from its base: maker (16 registers), model (16), version
/// (16), serial number (16), Modbus address, SunSpec id, then rated energy and continuous
/// charge and discharge power (each a float).
pub const BATTERY_INFO: (u16, u16) = (0, 0x48);
/// A battery's readings, from its base + 0x6C: average and highest temperature, voltage,
/// current, power, discharged and charged lifetime counters, maximum and available energy,
/// health, charge and status.
pub const BATTERY_NOW: (u16, u16) = (0x6C, 0x1C);

/// The battery states SolarEdge reports, by number; 6 isn't used and 7 is idle.
pub const BATTERY_STATES: &[&str] = &["off", "standby", "starting", "charging", "discharging", "fault", "idle"];

/// Text from string registers, two characters each.
pub fn text(regs: &[u16]) -> String {
    if regs.iter().all(|w| *w == 0xffff) {
        return String::new();
    }
    modbus_protocol::text(regs)
}

/// A float with its low word first, or None where it isn't set.
fn float(regs: &[u16], at: usize) -> Option<f64> {
    let w = regs.get(at..at + 2)?;
    Some(decode(w, DataType::Float32, WordOrder::Little)).filter(|v| v.is_finite() && v.abs() < 1e12)
}

/// A 64-bit counter with its low word first, or None where it isn't set.
fn counter(regs: &[u16], at: usize) -> Option<f64> {
    let w = regs.get(at..at + 4)?;
    if w.iter().all(|x| *x == 0xffff) {
        return None;
    }
    Some(decode(w, DataType::Uint64, WordOrder::Little)).filter(|v| *v < 1e13)
}

/// What a point of a SunSpec model reads, by its key.
fn get(model: u16, regs: &[u16], key: &str) -> Option<f64> {
    let (pts, _) = points(model)?;
    pts.iter().find(|p| p.0 == key).and_then(|p| point(regs, p))
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Inverter {
    /// AC power out of the inverter (W): the panels and, with a battery, what it gives.
    pub ac: Option<f64>,
    /// DC power into the inverter (W).
    pub dc: Option<f64>,
    /// AC energy the inverter has given in its life (kWh).
    pub energy: Option<f64>,
    pub temperature: Option<f64>,
    pub state: Option<&'static str>,
}

/// An inverter model's readings (101–103, or 111–113 in floating point).
pub fn inverter(model: u16, regs: &[u16]) -> Inverter {
    let state = points(model).and_then(|(_, s)| s).and_then(|(off, names, _)| {
        let v = *regs.get(off as usize)? as usize;
        v.checked_sub(1).and_then(|i| names.get(i)).copied()
    });
    Inverter {
        ac: get(model, regs, "power"),
        dc: get(model, regs, "dc_power"),
        energy: get(model, regs, "energy"),
        temperature: get(model, regs, "temperature"),
        state,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// At the grid connection, counting both ways ("Export+Import").
    Grid,
    Other,
}

/// Where a meter sits, from what its common model says it is for.
pub fn role(options: &str) -> Role {
    let o = options.to_ascii_lowercase();
    if o.contains("export") && o.contains("import") { Role::Grid } else { Role::Other }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Meter {
    /// Power as the meter reports it (W). At the grid, SolarEdge's meters count power sent
    /// out as positive.
    pub power: Option<f64>,
    /// Energy that came in through the meter, and went out (kWh).
    pub imported: Option<f64>,
    pub exported: Option<f64>,
}

/// A meter model's readings (201–204).
pub fn meter(model: u16, regs: &[u16]) -> Meter {
    Meter {
        power: get(model, regs, "power"),
        imported: get(model, regs, "energy_imported"),
        exported: get(model, regs, "energy_exported"),
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct BatteryInfo {
    pub maker: String,
    pub model: String,
    pub version: String,
    pub serial: String,
    /// Rated energy (Wh), and the continuous charge and discharge power it's made for (W).
    pub rated: Option<f64>,
    pub max_charge: Option<f64>,
    pub max_discharge: Option<f64>,
}

/// A battery's names and ratings, or None where no battery is set up in this place.
pub fn battery_info(regs: &[u16]) -> Option<BatteryInfo> {
    if regs.len() < BATTERY_INFO.1 as usize {
        return None;
    }
    // The Modbus address is 255 (or unset) where no battery is.
    if matches!(regs[0x40], 0xff | 0xffff) {
        return None;
    }
    let info = BatteryInfo {
        maker: text(&regs[0..0x10]),
        model: text(&regs[0x10..0x20]),
        version: text(&regs[0x20..0x30]),
        serial: text(&regs[0x30..0x40]),
        rated: float(regs, 0x42),
        max_charge: float(regs, 0x44),
        max_discharge: float(regs, 0x46),
    };
    if info.maker.is_empty() && info.serial.is_empty() {
        return None;
    }
    Some(info)
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct BatteryNow {
    pub temperature: Option<f64>,
    pub voltage: Option<f64>,
    pub current: Option<f64>,
    /// Power as the battery reports it (W): positive while it charges.
    pub power: Option<f64>,
    /// What it has given and taken in its life (Wh).
    pub discharged: Option<f64>,
    pub charged: Option<f64>,
    /// What it holds when full, and now (Wh).
    pub max_energy: Option<f64>,
    pub available: Option<f64>,
    pub health: Option<f64>,
    pub charge: Option<f64>,
    pub state: Option<&'static str>,
}

/// A battery's readings, from the registers at its base + 0x6C.
pub fn battery_now(regs: &[u16]) -> BatteryNow {
    let state = regs.get(26..28).and_then(|w| {
        let v = decode(w, DataType::Uint32, WordOrder::Little) as usize;
        if v == 7 { Some("idle") } else { BATTERY_STATES.get(v).copied().filter(|_| v != 6) }
    });
    BatteryNow {
        temperature: float(regs, 0),
        voltage: float(regs, 4),
        current: float(regs, 6),
        power: float(regs, 8),
        discharged: counter(regs, 10),
        charged: counter(regs, 14),
        max_energy: float(regs, 18),
        available: float(regs, 20),
        health: float(regs, 22).filter(|v| (0.0..=100.0).contains(v)),
        charge: float(regs, 24).filter(|v| (0.0..=100.0).contains(v)),
        state,
    }
}

/// The site's flows and totals from one poll. Signs: grid power is positive while the home
/// draws from the grid; battery power is positive while the batteries discharge.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Reading {
    pub solar: Option<f64>,
    pub grid: Option<f64>,
    pub home: Option<f64>,
    pub battery: Option<f64>,
    /// The batteries' charge (%) and what they hold (kWh).
    pub charge: Option<f64>,
    pub stored: Option<f64>,
    /// kWh totals.
    pub solar_total: Option<f64>,
    pub imported: Option<f64>,
    pub exported: Option<f64>,
    pub home_total: Option<f64>,
    pub charged: Option<f64>,
    pub discharged: Option<f64>,
}

/// A sum of every battery's value, or None if one doesn't have it.
fn sum(batteries: &[BatteryNow], f: impl Fn(&BatteryNow) -> Option<f64>) -> Option<f64> {
    if batteries.is_empty() {
        return None;
    }
    batteries.iter().map(f).sum()
}

/// The site's flows from the inverter, the grid meter (if there is one) and the batteries.
/// Totals that need the last poll (solar with a battery, what the home used) come from
/// [`Totals::update`].
pub fn combine(inv: &Inverter, grid: Option<&Meter>, batteries: &[BatteryNow]) -> Reading {
    // What the batteries take (positive) or give (negative), as they report it.
    let into = sum(batteries, |b| b.power);
    let solar = if batteries.is_empty() {
        inv.ac.map(|w| w.max(0.0))
    } else {
        // DC into the inverter is the panels less what goes into the battery.
        match (inv.dc.or(inv.ac), into) {
            (Some(dc), Some(b)) => Some((dc + b).max(0.0)),
            _ => None,
        }
    };
    let grid_w = grid.and_then(|m| m.power).map(|w| -w);
    let home = match (inv.ac, grid_w) {
        (Some(ac), Some(g)) => Some((ac + g).max(0.0)),
        _ => None,
    };
    let max = sum(batteries, |b| b.max_energy);
    let available = sum(batteries, |b| b.available);
    let charge = match (available, max) {
        (Some(a), Some(m)) if m > 0.0 => Some((a / m * 100.0).clamp(0.0, 100.0)),
        _ if !batteries.is_empty() => sum(batteries, |b| b.charge).map(|s| s / batteries.len() as f64),
        _ => None,
    };
    Reading {
        solar,
        grid: grid_w,
        home,
        battery: into.map(|w| -w),
        charge,
        stored: available.map(|wh| wh / 1000.0),
        solar_total: if batteries.is_empty() { inv.energy } else { None },
        imported: grid.and_then(|m| m.imported),
        exported: grid.and_then(|m| m.exported),
        home_total: None,
        charged: sum(batteries, |b| b.charged).map(|wh| wh / 1000.0),
        discharged: sum(batteries, |b| b.discharged).map(|wh| wh / 1000.0),
    }
}

/// Totals kept between polls (and restarts).
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct Totals {
    /// The panels' energy, added up from their power, where a battery hides it from the
    /// inverter's own counter (kWh).
    pub solar: f64,
    /// The most the home's total has been, so it never steps back (kWh).
    pub home: Option<f64>,
    #[serde(skip)]
    pub at: Option<u64>,
}

impl Totals {
    /// Fills in the totals that need the last poll. `now` in ms; a gap longer than `cap` ms
    /// (a restart, the inverter away) counts as `cap`.
    pub fn update(&mut self, r: &mut Reading, inv: &Inverter, batteries: bool, now: u64, cap: u64) {
        if batteries {
            if let (Some(at), Some(w)) = (self.at, r.solar) {
                // W for ms, in kWh.
                self.solar += w * now.saturating_sub(at).min(cap) as f64 / 3_600_000_000.0;
            }
            self.at = Some(now);
            r.solar_total = Some(self.solar);
        }
        // The home used what the inverter gave and the grid brought, less what went back.
        if let (Some(e), Some(i), Some(x)) = (inv.energy, r.imported, r.exported) {
            let home = (e + i - x).max(self.home.unwrap_or(0.0));
            self.home = Some(home);
            r.home_total = Some(home);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le_float(v: f32) -> [u16; 2] {
        let b = v.to_bits();
        [b as u16, (b >> 16) as u16]
    }

    fn le_u64(v: u64) -> [u16; 4] {
        [v as u16, (v >> 16) as u16, (v >> 32) as u16, (v >> 48) as u16]
    }

    #[test]
    fn reads_a_battery() {
        let mut info = vec![0u16; 0x48];
        info[..4].copy_from_slice(&[0x534f, 0x4c41, 0x5245, 0x4447]); // "SOLAREDG"
        info[0x30..0x32].copy_from_slice(&[0x3741, 0x3132]); // "7A12"
        info[0x40] = 15;
        info[0x42..0x44].copy_from_slice(&le_float(9700.0));
        let i = battery_info(&info).unwrap();
        assert_eq!((i.maker.as_str(), i.serial.as_str(), i.rated), ("SOLAREDG", "7A12", Some(9700.0)));
        let mut none = info.clone();
        none[0x40] = 0xff;
        assert_eq!(battery_info(&none), None);
        assert_eq!(battery_info(&[0xffff; 0x48]), None);

        let mut now = vec![0u16; 0x1C];
        now[0..2].copy_from_slice(&le_float(24.5));
        now[8..10].copy_from_slice(&le_float(-1200.0));
        now[10..14].copy_from_slice(&le_u64(812_345));
        now[14..18].copy_from_slice(&le_u64(905_000));
        now[18..20].copy_from_slice(&le_float(9200.0));
        now[20..22].copy_from_slice(&le_float(4600.0));
        now[24..26].copy_from_slice(&le_float(50.0));
        now[26] = 4;
        let b = battery_now(&now);
        assert_eq!(b.temperature, Some(24.5));
        assert_eq!(b.power, Some(-1200.0));
        assert_eq!((b.discharged, b.charged), (Some(812_345.0), Some(905_000.0)));
        assert_eq!((b.available, b.charge, b.state), (Some(4600.0), Some(50.0), Some("discharging")));
        now[26] = 7;
        assert_eq!(battery_now(&now).state, Some("idle"));
        now[10..14].copy_from_slice(&[0xffff; 4]);
        assert_eq!(battery_now(&now).discharged, None);
    }

    #[test]
    fn combines_without_a_battery() {
        let inv = Inverter { ac: Some(3000.0), dc: Some(3100.0), energy: Some(12_345.0), ..Default::default() };
        let grid = Meter { power: Some(1800.0), imported: Some(5000.0), exported: Some(2000.0) };
        assert_eq!(role("Export+Import"), Role::Grid);
        assert_eq!(role("Production"), Role::Other);
        let mut r = combine(&inv, Some(&grid), &[]);
        assert_eq!((r.solar, r.grid, r.home), (Some(3000.0), Some(-1800.0), Some(1200.0)));
        assert_eq!((r.battery, r.charge), (None, None));
        assert_eq!(r.solar_total, Some(12_345.0));
        let mut t = Totals::default();
        t.update(&mut r, &inv, false, 0, 60_000);
        assert_eq!(r.home_total, Some(15_345.0));
        // A meter read a moment before the inverter can't make the home's total step back.
        let mut r2 = combine(&inv, Some(&Meter { exported: Some(2001.0), ..grid }), &[]);
        t.update(&mut r2, &inv, false, 10_000, 60_000);
        assert_eq!(r2.home_total, Some(15_345.0));
    }

    #[test]
    fn combines_with_batteries() {
        let inv = Inverter { ac: Some(2500.0), dc: Some(2600.0), energy: Some(100.0), ..Default::default() };
        let charging = BatteryNow {
            power: Some(1000.0),
            max_energy: Some(10_000.0),
            available: Some(4000.0),
            charge: Some(40.0),
            charged: Some(2000.0),
            discharged: Some(1500.0),
            ..Default::default()
        };
        let other =
            BatteryNow { power: Some(400.0), max_energy: Some(10_000.0), available: Some(6000.0), ..charging.clone() };
        let mut r = combine(&inv, None, &[charging, other]);
        assert_eq!(r.solar, Some(4000.0));
        assert_eq!(r.battery, Some(-1400.0));
        assert_eq!((r.charge, r.stored), (Some(50.0), Some(10.0)));
        assert_eq!((r.charged, r.discharged), (Some(4.0), Some(3.0)));
        assert_eq!((r.grid, r.home, r.solar_total), (None, None, None));
        let mut t = Totals::default();
        t.update(&mut r, &inv, true, 0, 600_000);
        assert_eq!(r.solar_total, Some(0.0));
        t.update(&mut r, &inv, true, 900_000, 600_000);
        // Ten minutes at most, at 4 kW.
        assert!((r.solar_total.unwrap() - 4000.0 / 6.0 / 1000.0).abs() < 1e-9);
    }
}
