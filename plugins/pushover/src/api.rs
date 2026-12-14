//! The Pushover Message API as data: settings, the form for one message and what the answer
//! means. No host calls here, so it all runs in native unit tests.
//! Reference: https://pushover.net/api (messages) and https://pushover.net/api#verification.
use runewatt_plugin_sdk::serde_json::{Map, Value};

pub const MESSAGES_URL: &str = "https://api.pushover.net/1/messages.json";
pub const VALIDATE_URL: &str = "https://api.pushover.net/1/users/validate.json";

/// Pushover's documented limits.
pub const MESSAGE_MAX: usize = 1024;
pub const TITLE_MAX: usize = 250;
pub const URL_MAX: usize = 512;
pub const URL_TITLE_MAX: usize = 100;
const SOUND_MAX: usize = 20;
const DEVICE_NAME_MAX: usize = 25;
const DEVICES_MAX: usize = 10;
/// Emergency priority: retry at least every 30 seconds, for at most 3 hours.
pub const RETRY_MIN: u64 = 30;
pub const EXPIRE_MAX: u64 = 10_800;
/// Used for emergency priority when the action leaves retry or expire out.
pub const RETRY_DEFAULT: u64 = 60;
pub const EXPIRE_DEFAULT: u64 = 3_600;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub token: String,
    pub user: String,
}

/// App tokens and user or group keys are 30 letters and digits.
pub fn key_ok(key: &str) -> bool {
    key.len() == 30 && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn text<'a>(config: &'a Value, key: &str) -> &'a str {
    config.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

pub fn settings(config: &Value) -> Result<Settings, String> {
    let token = text(config, "app_token");
    if !key_ok(token) {
        return Err("Enter the 30-character API token of your Pushover application".into());
    }
    let user = text(config, "user_key");
    if !key_ok(user) {
        return Err("Enter your 30-character Pushover user key or a group key".into());
    }
    Ok(Settings { token: token.into(), user: user.into() })
}

fn sound_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= SOUND_MAX && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

