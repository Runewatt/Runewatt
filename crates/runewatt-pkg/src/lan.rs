//! `runewatt:lan@0.1.0` capability grammar.
//!
//! The `runewatt:lan` extension (wit/lan/v0.1.0) gives plugins host-mediated access
//! to devices on the local network. Every call is checked against one of these
//! grants, then against the host's LAN safety rules (`runewatt-lan`):
//!
//! | capability                    | grants |
//! |-------------------------------|--------|
//! | `lan:http:<target>`           | `http-local.fetch` to `<target>` (plain http:// or https:// with custom trust) |
//! | `lan:tcp:<target>:<port>`     | `tcp.connection.connect` to `<target>:<port>` |
//! | `lan:discover:mdns:<type>`    | `discovery.browse-mdns` for one service type (`_hue._tcp.local.`) |
//! | `lan:discover:ssdp:<st>`      | `discovery.search-ssdp` for one search target |
//! | `lan:discover:hosts`          | `matches.hosts`: the hosts the server's own scan matched to this plugin's manifest `discovery` patterns (`runewatt:scan@0.1.0`) |
//! | `lan:tls:repin:<target>`      | a trust-on-first-use pin for `<target>` follows the device when it replaces its self-signed certificate |
//! | `lan:wol:{config.<key>}`      | `wake.send-magic-packet` to the MAC in that config field |
//! | `lan:listen:<name>`           | a host-owned listening socket (stable port per plugin and name) |
//! | `lan:advertise:mdns:<type>`   | announce this plugin's own listeners under one service type |
//! | `lan:udp:<target>:<port>`     | `udp.socket.send-to` `<target>:<port>` and its answers (`runewatt:udp@0.1.0`) |
//! | `lan:udp-broadcast:<port>`    | `udp.socket.broadcast` to `<port>` on the local segment (`runewatt:udp@0.1.0`) |
//! | `lan:udp-multicast:<group>:<port>` | `udp.socket.multicast` to an IPv4 group (a literal) at `<port>`, TTL 1 (`runewatt:udp@0.1.0`) |
//! | `lan:udp-bind:<port>`         | `udp.open-on` the fixed local `<port>`, 1024 or above, not 1900 or 5353 (`runewatt:udp@0.1.0`) |
//!
//! `<target>` is `{config.<key>}` (the host or list of hosts the user typed into
//! that config field), `{discovered}` (addresses this plugin's own discovery calls
//! returned) or a CIDR (`192.168.1.0/24`). `<port>` is a number, an explicit
//! non-privileged range (`1024-65535`, for device-negotiated transfers), `{config.<key>}`
//! or `{discovered}`: only the port a discovery answer advertised for that same
//! address, so it requires a `{discovered}` target.
//! `{endpoint.<key>.<default>}` takes the port from the same configured `host[:port]`
//! entry (or the explicit default); it requires a `{config.<key>}` target.
//!
//! `lan:tls:repin:<target>` changes no call: when a `trust-on-first-use` connection to a
//! matching host presents a certificate other than the pinned one, the host replaces the pin
//! and lets the connection go ahead instead of refusing it. It never touches `public-roots`,
//! `ca-pem` or `cert-sha256` trust, and the LAN address rules apply as before. Hosts older
//! than it reject the manifest, as they do any capability they don't know.
//!
//! The UDP grants belong to the separate `runewatt:udp@0.1.0` extension
//! (wit/udp/v0.1.0), `lan:discover:hosts` to `runewatt:scan@0.1.0` (wit/scan/v0.1.0); the
//! others to `runewatt:lan@0.1.0`. [`LanCapability::extension`] says which.

use serde_json::Value;
use std::fmt;
use std::net::IpAddr;

/// The extension id a manifest lists in `extensions` to use these capabilities.
pub const EXTENSION: &str = "runewatt:lan@0.1.0";
/// WIT package name, as it appears in component import names (`runewatt:lan/tcp@0.1.0`).
pub const WIT_PACKAGE: &str = "runewatt:lan";
/// The extension a manifest lists to use `lan:udp*` capabilities (wit/udp/v0.1.0).
pub const UDP_EXTENSION: &str = "runewatt:udp@0.1.0";
/// Its WIT package name (`runewatt:udp/udp@0.1.0`).
pub const UDP_WIT_PACKAGE: &str = "runewatt:udp";
/// Additive fixed-group multicast receivers; requires the base UDP grants as well.
pub const UDP_DISCOVERY_EXTENSION: &str = "runewatt:udp@0.2.0";
pub const UDP_DISCOVERY_WIT_INTERFACE: &str = "runewatt:udp/discovery@0.2.0";
pub const UDP_IPV6_EXTENSION: &str = "runewatt:udp@0.3.0";
pub const UDP_IPV6_WIT_INTERFACE: &str = "runewatt:udp/ipv6@0.3.0";
/// The extension a manifest lists to use `lan:discover:hosts` (wit/scan/v0.1.0).
pub const SCAN_EXTENSION: &str = "runewatt:scan@0.1.0";
/// Its WIT package name (`runewatt:scan/matches@0.1.0`).
pub const SCAN_WIT_PACKAGE: &str = "runewatt:scan";

