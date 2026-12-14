//! Hosts the server's own network scan matched to this plugin's manifest `discovery`
//! patterns. Declare `runewatt:scan@0.1.0` in the manifest's `extensions` and request
//! `lan:discover:hosts`.
//!
//! Some devices never answer mDNS or SSDP, but the server still finds them by name or
//! maker. Their addresses join `{discovered}` exactly like a discovery answer, so a plugin
//! can treat them as one more set of candidates and check each the way it checks the rest.

/// A host the server's scan matched to this plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedHost {
    /// IPv4 or IPv6 address, as text.
    pub address: String,
    /// Name the device announced (mDNS instance or friendly name).
    pub name: Option<String>,
    /// DNS, mDNS or NetBIOS host name.
    pub hostname: Option<String>,
    /// Hardware maker from the MAC address.
    pub maker: Option<String>,
    /// Model the device reported.
    pub model: Option<String>,
    /// What matched: `"host"` (a `discovery.host` pattern) or `"mdns"` (an mDNS service).
    pub via: String,
}

/// Hosts from the server's latest scan that match this plugin's own manifest patterns.
/// Reads what the server already knows: cheap, sends nothing, spends no discovery budget.
/// Empty until the server's first scan finishes.
pub fn matched_hosts() -> crate::Result<Vec<MatchedHost>> {
    let hosts = crate::bindings::runewatt::scan::matches::hosts().map_err(crate::Error::msg)?;
    Ok(hosts
        .into_iter()
        .map(|h| MatchedHost {
            address: h.address,
            name: h.name,
            hostname: h.hostname,
            maker: h.maker,
            model: h.model,
            via: h.via,
        })
        .collect())
}
