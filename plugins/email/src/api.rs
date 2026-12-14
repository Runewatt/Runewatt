//! Settings and messages as data: what the plugin hands to the host's `runewatt:smtp`. The
//! host checks everything again and writes the message itself; these checks are here so a
//! wrong setting shows up in setup, with a clear reason, before anything connects. No host
//! calls here, so it all runs in native unit tests.
use runewatt_plugin_sdk::serde_json::{Map, Value};
use runewatt_plugin_sdk::smtp::{Mail, Security, Server};
use std::net::IpAddr;

pub const MESSAGE_MAX: usize = 64 * 1024;
pub const SUBJECT_MAX: usize = 200;
pub const NAME_MAX: usize = 64;
pub const RECIPIENTS_MAX: usize = 10;
const LOGIN_MAX: usize = 256;
/// The whole session, connecting to QUIT; the host caps it too.
const TIMEOUT_MS: u32 = 30_000;
pub const DEFAULT_SUBJECT: &str = "Runewatt notification";

/// The saved settings. Not `Debug`: the server holds the password.
pub struct Settings {
    pub server: Server,
    pub from: String,
    pub from_name: Option<String>,
    /// Default recipients, used when a send names none.
    pub to: Vec<String>,
}

/// A plain ASCII address, `local@domain.tld`, as the host accepts it.
pub fn address_ok(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else { return false };
    let atext = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&b);
    let local_ok =
        (1..=64).contains(&local.len()) && local.split('.').all(|part| !part.is_empty() && part.bytes().all(atext));
    let label_ok = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let labels: Vec<&str> = domain.split('.').collect();
    s.len() <= 254
        && local_ok
        && domain.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| label_ok(l))
        && labels.last().is_some_and(|tld| tld.bytes().any(|b| b.is_ascii_alphabetic()))
}

/// A server the host reaches over the LAN: a private address, or a name that only means
/// something there. Everything else is an internet server, which always needs TLS.
pub fn is_lan_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_private() || v4.is_link_local(),
        Ok(IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.is_private() || v4.is_link_local(),
            None => (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        },
        Err(_) => {
            let h = host.trim_end_matches('.').to_ascii_lowercase();
            h.ends_with(".local") || h.ends_with(".lan") || h.ends_with(".home.arpa") || !h.contains('.')
        }
    }
}

fn text<'a>(config: &'a Value, key: &str) -> &'a str {
    config.get(key).and_then(Value::as_str).unwrap_or("")
}

fn header_text_ok(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(char::is_control)
}

/// Recipients from a list (or one address), checked. Empty when none are given.
pub fn recipients(value: Option<&Value>) -> Result<Vec<String>, String> {
    let list: Vec<&str> = match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(s)) => vec![s],
        Some(Value::Array(items)) => {
            items.iter().map(|v| v.as_str().ok_or("Recipients must be email addresses")).collect::<Result<_, _>>()?
        }
        Some(_) => return Err("Recipients must be a list of email addresses".into()),
    };
    let list: Vec<String> = list.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if list.len() > RECIPIENTS_MAX {
        return Err(format!("Send to at most {RECIPIENTS_MAX} recipients"));
    }
    if let Some(i) = list.iter().position(|a| !address_ok(a)) {
        return Err(format!("Recipient {} is not a plain email address, such as name@example.com", i + 1));
    }
    Ok(list)
}

pub fn settings(config: &Value) -> Result<Settings, String> {
    let host = text(config, "host").trim();
    let bare = host.trim_matches(['[', ']']);
    if bare.is_empty()
        || bare.len() > 253
        || !bare.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:_".contains(&b))
        || bare.starts_with(['-', '.'])
    {
        return Err("Enter your mail server's host name or address, such as smtp.example.com".into());
    }
    let port = match config.get("port") {
        None => 587,
        Some(v) => v.as_u64().filter(|p| (1..=65535).contains(p)).ok_or("Enter a port from 1 to 65535")? as u16,
    };
    let security = match config.get("security").and_then(Value::as_str).unwrap_or("starttls") {
        "starttls" => Security::Starttls,
        "tls" => Security::ImplicitTls,
        "none" => Security::Plain,
        _ => return Err("Choose STARTTLS, TLS or no encryption".into()),
    };
    let username = text(config, "username").trim();
    let password = text(config, "password");
    let login_ok = |s: &str| s.len() <= LOGIN_MAX && !s.chars().any(char::is_control);
    if !login_ok(username) || !login_ok(password) {
        return Err(format!("The username and password can be at most {LOGIN_MAX} bytes, without control characters"));
    }
    let (username, password) = match (username.is_empty(), password.is_empty()) {
        (true, true) => (None, None),
        (false, false) => (Some(username.to_string()), Some(password.to_string())),
        _ => return Err("Enter both a username and a password, or neither".into()),
    };
    if security == Security::Plain {
        if username.is_some() {
            return Err("Without encryption Runewatt never sends a password. Clear the username and password, or choose STARTTLS or TLS".into());
        }
        if !is_lan_host(host) {
            return Err(
                "No encryption works only for a mail server on your local network. Choose STARTTLS or TLS".into()
            );
        }
    }
    let from = text(config, "from").trim();
    if !address_ok(from) {
        return Err("Enter the sender address, a plain email address such as runewatt@example.com".into());
    }
    let from_name = text(config, "from_name").trim();
    if !header_text_ok(from_name, NAME_MAX) {
        return Err(format!("The sender name can be at most {NAME_MAX} characters, on one line"));
    }
    let to = recipients(config.get("to")).map_err(|e| format!("Default recipients: {e}"))?;
    Ok(Settings {
        server: Server { host: host.into(), port, security, username, password, timeout_ms: TIMEOUT_MS },
        from: from.into(),
        from_name: (!from_name.is_empty()).then(|| from_name.into()),
        to,
    })
}

