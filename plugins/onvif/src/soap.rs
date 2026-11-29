//! SOAP 1.2 as ONVIF devices speak it: an envelope with a WS-Security `UsernameToken`
//! (the password sent as a digest: base64 of SHA-1 over a nonce, the time and the
//! password), faults turned into messages, and just enough XML reading for the answers.
//!
//! The digest carries the time, and cameras refuse one too far from their own clock, so
//! the time used is the camera's: `GetSystemDateAndTime` (which needs no sign-in) gives
//! the difference, and every request after adds it.

use runewatt_plugin_sdk::http::Request;
use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::util::{base64_encode, xml_escape, xml_unescape};
use sha1::{Digest, Sha1};

pub const DEVICE: &str = "http://www.onvif.org/ver10/device/wsdl";
pub const MEDIA: &str = "http://www.onvif.org/ver10/media/wsdl";
pub const PTZ: &str = "http://www.onvif.org/ver20/ptz/wsdl";
pub const SCHEMA: &str = "http://www.onvif.org/ver10/schema";
pub const EVENTS: &str = "http://www.onvif.org/ver10/events/wsdl";
/// WS-BaseNotification, for renewing and ending subscriptions.
pub const NOTIFY: &str = "http://docs.oasis-open.org/wsn/b-2";
const ADDRESSING: &str = "http://www.w3.org/2005/08/addressing";
const IO: Duration = Duration::from_secs(5);

/// The password digest: base64(SHA-1(nonce + created + password)).
pub fn digest(nonce: &[u8], created: &str, password: &str) -> String {
    let mut h = Sha1::new();
    h.update(nonce);
    h.update(created.as_bytes());
    h.update(password.as_bytes());
    base64_encode(&h.finalize())
}

/// Days since 1970-01-01 for a date (proleptic Gregorian).
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Unix seconds for a UTC date and time.
pub fn unix(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
    days(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s
}

/// `YYYY-MM-DDThh:mm:ssZ` for Unix seconds.
pub fn iso(secs: i64) -> String {
    let (z, rem) = (secs.div_euclid(86_400) + 719_468, secs.rem_euclid(86_400));
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// How to sign in to one camera.
#[derive(Clone, Debug, Default)]
pub struct Login {
    pub user: String,
    pub password: String,
    /// The camera's clock minus ours, in seconds.
    pub offset: i64,
}

impl Login {
    /// The `Security` header for a request made now.
    fn security(&self) -> Result<String> {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|e| Error::msg(format!("random: {e}")))?;
        let created = iso((timers::now_ms() / 1000) as i64 + self.offset);
        Ok(format!(
            concat!(
                r#"<Security s:mustUnderstand="1" xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd">"#,
                "<UsernameToken><Username>{}</Username>",
                r#"<Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{}</Password>"#,
                r#"<Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{}</Nonce>"#,
                r#"<Created xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd">{}</Created>"#,
                "</UsernameToken></Security>"
            ),
            xml_escape(&self.user),
            digest(&nonce, &created, &self.password),
            base64_encode(&nonce),
            created
        ))
    }
}

pub fn envelope(header: &str, body: &str) -> String {
    let header = if header.is_empty() { String::new() } else { format!("<s:Header>{header}</s:Header>") };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:tt="{SCHEMA}" xmlns:wsa="{ADDRESSING}">{header}<s:Body>{body}</s:Body></s:Envelope>"#
    )
}

/// Where a WS-Addressing request goes: a subscription's address, and the reference
/// parameters it came with (sent back as headers, as some cameras need).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct To {
    pub address: String,
    pub refs: String,
}

