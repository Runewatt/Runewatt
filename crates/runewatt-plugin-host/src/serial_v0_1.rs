//! Bindings for the `runewatt:serial@0.1.0` extension (`wit/serial/v0.1.0`, world `imports`).
//!
//! Self-contained and linked once for every core contract version, like `runewatt:ble`.
//! Calls go to the plugin's device session, which holds its serial grants, limits and log next
//! to its LAN ones, the serial backend the host gave it, and the claims every plugin shares.

use crate::bridge as b;
use crate::lan_ops::{LanOp, LanReply};
use crate::runtime::PluginState;
use runewatt_lan::runewatt_serial as rs;
use wasmtime::component::Resource;

/// Guest handle for a `runewatt:serial/serial.port` (a session port id).
pub struct Port(pub(crate) u32);

wasmtime::component::bindgen!({
    path: ["../../wit/serial/v0.1.0"],
    world: "runewatt:serial/imports",
    imports: { default: async },
    with: {
        "runewatt:serial/serial.port": Port,
    },
});

pub(crate) use self::Imports as World;
use self::runewatt::serial as w;

impl From<b::BridgeError> for w::types::Error {
    fn from(e: b::BridgeError) -> Self {
        use w::types::Error as E;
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

impl w::types::Host for PluginState {}

fn table_err(e: wasmtime::component::ResourceTableError) -> w::types::Error {
    w::types::Error::Internal(format!("resource table: {e}"))
}

fn settings(s: w::serial::Settings) -> rs::Settings {
    rs::Settings {
        baud: s.baud,
        data_bits: s.data_bits,
        parity: match s.parity {
            w::serial::Parity::None => rs::Parity::None,
            w::serial::Parity::Even => rs::Parity::Even,
            w::serial::Parity::Odd => rs::Parity::Odd,
        },
        stop_bits: s.stop_bits,
        flow: match s.flow {
            w::serial::Flow::None => rs::Flow::None,
            w::serial::Flow::RtsCts => rs::Flow::RtsCts,
        },
    }
}

fn port_info(p: rs::PortInfo) -> w::serial::PortInfo {
    w::serial::PortInfo { path: p.path, vid: p.vid, pid: p.pid, serial_number: p.serial_number, product: p.product }
}

impl w::serial::Host for PluginState {
    async fn list_ports(&mut self) -> Result<Vec<w::serial::PortInfo>, w::types::Error> {
        let got = self.link.lan_op(LanOp::SerialListPorts).await?.into_ports()?;
        Ok(got.into_iter().map(port_info).collect())
    }
}

impl w::serial::HostPort for PluginState {
    async fn open(&mut self, device: String, s: w::serial::Settings) -> Result<Resource<Port>, w::types::Error> {
        let h = self.link.lan_op(LanOp::SerialOpen { device, settings: settings(s) }).await?.into_handle()?;
        self.table.push(Port(h)).map_err(table_err)
    }

    async fn path(&mut self, p: Resource<Port>) -> String {
        let Ok(h) = self.table.get(&p).map(|x| x.0) else { return String::new() };
        self.link.lan_op(LanOp::SerialPath { port: h }).await.and_then(LanReply::into_text).unwrap_or_default()
    }

    async fn write(&mut self, p: Resource<Port>, data: Vec<u8>) -> Result<(), w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        Ok(self.link.lan_op(LanOp::SerialWrite { port: h, data }).await?.into_unit()?)
    }

    async fn read(&mut self, p: Resource<Port>, max: u32, timeout_ms: u32) -> Result<Vec<u8>, w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        Ok(self.link.lan_op(LanOp::SerialRead { port: h, max, timeout_ms }).await?.into_bytes()?)
    }

    async fn set_signals(&mut self, p: Resource<Port>, dtr: bool, rts: bool) -> Result<(), w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        Ok(self.link.lan_op(LanOp::SerialSetSignals { port: h, dtr, rts }).await?.into_unit()?)
    }

    async fn clear_input(&mut self, p: Resource<Port>) -> Result<(), w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        Ok(self.link.lan_op(LanOp::SerialClearInput { port: h }).await?.into_unit()?)
    }

    async fn drop(&mut self, p: Resource<Port>) -> wasmtime::Result<()> {
        let h = self.table.delete(p)?.0;
        let _ = self.link.lan_op(LanOp::SerialClose { port: h }).await;
        Ok(())
    }
}
