//! Finding Broadlink RM blasters: the hello a phone app broadcasts to UDP 80, and what a
//! device answers (its device type, MAC and name). Shared by the IR Blasters plugin and the
//! server's `broadlink` discovery probe.

/// The port Broadlink devices listen on.
pub const PORT: u16 = 80;

/// RM-family device types (plain RM and RM pro, RM mini B, RM4 mini, RM4 pro).
const RM: &[u16] = &[
    0x2712, 0x272a, 0x2737, 0x273d, 0x277c, 0x2783, 0x2787, 0x278b, 0x278f, 0x2797, 0x279d, 0x27a1, 0x27a6, 0x27a9,
    0x27c2, 0x27c3, 0x27c7, 0x27cc, 0x27cd, 0x27d0, 0x27d1, 0x27d3, 0x27dc, 0x27de, 0x5f36, 0x6508, 0x51da, 0x5209,
    0x520b, 0x520c, 0x520d, 0x5211, 0x5212, 0x5213, 0x5216, 0x5218, 0x6026, 0x6070, 0x610e, 0x610f, 0x6184, 0x61a2,
    0x62bc, 0x62be, 0x6364, 0x648d, 0x649b, 0x6539, 0x653a, 0x653c,
];

/// Whether a device type is an IR blaster this knows.
pub fn is_rm(devtype: u16) -> bool {
    RM.contains(&devtype)
}

/// RM4-era models (and the RM mini B) frame commands with a length.
pub fn is_rm4(devtype: u16) -> bool {
    devtype >= 0x5000
}

/// The checksum Broadlink packets carry: 0xBEAF plus every byte, low 16 bits.
pub fn checksum(data: &[u8]) -> u16 {
    (data.iter().fold(0xbeaf_u32, |a, &b| a + u32::from(b)) & 0xffff) as u16
}

/// What a device says about itself when greeted.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub devtype: u16,
    /// As sent: the MAC reversed.
    pub mac_raw: [u8; 6],
    pub name: String,
    pub locked: bool,
}

impl Hello {
    /// The MAC, `aa:bb:cc:dd:ee:ff`.
    pub fn mac(&self) -> String {
        self.mac_raw.iter().rev().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
    }
}

/// The discovery hello, answered to `port`.
pub fn hello_packet(port: u16) -> Vec<u8> {
    let mut p = vec![0u8; 0x30];
    p[0x1c..0x1e].copy_from_slice(&port.to_le_bytes());
    p[0x26] = 6;
    let sum = checksum(&p);
    p[0x20..0x22].copy_from_slice(&sum.to_le_bytes());
    p
}

/// A device's answer to the hello; `None` for anything else (a hello, too short).
pub fn parse_hello(d: &[u8]) -> Option<Hello> {
    // 0x26 is 6 in a hello and 7 in its answer: skip hellos (our own, or another hub's).
    if d.len() < 0x40 || d[0x26] == 6 {
        return None;
    }
    let devtype = u16::from_le_bytes([d[0x34], d[0x35]]);
    let mut mac_raw = [0u8; 6];
    mac_raw.copy_from_slice(&d[0x3a..0x40]);
    let name_bytes = d.get(0x40..).unwrap_or_default();
    let end = name_bytes.iter().position(|&b| b == 0).unwrap_or(name_bytes.len()).min(64);
    let name = String::from_utf8_lossy(&name_bytes[..end]).trim().to_string();
    let locked = d.get(0x7f).is_some_and(|&b| b != 0);
    Some(Hello { devtype, mac_raw, name, locked })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_has_checksum_and_port() {
        let p = hello_packet(0x1234);
        assert_eq!(p.len(), 0x30);
        assert_eq!(&p[0x1c..0x1e], &[0x34, 0x12]);
        let sum = u16::from_le_bytes([p[0x20], p[0x21]]);
        let mut zeroed = p.clone();
        zeroed[0x20] = 0;
        zeroed[0x21] = 0;
        assert_eq!(sum, checksum(&zeroed));
    }

    #[test]
    fn reads_a_hello_answer() {
        let mut d = vec![0u8; 0x80];
        d[..8].copy_from_slice(&[0x5a, 0xa5, 0xaa, 0x55, 0x5a, 0xa5, 0xaa, 0x55]);
        d[0x34..0x36].copy_from_slice(&0x6539u16.to_le_bytes());
        d[0x3a..0x40].copy_from_slice(&[0xff, 0xee, 0xdd, 0xcc, 0xbb, 0xaa]);
        d[0x40..0x47].copy_from_slice(b"Den RM4");
        let h = parse_hello(&d).unwrap();
        assert_eq!(h.devtype, 0x6539);
        assert_eq!(h.mac(), "aa:bb:cc:dd:ee:ff");
        assert_eq!(h.name, "Den RM4");
        assert!(!h.locked);
        assert!(is_rm(h.devtype) && is_rm4(h.devtype));
        assert!(!is_rm(0x2711));
        assert!(parse_hello(&[0; 10]).is_none());
    }
}
