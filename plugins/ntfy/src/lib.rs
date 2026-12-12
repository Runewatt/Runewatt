//! ntfy text notifications. No implicit sends, redirects or retries.
mod setup;
use runewatt_plugin_sdk::{
    http::Request,
    lan::Trust,
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use std::time::Duration;

struct Ntfy {
    status: Option<Entity>,
    config_error: Option<String>,
    server: String,
    local: bool,
    topic: String,
    token: String,
}

fn topic_ok(topic: &str) -> bool {
    !topic.is_empty() && topic.len() <= 64 && topic.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

impl Ntfy {
    fn configured(config: Config) -> Result<Self> {
        let server = config.0.get("server").and_then(Value::as_str).unwrap_or("https://ntfy.sh");
        let local = config.0.get("local").and_then(Value::as_bool).unwrap_or(false);
        if server.chars().any(char::is_control) {
            return Err(Error::invalid("Enter a server URL without control characters"));
        }
        let mut url = url::Url::parse(server)
            .map_err(|_| Error::invalid("Enter the ntfy server URL, such as https://ntfy.sh"))?;
        if url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !(url.scheme() == "https" || (local && url.scheme() == "http"))
        {
            return Err(Error::invalid(
                "Use an HTTPS server URL without credentials, query or fragment. Local servers also support HTTP",
            ));
        }
        let path = format!("{}/", url.path().trim_end_matches('/'));
        url.set_path(&path);
        let topic = config.0.get("topic").and_then(Value::as_str).unwrap_or("").to_owned();
        if !topic_ok(&topic) {
            return Err(Error::invalid("Set a topic using 1–64 letters, numbers, underscores or dashes"));
        }
        let token = config.0.get("access_token").and_then(Value::as_str).unwrap_or("").trim().to_owned();
        if token.len() > 8192
            || !token.is_ascii()
            || token.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return Err(Error::invalid("Enter a valid ntfy access token, or leave it empty for anonymous publishing"));
        }
        ServiceDef::new("ntfy", "send").name("Send notification")
            .description("Send a text notification. Success means the ntfy server accepted it, not that someone read it.")
            .schema(json!({"type":"object", "additionalProperties":false, "required":["message"], "properties":{
                "message":{"type":"string","title":"Message","minLength":1,"maxLength":4096},
                "title":{"type":"string","title":"Title","maxLength":200},
                "topic":{"type":"string","title":"Topic (optional)","description":"Leave unset to use the topic in settings.","minLength":1,"maxLength":64},
                "priority":{"type":"integer","title":"Priority","minimum":1,"maximum":5,"default":3}
            }})).response(ResponseSupport::Optional).register()?;
        Ok(Self { server: url.into(), local, topic, token, status: None, config_error: None })
    }

    fn deliver(&self, call: ServiceCall) -> Result<Option<Value>> {
        if !call.is("ntfy", "send") {
            return Err(call.unsupported());
        }
        if !call.entity_ids.is_empty() {
            return Err(Error::invalid("Use topic in the action data, not entity targets"));
        }
        let data = call.data.as_object().ok_or_else(|| Error::invalid("Enter a message"))?;
        if data.keys().any(|k| !matches!(k.as_str(), "message" | "title" | "topic" | "priority")) {
            return Err(Error::invalid("Unknown notification field"));
        }
        let message = data
            .get("message")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty() && s.len() <= 4096)
            .ok_or_else(|| Error::invalid("Enter a message of at most 4096 UTF-8 bytes"))?;
        let title = match data.get("title") {
            None => "",
            Some(Value::String(s)) if s.chars().count() <= 200 => s,
            _ => return Err(Error::invalid("Title must be text of at most 200 characters")),
        };
        let topic = match data.get("topic") {
            None => &self.topic,
            Some(Value::String(s)) if topic_ok(s) => s,
            _ => return Err(Error::invalid("Use a topic of 1–64 letters, numbers, underscores or dashes")),
        };
        let priority = match data.get("priority") {
            None => 3,
            Some(p) if p.as_u64().is_some_and(|p| (1..=5).contains(&p)) => p.as_u64().unwrap(),
            _ => return Err(Error::invalid("Priority must be a whole number from 1 to 5")),
        };
        let mut req = Request::post(&self.server)
            .json(&json!({"topic":topic,"message":message,"title":title,"priority":priority}))?
            .timeout(Duration::from_secs(10));
        if !self.token.is_empty() {
            req = req.bearer(&self.token);
        }
        let response = if self.local { req.send_lan(Trust::PublicRoots) } else { req.send() }
            .map_err(|_| Error::msg("Could not confirm delivery. Check the server address, local-server setting and plugin permissions before retrying; the message may already have been sent"))?;
        if !response.ok() {
            let hint = match response.status {
                401 | 403 => "Check the access token and permission to publish to this topic",
                404 => "Check the server URL and topic",
                413 => "The server rejected the message size",
                429 => "Rate limited; try again later",
                300..=399 => "Use the server's final URL; redirects are not followed",
                500..=599 => "The server is having trouble; delivery is unconfirmed",
                _ => "Check the topic and message settings",
            };
            return Err(Error::msg(format!("ntfy request failed (HTTP {}). {hint}", response.status)));
        }
        let body: Value = runewatt_plugin_sdk::serde_json::from_slice(&response.body)
            .map_err(|_| Error::msg("ntfy returned an unreadable response; delivery is unconfirmed"))?;
        if body["event"] != "message"
            || body["topic"] != topic.as_str()
            || body["id"].as_str().is_none_or(str::is_empty)
        {
            return Err(Error::msg("ntfy did not confirm the message for this topic; delivery is unconfirmed"));
        }
        Ok(Some(json!({"accepted":true})))
    }
}

impl Plugin for Ntfy {
    fn init(config: Config) -> Result<Self> {
        let mut notifier = match Self::configured(config) {
            Ok(notifier) => notifier,
            Err(Error::Host(runewatt_plugin_sdk::HostError::Invalid(error))) => Self {
                server: String::new(),
                local: false,
                topic: String::new(),
                token: String::new(),
                status: None,
                config_error: Some(error),
            },
            Err(error) => return Err(error),
        };
        notifier.register_setup()?;
        Ok(notifier)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("ntfy", "test_connection") || call.is("ntfy", "test_delivery") {
            return self.setup_call(call);
        }
        if let Some(error) = &self.config_error {
            return Err(Error::invalid(error));
        }
        self.deliver(call)
    }
}

export_plugin!(Ntfy);
