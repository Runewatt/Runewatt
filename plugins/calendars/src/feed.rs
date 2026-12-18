//! Feed addresses and downloads. A feed's address is its password: messages name only its
//! server, never its path or query, and it is never stored outside the plugin's settings.
use runewatt_plugin_sdk::{lan::Trust, prelude::*};
use url::Url;

pub const MAX_URL: usize = 4096;
const MAX_REDIRECTS: usize = 3;
/// The longest a busy server's Retry-After is honored.
const MAX_RETRY_AFTER_MS: u64 = 6 * 3600 * 1000;

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub url: Url,
    /// Fetched over the local network (`lan:http`), not the internet.
    pub lan: bool,
    /// With local access selected, an address that looks public may still name a server
    /// at home: when the internet can't reach it, try the local network.
    pub lan_fallback: bool,
}

impl Source {
    /// The server's name, the only part of the address shown anywhere.
    pub fn host(&self) -> String {
        self.url.host_str().unwrap_or("the server").trim_matches(['[', ']']).to_owned()
    }
}

pub fn private_host(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            ip.is_private() || ip.is_link_local() || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 64)
        }
        Some(url::Host::Ipv6(ip)) => {
            let first = ip.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !name.contains('.')
                || [".local", ".lan", ".home.arpa", ".internal", ".localdomain", ".home"]
                    .iter()
                    .any(|suffix| name.ends_with(suffix))
        }
        None => false,
    }
}

/// Read a configured address. `webcal://` and `webcals://` are HTTPS; plain HTTP is only
/// for feeds on the local network, and only with local access selected.
pub fn normalize(raw: &str, local: bool) -> Result<Source, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("The address is empty".into());
    }
    if raw.len() > MAX_URL || raw.chars().any(char::is_control) {
        return Err(format!("The address is longer than {MAX_URL} characters or contains control characters"));
    }
    let rewritten = match raw.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("webcal") || scheme.eq_ignore_ascii_case("webcals") => {
            format!("https://{rest}")
        }
        _ => raw.to_owned(),
    };
    let mut url = Url::parse(&rewritten).map_err(|_| {
        "The address isn't a web address. Copy the calendar's private address in iCal format".to_string()
    })?;
    match url.scheme() {
        "https" => {}
        "http" if local => {}
        "http" => {
            return Err("Use an https:// or webcal:// address. Plain http:// works only for a feed on your local network, with local access selected".into());
        }
        _ => return Err("Use an https:// or webcal:// address".into()),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Remove the user name and password from the address".into());
    }
    let host = url.host_str().unwrap_or("");
    if host.is_empty() || host.contains('*') {
        return Err("The address has no server name".into());
    }
    url.set_fragment(None);
    if let Some(feed) = crate::google::public_feed(&url) {
        url = feed?;
    }
    let lan = local && (url.scheme() == "http" || private_host(&url));
    Ok(Source { url, lan, lan_fallback: local && !lan })
}

/// HTTP validators for a conditional GET.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

impl Validators {
    fn from(response: &Response) -> Self {
        let clean = |v: Option<&str>| {
            v.map(str::trim)
                .filter(|v| !v.is_empty() && v.len() <= 256 && !v.chars().any(char::is_control))
                .map(str::to_owned)
        };
        Self { etag: clean(response.header("ETag")), last_modified: clean(response.header("Last-Modified")) }
    }
    pub fn is_empty(&self) -> bool {
        self.etag.is_none() && self.last_modified.is_none()
    }
}

pub enum Fetched {
    NotModified,
    Body(String, Validators),
}

#[derive(Debug, PartialEq)]
pub struct Failure {
    pub message: String,
    /// How long a busy server asked us to wait.
    pub retry_after_ms: Option<u64>,
}

impl Failure {
    fn new(message: String) -> Self {
        Self { message, retry_after_ms: None }
    }
}

