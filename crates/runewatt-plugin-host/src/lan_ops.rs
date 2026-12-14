//! A plugin's LAN-family calls (`runewatt:lan`, `runewatt:udp`, `runewatt:ble`,
//! `runewatt:serial`) as data: one [`LanOp`] per [`LanSession`] operation and a [`LanReply`] per
//! result shape. Both are plain owned values with serde derives (no wasmtime types, references
//! or closures), so a call can cross a process boundary (docs/process-isolation.md).
//!
//! The host impls build an op, send it through the store's link (a `HostCall::Lan`) to
//! [`crate::runtime::Shared::lan_op`] (which runs [`apply`] on the plugin's session) and unpack
//! the reply with the `into_*` accessors.
//! Session handles (connections, listeners, sockets, peripherals, ports) travel as the
//! session's `u32` ids; the guest's resource table stays with the store.

use crate::bridge::{BridgeError, BridgeResult};
use runewatt_lan::runewatt_ble::{Advertisement, GattService, Notification};
use runewatt_lan::runewatt_serial::{PortInfo, Settings};
use runewatt_lan::{
    Datagram, HttpRequest, HttpResponse, InboundConn, KeyAlgorithm, LanResult, LanSession, MdnsService,
    ScopedMdnsService, SsdpResponse, TlsOptions, Udp6Datagram, Udp6Endpoint,
};
use serde::{Deserialize, Serialize};

/// One operation on a plugin's [`LanSession`], with owned arguments. The variants map one to
/// one onto the session's methods of the same name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LanOp {
    // keystore
    KeyGenerate {
        name: String,
        algorithm: KeyAlgorithm,
    },
    KeyImportShared {
        name: String,
        cert_pem: String,
        key_pem: String,
    },
    KeyPublicKey {
        name: String,
    },
    KeySign {
        name: String,
        message: Vec<u8>,
    },
    KeyCertificateRequest {
        name: String,
        common_name: String,
    },
    KeySetCertificate {
        name: String,
        cert_pem: String,
    },
    KeyCertificate {
        name: String,
    },
    KeyDelete {
        name: String,
    },
    // wake
    SendMagicPacket {
        mac: String,
    },
    // http-local
    HttpFetch {
        request: HttpRequest,
        tls: TlsOptions,
    },
    // tcp
    TcpConnect {
        host: String,
        port: u16,
        tls: Option<TlsOptions>,
        connect_timeout_ms: u32,
    },
    TcpWrite {
        conn: u32,
        data: Vec<u8>,
    },
    TcpRead {
        conn: u32,
        max: u32,
        timeout_ms: u32,
    },
    TcpReadUntil {
        conn: u32,
        delimiter: Vec<u8>,
        max: u32,
        timeout_ms: u32,
    },
    /// One bounded wait of a draft `read-until` (`None` until the delimiter arrives).
    TcpReadUntilStep {
        conn: u32,
        delimiter: Vec<u8>,
        max: u32,
        slice_ms: u32,
    },
    TcpClose {
        conn: u32,
    },
    // listener
    ListenOpen {
        name: String,
    },
    ListenPort {
        server: u32,
    },
    ListenAccept {
        server: u32,
        timeout_ms: u32,
    },
    ListenClose {
        server: u32,
    },
    // advertise
    PublishMdns {
        service_type: String,
        instance_name: String,
        port: u16,
        txt: Vec<(String, String)>,
    },
    WithdrawMdns {
        service_type: String,
        instance_name: String,
    },
    // discovery
    BrowseMdns {
        service_type: String,
        timeout_ms: u32,
    },
    SearchSsdp {
        search_target: String,
        timeout_ms: u32,
    },
    // udp
    UdpOpen,
    UdpOpenOn {
        port: u16,
    },
    UdpLocalPort {
        socket: u32,
    },
    UdpSendTo {
        socket: u32,
        host: String,
        port: u16,
        data: Vec<u8>,
    },
    UdpBroadcast {
        socket: u32,
        port: u16,
        data: Vec<u8>,
    },
    UdpMulticast {
        socket: u32,
        group: String,
        port: u16,
        data: Vec<u8>,
    },
    UdpReceive {
        socket: u32,
        max: u32,
        timeout_ms: u32,
    },
    UdpClose {
        socket: u32,
    },
    // ble
    BleAdvertisements {
        max: u32,
        timeout_ms: u32,
    },
    BleConnect {
        address: String,
        timeout_ms: u32,
    },
    BleAddress {
        peripheral: u32,
    },
    BleConnected {
        peripheral: u32,
    },
    BleServices {
        peripheral: u32,
    },
    BleRead {
        peripheral: u32,
        service: String,
        characteristic: String,
    },
    BleWrite {
        peripheral: u32,
        service: String,
        characteristic: String,
        data: Vec<u8>,
        with_response: bool,
    },
    BleSubscribe {
        peripheral: u32,
        service: String,
        characteristic: String,
    },
    BleNotification {
        peripheral: u32,
        timeout_ms: u32,
    },
    BleClose {
        peripheral: u32,
    },
    // serial
    SerialListPorts,
    SerialOpen {
        device: String,
        settings: Settings,
    },
    SerialPath {
        port: u32,
    },
    SerialWrite {
        port: u32,
        data: Vec<u8>,
    },
    SerialRead {
        port: u32,
        max: u32,
        timeout_ms: u32,
    },
    SerialSetSignals {
        port: u32,
        dtr: bool,
        rts: bool,
    },
    SerialClearInput {
        port: u32,
    },
    SerialClose {
        port: u32,
    },
    // Additive UDP v0.2 operations: append to preserve existing IPC discriminants.
    UdpOpenMulticast {
        group: String,
        port: u16,
    },
    UdpLocalAddress,
    // Additive UDP v0.3: never reorder old postcard discriminants.
    Udp6Open {
        port: u16,
    },
    Udp6LocalPort {
        socket: u32,
    },
    Udp6SendTo {
        socket: u32,
        destination: Udp6Endpoint,
        data: Vec<u8>,
    },
    Udp6Receive {
        socket: u32,
        max: u32,
        timeout_ms: u32,
    },
    Udp6Close {
        socket: u32,
    },
    /// Not a socket operation: runs on the ordinary LAN path like `BrowseMdns`.
    BrowseMdnsIpv6 {
        service_type: String,
        timeout_ms: u32,
    },
}
impl LanOp {
    pub(crate) fn is_udp6(&self) -> bool {
        matches!(
            self,
            Self::Udp6Open { .. }
                | Self::Udp6LocalPort { .. }
                | Self::Udp6SendTo { .. }
                | Self::Udp6Receive { .. }
                | Self::Udp6Close { .. }
        )
    }
    pub(crate) fn udp6_socket(&self) -> Option<u32> {
        match self {
            Self::Udp6LocalPort { socket }
            | Self::Udp6SendTo { socket, .. }
            | Self::Udp6Receive { socket, .. }
            | Self::Udp6Close { socket } => Some(*socket),
            _ => None,
        }
    }
}

