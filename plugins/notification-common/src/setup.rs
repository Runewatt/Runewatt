use super::*;
use runewatt_plugin_sdk::HostError;
use std::time::Instant;

impl Notifier {
    pub(super) fn register_setup(&mut self) -> Result<()> {
        for (service, title, description) in [
            (
                "test_connection",
                "Test connection",
                "Check credentials and available destination information without sending a message.",
            ),
            (
                "test_delivery",
                "Send test notification",
                "Send one Runewatt test notification to the configured destination. No automatic retry.",
            ),
        ] {
            ServiceDef::new(self.provider.domain(), service)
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

    fn report(&mut self, state: &str, detail: &str) -> Result<()> {
        if let Some(entity) = self.status.as_mut() {
            entity.set(state, json!({"error":detail}))?;
        }
        Ok(())
    }

    pub(super) fn setup_call(&mut self, mut call: ServiceCall) -> Result<Option<Value>> {
        if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|data| !data.is_empty()) {
            return Err(Error::invalid(
                "Setup actions use the configured destination and accept no fields or entity targets",
            ));
        }
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        let result = if call.service == "test_delivery" {
            call.service = "send".into();
            call.data = json!({"message":"Runewatt test notification."});
            self.deliver(call).map(|_| {
                ("connected", "The service accepted the test notification. This does not confirm it was read.")
            })
        } else {
            self.probe()
        };
        match result {
            Ok((state, detail)) => {
                self.report(state, detail)?;
                Ok(Some(json!({"state":state})))
            }
            Err(error) => {
                let state =
                    if matches!(error, Error::Host(HostError::Invalid(_))) { "needs_setup" } else { "unavailable" };
                self.report(state, &error.to_string())?;
                Err(error)
            }
        }
    }

    fn probe(&self) -> Result<(&'static str, &'static str)> {
        let deadline = Instant::now() + Duration::from_secs(5);
        match self.provider {
            Provider::Telegram => {
                let base = format!("https://api.telegram.org/bot{}", self.credential);
                let me = self.probe_json(Request::get(format!("{base}/getMe")), deadline)?;
                let token_id = self.credential.split(':').next().and_then(|v| v.parse::<u64>().ok());
                if me["ok"] != true
                    || me["result"]["is_bot"] != true
                    || token_id.is_none()
                    || me["result"]["id"].as_u64() != token_id
                {
                    return Err(Error::invalid("Telegram did not verify the bot token. Check the token in settings"));
                }
                let chat = self.probe_json(
                    Request::get(format!("{base}/getChat")).query("chat_id", &self.destination),
                    deadline,
                )?;
                let id = chat["result"]["id"].as_i64();
                if chat["ok"] != true
                    || id.is_none()
                    || !matches!(chat["result"]["type"].as_str(), Some("private" | "group" | "supergroup" | "channel"))
                    || self.destination.parse::<i64>().is_ok_and(|expected| id != Some(expected))
                {
                    return Err(Error::invalid("Telegram did not verify the chat. Check its ID and bot access"));
                }
            }
            Provider::Discord if self.webhook => {
                let hook = self.probe_json(Request::get(&self.credential), deadline)?;
                let expected = self.credential.rsplit('/').nth(1).and_then(|v| v.parse::<u64>().ok());
                if hook["type"] != 1
                    || snowflake(&hook["id"]) != expected
                    || expected.is_none()
                    || snowflake(&hook["channel_id"]).is_none()
                {
                    return Err(Error::invalid("Discord did not verify an incoming channel webhook. Check its URL"));
                }
            }
            Provider::Discord => {
                let auth = format!("Bot {}", self.credential);
                let me = self.probe_json(
                    Request::get("https://discord.com/api/v10/users/@me").header("Authorization", &auth),
                    deadline,
                )?;
                if me["bot"] != true || snowflake(&me["id"]).is_none() {
                    return Err(Error::invalid("Discord did not verify a bot account. Check the bot token"));
                }
                let channel = self.probe_json(
                    Request::get(format!("https://discord.com/api/v10/channels/{}", self.destination))
                        .header("Authorization", auth),
                    deadline,
                )?;
                if snowflake(&channel["id"]) != self.destination.parse::<u64>().ok()
                    || !matches!(channel["type"].as_u64(), Some(0 | 1 | 3 | 5 | 10 | 11 | 12))
                {
                    return Err(Error::invalid("Choose a Discord text channel or thread the bot can access"));
                }
            }
            Provider::Slack if self.webhook => {
                return Ok((
                    "installed",
                    "Slack incoming webhooks have no read-only verification endpoint. Use Send test notification to verify delivery.",
                ));
            }
            Provider::Slack => {
                let me = self.probe_json(
                    Request::post("https://slack.com/api/auth.test").bearer(&self.credential).json(&json!({}))?,
                    deadline,
                )?;
                if me["ok"] != true
                    || !nonempty(&me["bot_id"])
                    || !nonempty(&me["team_id"])
                    || !nonempty(&me["user_id"])
                {
                    return Err(Error::invalid(
                        "Slack did not verify a bot token. Check the token and reinstall the app if it was revoked",
                    ));
                }
                return Ok((
                    "connected",
                    "Slack verified the bot token. Channel access and delivery are unchecked; use Send test notification to verify them.",
                ));
            }
            Provider::Matrix => {
                let base = format!("{}/_matrix/client/v3", self.matrix_base);
                let me =
                    self.probe_json(Request::get(format!("{base}/account/whoami")).bearer(&self.credential), deadline)?;
                let user = me["user_id"]
                    .as_str()
                    .filter(|s| s.starts_with('@') && s.contains(':') && s.len() <= 255)
                    .ok_or_else(|| Error::invalid("Matrix did not verify the access token"))?;
                let room = runewatt_plugin_sdk::util::percent_encode(&self.destination);
                let user = runewatt_plugin_sdk::util::percent_encode(user);
                let member = self.probe_json(
                    Request::get(format!("{base}/rooms/{room}/state/m.room.member/{user}")).bearer(&self.credential),
                    deadline,
                )?;
                if member["membership"] != "join" {
                    return Err(Error::invalid("The Matrix account must join the configured room first"));
                }
                let response = self.probe_request(
                    Request::get(format!("{base}/rooms/{room}/state/m.room.encryption")).bearer(&self.credential),
                    deadline,
                )?;
                let body = parse(&response)?;
                if response.ok() {
                    return Err(Error::invalid(
                        "Encrypted Matrix rooms are not supported yet. No test notification was sent",
                    ));
                }
                if response.status != 404 || body["errcode"] != "M_NOT_FOUND" {
                    return Err(Error::invalid(
                        "Could not verify Matrix room encryption and access. No test notification was sent",
                    ));
                }
            }
        }
        Ok((
            "connected",
            "Credentials and destination access checked. No message was sent; use Send test notification to verify delivery.",
        ))
    }

    fn probe_request(&self, request: Request, deadline: Instant) -> Result<Response> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::msg("Connection test timed out; no notification was sent"));
        }
        (self.send_request)(request.timeout(remaining)).map_err(|_| {
            Error::msg("Connection test failed. Check network access and plugin permissions; no notification was sent")
        })
    }

    fn probe_json(&self, request: Request, deadline: Instant) -> Result<Value> {
        let response = self.probe_request(request, deadline)?;
        if response.status != 200 {
            let message = match response.status {
                401 | 403 | 404 => "Check the credentials, destination and account access; no notification was sent",
                429 => "Rate limited; try again later. No notification was sent",
                300..=399 => "Redirect refused. Check the configured server URL; no notification was sent",
                _ => "The provider did not answer the connection check; no notification was sent",
            };
            return Err(if matches!(response.status, 401 | 403 | 404) {
                Error::invalid(message)
            } else {
                Error::msg(message)
            });
        }
        let body = parse(&response)?;
        if matches!(self.provider, Provider::Telegram | Provider::Slack) && body["ok"] == false {
            if body["error_code"] == 429
                || matches!(body["error"].as_str(), Some("ratelimited" | "internal_error" | "service_unavailable"))
            {
                return Err(Error::msg(
                    "The provider is temporarily unavailable or rate limited; try again later. No notification was sent",
                ));
            }
            return Err(Error::invalid(
                "The provider rejected the connection check. Check credentials and destination access; no notification was sent",
            ));
        }
        Ok(body)
    }
}

fn parse(response: &Response) -> Result<Value> {
    if response.body.len() > 512 * 1024 {
        return Err(Error::msg("The connection-check response was too large"));
    }
    runewatt_plugin_sdk::serde_json::from_slice(&response.body)
        .map_err(|_| Error::msg("The provider returned an unreadable connection-check response"))
}

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 255)
}

fn snowflake(value: &Value) -> Option<u64> {
    value.as_str()?.parse::<u64>().ok().filter(|id| *id > 0)
}
