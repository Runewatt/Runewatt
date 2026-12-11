use notification_common::{Notifier, Provider};
use runewatt_plugin_sdk::prelude::*;

struct Discord(Notifier);

impl Plugin for Discord {
    fn init(config: Config) -> Result<Self> {
        Ok(Self(Notifier::new(Provider::Discord, config)?))
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        self.0.call(call)
    }
}

export_plugin!(Discord);