/// What a [`LanOp`] returned, by shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LanReply {
    Unit,
    /// A new session handle (connection, listener, socket, peripheral or port).
    Handle(u32),
    Port(u16),
    Bool(bool),
    Text(String),
    MaybeText(Option<String>),
    Bytes(Vec<u8>),
    MaybeBytes(Option<Vec<u8>>),
    Http(HttpResponse),
    Inbound(Option<InboundConn>),
    Mdns(Vec<MdnsService>),
    Ssdp(Vec<SsdpResponse>),
    Datagram(Option<Datagram>),
    Advertisements(Vec<Advertisement>),
    Services(Vec<GattService>),
    Notification(Option<Notification>),
    Ports(Vec<PortInfo>),
    Udp6Datagram(Option<Udp6Datagram>),
    Mdns6(Vec<ScopedMdnsService>),
    /// `runewatt:scan`: hosts the server's own scan matched to the plugin. Answers
    /// [`HostCall::ScanMatches`](crate::host_call::HostCall), never a [`LanOp`]: the matches
    /// come from the server, so a plugin worker can't name them.
    ScanMatches(Vec<runewatt_lan::ScanMatch>),
}

/// Run one op on the session.
pub fn apply(s: &mut LanSession, op: LanOp) -> LanResult<LanReply> {
    use LanOp as O;
    use LanReply as R;
    Ok(match op {
        O::KeyGenerate { name, algorithm } => R::Text(s.key_generate(&name, algorithm)?),
        O::KeyImportShared { name, cert_pem, key_pem } => {
            s.key_import_shared(&name, cert_pem, key_pem)?;
            R::Unit
        }
        O::KeyPublicKey { name } => R::Bytes(s.key_public_key(&name)?),
        O::KeySign { name, message } => R::Bytes(s.key_sign(&name, &message)?),
        O::KeyCertificateRequest { name, common_name } => R::Text(s.key_certificate_request(&name, &common_name)?),
        O::KeySetCertificate { name, cert_pem } => {
            s.key_set_certificate(&name, cert_pem)?;
            R::Unit
        }
        O::KeyCertificate { name } => R::MaybeText(s.key_certificate(&name)),
        O::KeyDelete { name } => {
            s.key_delete(&name);
            R::Unit
        }
        O::SendMagicPacket { mac } => {
            s.send_magic_packet(&mac)?;
            R::Unit
        }
        O::HttpFetch { request, tls } => R::Http(s.http_fetch(&request, &tls)?),
        O::TcpConnect { host, port, tls, connect_timeout_ms } => {
            R::Handle(s.tcp_connect(&host, port, tls.as_ref(), connect_timeout_ms)?)
        }
        O::TcpWrite { conn, data } => {
            s.tcp_write(conn, &data)?;
            R::Unit
        }
        O::TcpRead { conn, max, timeout_ms } => R::Bytes(s.tcp_read(conn, max, timeout_ms)?),
        O::TcpReadUntil { conn, delimiter, max, timeout_ms } => {
            R::Bytes(s.tcp_read_until(conn, &delimiter, max, timeout_ms)?)
        }
        O::TcpReadUntilStep { conn, delimiter, max, slice_ms } => {
            R::MaybeBytes(s.tcp_read_until_step(conn, &delimiter, max, slice_ms)?)
        }
        O::TcpClose { conn } => {
            s.tcp_close(conn);
            R::Unit
        }
        O::ListenOpen { name } => R::Handle(s.listen_open(&name)?),
        O::ListenPort { server } => R::Port(s.listen_port(server)),
        O::ListenAccept { server, timeout_ms } => R::Inbound(s.listen_accept(server, timeout_ms)?),
        O::ListenClose { server } => {
            s.listen_close(server);
            R::Unit
        }
        O::PublishMdns { service_type, instance_name, port, txt } => {
            s.publish_mdns(&service_type, &instance_name, port, txt)?;
            R::Unit
        }
        O::WithdrawMdns { service_type, instance_name } => {
            s.withdraw_mdns(&service_type, &instance_name)?;
            R::Unit
        }
        O::BrowseMdns { service_type, timeout_ms } => R::Mdns(s.browse_mdns(&service_type, timeout_ms)?),
        O::SearchSsdp { search_target, timeout_ms } => R::Ssdp(s.search_ssdp(&search_target, timeout_ms)?),
        O::Udp6Open { port } => R::Handle(s.udp6_open(port)?),
        O::Udp6LocalPort { socket } => R::Port(s.udp6_local_port(socket)?),
        O::Udp6SendTo { socket, destination, data } => {
            s.udp6_send_to(socket, destination, &data)?;
            R::Unit
        }
        O::Udp6Receive { socket, max, timeout_ms } => R::Udp6Datagram(s.udp6_receive(socket, max, timeout_ms)?),
        O::Udp6Close { socket } => {
            s.udp6_close(socket);
            R::Unit
        }
        O::BrowseMdnsIpv6 { service_type, timeout_ms } => R::Mdns6(s.browse_mdns_ipv6(&service_type, timeout_ms)?),
        O::UdpOpen => R::Handle(s.udp_open()?),
        O::UdpOpenOn { port } => R::Handle(s.udp_open_on(port)?),
        O::UdpOpenMulticast { group, port } => R::Handle(s.udp_open_multicast(&group, port)?),
        O::UdpLocalAddress => R::Text(s.udp_local_address()?),
        O::UdpLocalPort { socket } => R::Port(s.udp_local_port(socket)),
        O::UdpSendTo { socket, host, port, data } => {
            s.udp_send_to(socket, &host, port, &data)?;
            R::Unit
        }
        O::UdpBroadcast { socket, port, data } => {
            s.udp_broadcast(socket, port, &data)?;
            R::Unit
        }
        O::UdpMulticast { socket, group, port, data } => {
            s.udp_multicast(socket, &group, port, &data)?;
            R::Unit
        }
        O::UdpReceive { socket, max, timeout_ms } => R::Datagram(s.udp_receive(socket, max, timeout_ms)?),
        O::UdpClose { socket } => {
            s.udp_close(socket);
            R::Unit
        }
        O::BleAdvertisements { max, timeout_ms } => R::Advertisements(s.ble_advertisements(max, timeout_ms)?),
        O::BleConnect { address, timeout_ms } => R::Handle(s.ble_connect(&address, timeout_ms)?),
        O::BleAddress { peripheral } => R::Text(s.ble_address(peripheral)),
        O::BleConnected { peripheral } => R::Bool(s.ble_connected(peripheral)),
        O::BleServices { peripheral } => R::Services(s.ble_services(peripheral)?),
        O::BleRead { peripheral, service, characteristic } => {
            R::Bytes(s.ble_read(peripheral, &service, &characteristic)?)
        }
        O::BleWrite { peripheral, service, characteristic, data, with_response } => {
            s.ble_write(peripheral, &service, &characteristic, &data, with_response)?;
            R::Unit
        }
        O::BleSubscribe { peripheral, service, characteristic } => {
            s.ble_subscribe(peripheral, &service, &characteristic)?;
            R::Unit
        }
        O::BleNotification { peripheral, timeout_ms } => R::Notification(s.ble_notification(peripheral, timeout_ms)?),
        O::BleClose { peripheral } => {
            s.ble_close(peripheral);
            R::Unit
        }
        O::SerialListPorts => R::Ports(s.serial_list_ports()?),
        O::SerialOpen { device, settings } => R::Handle(s.serial_open(&device, &settings)?),
        O::SerialPath { port } => R::Text(s.serial_path(port)),
        O::SerialWrite { port, data } => {
            s.serial_write(port, &data)?;
            R::Unit
        }
        O::SerialRead { port, max, timeout_ms } => R::Bytes(s.serial_read(port, max, timeout_ms)?),
        O::SerialSetSignals { port, dtr, rts } => {
            s.serial_set_signals(port, dtr, rts)?;
            R::Unit
        }
        O::SerialClearInput { port } => {
            s.serial_clear_input(port)?;
            R::Unit
        }
        O::SerialClose { port } => {
            s.serial_close(port);
            R::Unit
        }
    })
}