/// Parse an IPv6 authority without resolving names or discarding its numeric zone.
/// Bare IPv6 (including `%scope`) uses `default`; an explicit port needs brackets.
pub fn udp6_endpoint(raw: &str, default: u16) -> Option<std::net::SocketAddrV6> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().any(|c| c.is_whitespace() || c.is_control() || "/\\?#@".contains(c)) {
        return None;
    }
    let (host, port) = if let Some(rest) = raw.strip_prefix('[') {
        let (host, suffix) = rest.split_once(']')?;
        let port = if suffix.is_empty() { default } else { suffix.strip_prefix(':')?.parse().ok()? };
        (host, port)
    } else {
        (raw, default)
    };
    if port == 0 {
        return None;
    }
    let (address, scope) = match host.split_once('%') {
        Some((ip, zone)) => {
            if zone.is_empty() || !zone.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let zone: u32 = zone.parse().ok()?;
            if zone == 0 {
                return None;
            }
            (ip, zone)
        }
        None => (host, 0),
    };
    let address: std::net::Ipv6Addr = address.parse().ok()?;
    if address.to_ipv4_mapped().is_some() || address.is_unicast_link_local() != (scope != 0) {
        return None;
    }
    Some(std::net::SocketAddrV6::new(address, port, 0, scope))
}

