//! Google Calendar's share links (`calendar.google.com/calendar/u/0?cid=…`, `…/r?cid=…`,
//! `…/embed?src=…`) name a calendar, not a feed. They are read as that calendar's public iCal
//! feed. A private calendar has no public feed, so its error says where Google keeps the
//! calendar's secret address.
use runewatt_plugin_sdk::util::base64_decode;
use url::Url;

const HOST: &str = "calendar.google.com";
const MAX_ID: usize = 512;

/// What a failed public feed of Google's means: the calendar is private.
pub const PRIVATE: &str = "Google keeps this calendar private, so it has no public feed. In Google Calendar on a computer, open Settings, choose the calendar under Settings for my calendars, and copy its Secret address in iCal format (under Integrate calendar) into this calendar's address in settings";

/// Only Google Calendar's own server: the plugin may reach only the server an address names.
fn google_host(url: &Url) -> bool {
    url.host_str().is_some_and(|h| h.eq_ignore_ascii_case(HOST))
}

/// A Google calendar's ID: an e-mail address, `…@group.calendar.google.com` or
/// `…@group.v.calendar.google.com`.
fn plausible(id: &str) -> bool {
    id.contains('@') && id.len() <= MAX_ID && !id.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn subscription(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    ["http://", "https://", "webcal://", "webcals://"].iter().any(|s| lower.starts_with(s))
}

/// What a `cid` or `src` names, written plainly or in base64 (either alphabet, padding
/// optional): a calendar ID, or the address of a calendar Google subscribes to elsewhere.
fn decode(value: &str) -> Option<Result<String, String>> {
    let value = value.trim();
    let named = |v: &str| -> Option<Result<String, String>> {
        if subscription(v) {
            return Some(Err(v.to_owned()));
        }
        plausible(v).then(|| Ok(v.to_owned()))
    };
    // A query's '+' arrives as a space.
    named(value).or_else(|| named(&String::from_utf8(base64_decode(&value.replace(' ', "+"))?).ok()?))
}

/// The public feed of the calendar a Google Calendar share link names. `None` for any other
/// address, a calendar's own iCal address included; an error for a Google link that names no
/// calendar this plugin can read.
pub fn public_feed(url: &Url) -> Option<Result<Url, String>> {
    if !google_host(url) || !url.path().starts_with("/calendar") || url.path().starts_with("/calendar/ical/") {
        return None;
    }
    let named = url.query_pairs().find(|(k, _)| k == "cid" || k == "src").map(|(_, v)| v.into_owned());
    let Some(named) = named else {
        return Some(Err(
            "This Google Calendar address names no calendar. Use the calendar's share link or its Secret address in iCal format".into(),
        ));
    };
    Some(match decode(&named) {
        Some(Ok(id)) => {
            let mut feed = Url::parse("https://calendar.google.com/calendar/ical/").expect("constant URL");
            feed.path_segments_mut().expect("https URL").pop_if_empty().extend([id.as_str(), "public", "basic.ics"]);
            Ok(feed)
        }
        Some(Err(elsewhere)) => {
            let host = Url::parse(&elsewhere).ok().and_then(|u| u.host_str().map(str::to_owned));
            Err(format!(
                "This Google Calendar link is Google's copy of a calendar from {}. Enter that calendar's own address instead",
                host.as_deref().unwrap_or("another server")
            ))
        }
        None => Err("This Google Calendar link names no calendar Runewatt can read. Use the calendar's share link or its Secret address in iCal format".into()),
    })
}

/// Google's public feed address for a calendar, which fails when the calendar is private.
pub fn is_public_feed(url: &Url) -> bool {
    let mut segments = url.path_segments().into_iter().flatten();
    url.host_str().is_some_and(|h| h.eq_ignore_ascii_case(HOST))
        && segments.next() == Some("calendar")
        && segments.next() == Some("ical")
        && segments.next().is_some()
        && segments.next() == Some("public")
}

/// A Google Calendar link that isn't an iCal address: always read as a feed, never as a
/// CalDAV account's address.
pub fn is_share_link(raw: &str) -> bool {
    Url::parse(raw.trim()).ok().is_some_and(|url| public_feed(&url).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(raw: &str) -> Option<Result<String, String>> {
        public_feed(&Url::parse(raw).unwrap()).map(|r| r.map(|u| u.to_string()))
    }

    #[test]
    fn share_links_become_the_calendars_public_feed() {
        let primary = "https://calendar.google.com/calendar/ical/someone@example.com/public/basic.ics".to_owned();
        // "someone@example.com" in base64, with and without padding, and plainly.
        for link in [
            "https://calendar.google.com/calendar/u/0?cid=c29tZW9uZUBleGFtcGxlLmNvbQ",
            "https://calendar.google.com/calendar/u/1/r?cid=c29tZW9uZUBleGFtcGxlLmNvbQ%3D%3D",
            "https://calendar.google.com/calendar/r?cid=someone%40example.com",
            "https://calendar.google.com/calendar/embed?src=someone%40example.com&ctz=America%2FNew_York",
        ] {
            assert_eq!(feed(link), Some(Ok(primary.clone())), "{link}");
        }
        // A holiday calendar's ID has a '#', which the path must escape.
        let holidays = "https://calendar.google.com/calendar/embed?src=en.usa%23holiday%40group.v.calendar.google.com";
        let url = public_feed(&Url::parse(holidays).unwrap()).unwrap().unwrap();
        assert_eq!(
            url.as_str(),
            "https://calendar.google.com/calendar/ical/en.usa%23holiday@group.v.calendar.google.com/public/basic.ics"
        );
        assert!(is_public_feed(&url));
        // URL-safe base64 of a group calendar's ID.
        let id = "abc+/?@group.calendar.google.com";
        let b64 = runewatt_plugin_sdk::util::base64url_encode(id.as_bytes());
        let url = public_feed(&Url::parse(&format!("https://calendar.google.com/calendar/u/0?cid={b64}")).unwrap());
        assert!(url.unwrap().unwrap().as_str().contains("abc+%2F%3F@group.calendar.google.com/public/basic.ics"));
    }

    #[test]
    fn other_addresses_are_left_alone_and_bad_links_say_why() {
        for other in [
            "https://calendar.google.com/calendar/ical/someone%40example.com/private-abc123/basic.ics",
            "https://calendar.google.com/calendar/ical/someone%40example.com/public/basic.ics",
            "https://calendar.example.com/calendar/u/0?cid=c29tZW9uZUBleGFtcGxlLmNvbQ",
            "https://www.google.com/search?cid=someone@example.com",
        ] {
            assert_eq!(feed(other), None, "{other}");
        }
        assert!(!is_share_link("https://calendar.google.com/calendar/ical/x%40example.com/private-abc/basic.ics"));
        assert!(is_share_link("https://calendar.google.com/calendar/u/0?cid=c29tZW9uZUBleGFtcGxlLmNvbQ"));
        assert!(feed("https://calendar.google.com/calendar/u/0").unwrap().is_err());
        assert!(feed("https://calendar.google.com/calendar/u/0?cid=bm90IGFuIGlk").unwrap().is_err());
        // Google's copy of a calendar from elsewhere names only that server.
        let webcal = runewatt_plugin_sdk::util::base64url_encode(b"webcal://ics.example.org/secret-token/cal.ics");
        let error = feed(&format!("https://calendar.google.com/calendar/u/0?cid={webcal}")).unwrap().unwrap_err();
        assert!(error.contains("ics.example.org") && !error.contains("secret-token"), "{error}");
        assert!(!is_public_feed(
            &Url::parse("https://calendar.google.com/calendar/ical/x%40example.com/private-abc/basic.ics").unwrap()
        ));
    }
}