/// Why the camera refused, from a SOAP fault.
pub fn fault(xml: &str) -> Option<String> {
    let f = first(xml, "Fault")?;
    let codes: Vec<String> = all(f.body, "Value").iter().map(|e| xml_unescape(e.body.trim())).collect();
    if codes.iter().any(|c| c.ends_with("NotAuthorized")) {
        return Some("it refused the user name or password".into());
    }
    let reason = first(f.body, "Text").map(|e| xml_unescape(e.body.trim())).filter(|r| !r.is_empty());
    Some(reason.or_else(|| codes.last().cloned()).unwrap_or_else(|| "it refused".into()))
}

/// Call `action` (in namespace `ns`) at `url`, signed in when `login` is given. `body` is
/// the request element, `<GetProfiles xmlns="…"/>`. Gives back the answer's XML.
pub fn call(url: &str, ns: &str, action: &str, body: &str, login: Option<&Login>) -> Result<String> {
    send(url, &format!("{ns}/{action}"), action, body, login, None)
}

/// Call with WS-Addressing headers, as the event service wants: `uri` is the action's
/// full URI, `action` its short name for messages.
pub fn call_to(to: &To, uri: &str, action: &str, body: &str, login: &Login) -> Result<String> {
    send(&to.address, uri, action, body, Some(login), Some(to))
}

fn send(url: &str, uri: &str, action: &str, body: &str, login: Option<&Login>, to: Option<&To>) -> Result<String> {
    let mut header = match login {
        Some(l) if !l.user.is_empty() => l.security()?,
        _ => String::new(),
    };
    if let Some(to) = to {
        header.push_str(&format!(
            "<wsa:Action>{}</wsa:Action><wsa:To>{}</wsa:To>{}",
            xml_escape(uri),
            xml_escape(&to.address),
            to.refs
        ));
    }
    let r = Request::post(url)
        .header("Content-Type", format!("application/soap+xml; charset=utf-8; action=\"{uri}\""))
        .body(envelope(&header, body))
        .timeout(IO)
        .send_lan(Trust::PublicRoots)?;
    let text = r.text().unwrap_or_default();
    if let Some(why) = fault(&text) {
        bail!("{action}: {why}");
    }
    if r.status == 401 {
        bail!("{action}: it refused the user name or password");
    }
    if !r.ok() {
        bail!("{action}: HTTP {}", r.status);
    }
    Ok(text)
}

/// One element: what's in its start tag after the name, and what's between its tags.
#[derive(Clone, Copy, Debug)]
pub struct El<'a> {
    pub head: &'a str,
    pub body: &'a str,
}

impl El<'_> {
    pub fn attr(&self, name: &str) -> Option<String> {
        let mut from = 0;
        while let Some(i) = self.head[from..].find(name) {
            let at = from + i;
            let before = self.head[..at].chars().last();
            let rest = &self.head[at + name.len()..];
            if before.is_some_and(char::is_whitespace)
                && let Some(r) = rest.strip_prefix('=')
                && let Some(q) = r.chars().next().filter(|c| *c == '"' || *c == '\'')
                && let Some(end) = r[1..].find(q)
            {
                return Some(xml_unescape(&r[1..1 + end]));
            }
            from = at + name.len();
        }
        None
    }

    /// The text of the first `tag` inside.
    pub fn text(&self, tag: &str) -> Option<String> {
        text(self.body, tag)
    }
}

/// Every element named `tag` (whatever its prefix), not looking inside the ones found.
pub fn all<'a>(xml: &'a str, tag: &str) -> Vec<El<'a>> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(i) = xml[at..].find('<') {
        let start = at + i + 1;
        let after = &xml[start..];
        let Some(name_end) = after.find(|c: char| c.is_whitespace() || c == '>' || c == '/') else { break };
        let name = &after[..name_end];
        let Some(close) = after.find('>') else { break };
        at = start + close + 1;
        if name.is_empty() || name.starts_with(['/', '?', '!']) || name.rsplit(':').next() != Some(tag) {
            continue;
        }
        let head = &after[name_end..close];
        if let Some(h) = head.strip_suffix('/') {
            out.push(El { head: h, body: "" });
            continue;
        }
        let Some(end) = xml[at..].find(&format!("</{name}>")) else { break };
        out.push(El { head, body: &xml[at..at + end] });
        at += end + name.len() + 3;
    }
    out
}