/// One or more device names, comma separated.
pub fn devices_ok(s: &str) -> bool {
    let names: Vec<&str> = s.split(',').collect();
    names.len() <= DEVICES_MAX
        && names.iter().all(|n| {
            !n.is_empty()
                && n.len() <= DEVICE_NAME_MAX
                && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
}

fn url_ok(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    s.chars().count() <= URL_MAX
        && (lower.starts_with("https://") || lower.starts_with("http://"))
        && s.len() > "https://".len()
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn optional_text<'a>(data: &'a Map<String, Value>, key: &str, max: usize, what: &str) -> Result<&'a str, String> {
    match data.get(key) {
        None => Ok(""),
        Some(Value::String(s)) if s.chars().count() <= max => Ok(s.trim()),
        _ => Err(format!("{what} must be text of at most {max} characters")),
    }
}

fn whole(data: &Map<String, Value>, key: &str) -> Result<Option<i64>, String> {
    match data.get(key) {
        None => Ok(None),
        Some(v) => v.as_i64().map(Some).ok_or_else(|| format!("{key} must be a whole number")),
    }
}

/// The form fields for one message, without the token and user key (the caller adds them).
pub fn message(data: &Value) -> Result<Vec<(&'static str, String)>, String> {
    let data = data.as_object().ok_or("Enter a message")?;
    const KNOWN: &[&str] = &["message", "title", "priority", "retry", "expire", "sound", "device", "url", "url_title"];
    if let Some(k) = data.keys().find(|k| !KNOWN.contains(&k.as_str())) {
        return Err(format!("Unknown notification field {k:?}"));
    }
    let message = data
        .get("message")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.chars().count() <= MESSAGE_MAX)
        .ok_or_else(|| format!("Enter a message of at most {MESSAGE_MAX} characters"))?;
    let mut form = vec![("message", message.to_owned())];
    let title = optional_text(data, "title", TITLE_MAX, "Title")?;
    if !title.is_empty() {
        form.push(("title", title.into()));
    }
    let priority = match whole(data, "priority")? {
        None => 0,
        Some(p @ -2..=2) => p,
        Some(_) => return Err("Priority must be a whole number from -2 to 2".into()),
    };
    let (retry, expire) = (whole(data, "retry")?, whole(data, "expire")?);
    if priority == 2 {
        let retry = retry.unwrap_or(RETRY_DEFAULT as i64);
        let expire = expire.unwrap_or(EXPIRE_DEFAULT as i64);
        if !(RETRY_MIN as i64..=EXPIRE_MAX as i64).contains(&retry) {
            return Err(format!("Retry must be from {RETRY_MIN} to {EXPIRE_MAX} seconds"));
        }
        if !(1..=EXPIRE_MAX as i64).contains(&expire) {
            return Err(format!("Expire must be from 1 to {EXPIRE_MAX} seconds (3 hours)"));
        }
        form.extend([("priority", "2".into()), ("retry", retry.to_string()), ("expire", expire.to_string())]);
    } else {
        if retry.is_some() || expire.is_some() {
            return Err("Retry and expire apply only to emergency priority (2)".into());
        }
        if priority != 0 {
            form.push(("priority", priority.to_string()));
        }
    }
    let sound = optional_text(data, "sound", SOUND_MAX, "Sound")?;
    if !sound.is_empty() {
        if !sound_ok(sound) {
            return Err("Use a Pushover sound name, such as pushover, siren or none".into());
        }
        form.push(("sound", sound.into()));
    }
    let device = optional_text(data, "device", 512, "Device")?;
    if !device.is_empty() {
        if !devices_ok(device) {
            return Err(format!(
                "Use up to {DEVICES_MAX} device names separated by commas, each up to {DEVICE_NAME_MAX} letters, numbers, underscores or dashes"
            ));
        }
        form.push(("device", device.into()));
    }
    let url = optional_text(data, "url", URL_MAX, "URL")?;
    if !url.is_empty() {
        if !url_ok(url) {
            return Err(format!("Use an http:// or https:// link of at most {URL_MAX} characters"));
        }
        form.push(("url", url.into()));
    }
    let url_title = optional_text(data, "url_title", URL_TITLE_MAX, "Link title")?;
    if !url_title.is_empty() {
        if url.is_empty() {
            return Err("A link title needs a url".into());
        }
        form.push(("url_title", url_title.into()));
    }
    if form.iter().any(|(_, v)| v.contains('\0')) {
        return Err("Notification text can't contain NUL characters".into());
    }
    Ok(form)
}

