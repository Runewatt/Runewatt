//! Building the one message a send carries. The host writes every header itself from
//! checked parts, so nothing a plugin passes can add a header, a recipient or a second
//! message: addresses are a strict ASCII subset, header text refuses every control
//! character (CR and LF included) and is sent as RFC 2047 encoded words when it is not
//! plain ASCII, and the body travels as base64, so no line of it can end the DATA phase.
use super::SmtpError;

/// At most this many recipients per message.
pub const MAX_RECIPIENTS: usize = 10;
/// Subject length, in characters.
pub const MAX_SUBJECT_CHARS: usize = 200;
/// Sender display name length, in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// Body size, in UTF-8 bytes before encoding.
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// The whole encoded message, headers included.
pub const MAX_MESSAGE_BYTES: usize = 128 * 1024;

/// What a plugin asks to send.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Mail {
    pub from: String,
    /// Shown as the sender's name, if any.
    pub from_name: Option<String>,
    pub to: Vec<String>,
    pub subject: String,
    /// Plain text. Line endings are normalized to CRLF.
    pub body: String,
}

/// A checked message, ready for MAIL FROM, RCPT TO and DATA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub from: String,
    pub to: Vec<String>,
    /// The message as sent after DATA: CRLF lines, ending in CRLF, without the final ".".
    pub data: Vec<u8>,
}

/// When and under which id a message is sent; passed in so tests are repeatable.
#[derive(Debug, Clone, Copy)]
pub struct Stamp {
    /// Seconds since the Unix epoch.
    pub unix: i64,
    /// Random part of the Message-ID.
    pub id: u64,
}

impl Stamp {
    /// The current time and a random id.
    pub fn now() -> Self {
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        Stamp { unix, id: rand::random() }
    }
}

const ATEXT: &[u8] = b"!#$%&'*+-/=?^_`{|}~";

/// An addr-spec in the ASCII subset every server takes: a dot-atom local part (no quoted
/// strings, comments or IP literals) and a domain of at least two DNS labels.
pub fn valid_address(addr: &str) -> bool {
    let Some((local, domain)) = addr.split_once('@') else { return false };
    let label_ok = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    addr.len() <= 254
        && (1..=64).contains(&local.len())
        && local
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || ATEXT.contains(&b)))
        && domain.len() <= 253
        && domain.split('.').count() >= 2
        && domain.split('.').all(label_ok)
}

fn header_text_ok(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

/// Check a request and build its message. Errors name the field, never its value.
pub fn prepare(mail: &Mail, stamp: Stamp) -> Result<Prepared, SmtpError> {
    let invalid = |m: &str| Err(SmtpError::Invalid(m.into()));
    if !valid_address(&mail.from) {
        return invalid("the sender is not a valid email address");
    }
    if mail.to.is_empty() || mail.to.len() > MAX_RECIPIENTS {
        return Err(SmtpError::Invalid(format!("send to 1 to {MAX_RECIPIENTS} recipients")));
    }
    let mut to: Vec<String> = Vec::with_capacity(mail.to.len());
    for (i, addr) in mail.to.iter().enumerate() {
        if !valid_address(addr) {
            return Err(SmtpError::Invalid(format!("recipient {} is not a valid email address", i + 1)));
        }
        if !to.iter().any(|a| a.eq_ignore_ascii_case(addr)) {
            to.push(addr.clone());
        }
    }
    if let Some(name) = &mail.from_name
        && (!header_text_ok(name) || name.chars().count() > MAX_NAME_CHARS)
    {
        return Err(SmtpError::Invalid(format!(
            "the sender name must be at most {MAX_NAME_CHARS} characters, without line breaks or control characters"
        )));
    }
    if !header_text_ok(&mail.subject) || mail.subject.chars().count() > MAX_SUBJECT_CHARS {
        return Err(SmtpError::Invalid(format!(
            "the subject must be at most {MAX_SUBJECT_CHARS} characters, without line breaks or control characters"
        )));
    }
    if mail.body.len() > MAX_BODY_BYTES || mail.body.contains('\0') {
        return Err(SmtpError::Invalid(format!(
            "the message must be at most {MAX_BODY_BYTES} bytes of text, without NUL characters"
        )));
    }

    let domain = mail.from.rsplit_once('@').map_or("localhost", |(_, d)| d);
    let mut out = String::with_capacity(mail.body.len() * 4 / 3 + 1024);
    out.push_str(&format!("Date: {}\r\n", rfc5322_date(stamp.unix)));
    out.push_str(&format!("Message-ID: <{:016x}.{}@{domain}>\r\n", stamp.id, stamp.unix.max(0)));
    match mail.from_name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => out.push_str(&format!("From: {} <{}>\r\n", encoded_words(name), mail.from)),
        None => out.push_str(&format!("From: {}\r\n", mail.from)),
    }
    out.push_str(&format!("To: {}\r\n", to.join(",\r\n ")));
    let subject = mail.subject.trim();
    if !subject.is_empty() {
        let plain =
            subject.bytes().all(|b| (b' '..=b'~').contains(&b)) && subject.len() <= 66 && !subject.contains("=?");
        out.push_str(&format!("Subject: {}\r\n", if plain { subject.to_owned() } else { encoded_words(subject) }));
    }
    out.push_str("MIME-Version: 1.0\r\n");
    out.push_str("Content-Type: text/plain; charset=utf-8\r\n");
    out.push_str("Content-Transfer-Encoding: base64\r\n");
    out.push_str("Auto-Submitted: auto-generated\r\n\r\n");
    let body = normalize_newlines(&mail.body);
    let encoded = base64(body.as_bytes());
    for line in encoded.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(line).unwrap_or_default());
        out.push_str("\r\n");
    }
    // Nothing above can start a line with "." (header names, folded "=?" words, base64),
    // but stuff it anyway so the DATA phase can never end early.
    let data = dot_stuff(&out);
    if data.len() > MAX_MESSAGE_BYTES {
        return Err(SmtpError::Invalid(format!("the encoded message is larger than {} KiB", MAX_MESSAGE_BYTES / 1024)));
    }
    Ok(Prepared { from: mail.from.clone(), to, data })
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n")
}