fn retry_after(value: Option<&str>, now_ms: u64) -> Option<u64> {
    let value = value?.trim();
    let ms = match value.parse::<u64>() {
        Ok(seconds) => seconds.saturating_mul(1000),
        Err(_) => {
            let at = chrono::DateTime::parse_from_rfc2822(value).ok()?.timestamp_millis();
            u64::try_from(at).ok()?.saturating_sub(now_ms)
        }
    };
    Some(ms.min(MAX_RETRY_AFTER_MS))
}

/// What a status code means for a feed, in words that never include its address.
pub fn status_message(host: &str, status: u16) -> String {
    match status {
        401 | 403 => format!(
            "{host} refused access to the calendar feed (HTTP {status}). If its private address was reset, copy the new one into settings"
        ),
        404 | 410 => format!(
            "{host} has no calendar feed at this address (HTTP {status}). If its private address was reset, copy the new one into settings"
        ),
        429 | 503 => format!("{host} is busy or limiting requests (HTTP {status}). The feed will be read again later"),
        _ => format!("{host} could not return the calendar feed (HTTP {status})"),
    }
}

/// Download a feed, following at most three redirects within its own server.
pub fn fetch(source: &Source, validators: &Validators, timeout_ms: u64, now_ms: u64) -> Result<Fetched, Failure> {
    let host = source.host();
    // Google answers a private calendar's public feed with "not found" or a sign-in page.
    let google_public = crate::google::is_public_feed(&source.url);
    let mut url = source.url.clone();
    for _ in 0..=MAX_REDIRECTS {
        let mut request = Request::get(url.as_str())
            .header("Accept", "text/calendar, text/plain;q=0.9, */*;q=0.5")
            .timeout(std::time::Duration::from_millis(timeout_ms));
        if let Some(etag) = &validators.etag {
            request = request.header("If-None-Match", etag);
        }
        if let Some(modified) = &validators.last_modified {
            request = request.header("If-Modified-Since", modified);
        }
        let reply = if source.lan {
            request.send_lan(Trust::PublicRoots)
        } else {
            match request.clone().send() {
                Err(Error::Host(_)) if source.lan_fallback => request.send_lan(Trust::PublicRoots),
                reply => reply,
            }
        };
        let reply = reply.map_err(|error| {
            Failure::new(match error {
                Error::Host(HostError::Denied(_)) if source.lan => {
                    "Allow the local network permission for this plugin, then check again".into()
                }
                Error::Host(HostError::Denied(_)) if source.lan_fallback => {
                    "Allow the internet or local network permission for this plugin, then check again".into()
                }
                Error::Host(HostError::Denied(_)) => {
                    "Allow the internet permission for this plugin, then check again".into()
                }
                Error::Host(HostError::LimitExceeded(_)) => {
                    "The calendar feed is larger than 4 MiB, more than Runewatt reads".into()
                }
                _ => format!("Could not reach {host}. Check the address, its certificate and your network connection"),
            })
        })?;
        match reply.status {
            200..=299 => {
                if reply.body.len() > crate::ics::MAX_FEED_BYTES {
                    return Err(Failure::new(
                        "The calendar feed is larger than 4 MiB, more than Runewatt reads".into(),
                    ));
                }
                let validators = Validators::from(&reply);
                return Ok(Fetched::Body(String::from_utf8_lossy(&reply.body).into_owned(), validators));
            }
            304 if !validators.is_empty() => return Ok(Fetched::NotModified),
            301 | 302 | 303 | 307 | 308 => {
                let next = reply
                    .header("Location")
                    .filter(|l| l.len() <= MAX_URL)
                    .and_then(|l| url.join(l.trim()).ok())
                    .filter(|next| {
                        next.host_str() == url.host_str()
                            && next.port_or_known_default() == url.port_or_known_default()
                            && (next.scheme() == "https" || next.scheme() == url.scheme())
                            && next.username().is_empty()
                            && next.password().is_none()
                    });
                match next {
                    Some(next) => url = next,
                    None if google_public => return Err(Failure::new(crate::google::PRIVATE.into())),
                    None => {
                        return Err(Failure::new(format!(
                            "{host} redirects the calendar feed to a different server. Copy the calendar's current private address into settings"
                        )));
                    }
                }
            }
            401 | 403 | 404 if google_public => return Err(Failure::new(crate::google::PRIVATE.into())),
            status => {
                return Err(Failure {
                    message: status_message(&host, status),
                    retry_after_ms: matches!(status, 429 | 503)
                        .then(|| retry_after(reply.header("Retry-After"), now_ms))
                        .flatten(),
                });
            }
        }
    }
    Err(Failure::new(format!("{host} redirects the calendar feed too many times")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_normalize_and_never_leak_their_secret_part() {
        let s = normalize("  webcal://calendar.example.com/private-abc123/basic.ics#x ", false).unwrap();
        assert_eq!(s.url.as_str(), "https://calendar.example.com/private-abc123/basic.ics");
        assert!(!s.lan);
        assert_eq!(s.host(), "calendar.example.com");
        assert_eq!(normalize("WEBCALS://calendar.example.com/a.ics", false).unwrap().url.scheme(), "https");
        let lan = normalize("http://192.168.1.20:8080/family.ics?token=secret", true).unwrap();
        assert!(lan.lan);
        assert_eq!(lan.host(), "192.168.1.20");
        assert!(normalize("https://nas.local/cal.ics", true).unwrap().lan);
        let fallback = normalize("https://calendar.example.com/cal.ics", true).unwrap();
        assert!(!fallback.lan && fallback.lan_fallback);
        assert!(normalize("http://calendar.example.com/a.ics", true).unwrap().lan);
        assert!(!normalize("https://calendar.example.com/cal.ics", false).unwrap().lan_fallback);
        for (raw, local) in [
            ("", false),
            ("http://calendar.example.com/a.ics", false),
            ("http://192.168.1.20/a.ics", false),
            ("ftp://calendar.example.com/a.ics", false),
            ("https://user:pw@calendar.example.com/a.ics", false),
            ("calendar.example.com/a.ics", false),
            ("https://*.example.com/a.ics", false),
        ] {
            let error = normalize(raw, local).unwrap_err();
            assert!(!error.contains("a.ics") && !error.contains("pw"), "{error}");
        }
        assert!(normalize(&format!("https://calendar.example.com/{}", "a".repeat(MAX_URL)), false).is_err());
    }

    #[test]
    fn google_share_links_read_the_public_feed() {
        let s = normalize("https://calendar.google.com/calendar/u/0?cid=c29tZW9uZUBleGFtcGxlLmNvbQ", false).unwrap();
        assert_eq!(s.url.as_str(), "https://calendar.google.com/calendar/ical/someone@example.com/public/basic.ics");
        assert_eq!(s.host(), "calendar.google.com");
        let secret = "https://calendar.google.com/calendar/ical/someone%40example.com/private-abc123/basic.ics";
        assert_eq!(normalize(secret, false).unwrap().url.as_str(), secret);
        assert!(normalize("https://calendar.google.com/calendar/u/0", false).is_err());
        assert!(crate::google::PRIVATE.contains("Secret address in iCal format"));
    }

    #[test]
    fn status_messages_name_only_the_server() {
        for status in [401, 403, 404, 410, 429, 500, 503] {
            let message = status_message("calendar.example.com", status);
            assert!(message.starts_with("calendar.example.com "), "{message}");
            assert!(message.contains(&format!("HTTP {status}")));
        }
        assert!(status_message("h", 403).contains("reset"));
        assert_eq!(retry_after(Some("120"), 0), Some(120_000));
        assert_eq!(retry_after(Some("999999"), 0), Some(MAX_RETRY_AFTER_MS));
        assert_eq!(retry_after(Some("Thu, 01 Jan 1970 00:01:00 GMT"), 30_000), Some(30_000));
        assert_eq!(retry_after(Some("soon"), 0), None);
    }
}
