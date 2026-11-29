//! Xiaomi (MiBeacon, service data 0xFE95), Qingping (0xFDCD), Govee, Inkbird, ThermoBeacon and
//! SensorPush (manufacturer data) Bluetooth sensors on a [`FakeBle`].

use crate::{Advertisement, FakeBle};

/// MiBeacon objects: `id (2 bytes, little-endian) | length | value`.
pub fn object(id: u16, value: &[u8]) -> Vec<u8> {
    [&id.to_le_bytes()[..], &[value.len() as u8], value].concat()
}

/// A plain (version 2) MiBeacon packet with the MAC and objects.
pub fn mibeacon(address: &str, device_type: u16, pid: u8, objects: &[u8]) -> Vec<u8> {
    let mac: Vec<u8> = address.split(':').rev().map(|h| u8::from_str_radix(h, 16).unwrap()).collect();
    let fc: u16 = 0x2000 | 0x40 | 0x10;
    [&fc.to_le_bytes()[..], &device_type.to_le_bytes(), &[pid], &mac, objects].concat()
}

pub fn mi_ad(address: &str, name: &str, service_data: &[u8]) -> Advertisement {
    Advertisement::new(address).name(name).rssi(-70).service_data("fe95", service_data)
}

/// A version 5 encrypted LYWSD03MMC packet (packet id 0x21, counter 5): 21.5 °C, 48 %
/// humidity and 91 % battery, sealed with [`KEY`] for [`ENCRYPTED_MAC`].
pub const ENCRYPTED_MAC: &str = "A4:C1:38:5D:6E:7F";
pub const KEY: &str = "b853075158487ca39a5b5ea9b4f18f9c";
pub const ENCRYPTED: [u8; 33] = [
    0x58, 0x50, 0x5b, 0x05, 0x21, 0x7f, 0x6e, 0x5d, 0x38, 0xc1, 0xa4, 0xfa, 0x8b, 0x4c, 0x9f, 0x93, 0x2d, 0x28, 0x7b,
    0x99, 0x6b, 0xa9, 0x32, 0x84, 0x02, 0xe6, 0x05, 0x00, 0x00, 0x5e, 0xa1, 0x30, 0x28,
];

/// A Yeelight dimmer (YLKG07YL) with the older (version 3) encryption, and its 24-digit
/// bindkey: captured packets for one press, then a step to the left.
pub const DIMMER_MAC: &str = "F8:24:41:C5:98:8B";
pub const LEGACY_KEY: &str = "b853075158487ca39a5b5ea9";
pub const DIMMER_PRESSED: &[u8] = &[
    0x58, 0x30, 0xb6, 0x03, 0xd2, 0x8b, 0x98, 0xc5, 0x41, 0x24, 0xf8, 0xc3, 0x49, 0x14, 0x76, 0x75, 0x7e, 0x00, 0x00,
    0x00, 0x99,
];
pub const DIMMER_TURNED: &[u8] = &[
    0x58, 0x30, 0xb6, 0x03, 0x36, 0x8b, 0x98, 0xc5, 0x41, 0x24, 0xf8, 0x8b, 0xb8, 0xf2, 0x66, 0x13, 0x51, 0x00, 0x00,
    0x00, 0xd6,
];

