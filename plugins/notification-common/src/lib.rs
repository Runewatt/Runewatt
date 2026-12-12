//! Shared delivery handling for the official notification plugins.
//! Never return remote bodies or transport errors: they can contain credentials or messages.
mod setup;
use runewatt_plugin_sdk::{
    http::{Request, Response},
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
pub enum Provider {
    Telegram,
    Discord,
    Slack,
    Matrix,
}

impl Provider {
    pub fn domain(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Discord => "discord",
            Self::Slack => "slack",
            Self::Matrix => "matrix",
        }
    }
    fn limit(self) -> usize {
        match self {
            Self::Telegram => 4096,
            Self::Discord => 2000,
            Self::Slack | Self::Matrix => 4000,
        }
    }
}

pub struct Notifier {
    status: Option<Entity>,
    config_error: Option<String>,
    provider: Provider,
    webhook: bool,
    credential: String,
    destination: String,
    matrix_base: String,
    send_request: fn(Request) -> Result<Response>,
}

fn required(config: &Config, key: &str) -> Result<String> {
    let value = config.0.get(key).and_then(Value::as_str).unwrap_or("").trim();
    if value.is_empty() || value.len() > 8192 || value.chars().any(char::is_control) {
        return Err(Error::invalid(format!("Set a valid {key} in the plugin settings")));
    }
    Ok(value.into())
}

fn destination_ok(provider: Provider, value: &str) -> bool {
    if value.is_empty() || value.len() > 255 || value.chars().any(char::is_whitespace) {
        return false;
    }
    match provider {
        Provider::Telegram => {
            value
                .strip_prefix('@')
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
                || {
                    let n = value.strip_prefix('-').unwrap_or(value);
                    !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
                }
        }
        Provider::Slack => {
            matches!(value.as_bytes()[0], b'C' | b'G' | b'D')
                && value.len() > 1
                && value.bytes().all(|c| c.is_ascii_alphanumeric())
        }
        Provider::Matrix => value.starts_with('!') && value.contains(':') && !value.chars().any(char::is_control),
        Provider::Discord => value.bytes().all(|c| c.is_ascii_digit()) && value.parse::<u64>().is_ok_and(|id| id > 0),
    }
}

impl Notifier {
    pub fn new(provider: Provider, config: Config) -> Result<Self> {
        let mut notifier = match Self::configured(provider, config) {
            Ok(notifier) => notifier,
            Err(Error::Host(runewatt_plugin_sdk::HostError::Invalid(error))) => Self {
                provider,
                webhook: false,
                credential: String::new(),
                destination: String::new(),
                matrix_base: "https://matrix.org".into(),
                send_request: Request::send,
                status: None,
                config_error: Some(error),
            },
            Err(error) => return Err(error),
        };
        notifier.register_setup()?;
        Ok(notifier)
    }

    fn configured(provider: Provider, config: Config) -> Result<Self> {
        // Defaults preserve existing installs. Never infer or fall back based on populated secrets.
        let webhook = if matches!(provider, Provider::Discord | Provider::Slack) {
            match config.0.get("delivery_method") {
                None => provider == Provider::Discord,
                Some(Value::String(method)) if method == "webhook" => true,
                Some(Value::String(method)) if method == "bot" => false,
                _ => return Err(Error::invalid("Choose bot or webhook as the delivery method")),
            }
        } else {
            false
        };
        let (secret, target) = match provider {
            Provider::Telegram => ("bot_token", Some("chat_id")),
            Provider::Discord | Provider::Slack if webhook => ("webhook_url", None),
            Provider::Discord | Provider::Slack => ("bot_token", Some("channel_id")),
            Provider::Matrix => ("access_token", Some("room_id")),
        };
        let credential = required(&config, secret)?;
        match provider {
            Provider::Telegram => {
                let valid = credential.split_once(':').is_some_and(|(id, token)| {
                    !id.is_empty()
                        && id.bytes().all(|c| c.is_ascii_digit())
                        && !token.is_empty()
                        && token.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                });
                if !valid {
                    return Err(Error::invalid("Enter the bot token from Telegram's BotFather"));
                }
            }
            Provider::Discord if webhook => {
                let path = credential
                    .strip_prefix("https://discord.com/api/webhooks/")
                    .or_else(|| credential.strip_prefix("https://discord.com/api/v10/webhooks/"));
                let valid = path.and_then(|s| s.split_once('/')).is_some_and(|(id, token)| {
                    !id.is_empty()
                        && id.bytes().all(|c| c.is_ascii_digit())
                        && !token.is_empty()
                        && token.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                });
                if !valid {
                    return Err(Error::invalid(
                        "Paste a Discord channel webhook URL from discord.com (without query parameters)",
                    ));
                }
            }
            Provider::Slack if webhook => {
                let valid = credential.strip_prefix("https://hooks.slack.com/services/").is_some_and(|path| {
                    let parts: Vec<_> = path.split('/').collect();
                    parts.len() == 3
                        && parts.iter().all(|p| {
                            !p.is_empty()
                                && p.len() <= 256
                                && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                        })
                });
                if !valid {
                    return Err(Error::invalid(
                        "Paste an incoming webhook URL from hooks.slack.com/services (without query parameters)",
                    ));
                }
            }
            _ => {
                if !credential.is_ascii() || credential.contains(' ') {
                    return Err(Error::invalid("Enter a valid access token"));
                }
            }
        }
        let destination = match target {
            Some(key) => {
                let value = required(&config, key)?;
                if !destination_ok(provider, &value) {
                    return Err(Error::invalid(format!("Set a valid {key} in the plugin settings")));
                }
                value
            }
            None => String::new(),
        };
        let mut fields = json!({
            "type": "object", "additionalProperties": false, "required": ["message"],
            "properties": {
                "message": {"type": "string", "title": "Message", "minLength": 1, "maxLength": provider.limit()},
                "title": {"type": "string", "title": "Title", "maxLength": 200}
            }
        });
        if target.is_some() {
            fields["properties"]["destination"] = json!({"type":"string", "title":"Destination (optional)", "description":"A chat, conversation or room ID. Leave empty to use the plugin settings.", "maxLength":255});
        }
        ServiceDef::new(provider.domain(), "send")
            .name("Send notification")
            .description("Send a text notification. An optional title goes above the message. Success means the service accepted it, not that someone read it.")
            .schema(fields).response(ResponseSupport::Optional).register()?;
        Ok(Self {
            status: None,
            config_error: None,
            provider,
            webhook,
            credential,
            destination,
            matrix_base: "https://matrix.org".into(),
            send_request: Request::send,
        })
    }

