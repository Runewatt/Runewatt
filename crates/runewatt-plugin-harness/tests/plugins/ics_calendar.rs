use runewatt_harness::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The secret part of the feed address: it must never leave the plugin's settings.
const SECRET: &str = "s3cr3t-token";
const FEED: &str = "webcal://calendar.example.com/private/s3cr3t-token/basic.ics";

const ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Runewatt tests//EN\r\n\
BEGIN:VEVENT\r\nUID:standup\r\nDTSTAMP:20260101T000000Z\r\nSUMMARY:Standup\r\n\
DTSTART;TZID=America/New_York:20251229T090000\r\nDTEND;TZID=America/New_York:20251229T091500\r\n\
RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR\r\nEXDATE;TZID=America/New_York:20260107T090000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:standup\r\nDTSTAMP:20260101T000000Z\r\nRECURRENCE-ID;TZID=America/New_York:20260105T090000\r\n\
SUMMARY:Standup (moved)\r\nDTSTART;TZID=America/New_York:20260105T110000\r\nDURATION:PT15M\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:holiday\r\nDTSTAMP:20260101T000000Z\r\nSUMMARY:Holiday\\, family\r\n\
DTSTART;VALUE=DATE:20260101\r\nDTEND;VALUE=DATE:20260102\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:gone\r\nDTSTAMP:20260101T000000Z\r\nSUMMARY:Cancelled\r\nSTATUS:CANCELLED\r\n\
DTSTART:20260103T120000Z\r\nDURATION:PT1H\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

#[derive(Default)]
struct Fixture {
    requests: Vec<Req>,
    failure: Option<Resp>,
}
impl Fixture {
    fn reply(&mut self, req: &Req) -> Resp {
        self.requests.push(req.clone());
        if let Some(failure) = &self.failure {
            return failure.clone();
        }
        if req.header("If-None-Match") == Some("\"v1\"") {
            return Resp { status: 304, headers: vec![("ETag".into(), "\"v1\"".into())], body: vec![] };
        }
        Resp {
            status: 200,
            headers: vec![("Content-Type".into(), "text/calendar".into()), ("ETag".into(), "\"v1\"".into())],
            body: ICS.as_bytes().to_vec(),
        }
    }
}

fn fixture() -> Arc<Mutex<Fixture>> {
    Arc::new(Mutex::new(Fixture::default()))
}
fn config() -> Value {
    json!({"feeds":[FEED],"names":["Family"],"colors":["#3366CC"],"time_zone":"America/New_York"})
}
fn harness(cfg: Value, f: Arc<Mutex<Fixture>>) -> Harness {
    Harness::new("ics-calendar")
        .config(cfg)
        .net(FakeNet::new().http("calendar.example.com", move |r: &Req| f.lock().unwrap().reply(r)))
        .build()
        .unwrap()
}
fn range() -> Value {
    json!({"start_date_time":"2026-01-01T00:00:00Z","end_date_time":"2026-01-10T00:00:00Z"})
}
/// Everything the plugin shows or keeps: entities, storage and logs.
fn visible(h: &Harness) -> String {
    let host = h.host();
    let entities: Vec<_> =
        host.entities.values().map(|e| format!("{} {} {}", e.entity_id, e.state, e.attributes)).collect();
    let storage: Vec<_> = host.storage.values().map(|v| String::from_utf8_lossy(v).into_owned()).collect();
    let logs: Vec<_> = host.logs.iter().map(|(_, m)| m.clone()).collect();
    format!("{entities:?} {storage:?} {logs:?}")
}

#[test]
fn settings_without_feeds_are_refused_or_need_setup() {
    match Harness::new("ics-calendar").config(json!({})).build() {
        Err(e) => assert!(e.to_string().contains("config rejected"), "{e}"),
        Ok(_) => panic!("a config without feeds must be refused before the plugin sees it"),
    }
    let f = fixture();
    let mut h = harness(json!({"feeds":[]}), f.clone());
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    assert!(h.call("ics_calendar.test_connection", &[], json!({})).is_err());
    let mut plain = config();
    plain["feeds"] = json!(["http://calendar.example.com/private/s3cr3t-token/basic.ics"]);
    let mut h = harness(plain, f.clone());
    h.init().unwrap();
    let sensor = h.find("sensor", "connection");
    assert_eq!(h.state(&sensor).state, "needs_setup");
    assert!(!h.state(&sensor).attributes.to_string().contains(SECRET));
    assert!(f.lock().unwrap().requests.is_empty());
}

