use notification_common::{Notifier, Provider};
use runewatt_plugin_sdk::prelude::*;

struct Matrix(Notifier);

impl Plugin for Matrix {
    fn init(config: Config) -> Result<Self> {
        Ok(Self(Notifier::new(Provider::Matrix, config)?))
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        self.0.call(call)
    }
}

export_plugin!(Matrix);