/// Temperature and humidity in tenths packed the Govee way, top bit for below zero.
pub fn packed(t10: i32, h10: u32) -> [u8; 3] {
    let v = (t10.unsigned_abs() * 1000 + h10) | if t10 < 0 { 0x80_0000 } else { 0 };
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

/// A Govee H5075 (company 0xEC88).
pub fn h5075(address: &str, t10: i32, h10: u32, battery: u8) -> Advertisement {
    let p = packed(t10, h10);
    let short = address[12..].replace(':', "");
    Advertisement::new(address)
        .name(&format!("GVH5075_{short}"))
        .rssi(-75)
        .manufacturer(0xEC88, &[0x00, p[0], p[1], p[2], battery, 0x00])
}

/// A Govee H5179 (company 0x8801): hundredths, little-endian.
pub fn h5179(address: &str, t100: i16, h100: u16, battery: u8) -> Advertisement {
    let short = address[12..].replace(':', "");
    let mut d = vec![0x01, 0x01, 0x00, 0x00];
    d.extend_from_slice(&t100.to_le_bytes());
    d.extend_from_slice(&h100.to_le_bytes());
    d.push(battery);
    Advertisement::new(address).name(&format!("Govee_H5179_{short}")).rssi(-75).manufacturer(0x8801, &d)
}

/// A Govee H5101 (company 0x0001, known by its name).
pub fn h5101(address: &str, name: &str, t10: i32, h10: u32, battery: u8) -> Advertisement {
    let p = packed(t10, h10);
    Advertisement::new(address).name(name).rssi(-75).manufacturer(0x0001, &[0x01, 0x01, p[0], p[1], p[2], battery])
}

/// Qingping service data: frame control, device id, the MAC, then `id | length | value`
/// objects.
pub fn qingping(address: &str, device_id: u8, objects: &[u8]) -> Advertisement {
    let mac: Vec<u8> = address.split(':').rev().map(|h| u8::from_str_radix(h, 16).unwrap()).collect();
    let sd = [&[0x88, device_id][..], &mac, objects].concat();
    Advertisement::new(address).name("Qingping").rssi(-68).service_data("fdcd", &sd)
}

/// An Inkbird IBS-TH (`sps`): the temperature in hundredths where the company id goes.
pub fn ibs_th(address: &str, t100: i16, h100: u16, battery: u8) -> Advertisement {
    let h = h100.to_le_bytes();
    Advertisement::new(address).name("sps").rssi(-77).manufacturer(t100 as u16, &[h[0], h[1], 0, 0, 0, battery, 0])
}

/// An Inkbird ITH thermometer: tenths at bytes 6 to 9 (counting the company id), battery
/// at 10.
pub fn ith(address: &str, name: &str, t10: i16, h10: u16, battery: u8) -> Advertisement {
    let mut d = vec![0; 16];
    d[4..6].copy_from_slice(&t10.to_le_bytes());
    d[6..8].copy_from_slice(&h10.to_le_bytes());
    d[8] = battery;
    Advertisement::new(address).name(name).rssi(-77).manufacturer(0x2449, &d)
}

/// A ThermoBeacon smart hygrometer (company 0x11): millivolts, then sixteenths of a degree
/// and of a percent.
pub fn thermobeacon(address: &str, t16: i16, h16: u16, mv: u16) -> Advertisement {
    let mut d = vec![0; 18];
    d[8..10].copy_from_slice(&mv.to_le_bytes());
    d[10..12].copy_from_slice(&t16.to_le_bytes());
    d[12..14].copy_from_slice(&h16.to_le_bytes());
    Advertisement::new(address).name("ThermoBeacon").rssi(-66).service("fff0").manufacturer(0x11, &d)
}

/// The service SensorPush HT.w, HTP.xw and TC.x thermometers list.
pub const SENSORPUSH: &str = "ef090000-11d6-42ba-93b8-9dd7ec090ab0";

/// A SensorPush HT.w's manufacturer data (company id, rest): the page byte for an HT.w's
/// readings, then temperature and humidity in steps of 0.0025 as the digits of one number
/// (66001 temperature steps).
pub fn sensorpush_htw_data(t: f64, h: f64) -> (u16, Vec<u8>) {
    let n = ((t + 40.0) * 400.0).round() as u64 + 66001 * (h * 400.0).round() as u64;
    let b = n.to_le_bytes();
    (u16::from_le_bytes([0x04, b[0]]), b[1..4].to_vec())
}

/// A SensorPush HT.w, named and listing its service.
pub fn sensorpush_htw(address: &str, t: f64, h: f64) -> Advertisement {
    let (company, d) = sensorpush_htw_data(t, h);
    let short = address[12..].replace(':', "");
    Advertisement::new(address)
        .name(&format!("SensorPush HT.w {short}"))
        .rssi(-70)
        .service(SENSORPUSH)
        .manufacturer(company, &d)
}

/// An Inkbird iBBQ: eight bytes, then tenths of a degree for each probe (None: not plugged
/// in, 0xFFFF).
pub fn ibbq(address: &str, probes: &[Option<i16>]) -> Advertisement {
    let mut d = vec![0; 8];
    for p in probes {
        d.extend(p.unwrap_or(-1).to_le_bytes());
    }
    Advertisement::new(address).name("iBBQ").rssi(-60).manufacturer(0x0000, &d)
}

/// A Xiaomi thermometer, a Flower Care, a door sensor, a Govee H5075, a Qingping CO2
/// monitor and an Inkbird IBS-TH, for the demo.
pub fn demo() -> FakeBle {
    let air = FakeBle::new();
    let t = "A4:C1:38:1A:2B:3C";
    air.advertise(mi_ad(
        t,
        "MJ_HT_V1",
        &mibeacon(t, 0x01AA, 1, &[object(0x100D, &[0xEA, 0x00, 0x37, 0x02]), object(0x100A, &[87])].concat()),
    ));
    let f = "C4:7C:8D:6A:11:22";
    air.advertise(mi_ad(
        f,
        "Flower care",
        &mibeacon(
            f,
            0x0098,
            1,
            &[object(0x1008, &[41]), object(0x1009, &[0x5E, 0x01]), object(0x1007, &[0x10, 0x27, 0x00])].concat(),
        ),
    ));
    let d = "E4:AA:EC:00:33:44";
    air.advertise(mi_ad(d, "", &mibeacon(d, 0x098B, 1, &object(0x1019, &[0]))));
    air.advertise(h5075("A4:C1:38:77:88:99", 214, 455, 76));
    air.advertise(qingping(
        "58:2D:34:10:20:30",
        0x33,
        &[0x01, 0x04, 0xD7, 0x00, 0xE3, 0x01, 0x13, 0x02, 0x20, 0x03, 0x12, 0x04, 12, 0, 20, 0, 0x02, 0x01, 95],
    ));
    air.advertise(ibs_th("49:42:06:00:11:22", 2254, 4710, 77));
    air
}
