//! Setup codes and commissionable discovery.
//!
//! A user gives either the QR text (`MT:...`) or the 11/21-digit manual
//! pairing code; rs-matter's pairing crate decodes both (Matter Core spec
//! 5.1). The QR carries the full 12-bit discriminator, the manual code only
//! its upper 4 bits. Commissionable devices announce `_matterc._udp` with the
//! long discriminator in TXT `D` and the commissioning mode in `CM`
//! (Core spec 4.3.1); a device with `CM=0` has no open window.
use rs_matter::pairing::qr::QrPayload;
use runewatt_plugin_sdk::udp_ipv6::{Endpoint, MdnsService};

/// What a setup code tells a commissioner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetupCode {
    pub passcode: u32,
    pub discriminator: Discriminator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discriminator {
    /// All 12 bits, from a QR code.
    Long(u16),
    /// The upper 4 bits, from a manual pairing code.
    Short(u8),
}

impl Discriminator {
    pub fn matches(self, long: u16) -> bool {
        match self {
            Self::Long(d) => d == long,
            Self::Short(d) => (long >> 8) as u8 == d,
        }
    }
}

impl SetupCode {
    /// Parse QR text or a manual pairing code (separators allowed).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.starts_with("MT:") {
            let mut buf = [0u8; 512];
            let qr = QrPayload::parse(text, &mut buf).ok()?;
            return Some(Self { passcode: qr.passcode(), discriminator: Discriminator::Long(qr.discriminator()) });
        }
        let code = QrPayload::parse_pairing_code(text).ok()?;
        Some(Self { passcode: code.passcode(), discriminator: Discriminator::Short(code.short_discriminator()) })
    }

    /// The commissionable devices from a `_matterc._udp` browse that this code
    /// may be for, with the endpoint to reach each. Several can match a short
    /// discriminator; the caller must not guess between them.
    pub fn candidates(&self, services: &[MdnsService]) -> Vec<Endpoint> {
        services
            .iter()
            .filter(|s| {
                let txt = |k: &str| s.txt.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
                let open = txt("CM").is_none_or(|cm| cm != "0");
                let ours = txt("D").and_then(|d| d.parse::<u16>().ok()).is_some_and(|d| self.discriminator.matches(d));
                open && ours
            })
            .filter_map(|s| s.endpoints.iter().find(|e| usable(e)).cloned())
            .collect()
    }
}

/// An IPv6 endpoint that is not an IPv4-mapped address.
fn usable(e: &Endpoint) -> bool {
    e.address.parse::<core::net::Ipv6Addr>().is_ok_and(|ip| ip.to_ipv4_mapped().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_matter::pairing::BasicCommData;

    fn svc(name: &str, txt: &[(&str, &str)], address: &str, scope: u32) -> MdnsService {
        MdnsService {
            instance_name: name.into(),
            service_type: "_matterc._udp.local.".into(),
            hostname: "dev.local.".into(),
            endpoints: vec![Endpoint { address: address.into(), port: 5540, scope_id: scope }],
            txt: txt.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(),
        }
    }

    #[test]
    fn manual_codes_decode_to_passcode_and_short_discriminator() {
        // The upstream vector: passcode 123456, discriminator 250.
        let code = SetupCode::parse("00876800071").unwrap();
        assert_eq!(code, SetupCode { passcode: 123456, discriminator: Discriminator::Short(0) });
        let comm = BasicCommData { password: 20202021u32.to_le_bytes().into(), discriminator: 3840 };
        let pretty = comm.compute_pretty_pairing_code();
        let code = SetupCode::parse(&pretty).unwrap();
        assert_eq!(code, SetupCode { passcode: 20202021, discriminator: Discriminator::Short(15) });
        assert_eq!(SetupCode::parse(&comm.compute_pairing_code()), Some(code));
        assert_eq!(SetupCode::parse("34970112333"), None, "a bad check digit is refused");
        assert_eq!(SetupCode::parse("not a code"), None);
    }

    #[test]
    fn qr_codes_carry_the_long_discriminator() {
        // rs-matter-pairing's encoder vectors.
        let code = SetupCode::parse("MT:YNJV7VSC00CMVH7SR00").unwrap();
        assert_eq!(code, SetupCode { passcode: 34567890, discriminator: Discriminator::Long(2976) });
        let code = SetupCode::parse("MT:-24J0AFN00KA064IJ3P0IXZB0DK5N1K8SQ1RYCU1-A40").unwrap();
        assert_eq!(code, SetupCode { passcode: 20202021, discriminator: Discriminator::Long(3840) });
        assert_eq!(SetupCode::parse("MT:!!"), None);
    }

    #[test]
    fn only_open_windows_with_the_discriminator_are_candidates() {
        let services = [
            svc("A", &[("D", "3840"), ("CM", "1")], "fe80::1", 7),
            svc("B", &[("D", "3841"), ("CM", "1")], "fe80::2", 7),
            svc("C", &[("D", "3840"), ("CM", "0")], "fe80::3", 7),
            svc("D", &[("D", "3840")], "::ffff:10.0.0.4", 0),
            svc("E", &[("D", "100"), ("CM", "2")], "fe80::5", 9),
        ];
        let long = SetupCode { passcode: 1, discriminator: Discriminator::Long(3840) };
        let found = long.candidates(&services);
        assert_eq!(found.iter().map(|e| (e.address.as_str(), e.scope_id)).collect::<Vec<_>>(), [("fe80::1", 7)]);
        let short = SetupCode { passcode: 1, discriminator: Discriminator::Short(15) };
        assert_eq!(short.candidates(&services).len(), 2, "3840 and 3841 share the upper bits");
    }
}
