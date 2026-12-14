//! Email notifications through your own mail server, sent by the host over
//! `runewatt:smtp`. The host speaks SMTP, enforces TLS (plain only for a LAN relay without a
//! login) and writes the message; this plugin only turns settings and action data into a
//! server and a message. No implicit sends or retries; the password is never logged or
//! returned.
mod api;
use runewatt_plugin_sdk::{
    prelude::*,
    services::{ResponseSupport, ServiceDef},
    smtp::{self, SmtpError},
};

struct Email {
    status: Option<Entity>,
    config_error: Option<String>,
    settings: Option<api::Settings>,
}

impl Email {
    fn register_send() -> Result<()> {
        ServiceDef::new("email", "send")
            .name("Send email")
            .description(
                "Send a plain-text email. Success means the mail server accepted it for every recipient, not that it was read.",
            )
            .schema(json!({"type":"object", "additionalProperties":false, "required":["message"], "properties":{
                "message":{"type":"string","title":"Message","minLength":1,"maxLength":api::MESSAGE_MAX},
                "subject":{"type":"string","title":"Subject","maxLength":api::SUBJECT_MAX,
                    "description":format!("Leave out for \"{}\".", api::DEFAULT_SUBJECT)},
                "to":{"type":"array","title":"To","maxItems":api::RECIPIENTS_MAX,
                    "items":{"type":"string","maxLength":254},
                    "description":"Email addresses. Leave out to use the default recipients in settings."}
            }}))
            .response(ResponseSupport::Optional)
            .register()
    }

    fn register_setup(&mut self) -> Result<()> {
        for (service, title, description) in [
            (
                "test_connection",
                "Test connection",
                "Connect to the mail server, secure the connection and sign in, without sending anything.",
            ),
            (
                "test_delivery",
                "Send test email",
                "Send one Runewatt test email to the default recipients in settings. No automatic retry.",
            ),
        ] {
            ServiceDef::new("email", service)
                .name(title)
                .description(description)
                .schema(json!({"type":"object","additionalProperties":false}))
                .response(ResponseSupport::Optional)
                .register()?;
        }
        self.status = Some(Entity::register(
            EntityDescription::new("sensor", "connection").name("Mail server connection").diagnostic(),
            if self.config_error.is_some() { "needs_setup" } else { "installed" },
            json!({"error":self.config_error}),
        )?);
        Ok(())
    }

    fn settings(&self) -> Result<&api::Settings> {
        match (&self.settings, &self.config_error) {
            (Some(settings), _) => Ok(settings),
            (None, error) => {
                Err(Error::invalid(error.clone().unwrap_or_else(|| "Set up the mail server first".into())))
            }
        }
    }

    fn deliver(&self, call: &ServiceCall) -> Result<Option<Value>> {
        if !call.entity_ids.is_empty() {
            return Err(Error::invalid("Email goes to addresses, not entities; put them in \"to\""));
        }
        let settings = self.settings()?;
        let mail = api::mail(settings, &call.data).map_err(Error::invalid)?;
        smtp::send(&settings.server, &mail)?;
        Ok(Some(json!({"accepted":true, "recipients":mail.recipients.len()})))
    }

    fn setup_call(&mut self, call: &ServiceCall) -> Result<Option<Value>> {
        if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|data| !data.is_empty()) {
            return Err(Error::invalid("Setup actions use the saved settings and accept no fields or entity targets"));
        }
        let settings = self.settings()?;
        let result: std::result::Result<&str, SmtpError> = if call.service == "test_delivery" {
            if settings.to.is_empty() {
                return Err(Error::invalid("Set default recipients in settings to send a test email"));
            }
            let data = json!({"subject":"Runewatt test email",
                "message":"This is a test email from Runewatt. If you can read it, email notifications work."});
            let mail = api::mail(settings, &data).map_err(Error::invalid)?;
            smtp::send(&settings.server, &mail)
                .map(|()| "The mail server accepted the test email. This does not confirm it arrived.")
        } else {
            smtp::check(&settings.server).map(|()| "Connected, secured and signed in. Nothing was sent.")
        };
        let (state, detail) = match &result {
            Ok(detail) => ("connected", (*detail).to_owned()),
            Err(e) => (if e.is_transient() { "unavailable" } else { "needs_setup" }, e.message()),
        };
        if let Some(entity) = self.status.as_mut() {
            entity.set(state, json!({"error":detail}))?;
        }
        result?;
        Ok(Some(json!({"state":state})))
    }
}

impl Plugin for Email {
    fn init(config: Config) -> Result<Self> {
        let (settings, config_error) = match api::settings(&config.0) {
            Ok(settings) => (Some(settings), None),
            Err(error) => (None, Some(error)),
        };
        if config_error.is_none() {
            Self::register_send()?;
        }
        let mut plugin = Self { status: None, config_error, settings };
        plugin.register_setup()?;
        Ok(plugin)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("email", "test_connection") || call.is("email", "test_delivery") {
            return self.setup_call(&call);
        }
        if !call.is("email", "send") {
            return Err(call.unsupported());
        }
        self.deliver(&call)
    }
}

export_plugin!(Email);