#[test]
fn feed_becomes_a_calendar_with_expanded_events_and_conditional_refreshes() {
    let f = fixture();
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    let result = h.call("ics_calendar.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["feeds"], 1);
    assert_eq!(result["events"], 3);
    let id = h.find("calendar", "feed_1");
    assert_eq!(h.state(&id).name.as_deref(), Some("Family"));
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "message"), "Holiday, family");
    assert_eq!(h.attr(&id, "all_day"), true);
    assert_eq!(h.attr(&id, "color"), "#3366cc");
    assert_eq!(h.attr(&id, "time_zone"), "America/New_York");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");

    let result = h.call("calendar.get_events", &[&id], range()).unwrap().unwrap();
    let events = result[&id]["events"].as_array().unwrap();
    let found: Vec<_> = events.iter().map(|e| (e["summary"].as_str().unwrap(), e["start"].as_str().unwrap())).collect();
    assert_eq!(events.len(), 4, "{found:?}");
    for expected in [
        ("Holiday, family", "2026-01-01"),
        ("Standup", "2026-01-02T14:00:00+00:00"),
        ("Standup (moved)", "2026-01-05T16:00:00+00:00"),
        ("Standup", "2026-01-09T14:00:00+00:00"),
    ] {
        assert!(found.contains(&expected), "{expected:?} missing from {found:?}");
    }
    let holiday = events.iter().find(|e| e["uid"] == "holiday").unwrap();
    assert_eq!(holiday["end"], "2026-01-02");
    assert_eq!(holiday["transparency"], "transparent");
    let moved = events.iter().find(|e| e["summary"] == "Standup (moved)").unwrap();
    assert_eq!(moved["recurrence_id"], "2026-01-05T14:00:00+00:00");

    // webcal:// is read over HTTPS; the next refresh asks whether the feed changed.
    h.advance(Duration::from_secs(15 * 60 + 5)).unwrap();
    {
        let f = f.lock().unwrap();
        assert_eq!(f.requests.len(), 2);
        assert!(f.requests.iter().all(|r| r.scheme == "https" && r.path == "/private/s3cr3t-token/basic.ics"));
        assert_eq!(f.requests[0].header("If-None-Match"), None);
        assert_eq!(f.requests[1].header("If-None-Match"), Some("\"v1\""));
    }
    assert_eq!(h.attr(&id, "event_count"), 3);
    assert!(h.call("calendar.get_events", &[&id], range()).unwrap().is_some());
    assert!(!visible(&h).contains(SECRET));

    let long = json!({"start_date_time":"2026-01-01T00:00:00Z","end_date_time":"2027-01-03T00:00:00Z"});
    assert!(h.call("calendar.get_events", &[&id], long).is_err());
}