impl LanCapability {
    /// Exact scoped UDP authorization. Link-local CIDRs cannot authorize arbitrary zones.
    pub fn matches_udp6(
        &self,
        address: std::net::SocketAddrV6,
        config: &Value,
        discovered: &[String],
        discovered_ports: &[(String, u16)],
    ) -> bool {
        if udp6_endpoint(&address.to_string(), address.port()) != Some(address) {
            return false;
        }
        let Self::Udp(target, port) = self else { return false };
        let same = |raw: &str| {
            udp6_endpoint(raw, address.port())
                .is_some_and(|a| a.ip() == address.ip() && a.scope_id() == address.scope_id())
        };
        let configured: Vec<&str> = match target {
            LanTarget::Config(k) => config_strings(config, k),
            _ => vec![],
        };
        let target_ok = match target {
            LanTarget::Config(_) => configured.iter().any(|v| same(v)),
            LanTarget::Discovered => discovered.iter().any(|v| same(v)),
            LanTarget::Cidr(net, bits) => {
                !address.ip().is_unicast_link_local() && in_cidr(IpAddr::V6(*address.ip()), *net, *bits)
            }
        };
        target_ok
            && match port {
                LanPort::Fixed(p) => address.port() == *p,
                LanPort::Range(a, b) => (*a..=*b).contains(&address.port()),
                LanPort::Config(k) => config.get(k).and_then(Value::as_u64) == Some(address.port() as u64),
                LanPort::Endpoint(_, default) => configured.iter().any(|v| udp6_endpoint(v, *default) == Some(address)),
                LanPort::Discovered => discovered_ports.iter().any(|(v, p)| *p == address.port() && same(v)),
            }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LanCapability {
    Http(LanTarget),
    Tcp(LanTarget, LanPort),
    DiscoverMdns(String),
    DiscoverSsdp(String),
    /// The hosts the server's own network scan matched to this plugin's manifest
    /// `discovery` patterns (`runewatt:scan@0.1.0`). Takes no argument.
    DiscoverHosts,
    /// A trust-on-first-use pin for a matching host is replaced when the device presents a
    /// new certificate, instead of the connection being refused.
    TlsRepin(LanTarget),
    /// Always a `LanTarget::Config`: the MAC the user typed.
    Wol(LanTarget),
    Listen(String),
    AdvertiseMdns(String),
    Udp(LanTarget, LanPort),
    UdpBroadcast(u16),
    /// Always an IPv4 multicast group; never port 5353 (mDNS is the host's).
    UdpMulticast(std::net::Ipv4Addr, u16),
    /// A fixed local port, 1024 or above.
    UdpBind(u16),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LanTarget {
    Config(String),
    Discovered,
    Cidr(IpAddr, u8),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LanPort {
    Fixed(u16),
    /// Explicit non-privileged port range for device-negotiated transfers.
    Range(u16, u16),
    Config(String),
    /// Port in a configured host[:port] address, with an explicit default.
    Endpoint(String, u16),
    Discovered,
}

/// The setting a `{config.<key>}` placeholder names: `key`, or `key.field` for a field of
/// each entry in a list of objects (`{config.bmcs.address}`).
fn config_key(s: &str) -> Option<&str> {
    let k = s.strip_prefix("{config.")?.strip_suffix('}')?;
    let name = |k: &str| !k.is_empty() && k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let ok = match k.split_once('.') {
        Some((list, field)) => name(list) && name(field),
        None => name(k),
    };
    ok.then_some(k)
}

/// The text a `{config.<key>}` placeholder stands for: the setting's value, or each value of
/// a list; for `key.field`, that field of each entry in a list of objects.
pub fn config_strings<'a>(config: &'a Value, key: &str) -> Vec<&'a str> {
    let (key, field) = match key.split_once('.') {
        Some((k, f)) => (k, Some(f)),
        None => (key, None),
    };
    let one = |v: &'a Value| match field {
        Some(f) => v.get(f).and_then(Value::as_str),
        None => v.as_str(),
    };
    match config.get(key) {
        Some(Value::Array(a)) => a.iter().filter_map(one).collect(),
        Some(v @ Value::String(_)) if field.is_none() => v.as_str().into_iter().collect(),
        _ => vec![],
    }
}

/// mDNS service types: `_name._tcp.local.` / `_name._udp.local.`.
pub fn valid_service_type(t: &str) -> bool {
    let Some(rest) = t.strip_prefix('_') else { return false };
    let Some(name) = rest.strip_suffix("._tcp.local.").or_else(|| rest.strip_suffix("._udp.local.")) else {
        return false;
    };
    (1..=15).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Listener names: short, lowercase.
pub fn valid_listener_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 32
        && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

pub(crate) fn valid_ssdp_target(st: &str) -> bool {
    !st.is_empty() && st.len() <= 255 && st.bytes().all(|b| b.is_ascii_graphic())
}

impl LanTarget {
    fn parse(s: &str) -> Result<Self, String> {
        if let Some(k) = config_key(s) {
            return Ok(LanTarget::Config(k.into()));
        }
        if s == "{discovered}" {
            return Ok(LanTarget::Discovered);
        }
        let (ip, bits) = s
            .split_once('/')
            .ok_or_else(|| format!("LAN target {s:?} must be {{config.<key>}}, {{discovered}} or a CIDR"))?;
        let ip: IpAddr = ip.parse().map_err(|_| format!("bad CIDR address in {s:?}"))?;
        let bits: u8 = bits.parse().map_err(|_| format!("bad CIDR prefix in {s:?}"))?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        if bits > max {
            return Err(format!("CIDR prefix /{bits} too long in {s:?}"));
        }
        Ok(LanTarget::Cidr(ip, bits))
    }

    /// Does `host` (as the plugin passed it, or the IP it resolved to) match this target?
    /// `config` is the plugin's config object; `discovered` the hosts and addresses its
    /// discovery calls returned.
    pub fn matches(&self, host: &str, config: &Value, discovered: &[String]) -> bool {
        match self {
            // A config field may hold one host or a list of hosts, each maybe with a `:port`
            // or written as a URL (`ipp://host:631/printers/office`): only the host counts.
            // `key.field` reads that field of each entry in a list of objects.
            LanTarget::Config(k) => config_strings(config, k).iter().any(|v| config_host(v).eq_ignore_ascii_case(host)),
            LanTarget::Discovered => discovered.iter().any(|d| d.eq_ignore_ascii_case(host)),
            LanTarget::Cidr(net, bits) => host.parse::<IpAddr>().is_ok_and(|ip| in_cidr(ip, *net, *bits)),
        }
    }

    /// CIDRs wider than a /24 (IPv4) or /64 (IPv6) let a plugin sweep a large network.
    fn is_wide(&self) -> bool {
        match self {
            LanTarget::Cidr(IpAddr::V4(_), b) => *b < 24,
            LanTarget::Cidr(IpAddr::V6(_), b) => *b < 64,
            _ => false,
        }
    }
}

impl LanPort {
    fn parse(s: &str) -> Result<Self, String> {
        if let Some(value) = s.strip_prefix("{endpoint.").and_then(|s| s.strip_suffix('}')) {
            let (key, default) = value.rsplit_once('.').ok_or("endpoint port needs a field and default port")?;
            let binding = format!("{{config.{key}}}");
            if config_key(&binding).is_none() {
                return Err("invalid endpoint config field".into());
            }
            let default = default.parse::<u16>().ok().filter(|p| *p != 0).ok_or("invalid endpoint default port")?;
            return Ok(Self::Endpoint(key.into(), default));
        }
        if let Some(k) = config_key(s) {
            return Ok(LanPort::Config(k.into()));
        }
        if s == "{discovered}" {
            return Ok(LanPort::Discovered);
        }
        if let Some((lo, hi)) = s.split_once('-') {
            let (lo, hi) = (lo.parse::<u16>(), hi.parse::<u16>());
            return match (lo, hi) {
                (Ok(lo), Ok(hi)) if lo >= 1024 && lo < hi => Ok(LanPort::Range(lo, hi)),
                _ => Err(format!("bad non-privileged port range {s:?}")),
            };
        }
        match s.parse::<u16>() {
            Ok(p) if p != 0 => Ok(LanPort::Fixed(p)),
            _ => Err(format!("bad port {s:?}")),
        }
    }

    /// `discovered_ports`: (host or address, port) pairs this plugin's discovery returned.
    pub fn matches(&self, port: u16, host: &str, config: &Value, discovered_ports: &[(String, u16)]) -> bool {
        match self {
            LanPort::Fixed(p) => *p == port,
            LanPort::Range(lo, hi) => (*lo..=*hi).contains(&port),
            LanPort::Config(k) => config.get(k).and_then(Value::as_u64) == Some(port as u64),
            LanPort::Endpoint(k, default) => {
                let matches = |v: &str| {
                    endpoint(v, *default)
                        .is_some_and(|(h, p)| h.eq_ignore_ascii_case(host.trim_matches(['[', ']'])) && p == port)
                };
                config_strings(config, k).into_iter().any(matches)
            }
            LanPort::Discovered => discovered_ports.iter().any(|(h, p)| *p == port && h.eq_ignore_ascii_case(host)),
        }
    }
}

impl LanCapability {
    /// Parse the part after `lan:`.
    pub fn parse(rest: &str) -> Result<Self, String> {
        let (kind, arg) = rest.split_once(':').ok_or_else(|| format!("malformed capability \"lan:{rest}\""))?;
        Ok(match kind {
            "http" => LanCapability::Http(LanTarget::parse(arg)?),
            "tcp" | "udp" => {
                let (t, p) = arg.rsplit_once(':').ok_or_else(|| format!("lan:{kind} needs <target>:<port>"))?;
                let (t, p) = (LanTarget::parse(t)?, LanPort::parse(p)?);
                if p == LanPort::Discovered && t != LanTarget::Discovered {
                    return Err("a {discovered} port needs a {discovered} target".into());
                }
                if let LanPort::Endpoint(key, _) = &p
                    && t != LanTarget::Config(key.clone())
                {
                    return Err("an endpoint port needs the same configured target field".into());
                }
                if kind == "tcp" { LanCapability::Tcp(t, p) } else { LanCapability::Udp(t, p) }
            }
            "udp-broadcast" => match LanPort::parse(arg) {
                Ok(LanPort::Fixed(p)) => LanCapability::UdpBroadcast(p),
                _ => return Err("lan:udp-broadcast needs a port number".into()),
            },
            "udp-multicast" => {
                let (g, p) = arg.rsplit_once(':').ok_or("lan:udp-multicast needs <group>:<port>")?;
                let group = match g.parse::<std::net::Ipv4Addr>() {
                    Ok(g) if g.is_multicast() => g,
                    _ => {
                        return Err(format!(
                            "lan:udp-multicast needs an IPv4 multicast group (224.0.0.0/4), not \"{g}\""
                        ));
                    }
                };
                match LanPort::parse(p) {
                    Ok(LanPort::Fixed(5353)) => {
                        return Err(
                            "lan:udp-multicast can't use port 5353: mDNS is the host's (lan:discover:mdns)".into()
                        );
                    }
                    Ok(LanPort::Fixed(p)) => LanCapability::UdpMulticast(group, p),
                    _ => return Err("lan:udp-multicast needs a port number".into()),
                }
            }
            "udp-bind" => match LanPort::parse(arg) {
                Ok(LanPort::Fixed(1900 | 5353)) => {
                    return Err("lan:udp-bind can't use 1900 or 5353: SSDP and mDNS are the host's".into());
                }
                Ok(LanPort::Fixed(p)) if p >= 1024 => LanCapability::UdpBind(p),
                _ => return Err("lan:udp-bind needs a port number of 1024 or above".into()),
            },
            "discover" if arg == "hosts" => LanCapability::DiscoverHosts,
            "discover" => match arg.split_once(':') {
                Some(("mdns", t)) if valid_service_type(t) => LanCapability::DiscoverMdns(t.into()),
                Some(("ssdp", st)) if valid_ssdp_target(st) => LanCapability::DiscoverSsdp(st.into()),
                _ => {
                    return Err(format!(
                        "bad discovery capability \"lan:{rest}\" (lan:discover:mdns:_name._tcp.local., lan:discover:ssdp:<st> or lan:discover:hosts)"
                    ));
                }
            },
            "tls" => match arg.strip_prefix("repin:") {
                Some(t) => LanCapability::TlsRepin(LanTarget::parse(t)?),
                None => return Err(format!("bad capability \"lan:{rest}\" (lan:tls:repin:<target>)")),
            },
            "wol" => match LanTarget::parse(arg)? {
                t @ LanTarget::Config(_) => LanCapability::Wol(t),
                _ => return Err("lan:wol only accepts {config.<key>} (a MAC the user typed)".into()),
            },
            "listen" if valid_listener_name(arg) => LanCapability::Listen(arg.into()),
            "listen" => return Err("lan:listen needs a short lowercase name".into()),
            "advertise" => match arg.strip_prefix("mdns:") {
                Some(t) if valid_service_type(t) => LanCapability::AdvertiseMdns(t.into()),
                _ => return Err(format!("bad capability \"lan:{rest}\" (lan:advertise:mdns:_name._tcp.local.)")),
            },
            _ => return Err(format!("unknown capability \"lan:{rest}\"")),
        })
    }

    /// The capability kind without its argument, e.g. `lan:tcp`.
    pub fn kind(&self) -> &'static str {
        match self {
            LanCapability::Http(_) => "lan:http",
            LanCapability::Tcp(..) => "lan:tcp",
            LanCapability::DiscoverMdns(_) => "lan:discover:mdns",
            LanCapability::DiscoverSsdp(_) => "lan:discover:ssdp",
            LanCapability::DiscoverHosts => "lan:discover:hosts",
            LanCapability::TlsRepin(_) => "lan:tls:repin",
            LanCapability::Wol(_) => "lan:wol",
            LanCapability::Listen(_) => "lan:listen",
            LanCapability::AdvertiseMdns(_) => "lan:advertise:mdns",
            LanCapability::Udp(..) => "lan:udp",
            LanCapability::UdpBroadcast(_) => "lan:udp-broadcast",
            LanCapability::UdpMulticast(..) => "lan:udp-multicast",
            LanCapability::UdpBind(_) => "lan:udp-bind",
        }
    }

    /// The extension a manifest must declare to use this capability.
    pub fn extension(&self) -> &'static str {
        match self {
            LanCapability::Udp(..)
            | LanCapability::UdpBroadcast(_)
            | LanCapability::UdpMulticast(..)
            | LanCapability::UdpBind(_) => UDP_EXTENSION,
            LanCapability::DiscoverHosts => SCAN_EXTENSION,
            _ => EXTENSION,
        }
    }

