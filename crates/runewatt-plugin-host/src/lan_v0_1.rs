//! Bindings for the `runewatt:lan@0.1.0` extension (`wit/lan/v0.1.0`, world `imports`).
//!
//! The extension is self-contained (its own `types`), so these bindings are linked once and
//! serve every core contract version: a 0.1 or 0.2 plugin that declares the extension gets
//! the same functions. Whether a component may import them is decided at load (manifest
//! `extensions`) and per call (capabilities).

use crate::bridge as b;
use crate::runtime::PluginState;
use wasmtime::component::Resource;

/// Guest handle for a `runewatt:lan/tcp.connection` (a session connection id).
pub struct LanConn(pub(crate) u32);
/// Guest handle for a `runewatt:lan/listener.server` (a session listener id).
pub struct LanServer(pub(crate) u32);

wasmtime::component::bindgen!({
    path: ["../../wit/lan/v0.1.0"],
    world: "runewatt:lan/imports",
    imports: { default: async },
    with: {
        "runewatt:lan/tcp.connection": LanConn,
        "runewatt:lan/listener.server": LanServer,
    },
});

pub(crate) use self::Imports as World;
use self::runewatt::lan as l;

impl From<b::BridgeError> for l::types::Error {
    fn from(e: b::BridgeError) -> Self {
        use l::types::Error as E;
        match e {
            b::BridgeError::Denied(m) => E::Denied(m),
            b::BridgeError::NotFound(m) => E::NotFound(m),
            b::BridgeError::Invalid(m) => E::Invalid(m),
            b::BridgeError::Conflict(m) => E::Conflict(m),
            b::BridgeError::LimitExceeded(m) => E::LimitExceeded(m),
            b::BridgeError::Unavailable(m) => E::Unavailable(m),
            b::BridgeError::Timeout(m) => E::Timeout(m),
            b::BridgeError::Unsupported(m) => E::Unsupported(m),
            b::BridgeError::Internal(m) => E::Internal(m),
        }
    }
}

impl l::types::Host for PluginState {}

pub(crate) fn tls_from(o: l::tls::TlsOptions) -> runewatt_lan::TlsOptions {
    runewatt_lan::TlsOptions {
        trust: match o.trust {
            l::tls::Trust::PublicRoots => runewatt_lan::Trust::PublicRoots,
            l::tls::Trust::CaPem(p) => runewatt_lan::Trust::CaPem(p),
            l::tls::Trust::CertSha256(f) => runewatt_lan::Trust::CertSha256(f),
            l::tls::Trust::TrustOnFirstUse => runewatt_lan::Trust::TrustOnFirstUse,
        },
        server_name: o.server_name,
        verify_hostname: o.verify_hostname,
        client_identity: o.client_identity,
    }
}

fn table_err(e: wasmtime::component::ResourceTableError) -> l::types::Error {
    l::types::Error::Internal(format!("resource table: {e}"))
}

impl l::tls::Host for PluginState {}

impl l::keystore::Host for PluginState {
    async fn generate(
        &mut self,
        name: String,
        algorithm: l::keystore::KeyAlgorithm,
    ) -> Result<String, l::types::Error> {
        let alg = match algorithm {
            l::keystore::KeyAlgorithm::EcdsaP256 => runewatt_lan::KeyAlgorithm::EcdsaP256,
            l::keystore::KeyAlgorithm::Rsa2048 => runewatt_lan::KeyAlgorithm::Rsa2048,
            l::keystore::KeyAlgorithm::Ed25519 => runewatt_lan::KeyAlgorithm::Ed25519,
        };
        Ok(self.lan(move |s| s.key_generate(&name, alg)).await?)
    }
    async fn import_shared(&mut self, name: String, cert_pem: String, key_pem: String) -> Result<(), l::types::Error> {
        Ok(self.lan(move |s| s.key_import_shared(&name, cert_pem, key_pem)).await?)
    }
    async fn public_key(&mut self, name: String) -> Result<Vec<u8>, l::types::Error> {
        Ok(self.lan(move |s| s.key_public_key(&name)).await?)
    }
    async fn sign(&mut self, name: String, message: Vec<u8>) -> Result<Vec<u8>, l::types::Error> {
        Ok(self.lan(move |s| s.key_sign(&name, &message)).await?)
    }
    async fn certificate_request(&mut self, name: String, common_name: String) -> Result<String, l::types::Error> {
        Ok(self.lan(move |s| s.key_certificate_request(&name, &common_name)).await?)
    }
    async fn set_certificate(&mut self, name: String, cert_pem: String) -> Result<(), l::types::Error> {
        Ok(self.lan(move |s| s.key_set_certificate(&name, cert_pem)).await?)
    }
    async fn certificate(&mut self, name: String) -> Result<Option<String>, l::types::Error> {
        Ok(self.lan(move |s| Ok(s.key_certificate(&name))).await?)
    }
    async fn delete(&mut self, name: String) -> Result<(), l::types::Error> {
        Ok(self
            .lan(move |s| {
                s.key_delete(&name);
                Ok(())
            })
            .await?)
    }
}

impl l::wake::Host for PluginState {
    async fn send_magic_packet(&mut self, mac: String) -> Result<(), l::types::Error> {
        Ok(self.lan(move |s| s.send_magic_packet(&mac)).await?)
    }
}

