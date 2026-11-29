//! BTHome v2 sensors on a [`FakeBle`]: advertisements with service data for UUID 0xFCD2.

use crate::{Advertisement, FakeBle};

/// Service data for a plain (unencrypted) BTHome v2 packet that sends on a schedule.
pub fn packet(objects: &[u8]) -> Vec<u8> {
    [&[0x40][..], objects].concat()
}

/// The same for a device that sends only when something happens (bit 2).
pub fn trigger_packet(objects: &[u8]) -> Vec<u8> {
    [&[0x44][..], objects].concat()
}

/// A BTHome device's advertisement carrying `service_data`.
pub fn ad(address: &str, name: &str, service_data: &[u8]) -> Advertisement {
    Advertisement::new(address).name(name).rssi(-60).service_data("fcd2", service_data)
}

/// The encrypted example from bthome.io: 25.06 °C and 50.55 % with counter 0x00112233.
pub const SPEC_MAC: &str = "54:48:E6:8F:80:A5";
pub const SPEC_KEY: &str = "231d39c1d7cc1ab1aee224cd096db932";
pub const SPEC_ENCRYPTED: [u8; 15] =
    [0x41, 0xe4, 0x45, 0xf3, 0xc9, 0x96, 0x2b, 0x33, 0x22, 0x11, 0x00, 0x6c, 0x7c, 0x45, 0x19];

/// A thermometer, a door sensor and the spec's encrypted sensor, for the demo.
pub fn demo() -> FakeBle {
    let air = FakeBle::new();
    // 21.5 °C, 48 % humidity, battery 87 %
    air.advertise(ad("A4:C1:38:1A:2B:3C", "ATC_2B3C", &packet(&[0x01, 87, 0x02, 0x66, 0x08, 0x03, 0xC0, 0x12])));
    // door open, battery 100 %
    air.advertise(ad("3C:2E:F5:00:11:22", "SBDW-002C", &trigger_packet(&[0x01, 100, 0x1A, 1])));
    air.advertise(ad(SPEC_MAC, "Shelly BLU H&T", &SPEC_ENCRYPTED));
    air
}