/// One message from `email.send` data, to the given recipients or the default ones.
pub fn mail(settings: &Settings, data: &Value) -> Result<Mail, String> {
    let data: &Map<String, Value> = data.as_object().ok_or("Enter a message")?;
    if let Some(k) = data.keys().find(|k| !matches!(k.as_str(), "to" | "subject" | "message")) {
        return Err(format!("Unknown email field {k:?}"));
    }
    let message = data
        .get("message")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= MESSAGE_MAX)
        .ok_or_else(|| format!("Enter a message of at most {} KiB", MESSAGE_MAX / 1024))?;
    let subject = match data.get("subject") {
        None | Some(Value::Null) => DEFAULT_SUBJECT,
        Some(Value::String(s)) if header_text_ok(s, SUBJECT_MAX) => s.trim(),
        _ => return Err(format!("The subject must be one line of at most {SUBJECT_MAX} characters")),
    };
    let mut to = recipients(data.get("to"))?;
    if to.is_empty() {
        to = settings.to.clone();
    }
    if to.is_empty() {
        return Err("Enter recipients, or set default recipients in the plugin's settings".into());
    }
    Ok(Mail {
        sender: settings.from.clone(),
        sender_name: settings.from_name.clone(),
        recipients: to,
        subject: if subject.is_empty() { DEFAULT_SUBJECT } else { subject }.into(),
        body: message.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::serde_json::json;

    fn internet() -> Value {
        json!({"host":"smtp.example.com", "port":587, "username":"me@example.com", "password":" pass word ",
            "from":"me@example.com", "from_name":"Runewatt", "to":["you@example.org"]})
    }

    #[test]
    fn settings_build_a_tls_server_with_a_login_and_default_recipients() {
        let s = settings(&internet()).unwrap();
        assert_eq!(s.server.host, "smtp.example.com");
        assert_eq!(s.server.port, 587);
        assert_eq!(s.server.security, Security::Starttls);
        assert_eq!(s.server.username.as_deref(), Some("me@example.com"));
        assert_eq!(s.server.password.as_deref(), Some(" pass word "), "passwords are kept as typed");
        assert_eq!(s.server.timeout_ms, TIMEOUT_MS);
        assert_eq!((s.from.as_str(), s.from_name.as_deref()), ("me@example.com", Some("Runewatt")));
        assert_eq!(s.to, ["you@example.org"]);
        let tls = settings(&json!({"host":"smtp.example.com", "port":465, "security":"tls", "from":"a@b.co"})).unwrap();
        assert_eq!((tls.server.security, tls.server.port), (Security::ImplicitTls, 465));
        assert!(tls.server.username.is_none() && tls.to.is_empty() && tls.from_name.is_none());
        let relay =
            settings(&json!({"host":"192.168.1.20", "port":25, "security":"none", "from":"house@home.example"}));
        assert_eq!(relay.unwrap().server.security, Security::Plain);
        for host in ["mail.lan", "relay", "nas.local", "[fd00::25]", "10.0.0.5"] {
            let s = settings(&json!({"host":host, "port":25, "security":"none", "from":"a@b.co"}));
            assert!(s.is_ok(), "{host}");
        }
    }

    #[test]
    fn settings_refuse_unsafe_or_unclear_combinations() {
        let with = |patch: Value| {
            let mut c = internet();
            for (k, v) in patch.as_object().unwrap() {
                c[k] = v.clone();
            }
            settings(&c).err().expect("refused")
        };
        assert!(with(json!({"host":""})).contains("host name"));
        assert!(with(json!({"host":"smtp.example.com\r\nRCPT TO:<x@y.z>"})).contains("host name"));
        assert!(with(json!({"host":"-smtp.example.com"})).contains("host name"));
        assert!(with(json!({"port":0})).contains("port"));
        assert!(with(json!({"port":70000})).contains("port"));
        assert!(with(json!({"security":"ssl"})).contains("STARTTLS"));
        assert!(with(json!({"password":""})).contains("both"));
        assert!(with(json!({"username":"", "password":"x"})).contains("both"));
        assert!(with(json!({"password":"a\nb"})).contains("control"));
        assert!(with(json!({"security":"none", "host":"192.168.1.20"})).contains("never sends a password"));
        let relay = json!({"username":"", "password":"", "security":"none"});
        assert!(with(relay.clone()).contains("local network"), "an internet server never goes without TLS");
        let mut public_ip = relay;
        public_ip["host"] = json!("203.0.113.7");
        assert!(with(public_ip).contains("local network"));
        for from in
            ["", "me", "Me <me@example.com>", "me@example", "me@@example.com", "me@exa mple.com", "mé@example.com"]
        {
            assert!(with(json!({"from":from})).contains("sender address"), "{from}");
        }
        assert!(with(json!({"from_name":"Run\r\nBcc: x@y.z"})).contains("sender name"));
        assert!(with(json!({"from_name":"x".repeat(65)})).contains("sender name"));
        assert!(with(json!({"to":["you@example.org", "not an address"]})).contains("Recipient 2"));
        let eleven: Vec<String> = (0..11).map(|i| format!("p{i}@example.org")).collect();
        assert!(with(json!({"to":eleven})).contains("at most 10"));
        assert!(with(json!({"to":[1]})).contains("email addresses"));
    }

    #[test]
    fn mail_uses_given_or_default_recipients_and_checks_every_header_part() {
        let s = settings(&internet()).unwrap();
        let m = mail(&s, &json!({"message":"Door open\nPlease check", "subject":"Garage 🚪"})).unwrap();
        assert_eq!(m.recipients, ["you@example.org"]);
        assert_eq!((m.subject.as_str(), m.body.as_str()), ("Garage 🚪", "Door open\nPlease check"));
        assert_eq!((m.sender.as_str(), m.sender_name.as_deref()), ("me@example.com", Some("Runewatt")));
        let m = mail(&s, &json!({"message":"x", "to":["a@example.net", " b@example.net "]})).unwrap();
        assert_eq!(m.recipients, ["a@example.net", "b@example.net"], "given recipients replace the defaults");
        assert_eq!(m.subject, DEFAULT_SUBJECT);
        assert_eq!(mail(&s, &json!({"message":"x", "to":"c@example.net"})).unwrap().recipients, ["c@example.net"]);
        assert_eq!(mail(&s, &json!({"message":"x", "subject":"  "})).unwrap().subject, DEFAULT_SUBJECT);
        for bad in [
            json!({}),
            json!({"message":" "}),
            json!({"message":"x".repeat(MESSAGE_MAX + 1)}),
            json!({"message":"x", "subject":"a\r\nBcc: x@y.z"}),
            json!({"message":"x", "subject":"s".repeat(SUBJECT_MAX + 1)}),
            json!({"message":"x", "to":["a@example.net\r\nRCPT TO:<x@y.z>"]}),
            json!({"message":"x", "to":{"a":"b"}}),
            json!({"message":"x", "from":"other@example.com"}),
            json!({"message":"x", "password":"x"}),
            json!("x"),
        ] {
            assert!(mail(&s, &bad).is_err(), "{bad}");
        }
        let mut no_defaults = internet();
        no_defaults["to"] = json!([]);
        let s = settings(&no_defaults).unwrap();
        assert!(mail(&s, &json!({"message":"x"})).err().unwrap().contains("default recipients"));
    }

    #[test]
    fn addresses_and_lan_hosts_match_the_hosts_rules() {
        for ok in ["a@b.co", "first.last+tag@mail.example.org", "x_y-z@sub-1.example.io"] {
            assert!(address_ok(ok), "{ok}");
        }
        for bad in [".a@b.co", "a.@b.co", "a..b@b.co", "a@b", "a@-b.co", "a@b.123", "\"a\"@b.co", "a@[1.2.3.4]"] {
            assert!(!address_ok(bad), "{bad}");
        }
        for lan in ["192.168.1.2", "10.1.2.3", "172.20.0.1", "169.254.1.1", "fd12::1", "[fe80::1]", "nas", "m.lan"] {
            assert!(is_lan_host(lan), "{lan}");
        }
        for internet in ["smtp.example.com", "8.8.8.8", "2001:db8::1", "mail.local.example.com"] {
            assert!(!is_lan_host(internet), "{internet}");
        }
    }
}