    /// The argument after the kind, e.g. `{config.host}:20554`; empty for `lan:discover:hosts`.
    pub fn scope(&self) -> String {
        let s = self.to_string();
        s.get(self.kind().len() + 1..).unwrap_or_default().to_string()
    }

    pub fn describe(&self) -> String {
        match self {
            LanCapability::Http(t) => format!("Make HTTP(S) requests to {} on your local network", t.describe()),
            LanCapability::Tcp(t, p) => format!("Open network connections to {} on {}", t.describe(), p.describe()),
            LanCapability::DiscoverMdns(t) => format!("Find `{t}` devices on your local network"),
            LanCapability::DiscoverSsdp(st) => format!("Find `{st}` devices on your local network"),
            LanCapability::DiscoverHosts => {
                "See the devices on your local network that Runewatt's own scan matched to this plugin".into()
            }
            LanCapability::TlsRepin(t) => format!(
                "Accept a new self-signed certificate from {} when the device replaces its own, instead of \
                 refusing to connect; another machine on your local network could then pose as that device",
                t.describe()
            ),
            LanCapability::Wol(LanTarget::Config(k)) => {
                format!("Wake devices by the MAC addresses you enter in `{k}` (Wake-on-LAN)")
            }
            LanCapability::Wol(t) => format!("Wake the device whose MAC address is {}", t.describe()),
            LanCapability::Listen(n) => format!("Accept connections from devices on your local network (`{n}`)"),
            LanCapability::AdvertiseMdns(t) => format!("Announce itself on your local network as `{t}`"),
            LanCapability::Udp(t, p) => format!("Send UDP messages to {} on {}", t.describe(), p.describe()),
            LanCapability::UdpBroadcast(p) => {
                format!("Send UDP messages to every device on your local network on port {p}, to find devices")
            }
            LanCapability::UdpMulticast(g, p) => {
                format!("Send UDP messages to the {g} group on your local network on port {p}, to find devices")
            }
            LanCapability::UdpBind(p) => format!("Receive UDP messages from devices it talks to on port {p}"),
        }
    }

