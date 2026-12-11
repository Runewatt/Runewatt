use notification_common::{Notifier, Provider};
use runewatt_plugin_sdk::prelude::*;

struct Telegram(Notifier);

impl Plugin for Telegram {
    fn init(config: Config) -> Result<Self> {
        Ok(Self(Notifier::new(Provider::Telegram, config)?))
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        self.0.call(call)
    }
}

export_plugin!(Telegram);
