//! SwitchBot devices on a [`FakeBle`]: service data advertisements (UUID 0xFD3D) and, for Bots
//! and Curtains, a GATT service that answers each command with a notification.

use crate::{Advertisement, FakeBle, FakePeripheral};

pub const GATT: &str = "cba20d00-224d-11e6-9fb8-0002a5d5c51b";
pub const TX: &str = "cba20002-224d-11e6-9fb8-0002a5d5c51b";
pub const RX: &str = "cba20003-224d-11e6-9fb8-0002a5d5c51b";

fn ad(address: &str, data: &[u8]) -> Advertisement {
    Advertisement::new(address).rssi(-70).service_data("fd3d", data)
}

pub fn bot(address: &str, switch_mode: bool, on: bool, battery: u8) -> Advertisement {
    let flags = if switch_mode { 0x80 | if on { 0 } else { 0x40 } } else { 0 };
    ad(address, &[b'H', flags, battery])
}

/// `position` as Home Assistant counts it (100 open).
pub fn curtain(address: &str, position: u8, moving: bool, battery: u8) -> Advertisement {
    ad(address, &[b'c', 0x40, battery, (100 - position) | if moving { 0x80 } else { 0 }, 0])
}

pub fn meter(address: &str, celsius: f64, humidity: u8, battery: u8) -> Advertisement {
    let tenths = (celsius.abs() * 10.0).round() as u32;
    let whole = (tenths / 10) as u8 | if celsius >= 0.0 { 0x80 } else { 0 };
    ad(address, &[b'T', 0, battery, (tenths % 10) as u8, whole, humidity])
}

pub fn contact(address: &str, open: bool, motion: bool, battery: u8) -> Advertisement {
    ad(address, &[b'd', if motion { 0x40 } else { 0 }, battery, if open { 0x02 } else { 0 }])
}

/// A Bot or Curtain that answers every command with `answer` (1: done).
pub fn device(answer: u8) -> FakePeripheral {
    FakePeripheral::new()
        .service(GATT, &[(TX, &["write", "write-without-response"]), (RX, &["notify"])])
        .on_write(move |_, _, _| vec![(GATT.into(), RX.into(), vec![answer, 0])])
}

/// A Meter, a Contact Sensor, a Bot in switch mode and a Curtain, for the demo.
pub fn demo() -> FakeBle {
    let air = FakeBle::new();
    air.advertise(meter("C1:00:00:00:00:01", 21.5, 48, 90));
    air.advertise(contact("C1:00:00:00:00:02", false, false, 80));
    air.peripheral("C1:00:00:00:00:03", device(1)).peripheral("C1:00:00:00:00:04", device(1));
    air.advertise(bot("C1:00:00:00:00:03", true, false, 95));
    air.advertise(curtain("C1:00:00:00:00:04", 100, false, 70));
    air
}