    pub fn risk(&self) -> crate::capability::Risk {
        use crate::capability::Risk;
        match self {
            LanCapability::Http(t)
            | LanCapability::Tcp(t, _)
            | LanCapability::Udp(t, _)
            | LanCapability::TlsRepin(t)
                if t.is_wide() =>
            {
                Risk::High
            }
            LanCapability::Http(_) | LanCapability::Tcp(..) | LanCapability::Udp(..) => Risk::Review,
            // A machine that takes over a device's address is accepted in its place: what
            // trust-on-first-use otherwise refuses.
            LanCapability::TlsRepin(_) => Risk::Review,
            LanCapability::Listen(_) | LanCapability::AdvertiseMdns(_) => Risk::Review,
            LanCapability::DiscoverMdns(_)
            | LanCapability::DiscoverSsdp(_)
            | LanCapability::DiscoverHosts
            | LanCapability::Wol(_)
            | LanCapability::UdpBroadcast(_)
            | LanCapability::UdpMulticast(..)
            | LanCapability::UdpBind(_) => Risk::Low,
        }
    }
}

impl LanTarget {
    fn describe(&self) -> String {
        match self {
            LanTarget::Config(k) => format!("the address you enter in `{k}`"),
            LanTarget::Discovered => "devices it discovers".into(),
            LanTarget::Cidr(ip, b) => format!("any device in {ip}/{b}"),
        }
    }
}

impl LanPort {
    fn describe(&self) -> String {
        match self {
            LanPort::Fixed(p) => format!("port {p}"),
            LanPort::Range(lo, hi) => format!("ports {lo}–{hi} (device-negotiated transfers)"),
            LanPort::Config(k) => format!("the port you enter in `{k}`"),
            LanPort::Endpoint(k, default) => format!("the port in `{k}` (default {default})"),
            LanPort::Discovered => "the port the device advertises".into(),
        }
    }
}

impl fmt::Display for LanTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LanTarget::Config(k) => write!(f, "{{config.{k}}}"),
            LanTarget::Discovered => write!(f, "{{discovered}}"),
            LanTarget::Cidr(ip, b) => write!(f, "{ip}/{b}"),
        }
    }
}

impl fmt::Display for LanPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LanPort::Fixed(p) => write!(f, "{p}"),
            LanPort::Range(lo, hi) => write!(f, "{lo}-{hi}"),
            LanPort::Config(k) => write!(f, "{{config.{k}}}"),
            LanPort::Endpoint(k, default) => write!(f, "{{endpoint.{k}.{default}}}"),
            LanPort::Discovered => write!(f, "{{discovered}}"),
        }
    }
}

impl fmt::Display for LanCapability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LanCapability::Http(t) => write!(f, "lan:http:{t}"),
            LanCapability::Tcp(t, p) => write!(f, "lan:tcp:{t}:{p}"),
            LanCapability::DiscoverMdns(t) => write!(f, "lan:discover:mdns:{t}"),
            LanCapability::DiscoverSsdp(st) => write!(f, "lan:discover:ssdp:{st}"),
            LanCapability::DiscoverHosts => write!(f, "lan:discover:hosts"),
            LanCapability::TlsRepin(t) => write!(f, "lan:tls:repin:{t}"),
            LanCapability::Wol(t) => write!(f, "lan:wol:{t}"),
            LanCapability::Listen(n) => write!(f, "lan:listen:{n}"),
            LanCapability::AdvertiseMdns(t) => write!(f, "lan:advertise:mdns:{t}"),
            LanCapability::Udp(t, p) => write!(f, "lan:udp:{t}:{p}"),
            LanCapability::UdpBroadcast(p) => write!(f, "lan:udp-broadcast:{p}"),
            LanCapability::UdpMulticast(g, p) => write!(f, "lan:udp-multicast:{g}:{p}"),
            LanCapability::UdpBind(p) => write!(f, "lan:udp-bind:{p}"),
        }
    }
}