    /// The Matrix plugin validates its base URL and selects its permitted transport.
    /// Injecting transport here keeps LAN imports out of the other notification plugins.
    pub fn matrix(config: Config, base: String, send_request: fn(Request) -> Result<Response>) -> Result<Self> {
        let mut notifier = Self::new(Provider::Matrix, config)?;
        notifier.matrix_base = base;
        notifier.send_request = send_request;
        Ok(notifier)
    }

    pub fn call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is(self.provider.domain(), "test_connection") || call.is(self.provider.domain(), "test_delivery") {
            return self.setup_call(call);
        }
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        self.deliver(call)
    }

    fn deliver(&self, call: ServiceCall) -> Result<Option<Value>> {
        if !call.is(self.provider.domain(), "send") {
            return Err(call.unsupported());
        }
        if !call.entity_ids.is_empty() {
            return Err(Error::invalid("Use destination in the action data, not entity targets"));
        }
        let data = call.data.as_object().ok_or_else(|| Error::invalid("Expected message and optional title"))?;
        if data.keys().any(|k| !matches!(k.as_str(), "message" | "title" | "destination")) {
            return Err(Error::invalid("Unknown notification field"));
        }
        let message = data
            .get("message")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| Error::invalid("Enter a message"))?;
        let title = match data.get("title") {
            None => "",
            Some(Value::String(s)) if s.chars().count() <= 200 => s.trim(),
            _ => return Err(Error::invalid("Title must be text of at most 200 characters")),
        };
        let text = if title.is_empty() { message.to_owned() } else { format!("{title}\n\n{message}") };
        // UTF-16 is deliberately conservative for services which count supplementary characters as two.
        if text.encode_utf16().count() > self.provider.limit() {
            return Err(Error::invalid(format!(
                "Title and message together exceed the {} character limit",
                self.provider.limit()
            )));
        }
        let destination = match data.get("destination") {
            None => self.destination.as_str(),
            Some(_) if self.webhook => {
                return Err(Error::invalid(
                    "Webhook delivery uses its configured channel; remove destination or choose bot delivery",
                ));
            }
            Some(Value::String(s)) => {
                if s.trim().is_empty() {
                    &self.destination
                } else if destination_ok(self.provider, s) {
                    s
                } else {
                    return Err(Error::invalid("Enter a valid destination ID"));
                }
            }
            _ => return Err(Error::invalid("This action does not accept that destination")),
        };
        let (request, field) = match self.provider {
            Provider::Telegram => (
                Request::post(format!("https://api.telegram.org/bot{}/sendMessage", self.credential))
                    .json(&json!({"chat_id":destination, "text":text, "link_preview_options":{"is_disabled":true}}))?, "result"),
            Provider::Discord if self.webhook => (
                Request::post(&self.credential).query("wait", "true")
                    .json(&json!({"content":text, "allowed_mentions":{"parse":[]}}))?, "id"),
            Provider::Discord => (
                Request::post(format!("https://discord.com/api/v10/channels/{destination}/messages"))
                    .header("Authorization", format!("Bot {}", self.credential))
                    .json(&json!({"content":text, "allowed_mentions":{"parse":[]}}))?, "id"),
            Provider::Slack if self.webhook => (
                Request::post(&self.credential)
                    .json(&json!({"text":text, "mrkdwn":false, "parse":"none", "unfurl_links":false, "unfurl_media":false}))?, ""),
            Provider::Slack => (
                Request::post("https://slack.com/api/chat.postMessage").bearer(&self.credential)
                    .json(&json!({"channel":destination, "text":text, "mrkdwn":false, "parse":"none", "unfurl_links":false, "unfurl_media":false}))?, "ts"),
            Provider::Matrix => {
                let room = runewatt_plugin_sdk::util::percent_encode(destination);
                let base = format!("{}/_matrix/client/v3/rooms/{room}", self.matrix_base);
                let encryption = self.send(Request::get(format!("{base}/state/m.room.encryption")).bearer(&self.credential))?;
                if encryption.ok() { return Err(Error::msg("This room is encrypted. Encrypted Matrix rooms are not supported yet; no message was sent")); }
                let state: Value = runewatt_plugin_sdk::serde_json::from_slice(&encryption.body).unwrap_or(Value::Null);
                if encryption.status != 404 || state["errcode"] != "M_NOT_FOUND" {
                    return Err(Error::msg("Could not check Matrix room encryption. Check the access token and room membership; no message was sent"));
                }
                let mut random = [0u8; 16];
                getrandom::fill(&mut random).map_err(|_| Error::msg("Could not create a message ID; no message was sent"))?;
                let txn: String = random.iter().map(|b| format!("{b:02x}")).collect();
                (Request::put(format!("{base}/send/m.room.message/{txn}")).bearer(&self.credential)
                    .json(&json!({"msgtype":"m.text", "body":text}))?, "event_id")
            }
        };
        let response = self.send(request)?;
        if !response.ok() {
            return Err(status_error(response.status));
        }
        if self.provider == Provider::Slack && self.webhook {
            if response.status != 200 || std::str::from_utf8(&response.body).ok().map(str::trim) != Some("ok") {
                return Err(Error::msg(
                    "Slack did not confirm the webhook message. Check the webhook and its channel; delivery is unconfirmed",
                ));
            }
            return Ok(Some(json!({"accepted":true})));
        }
        let body: Value = runewatt_plugin_sdk::serde_json::from_slice(&response.body)
            .map_err(|_| Error::msg("The service returned an unreadable response; delivery is unconfirmed"))?;
        if matches!(self.provider, Provider::Telegram | Provider::Slack) && body["ok"] != true {
            let hint = match body["error"].as_str().unwrap_or("") {
                "invalid_auth" | "not_authed" | "token_revoked" | "account_inactive" => "Check the bot token",
                "channel_not_found" | "not_in_channel" | "is_archived" => {
                    "Check the channel ID and invite the bot to that channel"
                }
                "missing_scope" => "Give the Slack bot the chat:write permission and reinstall it in your workspace",
                "ratelimited" => "Rate limited; try again later",
                _ => match body["error_code"].as_u64() {
                    Some(401 | 403) => "Check the bot token and permission to send to this chat",
                    Some(429) => "Rate limited; try again later",
                    _ => "Check the credentials, destination and bot membership",
                },
            };
            return Err(Error::msg(format!("The service rejected the notification. {hint}")));
        }
        let confirmed = if self.provider == Provider::Telegram {
            body[field]["message_id"].is_i64()
        } else {
            body[field].as_str().is_some_and(|s| !s.is_empty())
        };
        if !confirmed {
            return Err(Error::msg("The service did not confirm the message; delivery is unconfirmed"));
        }
        Ok(Some(json!({"accepted":true})))
    }
    fn send(&self, request: Request) -> Result<Response> {
        (self.send_request)(request.timeout(Duration::from_secs(10)))
            .map_err(|_| Error::msg("Could not confirm delivery. Check network access and plugin permissions before retrying; the message may already have been sent"))
    }
}

fn status_error(status: u16) -> Error {
    let hint = match status {
        401 | 403 => "Check the credentials and permission to send to this destination",
        404 => "Check the destination and webhook settings",
        429 => "Rate limited; try again later",
        300..=399 => "Use the final server URL; redirects are not followed",
        500..=599 => "The service is having trouble; delivery is unconfirmed",
        _ => "Check the destination and message settings",
    };
    Error::msg(format!("Notification request failed (HTTP {status}). {hint}"))
}
