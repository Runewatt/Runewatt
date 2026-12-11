use notification_common::Notifier;
use runewatt_plugin_sdk::{http::Request, lan::Trust, prelude::*};

struct Matrix(Notifier);

impl Plugin for Matrix {
    fn init(config: Config) -> Result<Self> {
        let homeserver = config.0.get("homeserver").and_then(Value::as_str).unwrap_or("https://matrix.org");
        let local = config.0.get("local").and_then(Value::as_bool).unwrap_or(false);
        if homeserver.len() > 2048 || homeserver.chars().any(char::is_control) {
            return Err(Error::invalid("Enter a homeserver URL without control characters, at most 2048 bytes"));
        }
        let url = url::Url::parse(homeserver)
            .map_err(|_| Error::invalid("Enter the homeserver's client API base URL, such as https://matrix.org"))?;
        if url.host_str().is_none_or(|host| host.contains('*'))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !(url.scheme() == "https" || (local && url.scheme() == "http"))
        {
            return Err(Error::invalid(
                "Use an HTTPS homeserver URL without credentials, query or fragment. Local servers also support HTTP",
            ));
        }
        let base = url.as_str().trim_end_matches('/').to_owned();
        Ok(Self(Notifier::matrix(
            config,
            base,
            if local { |r| r.send_lan(Trust::PublicRoots) } else { Request::send },
        )?))
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        self.0.call(call)
    }
}

export_plugin!(Matrix);
