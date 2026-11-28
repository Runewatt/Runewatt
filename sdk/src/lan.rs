//! `runewatt:lan@0.1.0` helpers: TCP connections and discovery.

use crate::Result;
use crate::bindings::runewatt::lan::{advertise, discovery, keystore as ks, listener, tcp, wake};
use std::time::Duration;

pub use crate::bindings::runewatt::lan::discovery::{MdnsService, SsdpResponse};
pub use crate::bindings::runewatt::lan::keystore::KeyAlgorithm;
pub use crate::bindings::runewatt::lan::tls::{TlsOptions, Trust};

/// TLS options builder: `tls(Trust::TrustOnFirstUse).no_hostname().identity("leap")`.
pub fn tls(trust: Trust) -> TlsOptions {
    TlsOptions { trust, server_name: None, verify_hostname: true, client_identity: None }
}

pub trait TlsExt {
    fn no_hostname(self) -> Self;
    fn identity(self, keystore_name: &str) -> Self;
}

impl TlsExt for TlsOptions {
    fn no_hostname(mut self) -> Self {
        self.verify_hostname = false;
        self
    }
    fn identity(mut self, keystore_name: &str) -> Self {
        self.client_identity = Some(keystore_name.to_string());
        self
    }
}

/// Host-held keys. Private keys never enter the plugin.
pub mod keystore {
    use super::*;
    pub fn generate(name: &str, alg: KeyAlgorithm) -> Result<String> {
        Ok(ks::generate(name, alg)?)
    }
    pub fn import_shared(name: &str, cert_pem: &str, key_pem: &str) -> Result<()> {
        Ok(ks::import_shared(name, cert_pem, key_pem)?)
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

/// Needs `lan:wol:{config.<key>}`.
pub fn wake_on_lan(mac: &str) -> Result<()> {
    Ok(wake::send_magic_packet(mac)?)
}

/// A TCP (optionally TLS) connection to a LAN device. Closed on drop.
pub struct TcpConn(tcp::Connection);

impl TcpConn {
    /// Needs `lan:tcp:<target>:<port>`.
    pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Self> {
        let opts = tcp::ConnectOptions { tls: None, connect_timeout_ms: timeout.as_millis() as u32 };
        Ok(Self(tcp::Connection::connect(host, port, &opts)?))
    }
    pub fn connect_tls(host: &str, port: u16, tls: TlsOptions, timeout: Duration) -> Result<Self> {
        let opts = tcp::ConnectOptions { tls: Some(tls), connect_timeout_ms: timeout.as_millis() as u32 };
        Ok(Self(tcp::Connection::connect(host, port, &opts)?))
    }
    pub fn write(&self, data: &[u8]) -> Result<()> {
        Ok(self.0.write(data)?)
    }
    /// Up to `max` bytes; empty Vec means the timeout passed with nothing to read.
    pub fn read(&self, max: u32, timeout: Duration) -> Result<Vec<u8>> {
        Ok(self.0.read(max, timeout.as_millis() as u32)?)
    }
    /// Read exactly `n` bytes or fail.
    pub fn read_exact(&self, n: usize, timeout: Duration) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let chunk = self.read((n - out.len()) as u32, timeout)?;
            if chunk.is_empty() {
                crate::bail!("timed out after {} of {n} bytes", out.len());
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
    pub fn read_until(&self, delimiter: &[u8], max: u32, timeout: Duration) -> Result<Vec<u8>> {
        Ok(self.0.read_until(delimiter, max, timeout.as_millis() as u32)?)
    }
}

/// Event the host delivers to `on_event` when a listener or an accepted
/// connection has something waiting.
pub const READY_EVENT: &str = "runewatt.lan_ready";

/// A host-owned listening socket (`lan:listen:<name>`). The host picks a port
/// that stays the same for this plugin and name, and only hands over
/// connections from LAN clients. Closed on drop.
pub struct Server(listener::Server);

impl Server {
    pub fn open(name: &str) -> Result<Self> {
        Ok(Self(listener::Server::open(name)?))
    }
    pub fn port(&self) -> u16 {
        self.0.port()
    }
    /// Next accepted connection and the client's address, if one arrived within `timeout`.
    pub fn accept(&self, timeout: Duration) -> Result<Option<(TcpConn, String)>> {
        Ok(self.0.accept(timeout.as_millis() as u32)?.map(|i| (TcpConn(i.connection), i.peer)))
    }
}

/// Announce one of this plugin's listeners (`lan:advertise:mdns:<service_type>`).
/// The host fills in the hostname and its own LAN address. Calling it again updates the TXT record.
pub fn advertise_mdns(service_type: &str, instance: &str, port: u16, txt: &[(&str, String)]) -> Result<()> {
    let txt: Vec<(String, String)> = txt.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    Ok(advertise::publish_mdns(service_type, instance, port, &txt)?)
}

pub fn withdraw_mdns(service_type: &str, instance: &str) -> Result<()> {
    Ok(advertise::withdraw_mdns(service_type, instance)?)
}

/// Needs `lan:discover:mdns:<service_type>`.
pub fn browse_mdns(service_type: &str, timeout: Duration) -> Result<Vec<MdnsService>> {
    Ok(discovery::browse_mdns(service_type, timeout.as_millis() as u32)?)
}

/// Needs `lan:discover:ssdp:<search_target>`.
pub fn search_ssdp(search_target: &str, timeout: Duration) -> Result<Vec<SsdpResponse>> {
    Ok(discovery::search_ssdp(search_target, timeout.as_millis() as u32)?)
}
