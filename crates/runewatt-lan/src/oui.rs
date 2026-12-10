//! Who made a network card, from the first half of its MAC address: the IEEE registry's
//! public MA-L listing, shortened and sorted by `scripts/oui.py` into `data/oui.txt`.

/// One line per 24-bit prefix: six uppercase hex digits, a space, the maker's name.
const TABLE: &str = include_str!("../data/oui.txt");

/// The maker registered for `mac`'s first three bytes. Locally administered addresses
/// (see [`is_private`]) aren't registered to anyone.
pub fn maker(mac: [u8; 6]) -> Option<&'static str> {
    if is_private(mac) {
        return None;
    }
    let key = format!("{:02X}{:02X}{:02X}", mac[0], mac[1], mac[2]);
    let bytes = TABLE.as_bytes();
    // Binary search over byte offsets, stepping back to each line's start.
    let (mut lo, mut hi) = (0usize, bytes.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        let start = bytes[..mid].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let end = bytes[start..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |i| start + i);
        let line = &TABLE[start..end];
        let prefix = line.get(..6)?;
        match prefix.cmp(key.as_str()) {
            std::cmp::Ordering::Equal => return line.get(7..).filter(|n| !n.is_empty()),
            std::cmp::Ordering::Less => lo = end + 1,
            std::cmp::Ordering::Greater => hi = start,
        }
    }
    None
}

/// A locally administered address: phones, tablets and computers make up a random one per
/// network for privacy, so it names no maker and can change.
pub fn is_private(mac: [u8; 6]) -> bool {
    mac[0] & 0x02 != 0
}

/// `aa:bb:cc:dd:ee:ff`.
pub fn format(mac: [u8; 6]) -> String {
    mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_makers_by_prefix() {
        assert_eq!(maker([0x00, 0x17, 0x88, 1, 2, 3]), Some("Philips Lighting"));
        assert_eq!(maker([0x5c, 0xcf, 0x7f, 1, 2, 3]), Some("Espressif"));
        assert_eq!(maker([0xb8, 0x27, 0xeb, 0, 0, 0]), Some("Raspberry Pi Foundation"));
        // The first and last lines of the table.
        let first = TABLE.lines().next().unwrap();
        let last = TABLE.lines().last().unwrap();
        for line in [first, last] {
            let p = u32::from_str_radix(&line[..6], 16).unwrap().to_be_bytes();
            assert_eq!(maker([p[1], p[2], p[3], 0, 0, 0]), Some(&line[7..]));
        }
        assert!(TABLE.lines().count() > 30_000);
    }

    #[test]
    fn random_addresses_have_no_maker() {
        assert!(is_private([0xda, 0xa1, 0x19, 1, 2, 3]));
        assert_eq!(maker([0xda, 0xa1, 0x19, 1, 2, 3]), None);
        assert!(!is_private([0x00, 0x17, 0x88, 1, 2, 3]));
        assert_eq!(format([0, 0x17, 0x88, 0xa, 0xbc, 0xff]), "00:17:88:0a:bc:ff");
    }
}
