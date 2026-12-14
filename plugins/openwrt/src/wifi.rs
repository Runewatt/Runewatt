//! Reading OpenWrt's answers: access point interfaces and their associated stations (from
//! rpcd's `iwinfo` object or each interface's `hostapd.<ifname>` object), and DHCP leases for
//! names. Pure functions over JSON, so they're tested against recorded answers.

use router_presence::normalize_mac;
use runewatt_plugin_sdk::Value;
use std::collections::BTreeMap;

/// Stations one router may report in all, and leases read for names.
pub const MAX_STATIONS: usize = 1000;
pub const MAX_LEASES: usize = 2000;

/// Stations by MAC with their access point's label.
pub type Stations = Vec<(String, Option<String>)>;
/// Host name and address by MAC.
pub type Leases = BTreeMap<String, (Option<String>, Option<String>)>;

/// A Wi-Fi band from a frequency in MHz.
pub fn band(freq: u64) -> Option<&'static str> {
    match freq {
        2400..=2500 => Some("2.4 GHz"),
        4900..=5924 => Some("5 GHz"),
        5925..=7125 => Some("6 GHz"),
        57_000..=71_000 => Some("60 GHz"),
        _ => None,
    }
}

/// A Wi-Fi band from UCI's `band` option (`2g`, `5g`, `6g`, `60g`).
fn uci_band(b: &str) -> Option<&'static str> {
    match b {
        "2g" => Some("2.4 GHz"),
        "5g" => Some("5 GHz"),
        "6g" => Some("6 GHz"),
        "60g" => Some("60 GHz"),
        _ => None,
    }
}

/// A network interface name as the kernel allows them (it goes into an object name).
pub fn interface_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// "SSID, 5 GHz", or whichever half is known.
fn label(ssid: Option<&str>, band: Option<&str>) -> Option<String> {
    let ssid = ssid.and_then(clean_name);
    match (ssid, band) {
        (Some(s), Some(b)) => Some(format!("{s}, {b}")),
        (Some(s), None) => Some(s),
        (None, Some(b)) => Some(b.to_owned()),
        (None, None) => None,
    }
}

/// `iwinfo devices`: the wireless interfaces.
pub fn iwinfo_devices(data: &Value) -> Result<Vec<String>, String> {
    let list = data.get("devices").and_then(Value::as_array).ok_or("iwinfo listed no devices")?;
    let names: Vec<String> =
        list.iter().filter_map(Value::as_str).filter(|n| interface_ok(n)).map(String::from).collect();
    if names.len() > 32 {
        return Err("iwinfo listed too many wireless interfaces".into());
    }
    Ok(names)
}

/// `iwinfo info`: the interface's label when it's an access point (mode `Master`); a client or
/// mesh interface lists the stations it talks to, which aren't devices at home.
pub fn iwinfo_access_point(data: &Value) -> Option<Option<String>> {
    if data.get("mode").and_then(Value::as_str) != Some("Master") {
        return None;
    }
    let band = data.get("frequency").and_then(Value::as_u64).and_then(band);
    Some(label(data.get("ssid").and_then(Value::as_str), band))
}

/// `iwinfo assoclist`: the stations associated with one interface.
pub fn iwinfo_stations(data: &Value) -> Result<Vec<String>, String> {
    let list = data.get("results").and_then(Value::as_array).ok_or("iwinfo's station list is missing")?;
    let mut macs = Vec::new();
    for s in list {
        // Newer rpcd says whether the station finished the handshake; older ones don't.
        if s.get("authorized").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let mac = s.get("mac").and_then(Value::as_str).and_then(normalize_mac).ok_or("iwinfo listed a bad MAC")?;
        macs.push(mac);
    }
    Ok(macs)
}

/// `network.wireless status`: each access point interface that is up, with its label.
pub fn wireless_access_points(data: &Value) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let Some(radios) = data.as_object() else { return out };
    for radio in radios.values() {
        if radio.get("up").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let band = radio.pointer("/config/band").and_then(Value::as_str).and_then(uci_band);
        for iface in radio.get("interfaces").and_then(Value::as_array).into_iter().flatten() {
            let Some(ifname) = iface.get("ifname").and_then(Value::as_str).filter(|n| interface_ok(n)) else {
                continue;
            };
            if iface.pointer("/config/mode").and_then(Value::as_str) != Some("ap") {
                continue;
            }
            // The interface's config also carries its Wi-Fi key: only the SSID is taken.
            let ssid = iface.pointer("/config/ssid").and_then(Value::as_str);
            out.push((ifname.to_owned(), label(ssid, band)));
        }
    }
    out.truncate(32);
    out
}

/// `hostapd.<ifname> get_clients`: the stations associated and authorized, and the band from
/// the interface's frequency.
pub fn hostapd_stations(data: &Value) -> Result<(Vec<String>, Option<&'static str>), String> {
    let clients = data.get("clients").and_then(Value::as_object).ok_or("hostapd's station list is missing")?;
    let mut macs = Vec::new();
    for (mac, s) in clients {
        let flag = |k: &str| s.get(k).and_then(Value::as_bool) != Some(false);
        if !(flag("assoc") && flag("authorized")) {
            continue;
        }
        macs.push(normalize_mac(mac).ok_or("hostapd listed a bad MAC")?);
    }
    Ok((macs, data.get("freq").and_then(Value::as_u64).and_then(band)))
}

