use notification_common::{Notifier, Provider};
use runewatt_plugin_sdk::prelude::*;

struct Slack(Notifier);

impl Plugin for Slack {
    fn init(config: Config) -> Result<Self> {
        Ok(Self(Notifier::new(Provider::Slack, config)?))
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        self.0.call(call)
    }
}

export_plugin!(Slack);