/// A single host[:port] authority; paths, credentials and schemes are not endpoints.
fn endpoint(raw: &str, default: u16) -> Option<(String, u16)> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().any(|c| c.is_whitespace() || c.is_control() || "/\\?#@".contains(c)) {
        return None;
    }
    if let Ok(ip) = raw.parse::<std::net::Ipv6Addr>() {
        return Some((ip.to_string(), default));
    }
    if raw.ends_with(':') {
        return None;
    }
    let u = url::Url::parse(&format!("tcp://{raw}")).ok()?;
    let host = u.host_str()?.trim_matches(['[', ']']).to_owned();
    let port = u.port().unwrap_or(default);
    (port != 0).then_some((host, port))
}

/// `"192.168.1.5:8080"` -> `"192.168.1.5"` (IPv6 literals are left alone).
/// The host in a config value: `host`, `host:port`, `[v6]:port` or `scheme://user@host:port/path`.
pub fn config_host(v: &str) -> &str {
    let v = v.trim();
    let v = v.split_once("://").map_or(v, |(_, rest)| rest);
    let v = v.split(['/', '?', '#']).next().unwrap_or("");
    let v = v.rsplit('@').next().unwrap_or("");
    match v.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => strip_port(v),
    }
}

pub fn strip_port(v: &str) -> &str {
    match v.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => h,
        _ => v,
    }
}