impl l::http_local::Host for PluginState {
    async fn fetch(
        &mut self,
        r: l::types::HttpRequest,
        options: l::http_local::FetchOptions,
    ) -> Result<l::types::HttpResponse, l::types::Error> {
        let req = runewatt_lan::HttpRequest {
            method: r.method,
            url: r.url,
            headers: r.headers,
            body: r.body,
            timeout_ms: r.timeout_ms,
        };
        let tls = tls_from(options.tls);
        let resp = self.lan(move |s| s.http_fetch(&req, &tls)).await?;
        Ok(l::types::HttpResponse { status: resp.status, headers: resp.headers, body: resp.body })
    }
}

impl l::tcp::Host for PluginState {}

impl l::tcp::HostConnection for PluginState {
    async fn connect(
        &mut self,
        host: String,
        port: u16,
        options: l::tcp::ConnectOptions,
    ) -> Result<Resource<LanConn>, l::types::Error> {
        let tls = options.tls.map(tls_from);
        let timeout = options.connect_timeout_ms;
        let h = self.lan(move |s| s.tcp_connect(&host, port, tls.as_ref(), timeout)).await?;
        self.table.push(LanConn(h)).map_err(table_err)
    }
    async fn write(&mut self, c: Resource<LanConn>, data: Vec<u8>) -> Result<(), l::types::Error> {
        let h = self.table.get(&c).map_err(table_err)?.0;
        Ok(self.lan(move |s| s.tcp_write(h, &data)).await?)
    }
    async fn read(&mut self, c: Resource<LanConn>, max: u32, timeout_ms: u32) -> Result<Vec<u8>, l::types::Error> {
        let h = self.table.get(&c).map_err(table_err)?.0;
        Ok(self.lan(move |s| s.tcp_read(h, max, timeout_ms)).await?)
    }
    async fn read_until(
        &mut self,
        c: Resource<LanConn>,
        delimiter: Vec<u8>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Vec<u8>, l::types::Error> {
        let h = self.table.get(&c).map_err(table_err)?.0;
        Ok(self.lan(move |s| s.tcp_read_until(h, &delimiter, max, timeout_ms)).await?)
    }
    async fn drop(&mut self, c: Resource<LanConn>) -> wasmtime::Result<()> {
        let h = self.table.delete(c)?.0;
        let _ = self
            .lan(move |s| {
                s.tcp_close(h);
                Ok(())
            })
            .await;
        Ok(())
    }
}

impl l::listener::Host for PluginState {}

impl l::listener::HostServer for PluginState {
    async fn open(&mut self, name: String) -> Result<Resource<LanServer>, l::types::Error> {
        let h = self.lan(move |s| s.listen_open(&name)).await?;
        self.table.push(LanServer(h)).map_err(table_err)
    }
    async fn port(&mut self, l: Resource<LanServer>) -> u16 {
        let Ok(h) = self.table.get(&l).map(|l| l.0) else { return 0 };
        self.lan(move |s| Ok(s.listen_port(h))).await.unwrap_or(0)
    }
    async fn accept(
        &mut self,
        l: Resource<LanServer>,
        timeout_ms: u32,
    ) -> Result<Option<l::listener::Inbound>, l::types::Error> {
        let h = self.table.get(&l).map_err(table_err)?.0;
        let Some(got) = self.lan(move |s| s.listen_accept(h, timeout_ms)).await? else { return Ok(None) };
        let connection = self.table.push(LanConn(got.conn)).map_err(table_err)?;
        Ok(Some(l::listener::Inbound { connection, peer: got.peer }))
    }
    async fn drop(&mut self, l: Resource<LanServer>) -> wasmtime::Result<()> {
        let h = self.table.delete(l)?.0;
        let _ = self
            .lan(move |s| {
                s.listen_close(h);
                Ok(())
            })
            .await;
        Ok(())
    }
}

impl l::advertise::Host for PluginState {
    async fn publish_mdns(
        &mut self,
        service_type: String,
        instance_name: String,
        port: u16,
        txt: Vec<(String, String)>,
    ) -> Result<(), l::types::Error> {
        Ok(self.lan(move |s| s.publish_mdns(&service_type, &instance_name, port, txt)).await?)
    }
    async fn withdraw_mdns(&mut self, service_type: String, instance_name: String) -> Result<(), l::types::Error> {
        Ok(self.lan(move |s| s.withdraw_mdns(&service_type, &instance_name)).await?)
    }
}

impl l::discovery::Host for PluginState {
    async fn browse_mdns(
        &mut self,
        service_type: String,
        timeout_ms: u32,
    ) -> Result<Vec<l::discovery::MdnsService>, l::types::Error> {
        let found = self.lan(move |s| s.browse_mdns(&service_type, timeout_ms)).await?;
        Ok(found
            .into_iter()
            .map(|m| l::discovery::MdnsService {
                instance_name: m.instance_name,
                service_type: m.service_type,
                hostname: m.hostname,
                addresses: m.addresses,
                port: m.port,
                txt: m.txt,
            })
            .collect())
    }
    async fn search_ssdp(
        &mut self,
        search_target: String,
        timeout_ms: u32,
    ) -> Result<Vec<l::discovery::SsdpResponse>, l::types::Error> {
        let found = self.lan(move |s| s.search_ssdp(&search_target, timeout_ms)).await?;
        Ok(found
            .into_iter()
            .map(|r| l::discovery::SsdpResponse {
                address: r.address,
                location: r.location,
                search_target: r.search_target,
                usn: r.usn,
                server: r.server,
                headers: r.headers,
            })
            .collect())
    }
}