/// `into_<shape>()`: the reply's value if it has that shape, else an `Internal` error (the
/// session answered an op with the wrong shape, which is a host bug).
macro_rules! accessors {
    ($($method:ident: $variant:ident => $t:ty;)*) => {
        impl LanReply {
            $(
                pub fn $method(self) -> BridgeResult<$t> {
                    match self {
                        LanReply::$variant(v) => Ok(v),
                        other => Err(other.unexpected(stringify!($variant))),
                    }
                }
            )*
        }
    };
}

accessors! {
    into_handle: Handle => u32;
    into_port: Port => u16;
    into_bool: Bool => bool;
    into_text: Text => String;
    into_maybe_text: MaybeText => Option<String>;
    into_bytes: Bytes => Vec<u8>;
    into_maybe_bytes: MaybeBytes => Option<Vec<u8>>;
    into_http: Http => HttpResponse;
    into_inbound: Inbound => Option<InboundConn>;
    into_mdns: Mdns => Vec<MdnsService>;
    into_ssdp: Ssdp => Vec<SsdpResponse>;
    into_datagram: Datagram => Option<Datagram>;
    into_advertisements: Advertisements => Vec<Advertisement>;
    into_services: Services => Vec<GattService>;
    into_notification: Notification => Option<Notification>;
    into_ports: Ports => Vec<PortInfo>;
    into_udp6_datagram: Udp6Datagram => Option<Udp6Datagram>;
    into_mdns6: Mdns6 => Vec<ScopedMdnsService>;
    into_scan_matches: ScanMatches => Vec<runewatt_lan::ScanMatch>;
}

