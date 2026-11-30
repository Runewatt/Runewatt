//! Bindings for the `runewatt:backup@0.1.0` extension (`wit/backup/v0.1.0`, world `imports`).
//!
//! Self-contained and linked once for every core contract version, like `runewatt:locale`.
//! A plugin with the `backups:store` grant reads the part of a backup it is putting, and
//! writes the part it is bringing back, during the host's `runewatt_backup` step that named
//! the transfer ([`crate::PluginManager::backup_call`]). The bytes come from and go to the
//! server through the bridge ([`crate::bridge::HostBridge::backup_read`]).

use crate::bridge::BridgeError;
use crate::runtime::PluginState;

wasmtime::component::bindgen!({
    path: ["../../wit/backup/v0.1.0"],
    world: "runewatt:backup/imports",
    imports: { default: async },
});

pub(crate) use self::Imports as World;
use self::runewatt::backup::transfer as w;

impl From<BridgeError> for w::Error {
    fn from(e: BridgeError) -> Self {
        match e {
            BridgeError::Denied(m) => w::Error::Denied(m),
            BridgeError::NotFound(m) => w::Error::NotFound(m),
            other => w::Error::Invalid(other.to_string()),
        }
    }
}

impl w::Host for PluginState {
    async fn read(&mut self, transfer: String, offset: u64, len: u32) -> Result<Vec<u8>, w::Error> {
        Ok(self.link.backup_read(transfer, offset, len).await?)
    }

    async fn write(&mut self, transfer: String, offset: u64, data: Vec<u8>) -> Result<(), w::Error> {
        Ok(self.link.backup_write(transfer, offset, data).await?)
    }
}