pub fn in_cidr(ip: IpAddr, net: IpAddr, bits: u8) -> bool {
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let m = if bits == 0 { 0 } else { u32::MAX << (32 - bits as u32) };
            u32::from(a) & m == u32::from(b) & m
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let m = if bits == 0 { 0 } else { u128::MAX << (128 - bits as u32) };
            u128::from(a) & m == u128::from(b) & m
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scoped_ipv6_udp_grants_preserve_zone_and_endpoint_port() {
        let destination = udp6_endpoint("[fe80::abcd%12]:5540", 1).unwrap();
        let c = LanCapability::parse("udp:{config.devices}:{endpoint.devices.5540}").unwrap();
        let cfg = json!({"devices":["[FE80:0:0:0:0:0:0:ABCD%012]:5540","[fd00::5]:5555"]});
        assert!(c.matches_udp6(destination, &cfg, &[], &[]));
        for raw in ["[fe80::abcd%13]:5540", "[fe80::abcd%12]:5541", "[fd00::5]:5540"] {
            assert!(!c.matches_udp6(udp6_endpoint(raw, 1).unwrap(), &cfg, &[], &[]), "{raw}");
        }
        assert!(c.matches_udp6(udp6_endpoint("[fd00::5]:5555", 1).unwrap(), &cfg, &[], &[]));
        for raw in [
            "fe80::1",
            "fe80::1%0",
            "fe80::1%eth0",
            "fe80::1%4294967296",
            "fd00::1%2",
            "::ffff:192.168.1.1",
            "[fe80::1%1]:0",
            "[fe80::1%1]:5540/path",
            "udp://[fe80::1%1]:5540",
        ] {
            assert!(udp6_endpoint(raw, 5540).is_none(), "{raw}");
        }
        let fixed = LanCapability::parse("udp:{config.target}:5540").unwrap();
        assert!(!fixed.matches_udp6(destination, &json!({"target":"fe80::abcd"}), &[], &[]));
        assert!(!LanCapability::parse("udp:fe80::/64:5540").unwrap().matches_udp6(destination, &json!({}), &[], &[]));
        assert!(LanCapability::parse("udp:fd00::/64:5540").unwrap().matches_udp6(
            udp6_endpoint("fd00::1", 5540).unwrap(),
            &json!({}),
            &[],
            &[]
        ));
        let discovered = LanCapability::parse("udp:{discovered}:{discovered}").unwrap();
        assert!(!discovered.matches_udp6(
            destination,
            &json!({}),
            &["fe80::abcd".into()],
            &[("fe80::abcd".into(), 5540)]
        ));
        assert!(discovered.matches_udp6(
            destination,
            &json!({}),
            &["fe80::abcd%12".into()],
            &[("fe80::abcd%12".into(), 5540)]
        ));
        assert!(!discovered.matches_udp6(
            destination,
            &json!({}),
            &["fe80::abcd%12".into()],
            &[("fe80::abcd%13".into(), 5540)]
        ));
    }

    fn p(s: &str) -> Result<LanCapability, String> {
        LanCapability::parse(s.strip_prefix("lan:").unwrap())
    }

    #[test]
    fn endpoint_ports_remain_bound_to_the_same_configured_address() {
        let cap = "lan:tcp:{config.host}:{endpoint.host.443}";
        assert_eq!(p(cap).unwrap().to_string(), cap);
        let port = LanPort::Endpoint("host".into(), 443);
        for (input, host, want) in [
            ("bridge.local", "bridge.local", 443),
            ("192.168.1.30:8443", "192.168.1.30", 8443),
            ("[fd00::1]:8443", "fd00::1", 8443),
            ("fd00::1", "fd00::1", 443),
        ] {
            let config = json!({"host":input});
            assert!(port.matches(want, host, &config, &[]));
            assert!(!port.matches(22, host, &config, &[]));
            assert!(!port.matches(want, "192.168.1.99", &config, &[]));
        }
        let config = json!({"host":["a.local:8443","b.local:443"]});
        assert!(port.matches(8443, "a.local", &config, &[]));
        assert!(!port.matches(443, "a.local", &config, &[]));
        assert!(!port.matches(8443, "b.local", &config, &[]));
        for input in [
            "",
            "host:",
            "host:0",
            "host:65536",
            "host/path",
            "user@host",
            "https://host",
            "host\r\nHeader:x",
            "host?x",
            "host\\other",
        ] {
            assert!(!port.matches(443, "host", &json!({"host":input}), &[]), "{input}");
        }
        for cap in [
            "lan:tcp:{config.other}:{endpoint.host.443}",
            "lan:tcp:{discovered}:{endpoint.host.443}",
            "lan:tcp:192.168.1.0/24:{endpoint.host.443}",
            "lan:tcp:{config.host}:{endpoint.host.0}",
            "lan:tcp:{config.host}:{endpoint.host.65536}",
        ] {
            assert!(p(cap).is_err());
        }
    }

    #[test]
    fn grammar_roundtrip() {
        for s in [
            "lan:http:{config.host}",
            "lan:http:{discovered}",
            "lan:http:192.168.1.0/24",
            "lan:tcp:{config.host}:20554",
            "lan:tcp:{config.host}:{config.port}",
            "lan:tcp:{discovered}:{discovered}",
            "lan:discover:mdns:_hue._tcp.local.",
            "lan:discover:ssdp:urn:schemas-upnp-org:device:ZonePlayer:1",
            "lan:discover:hosts",
            "lan:tls:repin:{discovered}",
            "lan:tls:repin:{config.hosts}",
            "lan:tls:repin:192.168.1.0/24",
            "lan:wol:{config.mac}",
            "lan:listen:hap",
            "lan:advertise:mdns:_hap._tcp.local.",
            "lan:udp:{config.host}:38899",
            "lan:udp:{discovered}:{discovered}",
            "lan:udp:192.168.1.0/24:56700",
            "lan:udp-broadcast:38899",
            "lan:udp-multicast:239.255.255.250:4001",
            "lan:udp-bind:4002",
        ] {
            assert_eq!(p(s).unwrap().to_string(), s);
        }
        assert_eq!(p("lan:udp-bind:4002").unwrap().extension(), UDP_EXTENSION);
        assert_eq!(p("lan:udp-multicast:239.255.255.250:4001").unwrap().extension(), UDP_EXTENSION);
        assert_eq!(p("lan:udp-broadcast:38899").unwrap(), LanCapability::UdpBroadcast(38899));
        assert_eq!(p("lan:udp:{discovered}:38899").unwrap().extension(), UDP_EXTENSION);
        assert_eq!(p("lan:tcp:{discovered}:80").unwrap().extension(), EXTENSION);
        assert_eq!(p("lan:discover:hosts").unwrap(), LanCapability::DiscoverHosts);
        assert_eq!(p("lan:discover:hosts").unwrap().extension(), SCAN_EXTENSION);
        assert_eq!(p("lan:discover:hosts").unwrap().kind(), "lan:discover:hosts");
        assert_eq!(p("lan:discover:hosts").unwrap().scope(), "");
        let repin = p("lan:tls:repin:{config.hosts}").unwrap();
        assert_eq!(repin, LanCapability::TlsRepin(LanTarget::Config("hosts".into())));
        assert_eq!(repin.extension(), EXTENSION);
        assert_eq!(repin.kind(), "lan:tls:repin");
        assert_eq!(repin.scope(), "{config.hosts}");
        assert_eq!(
            p("lan:tcp:{config.host}:20554").unwrap(),
            LanCapability::Tcp(LanTarget::Config("host".into()), LanPort::Fixed(20554))
        );
        assert_eq!(p("lan:tcp:{config.host}:20554").unwrap().scope(), "{config.host}:20554");
    }

    #[test]
    fn grammar_rejects() {
        for s in [
            "lan:tcp:{config.host}:{discovered}",
            "lan:tcp:{config.host}:notaport",
            "lan:tcp:{config.host}:0",
            "lan:tcp:{config.host}",
            "lan:http:example.com",
            "lan:http:10.0.0.0/33",
            "lan:http:{config.}",
            "lan:listen:Bad Name",
            "lan:advertise:mdns:hap",
            "lan:advertise:_hap._tcp.local.",
            "lan:discover:mdns:hue",
            "lan:discover:ssdp:",
            "lan:discover:hosts:extra",
            "lan:discover:host",
            "lan:tls:repin",
            "lan:tls:repin:",
            "lan:tls:repin:example.com",
            "lan:tls:repin:{config.}",
            "lan:tls:pin:{discovered}",
            "lan:tls:{discovered}",
            "lan:wol:{discovered}",
            "lan:wol:192.168.1.0/24",
            "lan:udp:{config.host}",
            "lan:udp:{config.host}:{discovered}",
            "lan:udp-broadcast:{config.port}",
            "lan:udp-broadcast:0",
            "lan:udp-broadcast:",
            "lan:udp-multicast:192.168.1.5:4001",
            "lan:udp-multicast:{config.group}:4001",
            "lan:udp-multicast:ff02::1:4001",
            "lan:udp-multicast:224.0.0.251:5353",
            "lan:udp-multicast:239.255.255.250",
            "lan:udp-bind:80",
            "lan:udp-bind:{config.port}",
            "lan:udp-bind:0",
            "lan:udp-bind:5353",
            "lan:udp-bind:1900",
            "lan:udpx:{config.host}:1",
        ] {
            assert!(p(s).is_err(), "{s} should be rejected");
        }
    }

    #[test]
    fn matching() {
        let cfg = json!({"host": "192.168.1.5:8080", "hosts": ["10.0.0.2", "tv.local"], "port": 1883});
        assert!(LanTarget::Config("host".into()).matches("192.168.1.5", &cfg, &[]));
        assert!(LanTarget::Config("hosts".into()).matches("TV.local", &cfg, &[]));
        assert!(!LanTarget::Config("hosts".into()).matches("10.0.0.3", &cfg, &[]));
        assert!(!LanTarget::Config("missing".into()).matches("10.0.0.2", &cfg, &[]));
        assert!(LanTarget::Discovered.matches("10.0.0.9", &cfg, &["10.0.0.9".into()]));
        let urls = json!({"hosts": ["ipp://print-server:631/printers/office", " 10.0.0.7 ", "[fd00::5]:631/ipp"]});
        let hosts = LanTarget::Config("hosts".into());
        assert!(hosts.matches("print-server", &urls, &[]));
        assert!(hosts.matches("10.0.0.7", &urls, &[]));
        assert!(hosts.matches("fd00::5", &urls, &[]));
        assert!(!hosts.matches("ipp", &urls, &[]));
        assert!(!hosts.matches("printers", &urls, &[]));
        // A field of each entry in a list of objects; the other fields never grant anything.
        let list = json!({"bmcs": [{"address": "10.0.0.20:8443", "username": "nas.local"}, {"address": "bmc.local"}]});
        let bmcs = LanTarget::parse("{config.bmcs.address}").unwrap();
        assert_eq!(bmcs, LanTarget::Config("bmcs.address".into()));
        assert!(bmcs.matches("10.0.0.20", &list, &[]));
        assert!(bmcs.matches("BMC.local", &list, &[]));
        assert!(!bmcs.matches("nas.local", &list, &[]));
        assert!(!LanTarget::Config("bmcs".into()).matches("bmc.local", &list, &[]));
        assert!(!bmcs.matches("10.0.0.20", &json!({"bmcs": "10.0.0.20"}), &[]));
        for bad in ["{config.a.b.c}", "{config..b}", "{config.a.}"] {
            assert!(LanTarget::parse(bad).is_err(), "{bad}");
        }
        let cidr = LanTarget::parse("192.168.1.0/24").unwrap();
        assert!(cidr.matches("192.168.1.200", &cfg, &[]));
        assert!(!cidr.matches("192.168.2.1", &cfg, &[]));
        assert!(!cidr.matches("printer.local", &cfg, &[]));
        assert!(LanPort::Config("port".into()).matches(1883, "x", &cfg, &[]));
        assert!(LanPort::Discovered.matches(51826, "10.0.0.9", &cfg, &[("10.0.0.9".into(), 51826)]));
        assert!(!LanPort::Discovered.matches(22, "10.0.0.9", &cfg, &[("10.0.0.9".into(), 51826)]));
    }

    #[test]
    fn risk() {
        use crate::capability::Risk;
        assert_eq!(p("lan:http:10.0.0.0/8").unwrap().risk(), Risk::High);
        assert_eq!(p("lan:http:192.168.1.0/24").unwrap().risk(), Risk::Review);
        assert_eq!(p("lan:tcp:{config.host}:20554").unwrap().risk(), Risk::Review);
        assert_eq!(p("lan:discover:mdns:_hue._tcp.local.").unwrap().risk(), Risk::Low);
        assert_eq!(p("lan:discover:hosts").unwrap().risk(), Risk::Low);
        assert_eq!(p("lan:tls:repin:{discovered}").unwrap().risk(), Risk::Review);
        assert_eq!(p("lan:tls:repin:{config.hosts}").unwrap().risk(), Risk::Review);
        assert_eq!(p("lan:tls:repin:10.0.0.0/8").unwrap().risk(), Risk::High);
        assert_eq!(p("lan:udp:10.0.0.0/8:1").unwrap().risk(), Risk::High);
        assert_eq!(p("lan:udp:{discovered}:38899").unwrap().risk(), Risk::Review);
        assert_eq!(p("lan:udp-broadcast:38899").unwrap().risk(), Risk::Low);
    }
    #[test]
    fn negotiated_transfer_range_is_explicit_and_excludes_privileged_ports() {
        let cap = LanCapability::parse("tcp:{config.host}:1024-65535").unwrap();
        assert_eq!(cap.to_string(), "lan:tcp:{config.host}:1024-65535");
        let LanCapability::Tcp(target, port) = cap else {
            panic!("expected TCP");
        };
        let cfg = serde_json::json!({"host":"192.168.1.5"});
        assert!(port.matches(54321, "192.168.1.5", &cfg, &[]));
        assert!(!port.matches(22, "192.168.1.5", &cfg, &[]));
        assert_eq!(target, LanTarget::Config("host".into()));
        for invalid in ["1-65535", "1024-65536", "9000-8000", "1024-1024"] {
            assert!(LanCapability::parse(&format!("tcp:{{config.host}}:{invalid}")).is_err());
        }
    }
}
