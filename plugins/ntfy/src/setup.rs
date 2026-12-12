use super::*;
use runewatt_plugin_sdk::HostError;

impl Ntfy {
    pub(super) fn register_setup(&mut self) -> Result<()> {
        for (service, title, description) in [
            (
                "test_connection",
                "Test connection",
                "Check server health without publishing a message. This does not verify permission to publish.",
            ),
            (
                "test_delivery",
                "Send test notification",
                "Send one Runewatt test notification to the configured topic. No automatic retry.",
            ),
        ] {
            ServiceDef::new("ntfy", service)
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

    pub(super) fn setup_call(&mut self, mut call: ServiceCall) -> Result<Option<Value>> {
        if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|data| !data.is_empty()) {
            return Err(Error::invalid(
                "Setup actions use the configured topic and accept no fields or entity targets",
            ));
        }
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        let result = if call.service == "test_delivery" {
            call.service = "send".into();
            call.data = json!({"message":"Runewatt test notification."});
            self.deliver(call).map(|_| "The server accepted the test notification. This does not confirm it was read.")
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

    fn probe(&self) -> Result<&'static str> {
        // The health endpoint is public. Do not send a token or imply publishing was authorized.
        let req = Request::get(format!("{}v1/health", self.server)).timeout(Duration::from_secs(5));
        let response = if self.local { req.send_lan(Trust::PublicRoots) } else { req.send() }
            .map_err(|_| Error::msg("Could not check ntfy server health. Check the server address, local-server setting and plugin permissions"))?;
        if response.status != 200 {
            return Err(Error::msg(format!(
                "ntfy health check failed (HTTP {}). Check the server address and availability",
                response.status
            )));
        }
        if response.body.len() > 64 * 1024 {
            return Err(Error::msg("ntfy returned an oversized health response"));
        }
        let body: Value = runewatt_plugin_sdk::serde_json::from_slice(&response.body)
            .map_err(|_| Error::msg("ntfy returned an unreadable health response"))?;
        if body["healthy"] != true {
            return Err(Error::msg("ntfy did not report a healthy server"));
        }
        Ok(
            "Server health checked. Publishing permission and delivery are unchecked; use Send test notification to verify them.",
        )
    }
}