pub fn first<'a>(xml: &'a str, tag: &str) -> Option<El<'a>> {
    all(xml, tag).into_iter().next()
}

/// The text of the first `tag`, unescaped and trimmed.
pub fn text(xml: &str, tag: &str) -> Option<String> {
    first(xml, tag).map(|e| xml_unescape(e.body.trim()))
}

/// The camera's clock as Unix seconds, from a `GetSystemDateAndTime` answer.
pub fn camera_time(xml: &str) -> Option<i64> {
    let utc = first(xml, "UTCDateTime")?;
    let (d, t) = (first(utc.body, "Date")?, first(utc.body, "Time")?);
    let n = |e: El, k: &str| e.text(k).and_then(|v| v.parse::<i64>().ok());
    Some(unix(n(d, "Year")?, n(d, "Month")?, n(d, "Day")?, n(t, "Hour")?, n(t, "Minute")?, n(t, "Second")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_both_ways() {
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(1_795_942_400), "2026-11-29T08:53:20Z");
        assert_eq!(unix(2026, 11, 29, 8, 53, 20), 1_795_942_400);
        assert_eq!(unix(2024, 2, 29, 0, 0, 0), 1_709_164_800);
        assert_eq!(iso(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn password_digest() {
        // The example in the ONVIF Application Programmer's Guide.
        let nonce = runewatt_plugin_sdk::util::base64_decode("LKqI6G/AikKCQrN0zqZFlg==").unwrap();
        assert_eq!(digest(&nonce, "2010-09-16T07:50:45Z", "userpassword"), "tuOSpGlFlIXsozq4HFNeeGeFLEI=");
    }

    #[test]
    fn reads_answers_and_faults() {
        let x = r#"<env:Envelope><env:Body><trt:GetProfilesResponse>
            <trt:Profiles token="main" fixed="true"><tt:Name>mainStream</tt:Name></trt:Profiles>
            <trt:Profiles fixed='false' token='sub'><tt:Name>sub &amp; more</tt:Name></trt:Profiles>
            <trt:Profiles token="empty"/>
            </trt:GetProfilesResponse></env:Body></env:Envelope>"#;
        let p = all(x, "Profiles");
        assert_eq!(p.len(), 3);
        assert_eq!(
            (p[0].attr("token"), p[1].attr("token"), p[2].attr("token")),
            (Some("main".into()), Some("sub".into()), Some("empty".into()))
        );
        assert_eq!(p[1].text("Name").as_deref(), Some("sub & more"));
        assert_eq!(p[0].attr("ken"), None);
        let f = r#"<env:Envelope><env:Body><env:Fault><env:Code><env:Value>env:Sender</env:Value>
            <env:Subcode><env:Value>ter:NotAuthorized</env:Value></env:Subcode></env:Code>
            <env:Reason><env:Text xml:lang="en">Sender not Authorized</env:Text></env:Reason></env:Fault></env:Body></env:Envelope>"#;
        assert_eq!(fault(f).as_deref(), Some("it refused the user name or password"));
        let f = f.replace("ter:NotAuthorized", "ter:InvalidArgVal").replace("Sender not Authorized", "No such profile");
        assert_eq!(fault(&f).as_deref(), Some("No such profile"));
        let t = r#"<tds:SystemDateAndTime><tt:UTCDateTime><tt:Time><tt:Hour>8</tt:Hour><tt:Minute>53</tt:Minute>
            <tt:Second>20</tt:Second></tt:Time><tt:Date><tt:Year>2026</tt:Year><tt:Month>11</tt:Month><tt:Day>29</tt:Day>
            </tt:Date></tt:UTCDateTime></tds:SystemDateAndTime>"#;
        assert_eq!(camera_time(t), Some(1_795_942_400));
    }
}
