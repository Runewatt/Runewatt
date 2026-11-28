//! LAN access (`runewatt:lan@0.2.0-draft`): the same calls, grants and safety rules as the
//! stable SDK's `lan`, but everything that waits on the network is `async`. While one task
//! waits on a device, the plugin's other tasks and incoming calls keep running.
//!
//! Using anything here makes the component import `runewatt:lan`, so the manifest must list
//! `"extensions": ["runewatt:lan@0.1.0"]` (the extension's grammar and rules are 0.1's).
//!
//! There is no `READY_EVENT`: a server task awaits [`Server::accept`] instead.

use crate::Result;
use crate::bindings::runewatt::lan0_1_0::{advertise, keystore as ks, wake};
use crate::bindings::runewatt::lan0_2_0_draft::{discovery, http_local, listener, tcp};
use std::time::Duration;

pub use crate::bindings::runewatt::lan0_1_0::discovery::{MdnsService, SsdpResponse};
pub use crate::bindings::runewatt::lan0_1_0::keystore::KeyAlgorithm;
pub use crate::bindings::runewatt::lan0_1_0::tls::{TlsOptions, Trust};
pub use crate::bindings::runewatt::lan0_1_0::types::{HttpRequest, HttpResponse};

fn ms(d: Duration) -> u32 {
    d.as_millis().min(u32::MAX as u128) as u32
}

/// TLS options: `tls(Trust::TrustOnFirstUse)`, then adjust the fields.
pub fn tls(trust: Trust) -> TlsOptions {
    TlsOptions { trust, server_name: None, verify_hostname: true, client_identity: None }
}

/// HTTP to a LAN device (`lan:http:<target>`). `tls` applies to https:// URLs.
pub async fn fetch(request: HttpRequest, tls_options: TlsOptions) -> Result<HttpResponse> {
    let options = crate::bindings::runewatt::lan0_1_0::http_local::FetchOptions { tls: tls_options };
    Ok(http_local::fetch(request, options).await?)
}

/// `GET` a LAN URL with public-root TLS.
pub async fn get(url: &str) -> Result<HttpResponse> {
    let req = HttpRequest { method: "GET".into(), url: url.into(), headers: vec![], body: None, timeout_ms: None };
    fetch(req, tls(Trust::PublicRoots)).await
}

/// A TCP (optionally TLS) connection to a LAN device. Closed on drop.
pub struct TcpConn(tcp::Connection);

impl TcpConn {
    /// Needs `lan:tcp:<target>:<port>`.
    pub async fn connect(host: &str, port: u16, timeout: Duration) -> Result<Self> {
        let opts =
            crate::bindings::runewatt::lan0_1_0::tcp::ConnectOptions { tls: None, connect_timeout_ms: ms(timeout) };
        Ok(Self(tcp::Connection::connect(host.into(), port, opts).await?))
    }

    pub async fn connect_tls(host: &str, port: u16, tls_options: TlsOptions, timeout: Duration) -> Result<Self> {
        let opts = crate::bindings::runewatt::lan0_1_0::tcp::ConnectOptions {
            tls: Some(tls_options),
            connect_timeout_ms: ms(timeout),
        };
        Ok(Self(tcp::Connection::connect(host.into(), port, opts).await?))
    }

    pub async fn write(&self, data: &[u8]) -> Result<()> {
        Ok(self.0.write(data.to_vec()).await?)
    }

    /// Up to `max` bytes as soon as any arrive; empty means `timeout` passed with nothing.
    pub async fn read(&self, max: u32, timeout: Duration) -> Result<Vec<u8>> {
        Ok(self.0.read(max, ms(timeout)).await?)
    }

    /// Bytes up to and including `delimiter`. `Timeout` if it doesn't arrive in time
    /// (what did arrive is kept for the next read).
    pub async fn read_until(&self, delimiter: &[u8], max: u32, timeout: Duration) -> Result<Vec<u8>> {
        Ok(self.0.read_until(delimiter.to_vec(), max, ms(timeout)).await?)
    }

    /// One line (`\n`-terminated), without the line ending.
    pub async fn read_line(&self, max: u32, timeout: Duration) -> Result<String> {
        let mut bytes = self.read_until(b"\n", max, timeout).await?;
        while matches!(bytes.last(), Some(b'\n' | b'\r')) {
            bytes.pop();
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// A host-owned listening socket (`lan:listen:<name>`) on a port that stays the same for
/// this plugin and name. Only LAN clients get through. Closed on drop.
pub struct Server(listener::Server);

impl Server {
    pub fn open(name: &str) -> Result<Self> {
        Ok(Self(listener::Server::open(name)?))
    }

    pub fn port(&self) -> u16 {
        self.0.port()
    }

    /// The next connection and the client's address, if one arrives within `timeout`.
    pub async fn accept(&self, timeout: Duration) -> Result<Option<(TcpConn, String)>> {
        Ok(self.0.accept(ms(timeout)).await?.map(|i| (TcpConn(i.connection), i.peer)))
    }
}

/// Needs `lan:discover:mdns:<service_type>`.
pub async fn browse_mdns(service_type: &str, timeout: Duration) -> Result<Vec<MdnsService>> {
    Ok(discovery::browse_mdns(service_type.into(), ms(timeout)).await?)
}

/// Needs `lan:discover:ssdp:<search_target>`.
pub async fn search_ssdp(search_target: &str, timeout: Duration) -> Result<Vec<SsdpResponse>> {
    Ok(discovery::search_ssdp(search_target.into(), ms(timeout)).await?)
}

/// Announce one of this plugin's listeners (`lan:advertise:mdns:<service_type>`).
pub fn advertise_mdns(service_type: &str, instance: &str, port: u16, txt: &[(&str, String)]) -> Result<()> {
    let txt: Vec<(String, String)> = txt.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    Ok(advertise::publish_mdns(service_type, instance, port, &txt)?)
}

pub fn withdraw_mdns(service_type: &str, instance: &str) -> Result<()> {
    Ok(advertise::withdraw_mdns(service_type, instance)?)
}

/// Needs `lan:wol:{config.<key>}`.
pub fn wake_on_lan(mac: &str) -> Result<()> {
    Ok(wake::send_magic_packet(mac)?)
}

/// Host-held keys. Private keys never enter the plugin.
pub mod keystore {
    use super::*;
    pub fn generate(name: &str, alg: KeyAlgorithm) -> Result<String> {
        Ok(ks::generate(name, alg)?)
    }
    pub fn public_key(name: &str) -> Result<Vec<u8>> {
        Ok(ks::public_key(name)?)
    }
    pub fn sign(name: &str, message: &[u8]) -> Result<Vec<u8>> {
        Ok(ks::sign(name, message)?)
    }
    pub fn certificate_request(name: &str, common_name: &str) -> Result<String> {
        Ok(ks::certificate_request(name, common_name)?)
    }
    pub fn set_certificate(name: &str, cert_pem: &str) -> Result<()> {
        Ok(ks::set_certificate(name, cert_pem)?)
    }
    pub fn certificate(name: &str) -> Result<Option<String>> {
        Ok(ks::certificate(name)?)
    }
    pub fn delete(name: &str) -> Result<()> {
        Ok(ks::delete(name)?)
    }
}
