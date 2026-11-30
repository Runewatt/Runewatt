//! Bindings for the `runewatt:ble@0.1.0` extension (`wit/ble/v0.1.0`, world `imports`).
//!
//! Self-contained and linked once for every core contract version, like `runewatt:udp`.
//! Calls go to the plugin's device session, which holds its Bluetooth grants, limits and log
//! next to its LAN ones, and the radio the host gave it.

use crate::bridge as b;
use crate::lan_ops::{LanOp, LanReply};
use crate::runtime::PluginState;
use wasmtime::component::Resource;

/// Guest handle for a `runewatt:ble/ble.peripheral` (a session connection id).
pub struct Peripheral(pub(crate) u32);

wasmtime::component::bindgen!({
    path: ["../../wit/ble/v0.1.0"],
    world: "runewatt:ble/imports",
    imports: { default: async },
    with: {
        "runewatt:ble/ble.peripheral": Peripheral,
    },
});

pub(crate) use self::Imports as World;
use self::runewatt::ble as w;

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

fn ad(a: runewatt_lan::runewatt_ble::Advertisement) -> w::ble::Advertisement {
    w::ble::Advertisement {
        address: a.address,
        name: a.name,
        rssi: a.rssi,
        manufacturer_data: a
            .manufacturer_data
            .into_iter()
            .map(|(company, data)| w::ble::ManufacturerData { company, data })
            .collect(),
        service_data: a.service_data.into_iter().map(|(uuid, data)| w::ble::ServiceData { uuid, data }).collect(),
        service_uuids: a.service_uuids,
        seen_ms: a.seen_ms,
    }
}

impl w::ble::Host for PluginState {
    async fn advertisements(
        &mut self,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Vec<w::ble::Advertisement>, w::types::Error> {
        let got = self.link.lan_op(LanOp::BleAdvertisements { max, timeout_ms }).await?.into_advertisements()?;
        Ok(got.into_iter().map(ad).collect())
    }

    async fn connect(&mut self, address: String, timeout_ms: u32) -> Result<Resource<Peripheral>, w::types::Error> {
        let h = self.link.lan_op(LanOp::BleConnect { address, timeout_ms }).await?.into_handle()?;
        self.table.push(Peripheral(h)).map_err(table_err)
    }
}

impl w::ble::HostPeripheral for PluginState {
    async fn address(&mut self, p: Resource<Peripheral>) -> String {
        let Ok(h) = self.table.get(&p).map(|x| x.0) else { return String::new() };
        self.link.lan_op(LanOp::BleAddress { peripheral: h }).await.and_then(LanReply::into_text).unwrap_or_default()
    }

    async fn connected(&mut self, p: Resource<Peripheral>) -> bool {
        let Ok(h) = self.table.get(&p).map(|x| x.0) else { return false };
        self.link.lan_op(LanOp::BleConnected { peripheral: h }).await.and_then(LanReply::into_bool).unwrap_or(false)
    }

    async fn services(&mut self, p: Resource<Peripheral>) -> Result<Vec<w::ble::GattService>, w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        let got = self.link.lan_op(LanOp::BleServices { peripheral: h }).await?.into_services()?;
        Ok(got
            .into_iter()
            .map(|s| w::ble::GattService {
                uuid: s.uuid,
                characteristics: s
                    .characteristics
                    .into_iter()
                    .map(|c| w::ble::Characteristic { uuid: c.uuid, properties: c.properties })
                    .collect(),
            })
            .collect())
    }

    async fn read(
        &mut self,
        p: Resource<Peripheral>,
        service: String,
        characteristic: String,
    ) -> Result<Vec<u8>, w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        Ok(self.link.lan_op(LanOp::BleRead { peripheral: h, service, characteristic }).await?.into_bytes()?)
    }

    async fn write(
        &mut self,
        p: Resource<Peripheral>,
        service: String,
        characteristic: String,
        data: Vec<u8>,
        with_response: bool,
    ) -> Result<(), w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        let op = LanOp::BleWrite { peripheral: h, service, characteristic, data, with_response };
        Ok(self.link.lan_op(op).await?.into_unit()?)
    }

    async fn subscribe(
        &mut self,
        p: Resource<Peripheral>,
        service: String,
        characteristic: String,
    ) -> Result<(), w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        Ok(self.link.lan_op(LanOp::BleSubscribe { peripheral: h, service, characteristic }).await?.into_unit()?)
    }

    async fn notification(
        &mut self,
        p: Resource<Peripheral>,
        timeout_ms: u32,
    ) -> Result<Option<w::ble::Notification>, w::types::Error> {
        let h = self.table.get(&p).map_err(table_err)?.0;
        let got = self.link.lan_op(LanOp::BleNotification { peripheral: h, timeout_ms }).await?.into_notification()?;
        Ok(got.map(|n| w::ble::Notification { service: n.service, characteristic: n.characteristic, data: n.data }))
    }

    async fn drop(&mut self, p: Resource<Peripheral>) -> wasmtime::Result<()> {
        let h = self.table.delete(p)?.0;
        let _ = self.link.lan_op(LanOp::BleClose { peripheral: h }).await;
        Ok(())
    }
}
