//! Pushover notifications through api.pushover.net. No implicit sends, redirects or retries.
//! Never log or return the token, the user key or Pushover's own error text.
mod api;
use api::Failure;
use runewatt_plugin_sdk::{
    HostError,
    http::{Request, Response},
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use std::time::Duration;

struct Pushover {
    status: Option<Entity>,
    config_error: Option<String>,
    settings: api::Settings,
}

fn failure(f: Failure) -> Error {
    match f {
        Failure::Rejected(m) => Error::invalid(m),
        Failure::Unconfirmed(m) => Error::msg(m),
    }
}

fn post(url: &str, form: &[(&str, &str)], timeout: Duration) -> Result<Response> {
    Request::post(url).form(form).timeout(timeout).send()
}

impl Pushover {
    fn register_send() -> Result<()> {
        ServiceDef::new("pushover", "send")
            .name("Send notification")
            .description("Send a Pushover notification. Success means Pushover accepted it, not that someone read it.")
            .schema(json!({"type":"object", "additionalProperties":false, "required":["message"], "properties":{
                "message":{"type":"string","title":"Message","minLength":1,"maxLength":api::MESSAGE_MAX},
                "title":{"type":"string","title":"Title","maxLength":api::TITLE_MAX},
                "priority":{"type":"integer","title":"Priority","minimum":-2,"maximum":2,
                    "description":"-2 lowest, -1 quiet, 0 normal, 1 high, 2 emergency (repeats until acknowledged)."},
                "retry":{"type":"integer","title":"Retry every (seconds)","minimum":api::RETRY_MIN,"maximum":api::EXPIRE_MAX,
                    "description":"Emergency priority only: how often to repeat. 60 when left out."},
                "expire":{"type":"integer","title":"Stop retrying after (seconds)","minimum":1,"maximum":api::EXPIRE_MAX,
                    "description":"Emergency priority only: at most 10800 (3 hours). 3600 when left out."},
                "sound":{"type":"string","title":"Sound","maxLength":20,"description":"A Pushover sound name, such as pushover, siren or none."},
                "device":{"type":"string","title":"Devices","maxLength":512,"description":"Device names separated by commas. Leave out to notify every device."},
                "url":{"type":"string","title":"Link","maxLength":api::URL_MAX},
                "url_title":{"type":"string","title":"Link title","maxLength":api::URL_TITLE_MAX}
            }}))
            .response(ResponseSupport::Optional)
            .register()
    }

    fn register_setup(&mut self) -> Result<()> {
        for (service, title, description) in [
            (
                "test_connection",
                "Test connection",
                "Check the app token and user key with Pushover without sending a message.",
            ),
            (
                "test_delivery",
                "Send test notification",
                "Send one Runewatt test notification to every device of the user or group. No automatic retry.",
            ),
        ] {
            ServiceDef::new("pushover", service)
                .name(title)
                .description(description)
                .schema(json!({"type":"object","additionalProperties":false}))
                .response(ResponseSupport::Optional)
                .register()?;
        }
        self.status = Some(Entity::register(
            EntityDescription::new("sensor", "connection").name("Notification connection").diagnostic(),
            if self.config_error.is_some() { "needs_setup" } else { "installed" },
            json!({"error":self.config_error}),
        )?);
        Ok(())
    }

    fn deliver(&self, call: ServiceCall) -> Result<Option<Value>> {
        if !call.is("pushover", "send") {
            return Err(call.unsupported());
        }
        if !call.entity_ids.is_empty() {
            return Err(Error::invalid("Use device in the action data, not entity targets"));
        }
        let fields = api::message(&call.data).map_err(Error::invalid)?;
        let mut form: Vec<(&str, &str)> = vec![("token", &self.settings.token), ("user", &self.settings.user)];
        form.extend(fields.iter().map(|(k, v)| (*k, v.as_str())));
        let response = post(api::MESSAGES_URL, &form, Duration::from_secs(10)).map_err(|_| {
            Error::msg("Could not confirm delivery. Check network access and plugin permissions before retrying; the message may already have been sent")
        })?;
        let receipt = api::sent(response.status, &response.body).map_err(failure)?;
        Ok(Some(match receipt {
            Some(receipt) => json!({"accepted":true, "receipt":receipt}),
            None => json!({"accepted":true}),
        }))
    }

    fn probe(&self) -> Result<String> {
        let form = [("token", self.settings.token.as_str()), ("user", self.settings.user.as_str())];
        let response = post(api::VALIDATE_URL, &form, Duration::from_secs(5))
            .map_err(|_| Error::msg("Could not reach Pushover. Check network access and plugin permissions"))?;
        let devices = api::validated(response.status, &response.body).map_err(failure)?;
        Ok(format!(
            "Pushover verified the app token and user key ({devices} active device{}). No message was sent; use Send test notification to verify delivery.",
            if devices == 1 { "" } else { "s" }
        ))
    }

    fn setup_call(&mut self, mut call: ServiceCall) -> Result<Option<Value>> {
        if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|data| !data.is_empty()) {
            return Err(Error::invalid("Setup actions use the saved settings and accept no fields or entity targets"));
        }
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        let result = if call.service == "test_delivery" {
            call.service = "send".into();
            call.data = json!({"message":"Runewatt test notification."});
            self.deliver(call)
                .map(|_| "Pushover accepted the test notification. This does not confirm it was read.".to_owned())
        } else {
            self.probe()
        };
        let (state, detail) = match &result {
            Ok(detail) => ("connected", detail.clone()),
            Err(error) => (
                if matches!(error, Error::Host(HostError::Invalid(_))) { "needs_setup" } else { "unavailable" },
                error.to_string(),
            ),
        };
        if let Some(entity) = self.status.as_mut() {
            entity.set(state, json!({"error":detail}))?;
        }
        result.map(|_| Some(json!({"state":state})))
    }
}

impl Plugin for Pushover {
    fn init(config: Config) -> Result<Self> {
        let (settings, config_error) = match api::settings(&config.0) {
            Ok(settings) => (settings, None),
            Err(error) => (api::Settings { token: String::new(), user: String::new() }, Some(error)),
        };
        if config_error.is_none() {
            Self::register_send()?;
        }
        let mut plugin = Self { status: None, config_error, settings };
        plugin.register_setup()?;
        Ok(plugin)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("pushover", "test_connection") || call.is("pushover", "test_delivery") {
            return self.setup_call(call);
        }
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        self.deliver(call)
    }
}

export_plugin!(Pushover);