/// What a rejected request means, without repeating Pushover's text (it can name the
/// fields' values).
fn hint(status: u16, body: &Value) -> &'static str {
    let invalid = |k: &str| body.get(k).and_then(Value::as_str) == Some("invalid");
    if invalid("token") {
        "Check the application API token"
    } else if invalid("user") {
        "Check the user or group key, and that it has an active device"
    } else if invalid("device") {
        "Check the device names; they must be devices on this Pushover account"
    } else if invalid("sound") {
        "Check the sound name"
    } else {
        match status {
            429 => {
                "The application's monthly message limit is used up; try again next month or upgrade the app's limit"
            }
            401 | 403 => "Check the application API token",
            500..=599 => "Pushover is having trouble; delivery is unconfirmed",
            300..=399 => "Pushover answered with a redirect, which isn't followed",
            _ => "Check the user key, device, sound and message settings",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// Settings or message fields Pushover refused: fix them before trying again.
    Rejected(String),
    /// Pushover didn't confirm; the message may or may not have been sent.
    Unconfirmed(String),
}

fn parse(body: &[u8]) -> Value {
    if body.len() > 64 * 1024 {
        return Value::Null;
    }
    runewatt_plugin_sdk::serde_json::from_slice(body).unwrap_or(Value::Null)
}

/// A send's answer: the receipt for an emergency-priority message, if any.
pub fn sent(status: u16, body: &[u8]) -> Result<Option<String>, Failure> {
    let body = parse(body);
    if status == 200 && body["status"] == 1 && body["request"].as_str().is_some_and(|r| !r.is_empty()) {
        let receipt = body["receipt"]
            .as_str()
            .filter(|r| !r.is_empty() && r.len() <= 64 && r.bytes().all(|b| b.is_ascii_alphanumeric()))
            .map(str::to_owned);
        return Ok(receipt);
    }
    if status == 200 {
        return Err(Failure::Unconfirmed("Pushover did not confirm the message; delivery is unconfirmed".into()));
    }
    let text = format!("Pushover refused the notification (HTTP {status}). {}", hint(status, &body));
    if (400..500).contains(&status) && status != 429 {
        Err(Failure::Rejected(text))
    } else {
        Err(Failure::Unconfirmed(text))
    }
}

/// A user-key check's answer: how many active devices the user or group has.
pub fn validated(status: u16, body: &[u8]) -> Result<usize, Failure> {
    let body = parse(body);
    if status == 200 && body["status"] == 1 {
        return Ok(body["devices"].as_array().map_or(0, Vec::len));
    }
    let text = format!("Pushover did not verify the settings (HTTP {status}). {}", hint(status, &body));
    if (400..500).contains(&status) && status != 429 {
        Err(Failure::Rejected(text))
    } else {
        Err(Failure::Unconfirmed(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::serde_json::json;

    const TOKEN: &str = "azGDORePK8gMaC0QOYAMyEEuzJnyUi";
    const USER: &str = "uQiRzpo4DXghDmr9QzzfQu27cmVRsG";

    fn fields(data: Value) -> Result<Vec<(&'static str, String)>, String> {
        message(&data)
    }

    #[test]
    fn settings_need_both_keys_in_pushover_format() {
        assert_eq!(
            settings(&json!({"app_token":TOKEN, "user_key":format!(" {USER} ")})),
            Ok(Settings { token: TOKEN.into(), user: USER.into() })
        );
        for bad in [
            json!({}),
            json!({"app_token":TOKEN}),
            json!({"app_token":"short", "user_key":USER}),
            json!({"app_token":format!("{TOKEN}x"), "user_key":USER}),
            json!({"app_token":TOKEN, "user_key":"uQiRzpo4DXghDmr9QzzfQu27cmVR\nG"}),
            json!({"app_token":TOKEN, "user_key":"uQiRzpo4DXghDmr9QzzfQu27cmVR-G"}),
            json!({"app_token":7, "user_key":USER}),
        ] {
            assert!(settings(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_plain_message_sends_only_what_was_given() {
        assert_eq!(fields(json!({"message":"Door open"})).unwrap(), vec![("message", "Door open".to_owned())]);
        let all = fields(json!({
            "message":"Leak in the basement 💧", "title":" Water ", "priority":1, "sound":"siren",
            "device":"iphone,pixel_8", "url":"https://example.com/cam?id=1", "url_title":"Camera"
        }))
        .unwrap();
        assert_eq!(
            all,
            vec![
                ("message", "Leak in the basement 💧".into()),
                ("title", "Water".into()),
                ("priority", "1".into()),
                ("sound", "siren".into()),
                ("device", "iphone,pixel_8".into()),
                ("url", "https://example.com/cam?id=1".into()),
                ("url_title", "Camera".into()),
            ]
        );
        // Normal priority is Pushover's default, so it isn't sent; quiet ones are.
        assert_eq!(fields(json!({"message":"m", "priority":0})).unwrap().len(), 1);
        assert!(fields(json!({"message":"m", "priority":-2})).unwrap().contains(&("priority", "-2".into())));
    }

    #[test]
    fn emergency_priority_carries_retry_and_expire_within_limits() {
        let f = fields(json!({"message":"Smoke", "priority":2})).unwrap();
        assert!(f.contains(&("priority", "2".into())));
        assert!(f.contains(&("retry", "60".into())) && f.contains(&("expire", "3600".into())));
        let f = fields(json!({"message":"Smoke", "priority":2, "retry":30, "expire":10800})).unwrap();
        assert!(f.contains(&("retry", "30".into())) && f.contains(&("expire", "10800".into())));
        for bad in [
            json!({"message":"m", "priority":2, "retry":29}),
            json!({"message":"m", "priority":2, "retry":10801}),
            json!({"message":"m", "priority":2, "expire":10801}),
            json!({"message":"m", "priority":2, "expire":0}),
            json!({"message":"m", "priority":2, "retry":"60"}),
            json!({"message":"m", "priority":1, "retry":60}),
            json!({"message":"m", "expire":60}),
        ] {
            assert!(fields(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn bad_fields_are_refused_before_sending() {
        let eleven_devices = ["d"; 11].join(",");
        for bad in [
            json!("text"),
            json!({}),
            json!({"message":"   "}),
            json!({"message":"x".repeat(MESSAGE_MAX + 1)}),
            json!({"message":"m", "title":"t".repeat(TITLE_MAX + 1)}),
            json!({"message":"m", "priority":3}),
            json!({"message":"m", "priority":-3}),
            json!({"message":"m", "priority":1.5}),
            json!({"message":"m", "sound":"no spaces"}),
            json!({"message":"m", "sound":"s".repeat(21)}),
            json!({"message":"m", "device":"phone,"}),
            json!({"message":"m", "device":"my phone"}),
            json!({"message":"m", "device":"d".repeat(26)}),
            json!({"message":"m", "device":eleven_devices}),
            json!({"message":"m", "url":"javascript:alert(1)"}),
            json!({"message":"m", "url":"https://exa mple.com"}),
            json!({"message":"m", "url":"https://"}),
            json!({"message":"m", "url_title":"Camera"}),
            json!({"message":"m", "token":TOKEN}),
            json!({"message":"m", "user":USER}),
            json!({"message":"m", "html":1}),
            json!({"message":"a\0b"}),
        ] {
            assert!(fields(bad.clone()).is_err(), "{bad}");
        }
        // Exactly at the limits is fine, counted in characters.
        assert!(fields(json!({"message":"é".repeat(MESSAGE_MAX), "title":"t".repeat(TITLE_MAX)})).is_ok());
    }

    #[test]
    fn answers_are_read_without_echoing_pushover_text() {
        assert_eq!(sent(200, br#"{"status":1,"request":"5042853c-402d-4a18-abcb-168734a801de"}"#), Ok(None));
        assert_eq!(
            sent(200, br#"{"status":1,"request":"r","receipt":"rLqVuqTRh62UzxtmqiaLzQmVcPgiCy"}"#),
            Ok(Some("rLqVuqTRh62UzxtmqiaLzQmVcPgiCy".into()))
        );
        assert!(matches!(sent(200, b"{}"), Err(Failure::Unconfirmed(_))));
        assert!(matches!(sent(200, br#"{"status":1}"#), Err(Failure::Unconfirmed(_))));
        let Err(Failure::Rejected(e)) =
            sent(400, br#"{"user":"invalid","errors":["user identifier is not valid: uQiRzpo"],"status":0}"#)
        else {
            panic!("a bad user key is the settings' fault");
        };
        assert!(e.contains("user or group key") && !e.contains("uQiRzpo"), "{e}");
        let Err(Failure::Rejected(e)) = sent(400, br#"{"token":"invalid","status":0}"#) else { panic!() };
        assert!(e.contains("API token"));
        assert!(matches!(sent(429, b""), Err(Failure::Unconfirmed(e)) if e.contains("monthly")));
        assert!(matches!(sent(503, b"<html>"), Err(Failure::Unconfirmed(_))));
        assert_eq!(validated(200, br#"{"status":1,"group":0,"devices":["iphone","desktop"]}"#), Ok(2));
        assert!(matches!(validated(400, br#"{"status":0,"user":"invalid"}"#), Err(Failure::Rejected(_))));
        assert!(matches!(validated(500, b""), Err(Failure::Unconfirmed(_))));
    }
}
