//! Gotify notifications to your own server. No implicit sends, redirects or retries.
//! The application token goes in a header, never in a URL, and is never logged or returned.
mod api;
use api::Failure;
use runewatt_plugin_sdk::{
    HostError,
    http::{Request, Response},
    lan::Trust,
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use std::time::Duration;

struct Gotify {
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

impl Gotify {
    fn send(&self, req: Request) -> Result<Response> {
        if self.settings.local { req.send_lan(Trust::PublicRoots) } else { req.send() }
    }

    fn register_send() -> Result<()> {
        ServiceDef::new("gotify", "send")
            .name("Send notification")
            .description("Send a Gotify notification. Success means the server stored it, not that someone read it.")
            .schema(json!({"type":"object", "additionalProperties":false, "required":["message"], "properties":{
                "message":{"type":"string","title":"Message","minLength":1,"maxLength":api::MESSAGE_MAX},
                "title":{"type":"string","title":"Title","maxLength":api::TITLE_MAX},
                "priority":{"type":"integer","title":"Priority","minimum":0,"maximum":api::PRIORITY_MAX,
                    "description":"0 to 10. Leave out to use the application's default priority on the server."}
            }}))
            .response(ResponseSupport::Optional)
            .register()
    }

    fn register_setup(&mut self) -> Result<()> {
        for (service, title, description) in [
            (
                "test_connection",
                "Test connection",
                "Check the server's health without sending a message. This does not check the application token.",
            ),
            (
                "test_delivery",
                "Send test notification",
                "Send one Runewatt test notification through the application in settings. No automatic retry.",
            ),
        ] {
            ServiceDef::new("gotify", service)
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
        if !call.is("gotify", "send") {
            return Err(call.unsupported());
        }
        if !call.entity_ids.is_empty() {
            return Err(Error::invalid("Gotify sends to the application in settings; it takes no entity targets"));
        }
        let body = api::message(&call.data).map_err(Error::invalid)?;
        let req = Request::post(format!("{}message", self.settings.server))
            .header("X-Gotify-Key", &self.settings.token)
            .json(&body)?
            .timeout(Duration::from_secs(10));
        let response = self.send(req).map_err(|_| {
            Error::msg("Could not confirm delivery. Check the server address, local-server setting and plugin permissions before retrying; the message may already have been sent")
        })?;
        api::sent(response.status, &response.body).map_err(failure)?;
        Ok(Some(json!({"accepted":true})))
    }

    fn probe(&self) -> Result<&'static str> {
        // The health endpoint is public: don't send the token or imply it was checked.
        let req = Request::get(format!("{}health", self.settings.server)).timeout(Duration::from_secs(5));
        let response = self.send(req).map_err(|_| {
            Error::msg("Could not check Gotify server health. Check the server address, local-server setting and plugin permissions")
        })?;
        api::healthy(response.status, &response.body).map_err(failure)?;
        Ok(
            "Server and database are healthy. The application token is unchecked; use Send test notification to verify it.",
        )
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
            self.deliver(call).map(|_| "The server stored the test notification. This does not confirm it was read.")
        } else {
            self.probe()
        };
        let (state, detail) = match &result {
            Ok(detail) => ("connected", (*detail).to_owned()),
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

impl Plugin for Gotify {
    fn init(config: Config) -> Result<Self> {
        let (settings, config_error) = match api::settings(&config.0) {
            Ok(settings) => (settings, None),
            Err(error) => (api::Settings { server: String::new(), local: false, token: String::new() }, Some(error)),
        };
        if config_error.is_none() {
            Self::register_send()?;
        }
        let mut plugin = Self { status: None, config_error, settings };
        plugin.register_setup()?;
        Ok(plugin)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("gotify", "test_connection") || call.is("gotify", "test_delivery") {
            return self.setup_call(call);
        }
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        self.deliver(call)
    }
}

export_plugin!(Gotify);