fn dot_stuff(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 8);
    for line in s.split_inclusive("\r\n") {
        if line.starts_with('.') {
            out.push(b'.');
        }
        out.extend_from_slice(line.as_bytes());
    }
    out
}

/// RFC 2047 "B" encoded words, each under 76 characters, folded onto continuation lines.
/// Splits only between characters, so every word decodes on its own.
pub(crate) fn encoded_words(text: &str) -> String {
    const CHUNK: usize = 45; // 45 bytes -> 60 base64 characters + 12 for "=?UTF-8?B??="
    let mut words = Vec::new();
    let mut start = 0;
    let mut end = 0;
    for (i, c) in text.char_indices() {
        if i + c.len_utf8() - start > CHUNK {
            words.push(&text[start..end]);
            start = i;
        }
        end = i + c.len_utf8();
    }
    if start < text.len() {
        words.push(&text[start..]);
    }
    words.iter().map(|w| format!("=?UTF-8?B?{}?=", base64(w.as_bytes()))).collect::<Vec<_>>().join("\r\n ")
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// "Mon, 14 Dec 2026 10:00:00 +0000".
fn rfc5322_date(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} +0000",
        WEEKDAYS[days.rem_euclid(7) as usize],
        MONTHS[(month - 1) as usize],
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: Stamp = Stamp { unix: 1_797_242_400, id: 0xabcdef };

    fn mail() -> Mail {
        Mail {
            from: "home@example.com".into(),
            from_name: None,
            to: vec!["me@example.org".into()],
            subject: "Garage".into(),
            body: "The garage door is open.".into(),
        }
    }

    fn text(p: &Prepared) -> String {
        String::from_utf8(p.data.clone()).unwrap()
    }

    fn decode64(s: &str) -> Vec<u8> {
        const T: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut bits = 0u32;
        let mut n = 0;
        let mut out = vec![];
        for c in s.chars().filter(|c| *c != '=' && !c.is_whitespace()) {
            bits = (bits << 6) | T.find(c).unwrap() as u32;
            n += 6;
            if n >= 8 {
                n -= 8;
                out.push((bits >> n) as u8);
            }
        }
        out
    }

    #[test]
    fn addresses_are_a_strict_ascii_subset() {
        for ok in ["a@b.co", "first.last+tag@mail.example.com", "x_y-z@sub-domain.example", "o'neil@example.ie"] {
            assert!(valid_address(ok), "{ok}");
        }
        for bad in [
            "",
            "plain",
            "@example.com",
            "a@",
            "a@localhost",
            "a@@example.com",
            "a..b@example.com",
            ".a@example.com",
            "a.@example.com",
            "a b@example.com",
            "\"quoted\"@example.com",
            "a@[192.168.1.1]",
            "a@-example.com",
            "a@example-.com",
            "a@exa_mple.com",
            "a@example.com\r\nRCPT TO:<b@example.com>",
            "a@example.com>",
            "<a@example.com>",
            "a,b@example.com",
            "jos\u{e9}@example.com",
            "a@ex\u{e4}mple.com",
        ] {
            assert!(!valid_address(bad), "{bad:?}");
        }
        assert!(!valid_address(&format!("{}@example.com", "a".repeat(65))));
        assert!(!valid_address(&format!("a@{}.com", "b".repeat(64))));
    }

    #[test]
    fn a_message_has_host_written_headers_and_a_base64_body() {
        let p = prepare(&mail(), STAMP).unwrap();
        assert_eq!(p.from, "home@example.com");
        assert_eq!(p.to, vec!["me@example.org"]);
        let t = text(&p);
        let (head, body) = t.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            head,
            "Date: Mon, 14 Dec 2026 10:00:00 +0000\r\n\
             Message-ID: <0000000000abcdef.1797242400@example.com>\r\n\
             From: home@example.com\r\n\
             To: me@example.org\r\n\
             Subject: Garage\r\n\
             MIME-Version: 1.0\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\
             Content-Transfer-Encoding: base64\r\n\
             Auto-Submitted: auto-generated"
        );
        assert_eq!(decode64(body), b"The garage door is open.");
        assert!(t.ends_with("\r\n"));
    }

    #[test]
    fn unicode_names_and_subjects_become_encoded_words_and_bodies_keep_their_text() {
        let mut m = mail();
        m.from_name = Some("Maison \u{1f3e0}".into());
        m.subject = "Fuite d\u{e9}tect\u{e9}e dans la cave \u{1f4a7} ".repeat(4).trim().into();
        m.body = "Line one\nLine two\r\n.\r\n.leading dot\rend \u{1f4a7}".into();
        m.to = vec!["a@example.com".into(), "B@example.com".into(), "b@EXAMPLE.com".into()];
        let t = text(&prepare(&m, STAMP).unwrap());
        assert!(
            t.contains(&format!("From: =?UTF-8?B?{}?= <home@example.com>\r\n", base64("Maison \u{1f3e0}".as_bytes())))
        );
        // Duplicate recipients (ignoring case) go once; long lists fold.
        assert!(t.contains("To: a@example.com,\r\n B@example.com\r\n"));
        let subject = t.split("Subject: ").nth(1).unwrap().split("\r\nMIME").next().unwrap();
        let mut decoded = Vec::new();
        for word in subject.split("\r\n ") {
            assert!(word.len() <= 75, "{word}");
            let inner = word.strip_prefix("=?UTF-8?B?").unwrap().strip_suffix("?=").unwrap();
            let part = decode64(inner);
            assert!(std::str::from_utf8(&part).is_ok(), "each word decodes on its own");
            decoded.extend(part);
        }
        assert_eq!(String::from_utf8(decoded).unwrap(), m.subject);
        let body = t.split_once("\r\n\r\n").unwrap().1;
        assert!(body.lines().all(|l| l.len() <= 76 && !l.starts_with('.')));
        assert_eq!(
            String::from_utf8(decode64(body)).unwrap(),
            "Line one\r\nLine two\r\n.\r\n.leading dot\r\nend \u{1f4a7}"
        );
    }

    #[test]
    fn header_injection_and_oversize_requests_are_refused() {
        type Change = Box<dyn Fn(&mut Mail)>;
        let cases: Vec<Change> = vec![
            Box::new(|m| m.subject = "Hi\r\nBcc: victim@example.com".into()),
            Box::new(|m| m.subject = "Hi\nBcc: victim@example.com".into()),
            Box::new(|m| m.subject = "Hi\rthere".into()),
            Box::new(|m| m.subject = "tab\there".into()),
            Box::new(|m| m.subject = "x".repeat(MAX_SUBJECT_CHARS + 1)),
            Box::new(|m| m.from_name = Some("Home\r\nBcc: victim@example.com".into())),
            Box::new(|m| m.from_name = Some("n".repeat(MAX_NAME_CHARS + 1))),
            Box::new(|m| m.from = "home@example.com\r\nBcc: victim@example.com".into()),
            Box::new(|m| m.from = "home@example.com> SIZE=1".into()),
            Box::new(|m| m.to = vec!["me@example.org\r\nRCPT TO:<victim@example.com>".into()]),
            Box::new(|m| m.to = vec![]),
            Box::new(|m| m.to = (0..=MAX_RECIPIENTS).map(|i| format!("u{i}@example.com")).collect()),
            Box::new(|m| m.body = "x".repeat(MAX_BODY_BYTES + 1)),
            Box::new(|m| m.body = "nul\0byte".into()),
        ];
        for (i, change) in cases.iter().enumerate() {
            let mut m = mail();
            change(&mut m);
            let err = prepare(&m, STAMP).unwrap_err();
            assert!(matches!(err, SmtpError::Invalid(_)), "case {i}: {err:?}");
            assert!(!err.to_string().contains("victim"), "case {i}: errors never repeat values");
        }
        let mut m = mail();
        m.to = (0..MAX_RECIPIENTS).map(|i| format!("u{i}@example.com")).collect();
        m.subject = "\u{e9}".repeat(MAX_SUBJECT_CHARS);
        m.body = "\u{1f4a7}".repeat(MAX_BODY_BYTES / 4);
        let p = prepare(&m, STAMP).unwrap();
        assert_eq!(p.to.len(), MAX_RECIPIENTS);
        assert!(p.data.len() <= MAX_MESSAGE_BYTES);
        assert!(text(&p).split("\r\n").all(|l| l.len() <= 998));
    }

    #[test]
    fn dates_and_base64_match_known_values() {
        assert_eq!(rfc5322_date(0), "Thu, 01 Jan 1970 00:00:00 +0000");
        assert_eq!(rfc5322_date(951_782_400), "Tue, 29 Feb 2000 00:00:00 +0000");
        assert_eq!(rfc5322_date(1_797_242_400 + 3661), "Mon, 14 Dec 2026 11:01:01 +0000");
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"\0user\0pass"), "AHVzZXIAcGFzcw==");
    }
}