impl LanReply {
    pub fn into_unit(self) -> BridgeResult<()> {
        match self {
            LanReply::Unit => Ok(()),
            other => Err(other.unexpected("Unit")),
        }
    }

    fn shape(&self) -> &'static str {
        match self {
            LanReply::Unit => "Unit",
            LanReply::Handle(_) => "Handle",
            LanReply::Port(_) => "Port",
            LanReply::Bool(_) => "Bool",
            LanReply::Text(_) => "Text",
            LanReply::MaybeText(_) => "MaybeText",
            LanReply::Bytes(_) => "Bytes",
            LanReply::MaybeBytes(_) => "MaybeBytes",
            LanReply::Http(_) => "Http",
            LanReply::Inbound(_) => "Inbound",
            LanReply::Mdns(_) => "Mdns",
            LanReply::Ssdp(_) => "Ssdp",
            LanReply::Datagram(_) => "Datagram",
            LanReply::Advertisements(_) => "Advertisements",
            LanReply::Services(_) => "Services",
            LanReply::Notification(_) => "Notification",
            LanReply::Ports(_) => "Ports",
            LanReply::Udp6Datagram(_) => "Udp6Datagram",
            LanReply::Mdns6(_) => "Mdns6",
            LanReply::ScanMatches(_) => "ScanMatches",
        }
    }

    fn unexpected(&self, want: &str) -> BridgeError {
        BridgeError::Internal(format!("LAN call returned {}, expected {want}", self.shape()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_lan::runewatt_ble::Characteristic;
    use runewatt_lan::runewatt_serial::{Flow, Parity};
    use runewatt_lan::{LanError, Trust};

    fn tls(trust: Trust) -> TlsOptions {
        TlsOptions {
            trust,
            server_name: Some("bridge.local".into()),
            verify_hostname: false,
            client_identity: Some("client".into()),
        }
    }

    /// One of every op. The match in `index` has no wildcard, so a new variant fails to
    /// compile here until it gets an index (and a sample, or the count check fails).
    fn every_op() -> Vec<LanOp> {
        use LanOp as O;
        let n = || "name".to_string();
        let bytes = || vec![0u8, 1, 0xff, b'\n'];
        vec![
            O::KeyGenerate { name: n(), algorithm: KeyAlgorithm::EcdsaP256 },
            O::KeyImportShared { name: n(), cert_pem: "cert".into(), key_pem: "key".into() },
            O::KeyPublicKey { name: n() },
            O::KeySign { name: n(), message: bytes() },
            O::KeyCertificateRequest { name: n(), common_name: "cn".into() },
            O::KeySetCertificate { name: n(), cert_pem: "cert".into() },
            O::KeyCertificate { name: n() },
            O::KeyDelete { name: n() },
            O::SendMagicPacket { mac: "aa:bb:cc:dd:ee:ff".into() },
            O::HttpFetch {
                request: HttpRequest {
                    method: "POST".into(),
                    url: "https://192.168.1.2/api".into(),
                    headers: vec![("content-type".into(), "application/json".into())],
                    body: Some(br#"{"on":true}"#.to_vec()),
                    timeout_ms: Some(5000),
                },
                tls: tls(Trust::CaPem("-----BEGIN CERTIFICATE-----".into())),
            },
            O::TcpConnect {
                host: "192.168.1.2".into(),
                port: 8443,
                tls: Some(tls(Trust::CertSha256("ab".repeat(32)))),
                connect_timeout_ms: 3000,
            },
            O::TcpConnect { host: "h".into(), port: 1, tls: None, connect_timeout_ms: 0 },
            O::TcpWrite { conn: 1, data: bytes() },
            O::TcpRead { conn: 1, max: 4096, timeout_ms: 100 },
            O::TcpReadUntil { conn: 1, delimiter: b"\r\n".to_vec(), max: 4096, timeout_ms: 100 },
            O::TcpReadUntilStep { conn: 1, delimiter: vec![0], max: 64, slice_ms: 25 },
            O::TcpClose { conn: u32::MAX },
            O::ListenOpen { name: "push".into() },
            O::ListenPort { server: 2 },
            O::ListenAccept { server: 2, timeout_ms: 25 },
            O::ListenClose { server: 2 },
            O::PublishMdns {
                service_type: "_hap._tcp".into(),
                instance_name: "Runewatt Bridge".into(),
                port: 51826,
                txt: vec![("c#".into(), "1".into()), ("sf".into(), String::new())],
            },
            O::WithdrawMdns { service_type: "_hap._tcp".into(), instance_name: "Runewatt Bridge".into() },
            O::BrowseMdns { service_type: "_hue._tcp".into(), timeout_ms: 2000 },
            O::SearchSsdp { search_target: "ssdp:all".into(), timeout_ms: 2000 },
            O::UdpOpen,
            O::UdpOpenMulticast { group: "239.0.1.251".into(), port: 25353 },
            O::UdpLocalAddress,
            O::UdpOpenOn { port: 4002 },
            O::UdpLocalPort { socket: 3 },
            O::UdpSendTo { socket: 3, host: "192.168.1.9".into(), port: 38899, data: bytes() },
            O::UdpBroadcast { socket: 3, port: 9, data: bytes() },
            O::UdpMulticast { socket: 3, group: "239.255.255.250".into(), port: 1900, data: Vec::new() },
            O::UdpReceive { socket: 3, max: 1500, timeout_ms: 0 },
            O::UdpClose { socket: 3 },
            O::BleAdvertisements { max: 32, timeout_ms: 1000 },
            O::BleConnect { address: "AA:BB:CC:DD:EE:FF".into(), timeout_ms: 10_000 },
            O::BleAddress { peripheral: 4 },
            O::BleConnected { peripheral: 4 },
            O::BleServices { peripheral: 4 },
            O::BleRead { peripheral: 4, service: "180f".into(), characteristic: "2a19".into() },
            O::BleWrite {
                peripheral: 4,
                service: "fff0".into(),
                characteristic: "fff1".into(),
                data: bytes(),
                with_response: true,
            },
            O::BleSubscribe { peripheral: 4, service: "fff0".into(), characteristic: "fff2".into() },
            O::BleNotification { peripheral: 4, timeout_ms: 500 },
            O::BleClose { peripheral: 4 },
            O::SerialListPorts,
            O::SerialOpen {
                device: "/dev/ttyUSB0".into(),
                settings: Settings {
                    baud: 115_200,
                    data_bits: 7,
                    parity: Parity::Even,
                    stop_bits: 2,
                    flow: Flow::RtsCts,
                },
            },
            O::SerialPath { port: 5 },
            O::SerialWrite { port: 5, data: bytes() },
            O::SerialRead { port: 5, max: 256, timeout_ms: 50 },
            O::SerialSetSignals { port: 5, dtr: true, rts: false },
            O::SerialClearInput { port: 5 },
            O::SerialClose { port: 5 },
            O::Udp6Open { port: 0 },
            O::Udp6LocalPort { socket: 6 },
            O::Udp6SendTo {
                socket: 6,
                destination: Udp6Endpoint { address: "fe80::1234".into(), port: 5540, scope_id: 12 },
                data: bytes(),
            },
            O::Udp6Receive { socket: 6, max: 2048, timeout_ms: 100 },
            O::Udp6Close { socket: 6 },
            O::BrowseMdnsIpv6 { service_type: "_matterc._udp.local.".into(), timeout_ms: 2000 },
        ]
    }

    fn index(op: &LanOp) -> usize {
        use LanOp as O;
        match op {
            O::KeyGenerate { .. } => 0,
            O::KeyImportShared { .. } => 1,
            O::KeyPublicKey { .. } => 2,
            O::KeySign { .. } => 3,
            O::KeyCertificateRequest { .. } => 4,
            O::KeySetCertificate { .. } => 5,
            O::KeyCertificate { .. } => 6,
            O::KeyDelete { .. } => 7,
            O::SendMagicPacket { .. } => 8,
            O::HttpFetch { .. } => 9,
            O::TcpConnect { .. } => 10,
            O::TcpWrite { .. } => 11,
            O::TcpRead { .. } => 12,
            O::TcpReadUntil { .. } => 13,
            O::TcpReadUntilStep { .. } => 14,
            O::TcpClose { .. } => 15,
            O::ListenOpen { .. } => 16,
            O::ListenPort { .. } => 17,
            O::ListenAccept { .. } => 18,
            O::ListenClose { .. } => 19,
            O::PublishMdns { .. } => 20,
            O::WithdrawMdns { .. } => 21,
            O::BrowseMdns { .. } => 22,
            O::SearchSsdp { .. } => 23,
            O::UdpOpen => 24,
            O::UdpOpenOn { .. } => 25,
            O::UdpLocalPort { .. } => 26,
            O::UdpSendTo { .. } => 27,
            O::UdpBroadcast { .. } => 28,
            O::UdpMulticast { .. } => 29,
            O::UdpReceive { .. } => 30,
            O::UdpClose { .. } => 31,
            O::BleAdvertisements { .. } => 32,
            O::BleConnect { .. } => 33,
            O::BleAddress { .. } => 34,
            O::BleConnected { .. } => 35,
            O::BleServices { .. } => 36,
            O::BleRead { .. } => 37,
            O::BleWrite { .. } => 38,
            O::BleSubscribe { .. } => 39,
            O::BleNotification { .. } => 40,
            O::BleClose { .. } => 41,
            O::SerialListPorts => 42,
            O::SerialOpen { .. } => 43,
            O::SerialPath { .. } => 44,
            O::SerialWrite { .. } => 45,
            O::SerialRead { .. } => 46,
            O::SerialSetSignals { .. } => 47,
            O::SerialClearInput { .. } => 48,
            O::SerialClose { .. } => 49,
            O::UdpOpenMulticast { .. } => 50,
            O::UdpLocalAddress => 51,
            O::Udp6Open { .. } => 52,
            O::Udp6LocalPort { .. } => 53,
            O::Udp6SendTo { .. } => 54,
            O::Udp6Receive { .. } => 55,
            O::Udp6Close { .. } => 56,
            O::BrowseMdnsIpv6 { .. } => 57,
        }
    }
    const OPS: usize = 58;

    fn every_reply() -> Vec<LanReply> {
        use LanReply as R;
        vec![
            R::Unit,
            R::Handle(7),
            R::Port(51826),
            R::Bool(true),
            R::Text("-----BEGIN CERTIFICATE REQUEST-----".into()),
            R::MaybeText(None),
            R::MaybeText(Some("pem".into())),
            R::Bytes(vec![0, 1, 2, 0xff]),
            R::MaybeBytes(None),
            R::MaybeBytes(Some(b"line\n".to_vec())),
            R::Http(HttpResponse {
                status: 200,
                headers: vec![("content-type".into(), "application/json".into())],
                body: br#"{"ok":true}"#.to_vec(),
            }),
            R::Inbound(None),
            R::Inbound(Some(InboundConn { conn: 9, peer: "192.168.1.20:50123".into() })),
            R::Mdns(vec![MdnsService {
                instance_name: "Hue Bridge".into(),
                service_type: "_hue._tcp".into(),
                hostname: "hue.local".into(),
                addresses: vec!["192.168.1.2".into(), "fe80::1".into()],
                port: 443,
                txt: vec![("bridgeid".into(), "001788".into())],
            }]),
            R::Ssdp(vec![SsdpResponse {
                address: "192.168.1.3".into(),
                location: "http://192.168.1.3:1400/xml/device_description.xml".into(),
                search_target: "upnp:rootdevice".into(),
                usn: "uuid:abc::upnp:rootdevice".into(),
                server: None,
                headers: vec![("ext".into(), String::new())],
            }]),
            R::Datagram(None),
            R::Datagram(Some(Datagram { address: "192.168.1.9".into(), port: 38899, data: vec![1, 2, 3] })),
            R::Advertisements(vec![Advertisement {
                address: "AA:BB:CC:DD:EE:FF".into(),
                name: Some("sensor".into()),
                rssi: -71,
                manufacturer_data: vec![(0x004c, vec![2, 21])],
                service_data: vec![("0000fcd2-0000-1000-8000-00805f9b34fb".into(), vec![0x40, 0x01])],
                service_uuids: vec!["0000180f-0000-1000-8000-00805f9b34fb".into()],
                seen_ms: 1_764_400_000_000,
            }]),
            R::Services(vec![GattService {
                uuid: "180f".into(),
                characteristics: vec![Characteristic {
                    uuid: "2a19".into(),
                    properties: vec!["read".into(), "notify".into()],
                }],
            }]),
            R::Notification(None),
            R::Notification(Some(Notification {
                service: "fff0".into(),
                characteristic: "fff2".into(),
                data: vec![9],
            })),
            R::Udp6Datagram(None),
            R::Udp6Datagram(Some(Udp6Datagram {
                source: Udp6Endpoint { address: "fe80::1234".into(), port: 5540, scope_id: u32::MAX },
                data: vec![0, 255, 1],
            })),
            R::Mdns6(vec![ScopedMdnsService {
                instance_name: "A1._matterc._udp.local.".into(),
                service_type: "_matterc._udp.local.".into(),
                hostname: "device.local.".into(),
                endpoints: vec![Udp6Endpoint { address: "fe80::1234".into(), port: 5540, scope_id: 12 }],
                txt: vec![("D".into(), "3840".into())],
            }]),
            R::Ports(vec![PortInfo {
                path: "/dev/ttyUSB0".into(),
                vid: Some(0x10c4),
                pid: Some(0xea60),
                serial_number: None,
                product: Some("CP2102".into()),
            }]),
            R::ScanMatches(vec![runewatt_lan::ScanMatch {
                address: "192.168.0.169".into(),
                name: None,
                hostname: Some("Samsung.local".into()),
                maker: Some("Samsung".into()),
                model: None,
                via: "host".into(),
            }]),
        ]
    }

    fn round_trip<T>(v: &T)
    where
        T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let bytes = postcard::to_allocvec(v).expect("postcard encode");
        let back: T = postcard::from_bytes(&bytes).expect("postcard decode");
        assert_eq!(&back, v, "postcard");
        let json = serde_json::to_string(v).expect("json encode");
        let back: T = serde_json::from_str(&json).expect("json decode");
        assert_eq!(&back, v, "json: {json}");
    }

    #[test]
    fn lan_ops_and_replies_round_trip_through_postcard_and_json() {
        let ops = every_op();
        let mut seen = [false; OPS];
        for op in &ops {
            seen[index(op)] = true;
            assert_eq!(postcard::to_allocvec(op).unwrap()[0] as usize, index(op), "IPC discriminants are append-only");
            round_trip(op);
        }
        assert!(seen.iter().all(|s| *s), "every LanOp variant needs a sample: {seen:?}");

        for reply in every_reply() {
            round_trip(&reply);
        }
        for trust in [Trust::PublicRoots, Trust::TrustOnFirstUse] {
            round_trip(&LanOp::HttpFetch { request: HttpRequest::default(), tls: tls(trust) });
        }
        for algorithm in [KeyAlgorithm::Rsa2048, KeyAlgorithm::Ed25519] {
            round_trip(&LanOp::KeyGenerate { name: "k".into(), algorithm });
        }
        for parity in [Parity::None, Parity::Odd] {
            let settings = Settings { parity, flow: Flow::None, ..Settings::default() };
            round_trip(&LanOp::SerialOpen { device: "COM3".into(), settings });
        }
        // The error half of a reply, for when it crosses a process boundary too.
        let results: Vec<Result<LanReply, LanError>> = vec![
            Ok(LanReply::Unit),
            Err(LanError::Denied("lan:tcp:192.168.1.2:80".into())),
            Err(LanError::Unsupported("IPv6".into())),
        ];
        for r in &results {
            round_trip(r);
        }
    }

    #[test]
    fn ipv6_ipc_preserves_scope_and_legacy_reply_tags() {
        assert_eq!(postcard::to_allocvec(&LanReply::Ports(vec![])).unwrap()[0], 16);
        assert_eq!(postcard::to_allocvec(&LanReply::Udp6Datagram(None)).unwrap()[0], 17);
        assert_eq!(postcard::to_allocvec(&LanReply::Mdns6(vec![])).unwrap()[0], 18);
        assert_eq!(postcard::to_allocvec(&LanReply::ScanMatches(vec![])).unwrap()[0], 19);
        let peer = Udp6Endpoint { address: "fe80::1234".into(), port: 5540, scope_id: 12 };
        let a = LanOp::Udp6SendTo { socket: 1, destination: peer.clone(), data: vec![1] };
        let b = LanOp::Udp6SendTo { socket: 1, destination: Udp6Endpoint { scope_id: 13, ..peer }, data: vec![1] };
        assert_ne!(postcard::to_allocvec(&a).unwrap(), postcard::to_allocvec(&b).unwrap());
        assert!(matches!(LanReply::Datagram(None).into_udp6_datagram(), Err(BridgeError::Internal(_))));
    }
    #[test]
    fn a_reply_of_the_wrong_shape_is_an_internal_error() {
        assert_eq!(LanReply::Handle(3).into_handle().unwrap(), 3);
        match LanReply::Unit.into_bytes() {
            Err(BridgeError::Internal(m)) => assert_eq!(m, "LAN call returned Unit, expected Bytes"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(LanReply::Port(1).into_unit(), Err(BridgeError::Internal(_))));
    }
}
