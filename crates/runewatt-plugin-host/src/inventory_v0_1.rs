//! Optional complete-inventory reconciliation, scoped to the calling plugin.
use crate::runtime::PluginState;

wasmtime::component::bindgen!({
    path: ["../../wit/inventory/v0.1.0"],
    world: "runewatt:inventory/imports",
    imports: { default: async },
});

pub(crate) use self::Imports as World;

impl runewatt::inventory::inventory::Host for PluginState {
    async fn reconcile(&mut self, keep: Vec<String>) -> Result<(), String> {
        self.link.inventory_reconcile(keep).await.map_err(|e| e.to_string())
    }
}