/// A name or label fit to show: trimmed, without control characters, at most 64 characters.
/// dnsmasq writes `*` for a lease without a host name.
pub fn clean_name(s: &str) -> Option<String> {
    let s: String = s.chars().filter(|c| !c.is_control()).take(64).collect();
    let s = s.trim();
    (!s.is_empty() && s != "*").then(|| s.to_owned())
}

/// Names and addresses by MAC, from `luci-rpc getDHCPLeases`.
pub fn dhcp_leases(data: &Value) -> Leases {
    let mut out = BTreeMap::new();
    for l in data.get("dhcp_leases").and_then(Value::as_array).into_iter().flatten().take(MAX_LEASES) {
        let Some(mac) = l.get("macaddr").and_then(Value::as_str).and_then(normalize_mac) else { continue };
        let name = l.get("hostname").and_then(Value::as_str).and_then(clean_name);
        let ip = l.get("ipaddr").and_then(Value::as_str).filter(|ip| ip.parse::<std::net::IpAddr>().is_ok());
        out.insert(mac, (name, ip.map(String::from)));
    }
    out
}

/// The same from dnsmasq's lease file (`<expiry> <mac> <ip> <name> <client id>` a line), read
/// with `file read` where LuCI's RPC isn't installed.
pub fn lease_file(text: &str) -> Leases {
    let mut out = BTreeMap::new();
    for line in text.lines().take(MAX_LEASES) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [_, mac, ip, name, ..] = f.as_slice() else { continue };
        let Some(mac) = normalize_mac(mac) else { continue };
        let ip = ip.parse::<std::net::IpAddr>().is_ok().then(|| (*ip).to_owned());
        out.insert(mac, (clean_name(name), ip));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::{json, serde_json};

    fn fixture(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn iwinfo_finds_access_points_and_stations() {
        let devices = iwinfo_devices(&fixture(include_str!("fixtures/iwinfo_devices.json"))).unwrap();
        assert_eq!(devices, ["phy0-ap0", "phy1-ap0", "phy1-sta0"]);
        let ap = fixture(include_str!("fixtures/iwinfo_info_ap.json"));
        assert_eq!(iwinfo_access_point(&ap), Some(Some("HomeNet, 5 GHz".into())));
        let sta = fixture(include_str!("fixtures/iwinfo_info_sta.json"));
        assert_eq!(iwinfo_access_point(&sta), None, "a client interface's peer isn't a device at home");
        let stations = iwinfo_stations(&fixture(include_str!("fixtures/iwinfo_assoclist.json"))).unwrap();
        assert_eq!(stations, ["3c:22:fb:12:34:56", "f2:6e:0b:aa:bb:cc"], "the unauthorized station is left out");
    }

    #[test]
    fn hostapd_finds_access_points_and_stations() {
        let aps = wireless_access_points(&fixture(include_str!("fixtures/wireless_status.json")));
        assert_eq!(
            aps,
            [("phy0-ap0".into(), Some("HomeNet, 2.4 GHz".into())), ("phy1-ap0".into(), Some("HomeNet, 5 GHz".into()))],
            "the mesh interface and the radio that is down are left out"
        );
        let (macs, band) = hostapd_stations(&fixture(include_str!("fixtures/hostapd_clients.json"))).unwrap();
        assert_eq!(macs, ["3c:22:fb:12:34:56", "f2:6e:0b:aa:bb:cc"], "the station still in its handshake is left out");
        assert_eq!(band, Some("2.4 GHz"));
    }

    #[test]
    fn bad_station_lists_are_refused() {
        assert!(iwinfo_stations(&json!({"results": [{"mac": "nonsense"}]})).is_err());
        assert!(iwinfo_stations(&json!({})).is_err());
        assert!(hostapd_stations(&json!({"freq": 2412})).is_err());
        assert!(iwinfo_devices(&json!({"error": 1})).is_err());
    }

    #[test]
    fn names_from_leases() {
        let leases = dhcp_leases(&fixture(include_str!("fixtures/dhcp_leases.json")));
        assert_eq!(leases["3c:22:fb:12:34:56"], (Some("Alex-iPhone".into()), Some("192.168.1.142".into())));
        assert_eq!(leases["f2:6e:0b:aa:bb:cc"], (None, Some("192.168.1.188".into())), "no host name");
        let file = lease_file(include_str!("fixtures/dhcp.leases"));
        assert_eq!(file["3c:22:fb:12:34:56"], (Some("Alex-iPhone".into()), Some("192.168.1.142".into())));
        assert_eq!(file["f2:6e:0b:aa:bb:cc"].0, None, "dnsmasq's * for no name");
        assert_eq!(file.len(), 2, "the malformed line is skipped");
    }

    #[test]
    fn bands_and_names() {
        assert_eq!(band(2412), Some("2.4 GHz"));
        assert_eq!(band(5180), Some("5 GHz"));
        assert_eq!(band(5955), Some("6 GHz"));
        assert_eq!(band(900), None);
        assert_eq!(clean_name(" Kitchen\u{7} tablet "), Some("Kitchen tablet".into()));
        assert_eq!(clean_name("*"), None);
        assert!(!interface_ok("wlan0; rm"));
        assert!(interface_ok("phy0-ap0"));
    }
}
