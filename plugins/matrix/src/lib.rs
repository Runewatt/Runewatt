//! Text notifications with explicit Matrix device setup and verified-recipient encryption.
mod api;
mod auth;
mod crypto;
mod keys;
use api::{Api, enc};
use crypto::Store;
use runewatt_plugin_sdk::{
    http::Request,
    lan::Trust,
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, time::Instant};

struct Matrix {
    login: auth::Login,
    api: Api,
    room: String,
    approved: BTreeSet<String>,
    config_error: Option<String>,
    status: Entity,
    choices: Vec<Value>,
}
fn room_id(s: &str) -> bool {
    s.starts_with('!') && s.contains(':') && s.len() <= 255 && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}
fn text(config: &Config, key: &str) -> String {
    config.0.get(key).and_then(Value::as_str).unwrap_or("").trim().to_owned()
}
impl Matrix {
    fn report(&mut self, state: &str, detail: &str) -> Result<()> {
        self.status.set(state, json!({"error":detail,"config_choices":{"verified_devices":self.choices}}))?;
        Ok(())
    }
    fn checked(&self) -> Result<()> {
        if let Some(error) = &self.config_error { Err(Error::invalid(error)) } else { Ok(()) }
    }
    fn encryption(&self, room: &str, deadline: Instant) -> Result<Option<Value>> {
        let digest = Sha256::digest(json!([self.api.base, room]).to_string().as_bytes());
        let key = format!("matrix_encrypted:{}", digest.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let (status, body) =
            self.api.request("GET", &format!("/rooms/{}/state/m.room.encryption", enc(room)), None, deadline)?;
        if (200..300).contains(&status) {
            // Encryption is sticky even before this instance has a prepared device.
            if storage::get(&key)?.is_none() {
                if storage::list_keys("matrix_encrypted:")?.len() >= 32 {
                    return Err(Error::invalid("Matrix encrypted room tracking limit reached; no message was sent"));
                }
                storage::set(&key, b"encrypted")?;
            }
            if body["algorithm"] != keys::MEGOLM {
                return Err(Error::invalid("This Matrix encryption algorithm is unsupported; no message was sent"));
            }
            for field in ["rotation_period_ms", "rotation_period_msgs"] {
                if body.get(field).is_some_and(|v| v.as_u64().is_none_or(|v| v == 0)) {
                    return Err(Error::invalid("Invalid Matrix room rotation settings; no message was sent"));
                }
            }
            return Ok(Some(body));
        }
        if status != 404 || body["errcode"] != "M_NOT_FOUND" || storage::get(&key)?.is_some() {
            return Err(Error::invalid(
                "Could not check Matrix room encryption. Encrypted rooms never fall back to plaintext; no message was sent",
            ));
        }
        Ok(None)
    }
    fn whoami(&self, deadline: Instant) -> Result<(String, Option<String>)> {
        let me = self.api.json("GET", "/account/whoami", None, deadline)?;
        let user = me["user_id"]
            .as_str()
            .filter(|s| keys::user(s))
            .ok_or_else(|| Error::invalid("Matrix did not verify the access token; no message was sent"))?
            .to_owned();
        let device = me["device_id"].as_str().filter(|s| keys::device_id(s)).map(str::to_owned);
        Ok((user, device))
    }
    fn member(&self, room: &str, user: &str, deadline: Instant) -> Result<()> {
        let member =
            self.api.json("GET", &format!("/rooms/{}/state/m.room.member/{}", enc(room), enc(user)), None, deadline)?;
        if member["membership"] != "join" {
            return Err(Error::invalid("The Matrix account must join the configured room first; no message was sent"));
        }
        Ok(())
    }
    fn devices(
        &mut self,
        room: &str,
        user: &str,
        device: &str,
        deadline: Instant,
    ) -> Result<(Value, Vec<keys::Device>, String)> {
        let response =
            self.api.json("GET", &format!("/rooms/{}/members?membership=join", enc(room)), None, deadline)?;
        let events = response["chunk"]
            .as_array()
            .filter(|e| e.len() <= 32)
            .ok_or("Matrix did not return bounded room membership; no message was sent")?;
        let mut joined = std::collections::BTreeMap::new();
        for event in events {
            let user = event["state_key"].as_str().filter(|s| keys::user(s)).ok_or("Invalid Matrix room member")?;
            let id = event["event_id"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 255 && !s.chars().any(char::is_control))
                .ok_or("Matrix membership event has no valid ID")?;
            if event["type"] != "m.room.member"
                || event["content"]["membership"] != "join"
                || joined.insert(user.to_owned(), id.to_owned()).is_some()
            {
                return Err(Error::invalid("Matrix membership snapshot is inconsistent; no message was sent"));
            }
        }
        if !joined.contains_key(user) {
            return Err(Error::invalid(
                "Encrypted notifications need complete membership for a room of at most 32 users; no message was sent",
            ));
        }
        let members: BTreeSet<_> = joined.keys().cloned().collect();
        let mut query = json!({});
        for user in &members {
            query[user] = json!([]);
        }
        let reply =
            self.api.json("POST", "/keys/query", Some(&json!({"device_keys":query,"timeout":5000})), deadline)?;
        let devices = keys::parse_devices(&reply, &members, user, device)?;
        self.choices = devices.iter().map(keys::Device::choice).collect();
        Ok((reply, devices, json!(joined).to_string()))
    }
    fn verify_recipients(&self, devices: &[keys::Device]) -> Result<()> {
        if devices.is_empty() {
            return Err(Error::invalid("No recipient encryption devices were found; no message was sent"));
        }
        if devices.iter().any(|d| !self.approved.contains(&d.pin())) {
            return Err(Error::invalid(
                "Compare recipient fingerprints in their trusted Matrix clients, select the matching devices in Settings and save. New or changed devices need approval; no message was sent",
            ));
        }
        Ok(())
    }
    fn send(&mut self, call: &ServiceCall) -> Result<Option<Value>> {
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
        let body = if title.is_empty() { message.to_owned() } else { format!("{title}\n\n{message}") };
        if body.encode_utf16().count() > 4000 {
            return Err(Error::invalid("Title and message together exceed the 4000 character limit"));
        }
        let room = match data.get("destination") {
            None => self.room.clone(),
            Some(Value::String(s)) if s.trim().is_empty() => self.room.clone(),
            Some(Value::String(s)) if room_id(s) => s.clone(),
            _ => return Err(Error::invalid("Enter a valid destination ID")),
        };
        let deadline = api::deadline();
        let (event, content) = if let Some(settings) = self.encryption(&room, deadline)? {
            if !Store::any_prepared(&self.api.base)? {
                return Err(Error::invalid(
                    "This room is encrypted. Choose Prepare encryption with a dedicated Matrix device token first; no message was sent",
                ));
            }
            let (user, device) = self.whoami(deadline)?;
            let device = device.ok_or_else(|| {
                Error::invalid("Encrypted notifications need a dedicated Matrix device token; no message was sent")
            })?;
            let mut store = Store::load(&self.api.base, &user, &device)?.ok_or_else(|| {
                Error::invalid("Prepare encryption for this Matrix account and device first; no message was sent")
            })?;
            let (query, devices, membership) = self.devices(&room, &user, &device, deadline)?;
            store.ready(&query)?;
            self.verify_recipients(&devices)?;
            (
                "m.room.encrypted",
                store.encrypt(
                    &self.api,
                    crypto::RoomContext { id: &room, settings: &settings, membership: &membership },
                    &devices,
                    &body,
                    deadline,
                )?,
            )
        } else {
            ("m.room.message", json!({"msgtype":"m.text","body":body}))
        };
        let reply = self.api.json(
            "PUT",
            &format!("/rooms/{}/send/{event}/{}", enc(&room), api::txn()?),
            Some(&content),
            deadline,
        )?;
        if reply["event_id"].as_str().is_none_or(str::is_empty) {
            return Err(Error::unavailable("Matrix did not confirm delivery; delivery is unconfirmed"));
        }
        Ok(Some(json!({"accepted":true})))
    }
    fn setup(&mut self, call: &ServiceCall) -> Result<Option<Value>> {
        if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|m| !m.is_empty()) {
            return Err(Error::invalid(
                "Setup actions use the configured destination and accept no fields or entity targets",
            ));
        }
        if call.service == "test_delivery" {
            let mut send = call.clone();
            send.service = "send".into();
            send.data = json!({"message":"Runewatt test notification."});
            self.send(&send)?;
            self.report("connected", "The service accepted the test notification. This does not confirm it was read.")?;
            return Ok(Some(json!({"status":"connected"})));
        }
        let deadline = api::deadline();
        let (user, device) = self.whoami(deadline)?;
        let room = self.room.clone();
        self.member(&room, &user, deadline)?;
        let encrypted = self.encryption(&room, deadline)?;
        if encrypted.is_none() {
            if call.service != "test_connection" {
                return Err(Error::invalid("The configured room is unencrypted; encryption preparation is not needed"));
            }
            self.report("connected","Credentials and destination access checked. No message was sent; use Send test notification to verify delivery.")?;
            return Ok(Some(json!({"status":"connected"})));
        }
        let device = device.ok_or_else(|| {
            Error::invalid(
                "Encrypted notifications need a token tied to a new dedicated Matrix device; no message was sent",
            )
        })?;
        let (query, devices, _) = self.devices(&room, &user, &device, deadline)?;
        let store = match call.service.as_str() {
            "prepare_encryption" => Some(Store::prepare(&self.api, &user, &device, &query, deadline)?),
            "renew_sessions" => {
                let mut store = Store::load(&self.api.base, &user, &device)?
                    .ok_or_else(|| Error::invalid("Prepare encryption first"))?;
                store.ready(&query)?;
                store.rotate()?;
                Some(store)
            }
            _ => Store::load(&self.api.base, &user, &device)?,
        };
        let Some(store) = store else {
            return Err(Error::invalid(
                "Choose Prepare encryption to publish a new dedicated device identity, then verify recipient fingerprints; no message was sent",
            ));
        };
        // Prepare may have just uploaded keys absent from the earlier query.
        if call.service != "prepare_encryption" {
            store.ready(&query)?;
        }
        let fingerprint = store.fingerprint()?;
        if let Err(error) = self.verify_recipients(&devices) {
            self.report("needs_setup", &format!("Encryption device {device}; fingerprint {fingerprint}. {error}"))?;
            return if call.service == "test_connection" {
                Err(error)
            } else {
                Ok(Some(json!({"status":"needs_setup"})))
            };
        }
        self.report(
            "connected",
            &format!("Encrypted delivery ready. Device {device}; fingerprint {fingerprint}. No message was sent."),
        )?;
        Ok(Some(json!({"status":"connected"})))
    }
}
impl Plugin for Matrix {
    fn init(config: Config) -> Result<Self> {
        let homeserver = config.0.get("homeserver").and_then(Value::as_str).unwrap_or("https://matrix.org");
        let local = config.0.get("local").and_then(Value::as_bool).unwrap_or(false);
        if homeserver.len() > 2048 || homeserver.chars().any(char::is_control) {
            return Err(Error::invalid("Enter a homeserver URL without control characters, at most 2048 bytes"));
        }
        let url = url::Url::parse(homeserver)
            .map_err(|_| Error::invalid("Enter the homeserver's client API base URL, such as https://matrix.org"))?;
        if url.host_str().is_none_or(|s| s.contains('*'))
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
        let login = auth::Login::from_config(&config);
        let base = url.as_str().trim_end_matches('/').to_owned();
        let token = if login.method == "password" { login.saved_token(&base) } else { text(&config, "access_token") };
        let room = text(&config, "room_id");
        let mut config_error = if !matches!(login.method.as_str(), "password" | "token") {
            Some("Choose Password or Access token as the sign-in method".into())
        } else if !auth::token_ok(&token) {
            Some(if login.method == "password" {
                "Save your username and password, then choose Sign in".into()
            } else {
                "Enter a valid access token".into()
            })
        } else if !room_id(&room) {
            Some("Set a valid room_id in the plugin settings".into())
        } else {
            None
        };
        let approved = match config.0.get("verified_devices") {
            None => BTreeSet::new(),
            Some(Value::Array(values)) if values.len() <= 64 => {
                let mut set = BTreeSet::new();
                for v in values {
                    if let Some(s) = v.as_str().filter(|s| s.len() <= 512) {
                        set.insert(s.to_owned());
                    } else {
                        config_error = Some("Choose valid recipient devices in Settings".into());
                    }
                }
                set
            }
            _ => {
                config_error = Some("Choose at most 64 recipient devices in Settings".into());
                BTreeSet::new()
            }
        };
        ServiceDef::new("matrix","send").name("Send notification").description("Send a text notification. Success means Matrix accepted it, not that it was read.")
            .schema(json!({"type":"object","additionalProperties":false,"required":["message"],"properties":{
                "message":{"type":"string","title":"Message","minLength":1,"maxLength":4000},"title":{"type":"string","title":"Title","maxLength":200},
                "destination":{"type":"string","title":"Destination (optional)","maxLength":255}}})).response(ResponseSupport::Optional).register()?;
        for (service, name, description) in [
            (
                "sign_in",
                "Sign in",
                "Create a dedicated Matrix device using the password sign-in offered by this homeserver. No room message is sent.",
            ),
            (
                "test_connection",
                "Test connection",
                "Check credentials, room access and recipient encryption devices without sending a message.",
            ),
            ("test_delivery", "Send test notification", "Send one Runewatt test notification. No automatic retry."),
            (
                "prepare_encryption",
                "Prepare encryption",
                "Publish keys for a new dedicated Matrix device. Existing client keys are never replaced; no room message is sent.",
            ),
            (
                "renew_sessions",
                "Renew encryption sessions",
                "Keep this device identity and start fresh delivery sessions on the next notification. No message is sent.",
            ),
        ] {
            ServiceDef::new("matrix", service)
                .name(name)
                .description(description)
                .schema(json!({"type":"object","additionalProperties":false}))
                .response(ResponseSupport::Optional)
                .register()?;
        }
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("Notification connection").diagnostic(),
            if config_error.is_some() { "needs_setup" } else { "installed" },
            json!({"error":config_error}),
        )?;
        Ok(Self {
            login,
            api: Api::new(
                url.as_str().trim_end_matches('/').into(),
                token,
                if local { |r| r.send_lan(Trust::PublicRoots) } else { Request::send },
            ),
            room,
            approved,
            config_error,
            status,
            choices: vec![],
        })
    }
    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("matrix", "sign_in") {
            if !call.entity_ids.is_empty() || call.data.as_object().is_none_or(|m| !m.is_empty()) {
                return Err(Error::invalid(
                    "Sign in uses the credentials in Settings and accepts no fields or entity targets",
                ));
            }
            match self.login.sign_in(&mut self.api) {
                Ok(()) => {
                    self.config_error = if room_id(&self.room) {
                        None
                    } else {
                        Some("Set a valid room_id in the plugin settings".into())
                    };
                    self.choices.clear();
                    self.report("needs_setup","Signed in with a new dedicated device. Test the connection, then choose Prepare encryption for an encrypted room and verify recipient fingerprints. You can clear the password from Settings after signing in.")?;
                    return Ok(Some(json!({"status":"needs_setup"})));
                }
                Err(error) => {
                    self.report("needs_setup", &error.to_string())?;
                    return Err(error);
                }
            }
        }
        self.checked()?;
        let result = if call.is("matrix", "send") {
            self.send(&call)
        } else if ["test_connection", "test_delivery", "prepare_encryption", "renew_sessions"]
            .iter()
            .any(|name| call.is("matrix", name))
        {
            self.setup(&call)
        } else {
            Err(call.unsupported())
        };
        if let Err(error) = &result {
            let state = if matches!(error, Error::Host(runewatt_plugin_sdk::HostError::Invalid(_))) {
                "needs_setup"
            } else {
                "unavailable"
            };
            self.report(state, &error.to_string())?;
        }
        result
    }
}
export_plugin!(Matrix);
