//! WS-Discovery: a SOAP `Probe` for `NetworkVideoTransmitter`s multicast to
//! 239.255.255.250:3702, and the `ProbeMatches` cameras answer with (their endpoint id and
//! the addresses of their device service).

use crate::soap::all;
use crate::{bare, parts};
use runewatt_plugin_sdk::util::xml_unescape;

pub const GROUP: &str = "239.255.255.250";
pub const PORT: u16 = 3702;

/// The probe, with a fresh message id.
pub fn probe(id: &str) -> String {
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:a="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl">"#,
            r#"<s:Header><a:Action s:mustUnderstand="1">http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</a:Action>"#,
            "<a:MessageID>uuid:{}</a:MessageID>",
            "<a:ReplyTo><a:Address>http://schemas.xmlsoap.org/ws/2004/08/addressing/role/anonymous</a:Address></a:ReplyTo>",
            r#"<a:To s:mustUnderstand="1">urn:schemas-xmlsoap-org:ws:2005:04:discovery</a:To></s:Header>"#,
            "<s:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></s:Body></s:Envelope>"
        ),
        id
    )
}

/// A message id from 16 random bytes, as a UUID.
pub fn uuid(b: [u8; 16]) -> String {
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// One camera that answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Its endpoint id (`urn:uuid:…`), the same whatever its address.
    pub id: String,
    /// The address to use: the one it answered from, with the port its device service is on.
    pub host: String,
}

/// The cameras in an answer from `sender`. Only video transmitters (cameras, encoders, NVRs)
/// count. Their device service addresses often name another host (an old address, IPv6), so
/// only the port is taken from them; the address is the one that answered, which is the one
/// the host lets this plugin reach.
pub fn matches(xml: &str, sender: &str) -> Vec<Found> {
    all(xml, "ProbeMatch")
        .iter()
        .filter_map(|m| {
            let types = m.text("Types").unwrap_or_default();
            if !types.split_whitespace().any(|t| t.rsplit(':').next() == Some("NetworkVideoTransmitter")) {
                return None;
            }
            let id = m.text("Address").filter(|a| !a.is_empty())?;
            let xaddrs = xml_unescape(&m.text("XAddrs").unwrap_or_default());
            let port = xaddrs
                .split_whitespace()
                .filter_map(parts)
                .find(|(scheme, ..)| scheme.eq_ignore_ascii_case("http"))
                .and_then(|(_, _, port, _)| port)
                .filter(|p| *p != 80);
            let ip = bare(sender);
            let host = match port {
                Some(p) => format!("{ip}:{p}"),
                None => ip.to_string(),
            };
            Some(Found { id, host })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_and_matches() {
        let p = probe(&uuid([0xab; 16]));
        assert!(p.contains("<a:MessageID>uuid:abababab-abab-abab-abab-abababababab</a:MessageID>"), "{p}");
        assert!(p.contains("dn:NetworkVideoTransmitter") && p.len() < 1472);
        let answer = r#"<SOAP-ENV:Envelope><SOAP-ENV:Body><d:ProbeMatches><d:ProbeMatch>
            <wsadis:EndpointReference><wsadis:Address>urn:uuid:4419d2b7-0000-1000-8000-a0bd1d000001</wsadis:Address></wsadis:EndpointReference>
            <d:Types>dn:NetworkVideoTransmitter tds:Device</d:Types>
            <d:Scopes>onvif://www.onvif.org/type/video_encoder onvif://www.onvif.org/name/C320WS</d:Scopes>
            <d:XAddrs>http://10.0.0.5:2020/onvif/device_service http://[fe80::1]:2020/onvif/device_service</d:XAddrs>
            <d:MetadataVersion>1</d:MetadataVersion></d:ProbeMatch></d:ProbeMatches></SOAP-ENV:Body></SOAP-ENV:Envelope>"#;
        assert_eq!(
            matches(answer, "192.168.1.70"),
            vec![Found {
                id: "urn:uuid:4419d2b7-0000-1000-8000-a0bd1d000001".into(),
                host: "192.168.1.70:2020".into()
            }]
        );
        let on80 = answer.replace(":2020/", "/");
        assert_eq!(matches(&on80, "192.168.1.70")[0].host, "192.168.1.70");
        // A printer answering the same probe isn't a camera.
        let printer = answer.replace("dn:NetworkVideoTransmitter tds:Device", "wprt:PrintDeviceType");
        assert!(matches(&printer, "192.168.1.70").is_empty());
    }
}