#[test]
fn failures_back_off_keep_recent_events_and_never_reveal_the_address() {
    let f = fixture();
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    h.call("ics_calendar.test_connection", &[], json!({})).unwrap();
    let id = h.find("calendar", "feed_1");
    let sensor = h.find("sensor", "connection");

    f.lock().unwrap().failure = Some(Resp::text(404, "no feed at /private/s3cr3t-token/basic.ics"));
    let error = h.call("ics_calendar.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("Calendar feed 1 (Family)") && error.contains("calendar.example.com"), "{error}");
    assert!(!error.contains(SECRET), "{error}");
    // Data read a moment ago still serves, with the failure shown beside it.
    assert_eq!(h.state(&id).state, "off");
    assert!(h.attr(&id, "refresh_error").as_str().unwrap().contains("HTTP 404"));
    assert_eq!(h.state(&sensor).state, "unavailable");
    assert!(h.call("calendar.get_events", &[&id], range()).is_ok());

    // The first retry waits a minute.
    let count = f.lock().unwrap().requests.len();
    h.advance(Duration::from_secs(55)).unwrap();
    assert_eq!(f.lock().unwrap().requests.len(), count);
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(f.lock().unwrap().requests.len(), count + 1);

    // A web page in place of the feed is named for what it is.
    f.lock().unwrap().failure = Some(Resp::text(200, "<!DOCTYPE html><html>sign in</html>"));
    let error = h.call("ics_calendar.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("web page"), "{error}");

    // Redirects stay on the feed's own server.
    f.lock().unwrap().failure = Some(Resp {
        status: 302,
        headers: vec![("Location".into(), "https://elsewhere.example.org/s3cr3t-token.ics".into())],
        body: vec![],
    });
    let error = h.call("ics_calendar.test_connection", &[], json!({})).unwrap_err();
    assert!(!error.contains(SECRET), "{error}");
    assert!(f.lock().unwrap().requests.iter().all(|r| r.host == "calendar.example.com"));
    assert!(!visible(&h).contains(SECRET));

    // Recovery downloads the whole feed again and clears the error.
    f.lock().unwrap().failure = None;
    h.call("ics_calendar.test_connection", &[], json!({})).unwrap();
    assert_eq!(f.lock().unwrap().requests.last().unwrap().header("If-None-Match"), None);
    assert_eq!(h.state(&sensor).state, "connected");
    assert!(h.state(&id).attributes.get("refresh_error").is_none());

    // After a day without a successful read, old events are no longer served.
    f.lock().unwrap().failure = Some(Resp::text(503, "busy"));
    // In steps: one advance fires at most 10,000 timer ticks (under 14 hours of them).
    for _ in 0..25 {
        h.advance(Duration::from_secs(3600)).unwrap();
    }
    assert_eq!(h.state(&id).state, "unavailable");
    let error = h.call("calendar.get_events", &[&id], range()).unwrap_err();
    assert!(!error.contains(SECRET), "{error}");
}

#[test]
fn removed_feeds_take_their_calendars_with_them() {
    let f = fixture();
    let mut cfg = config();
    cfg["feeds"] = json!([FEED, "https://calendar.example.com/private/other/basic.ics"]);
    let mut h = harness(cfg, f.clone());
    h.init().unwrap();
    h.call("ics_calendar.test_connection", &[], json!({})).unwrap();
    let second = h.find("calendar", "feed_2");
    assert_eq!(h.state(&second).name.as_deref(), Some("Calendar feed 2"));
    h.reconfigure(config()).unwrap();
    assert!(!h.host().entities.contains_key(&second));
    assert!(h.host().entities.contains_key(&h.find("calendar", "feed_1")));
}

#[test]
fn local_feeds_use_the_local_network_permission_alone() {
    let f = fixture();
    let f2 = f.clone();
    // New York, so the all-day holiday hasn't begun at the harness clock's midnight UTC.
    let cfg =
        json!({"feeds":["http://192.168.1.9:8080/calendars/home.ics"],"local":true,"time_zone":"America/New_York"});
    let mut h = Harness::new("ics-calendar")
        .config(cfg)
        .revoke("network:http")
        .net(FakeNet::new().http("192.168.1.9", move |r: &Req| f2.lock().unwrap().reply(r)))
        .build()
        .unwrap();
    h.init().unwrap();
    h.call("ics_calendar.test_connection", &[], json!({})).unwrap();
    assert_eq!(f.lock().unwrap().requests[0].path, "/calendars/home.ics");
    assert_eq!(h.state(&h.find("calendar", "feed_1")).state, "off");

    let mut denied = Harness::new("ics-calendar").config(config()).revoke("network:http").build().unwrap();
    denied.init().unwrap();
    let error = denied.call("ics_calendar.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("permission") && !error.contains(SECRET), "{error}");
}

#[test]
fn production_host_admits_each_configured_feed_and_nothing_else() {
    let mut cfg = config();
    cfg["feeds"] = json!([FEED, "https://feeds.example.org/team.ics"]);
    let h = Hosted::new("ics-calendar").config(cfg.clone()).build().unwrap();
    // The production bridge stub answers "ok", not a calendar, so parsing fails. Reaching
    // the bridge proves the list-valued network grant admitted both hosts.
    let error = h.call("ics_calendar.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("iCalendar") && !error.contains(SECRET), "{error}");
    let urls: Vec<_> = h.bridge().http_requests().into_iter().map(|(_, r)| r.url).collect();
    assert!(urls.iter().any(|u| u.starts_with("https://calendar.example.com/")), "{urls:?}");
    assert!(urls.iter().any(|u| u.starts_with("https://feeds.example.org/")), "{urls:?}");
    let denied = Hosted::new("ics-calendar").config(cfg).revoke("network:http").build().unwrap();
    assert!(denied.call("ics_calendar.test_connection", &[], json!({})).unwrap_err().contains("permission"));
    assert!(denied.bridge().http_requests().is_empty());
}
