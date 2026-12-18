//! Calendars: iCal feeds and CalDAV accounts, read by one plugin.
use runewatt_harness::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---- iCal feeds ----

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
struct FeedServer {
    requests: Vec<Req>,
    failure: Option<Resp>,
}
impl FeedServer {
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

fn feed_fixture() -> Arc<Mutex<FeedServer>> {
    Arc::new(Mutex::new(FeedServer::default()))
}
fn feed_config() -> Value {
    json!({"calendars":[{"name":"Family","address":FEED,"color":"#3366CC"}],"time_zone":"America/New_York"})
}
fn feed_harness(cfg: Value, f: Arc<Mutex<FeedServer>>) -> Harness {
    Harness::new("calendars")
        .config(cfg)
        .net(FakeNet::new().http("calendar.example.com", move |r: &Req| f.lock().unwrap().reply(r)))
        .build()
        .unwrap()
}
fn feed_range() -> Value {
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
fn settings_without_addresses_are_refused_or_need_setup() {
    match Harness::new("calendars").config(json!({})).build() {
        Err(e) => assert!(e.to_string().contains("config rejected"), "{e}"),
        Ok(_) => panic!("a config without addresses must be refused before the plugin sees it"),
    }
    let f = feed_fixture();
    let mut h = feed_harness(json!({"calendars":[]}), f.clone());
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    assert!(h.call("calendars.test_connection", &[], json!({})).is_err());
    let mut plain = feed_config();
    plain["calendars"][0]["address"] = json!("http://calendar.example.com/private/s3cr3t-token/basic.ics");
    let mut h = feed_harness(plain, f.clone());
    h.init().unwrap();
    let sensor = h.find("sensor", "connection");
    assert_eq!(h.state(&sensor).state, "needs_setup");
    assert!(!h.state(&sensor).attributes.to_string().contains(SECRET));
    assert!(f.lock().unwrap().requests.is_empty());
}

#[test]
fn feed_becomes_a_calendar_with_expanded_events_and_conditional_refreshes() {
    let f = feed_fixture();
    let mut h = feed_harness(feed_config(), f.clone());
    h.init().unwrap();
    let result = h.call("calendars.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["feeds"], 1);
    assert_eq!(result["accounts"], 0);
    assert_eq!(result["events"], 3);
    let id = h.find("calendar", "feed_1");
    assert_eq!(h.state(&id).name.as_deref(), Some("Family"));
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "message"), "Holiday, family");
    assert_eq!(h.attr(&id, "all_day"), true);
    assert_eq!(h.attr(&id, "color"), "#3366cc");
    assert_eq!(h.attr(&id, "time_zone"), "America/New_York");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");

    let result = h.call("calendar.get_events", &[&id], feed_range()).unwrap().unwrap();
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
    assert!(h.call("calendar.get_events", &[&id], feed_range()).unwrap().is_some());
    assert!(!visible(&h).contains(SECRET));

    let long = json!({"start_date_time":"2026-01-01T00:00:00Z","end_date_time":"2027-01-03T00:00:00Z"});
    assert!(h.call("calendar.get_events", &[&id], long).is_err());
}

#[test]
fn failures_back_off_keep_recent_events_and_never_reveal_the_address() {
    let f = feed_fixture();
    let mut h = feed_harness(feed_config(), f.clone());
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let id = h.find("calendar", "feed_1");
    let sensor = h.find("sensor", "connection");

    f.lock().unwrap().failure = Some(Resp::text(404, "no feed at /private/s3cr3t-token/basic.ics"));
    let error = h.call("calendars.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("Calendar feed 1 (Family)") && error.contains("calendar.example.com"), "{error}");
    assert!(!error.contains(SECRET), "{error}");
    // Data read a moment ago still serves, with the failure shown beside it.
    assert_eq!(h.state(&id).state, "off");
    assert!(h.attr(&id, "refresh_error").as_str().unwrap().contains("HTTP 404"));
    assert_eq!(h.state(&sensor).state, "unavailable");
    assert!(h.call("calendar.get_events", &[&id], feed_range()).is_ok());

    // The first retry waits a minute.
    let count = f.lock().unwrap().requests.len();
    h.advance(Duration::from_secs(55)).unwrap();
    assert_eq!(f.lock().unwrap().requests.len(), count);
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(f.lock().unwrap().requests.len(), count + 1);

    // A web page in place of the feed is named for what it is.
    f.lock().unwrap().failure = Some(Resp::text(200, "<!DOCTYPE html><html>sign in</html>"));
    let error = h.call("calendars.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("web page"), "{error}");

    // Redirects stay on the feed's own server.
    f.lock().unwrap().failure = Some(Resp {
        status: 302,
        headers: vec![("Location".into(), "https://elsewhere.example.org/s3cr3t-token.ics".into())],
        body: vec![],
    });
    let error = h.call("calendars.test_connection", &[], json!({})).unwrap_err();
    assert!(!error.contains(SECRET), "{error}");
    assert!(f.lock().unwrap().requests.iter().all(|r| r.host == "calendar.example.com"));
    assert!(!visible(&h).contains(SECRET));

    // Recovery downloads the whole feed again and clears the error.
    f.lock().unwrap().failure = None;
    h.call("calendars.test_connection", &[], json!({})).unwrap();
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
    let error = h.call("calendar.get_events", &[&id], feed_range()).unwrap_err();
    assert!(!error.contains(SECRET), "{error}");
}

#[test]
fn google_share_links_read_the_public_feed_and_private_calendars_say_where_the_secret_address_is() {
    // "someone@example.com" in base64, as Google's share links carry it.
    let link = "https://calendar.google.com/calendar/u/0?cid=c29tZW9uZUBleGFtcGxlLmNvbQ";
    let private = Arc::new(Mutex::new(false));
    let paths = Arc::new(Mutex::new(Vec::new()));
    let (p, seen) = (private.clone(), paths.clone());
    let mut h = Harness::new("calendars")
        .config(json!({"calendars":[{"name":"Mine","address":link}],"time_zone":"America/New_York"}))
        .net(FakeNet::new().http("calendar.google.com", move |r: &Req| {
            seen.lock().unwrap().push(r.path.clone());
            match *p.lock().unwrap() {
                false => Resp {
                    status: 200,
                    headers: vec![("Content-Type".into(), "text/calendar".into())],
                    body: ICS.as_bytes().to_vec(),
                },
                true => Resp::text(404, "Not Found"),
            }
        }))
        .build()
        .unwrap();
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    assert_eq!(paths.lock().unwrap().last().unwrap(), "/calendar/ical/someone@example.com/public/basic.ics");
    let id = h.find("calendar", "feed_1");
    assert!(h.call("calendar.get_events", &[&id], feed_range()).is_ok());

    *private.lock().unwrap() = true;
    let error = h.call("calendars.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("private") && error.contains("Secret address in iCal format"), "{error}");
    assert!(!error.contains("CalDAV"), "{error}");
}

#[test]
fn removed_feeds_take_their_calendars_with_them() {
    let f = feed_fixture();
    let mut cfg = feed_config();
    cfg["calendars"] = json!([
        {"name":"Family","address":FEED},
        {"name":"Team","address":"https://calendar.example.com/private/other/basic.ics"}
    ]);
    let mut h = feed_harness(cfg, f.clone());
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let second = h.find("calendar", "feed_2");
    assert_eq!(h.state(&second).name.as_deref(), Some("Team"));
    h.reconfigure(feed_config()).unwrap();
    assert!(!h.host().entities.contains_key(&second));
    assert!(h.host().entities.contains_key(&h.find("calendar", "feed_1")));
}

#[test]
fn local_feeds_use_the_local_network_permission_alone() {
    let f = feed_fixture();
    let f2 = f.clone();
    // New York, so the all-day holiday hasn't begun at the harness clock's midnight UTC.
    let cfg = json!({
        "calendars":[{"name":"Home","address":"http://192.168.1.9:8080/calendars/home.ics"}],
        "local":true,"time_zone":"America/New_York"
    });
    let mut h = Harness::new("calendars")
        .config(cfg)
        .revoke("network:http")
        .net(FakeNet::new().http("192.168.1.9", move |r: &Req| f2.lock().unwrap().reply(r)))
        .build()
        .unwrap();
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    assert_eq!(f.lock().unwrap().requests[0].path, "/calendars/home.ics");
    assert_eq!(h.state(&h.find("calendar", "feed_1")).state, "off");

    let mut denied = Harness::new("calendars").config(feed_config()).revoke("network:http").build().unwrap();
    denied.init().unwrap();
    let error = denied.call("calendars.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("permission") && !error.contains(SECRET), "{error}");
}

#[test]
fn production_host_admits_each_configured_feed_and_nothing_else() {
    let mut cfg = feed_config();
    cfg["calendars"] =
        json!([{"name":"Family","address":FEED},{"name":"Team","address":"https://feeds.example.org/team.ics"}]);
    let h = Hosted::new("calendars").config(cfg.clone()).build().unwrap();
    // The production bridge stub answers "ok", not a calendar, so parsing fails. Reaching
    // the bridge proves the list-valued network grant admitted both hosts.
    let error = h.call("calendars.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("iCalendar") && !error.contains(SECRET), "{error}");
    let urls: Vec<_> = h.bridge().http_requests().into_iter().map(|(_, r)| r.url).collect();
    assert!(urls.iter().any(|u| u.starts_with("https://calendar.example.com/")), "{urls:?}");
    assert!(urls.iter().any(|u| u.starts_with("https://feeds.example.org/")), "{urls:?}");
    let denied = Hosted::new("calendars").config(cfg).revoke("network:http").build().unwrap();
    assert!(denied.call("calendars.test_connection", &[], json!({})).unwrap_err().contains("permission"));
    assert!(denied.bridge().http_requests().is_empty());
}

// ---- CalDAV accounts ----

const ROOT: &str = "<d:multistatus xmlns:d='DAV:' xmlns:c='urn:ietf:params:xml:ns:caldav'>";
fn multi(rows: &str) -> String {
    format!("{ROOT}{rows}</d:multistatus>")
}
fn row(href: &str, props: &str) -> String {
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{props}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}
fn collection(href: &str, name: &str) -> String {
    row(
        href,
        &format!(
            "<d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>{name}</d:displayname><c:supported-calendar-component-set><c:comp name='VEVENT'/></c:supported-calendar-component-set>"
        ),
    )
}
fn ical(events: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Runewatt tests//EN\r\n{events}END:VCALENDAR\r\n")
}
fn event(uid: &str, extra: &str) -> String {
    format!("BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20260101T000000Z\r\n{extra}\r\nEND:VEVENT\r\n")
}
fn report(events: &str) -> Resp {
    Resp::text(
        207,
        &multi(&row("/home/work/one.ics", &format!("<c:calendar-data><![CDATA[{}]]></c:calendar-data>", ical(events)))),
    )
}
fn config() -> Value {
    json!({
        "calendars":[{"name":"Work","address":"https://cal.example/account/","username":"alice","password":"app-secret"}],
        "time_zone":"America/New_York"
    })
}
fn range() -> Value {
    json!({"start_date_time":"2026-01-01T00:00:00Z","end_date_time":"2026-01-03T00:00:00Z"})
}

#[derive(Default)]
struct Fixture {
    requests: Vec<Req>,
    events: String,
    failure: Option<Resp>,
    calendars: usize,
    home: Option<String>,
}
impl Fixture {
    fn reply(&mut self, req: &Req) -> Resp {
        self.requests.push(req.clone());
        if let Some(failure) = &self.failure {
            return failure.clone();
        }
        if req.method == "REPORT" {
            return report(&self.events);
        }
        let path = req.path.clone();
        let rows = match path.as_str() {
            "/account/" => row(
                "/account/",
                "<d:resourcetype/><d:current-user-principal><d:href>/principal/alice/</d:href></d:current-user-principal>",
            ),
            "/principal/alice/" => row(
                "/principal/alice/",
                &format!(
                    "<d:resourcetype/><c:calendar-home-set><d:href>{}</d:href></c:calendar-home-set>",
                    self.home.as_deref().unwrap_or("/home/")
                ),
            ),
            "/home/" => (0..self.calendars)
                .map(|i| collection(&format!("/home/{i}/"), &format!("Calendar {i}")))
                .collect::<Vec<_>>()
                .join(""),
            _ => collection(&path, "Direct calendar"),
        };
        Resp::text(207, &multi(&rows))
    }
}

fn fixture() -> Arc<Mutex<Fixture>> {
    Arc::new(Mutex::new(Fixture {
        calendars: 2,
        events: event(
            "one",
            "SUMMARY:Work\\, planning\r\nDTSTART:20260101T120000Z\r\nDTEND:20260101T130000Z\r\nDESCRIPTION:First line\\nSecond line",
        ),
        ..Default::default()
    }))
}
fn harness(cfg: Value, f: Arc<Mutex<Fixture>>) -> Harness {
    Harness::new("calendars")
        .config(cfg)
        .net(FakeNet::new().http("cal.example", move |r: &Req| f.lock().unwrap().reply(r)))
        .build()
        .unwrap()
}
fn calendars(h: &Harness) -> Vec<String> {
    h.host().entities.keys().filter(|id| id.starts_with("calendar.")).cloned().collect()
}

/// The real engine queries the Wasm provider, then executes an action for every occurrence.
/// Transport is injected by the caller: protocol fixtures in CI, Radicale in the live check.
fn assert_automation_occurrences(h: Arc<Mutex<Harness>>, id: &str, at: &str, expected: &[(&str, &str)]) {
    use chrono::{DateTime, Duration as Cd, Utc};
    use runewatt_core::{EntityId, Runewatt, ServiceDescription, SetStateOptions, SupportsResponse};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let at = DateTime::parse_from_rfc3339(at).unwrap().with_timezone(&Utc);
    let home = Runewatt::new_in_memory();
    home.config.write().time_zone = "UTC".into();
    {
        let h = h.lock().unwrap();
        let state = h.state(id);
        home.states
            .set(
                EntityId::new(id).unwrap(),
                &state.state,
                state.attributes.as_object().unwrap().clone(),
                SetStateOptions::default(),
            )
            .unwrap();
    }
    let fetched = Arc::new(AtomicUsize::new(0));
    let reads = fetched.clone();
    home.services
        .register_fn(
            "calendar",
            "get_events",
            ServiceDescription { supports_response: SupportsResponse::Only, ..Default::default() },
            move |call: runewatt_core::ServiceCall| {
                let h = h.clone();
                let reads = reads.clone();
                async move {
                    let result = tokio::task::spawn_blocking(move || {
                        let targets: Vec<_> = call.targets().iter().map(EntityId::as_str).collect();
                        h.lock()
                            .unwrap()
                            .call("calendar.get_events", &targets, json!(call.data))
                            .map_err(runewatt_core::ServiceError::Failed)
                    })
                    .await
                    .unwrap();
                    // On the current-thread runtime the engine consumes this answer in
                    // the same poll, before the test can advance its manual clock.
                    if result.is_ok() {
                        reads.fetch_add(1, Ordering::SeqCst);
                    }
                    result
                }
            },
        )
        .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let engine = runewatt_automation::Engine::new(home.clone(), Arc::new(runewatt_automation::AllowAll));
        engine.start_manual_clock(at - Cd::minutes(10));
        let (automation, problems) = runewatt_automation::parse(&json!({
            "id":"calendar_check","mode":"parallel","max":10,
            "triggers":[{"trigger":"calendar","entity_id":id,"event":"start"}],
            "actions":[{"event":"calendar_triggered","event_data":{
                "uid":"{{ trigger.calendar_event.uid }}", "recurrence_id":"{{ trigger.calendar_event.recurrence_id }}"
            }}]
        }));
        assert!(problems.iter().all(|p| p.severity != runewatt_automation::Severity::Error), "{problems:?}");
        engine.set(automation.unwrap(), true);
        let mut events = home.bus.subscribe(Some("calendar_triggered"));
        engine.tick_at(at - Cd::minutes(9));
        tokio::time::timeout(Duration::from_secs(10), async {
            while fetched.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the engine must fetch events from the Wasm provider");
        engine.tick_at(at);
        let mut actual = Vec::new();
        for _ in expected {
            let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap();
            actual.push((
                event.data["uid"].as_str().unwrap().to_owned(),
                event.data["recurrence_id"].as_str().unwrap().to_owned(),
            ));
        }
        actual.sort();
        let mut expected: Vec<_> = expected.iter().map(|(uid, rid)| (uid.to_string(), rid.to_string())).collect();
        expected.sort();
        assert_eq!(actual, expected);
        engine.tick_at(at + Cd::seconds(1));
        assert!(
            tokio::time::timeout(Duration::from_millis(30), events.recv()).await.is_err(),
            "duplicate occurrence fired"
        );
    });
}

#[test]
fn fetched_caldav_occurrences_drive_actions_once_including_all_day_events() {
    let f = fixture();
    f.lock().unwrap().events = [
        event("one", "SUMMARY:Same title\r\nDTSTART:20260101T120000Z\r\nDURATION:PT1H"),
        event("two", "SUMMARY:Same title\r\nDTSTART:20260101T120000Z\r\nDURATION:PT1H"),
        event("holiday", "SUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20260102\r\nDURATION:P1D"),
    ]
    .join("");
    let mut h = harness(config(), f);
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let id = calendars(&h)[0].clone();
    let h = Arc::new(Mutex::new(h));
    assert_automation_occurrences(
        h.clone(),
        &id,
        "2026-01-01T12:00:00Z",
        &[("one", "2026-01-01T12:00:00+00:00"), ("two", "2026-01-01T12:00:00+00:00")],
    );
    assert_automation_occurrences(h, &id, "2026-01-02T05:00:00Z", &[("holiday", "2026-01-02")]);
}

#[test]
fn account_discovery_setup_and_event_reads() {
    let f = fixture();
    let mut h = harness(json!({"calendars":[]}), f.clone());
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    assert!(h.call("calendars.test_connection", &[], json!({})).is_err());
    assert!(f.lock().unwrap().requests.is_empty());
    h.reconfigure(config()).unwrap();
    let result = h.call("calendars.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["calendars"], 2);
    assert_eq!((result["accounts"].as_u64(), result["feeds"].as_u64()), (Some(1), Some(0)));
    let ids = calendars(&h);
    assert_eq!(ids.len(), 2);
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).attributes["pending_calendars"], 0);
    let result = h.call("calendar.get_events", &[&ids[0], &ids[1]], range()).unwrap().unwrap();
    assert_eq!(result[&ids[0]]["events"][0]["summary"], "Work, planning");
    assert_eq!(result[&ids[1]]["events"][0]["description"], "First line\nSecond line");
    assert_eq!(result[&ids[0]]["events"][0]["start"], "2026-01-01T12:00:00+00:00");
    let f = f.lock().unwrap();
    assert_eq!(f.requests.iter().filter(|r| r.method == "PROPFIND").count(), 3);
    assert!(
        f.requests
            .iter()
            .all(|r| r.headers.iter().any(|(k, v)| k == "Authorization" && v == "Basic YWxpY2U6YXBwLXNlY3JldA=="))
    );
    // Series come back whole and are expanded here, so servers that can't expand still work.
    let request = f.requests.iter().find(|r| r.method == "REPORT").unwrap();
    let body = String::from_utf8_lossy(&request.body);
    assert!(body.contains("<c:time-range") && !body.contains("<c:expand"), "{body}");
    assert!(!String::from_utf8_lossy(h.host().storage.get("calendars-v1").unwrap()).contains("app-secret"));
}

#[test]
fn recurrence_id_all_day_duration_folding_and_timezone_are_preserved() {
    let f = fixture();
    f.lock().unwrap().events = [
        event(
            "repeat",
            "SUMMARY:Same title\r\nDTSTART:20260101T120000Z\r\nDURATION:PT1H\r\nRECURRENCE-ID:20260101T120000Z",
        ),
        event(
            "repeat",
            "SUMMARY:Moved occurrence\r\nDTSTART:20260102T140000Z\r\nDURATION:PT30M\r\nRECURRENCE-ID:20260102T120000Z",
        ),
        event("another", "SUMMARY:Same title\r\nDTSTART:20260101T120000Z\r\nDTEND:20260101T130000Z"),
        event("day", "SUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20260101\r\nDURATION:P1D"),
        event(
            "local",
            "SUMMARY:Long \r\n folded title\r\nDTSTART;TZID=America/New_York:20260101T090000\r\nDURATION:PT1H",
        ),
        event("cancel", "STATUS:CANCELLED"),
    ]
    .join("");
    let mut h = harness(config(), f);
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let id = calendars(&h)[0].clone();
    let result = h.call("calendar.get_events", &[&id], range()).unwrap().unwrap();
    let events = result[&id]["events"].as_array().unwrap();
    assert_eq!(events.len(), 5);
    assert_eq!(events[0]["start"], "2026-01-01");
    assert_eq!(events[0]["end"], "2026-01-02");
    assert!(events.iter().any(|e| e["summary"] == "Long folded title" && e["start"] == "2026-01-01T14:00:00+00:00"));
    assert!(
        events.iter().any(|e| e["summary"] == "Moved occurrence" && e["recurrence_id"] == "2026-01-02T12:00:00+00:00")
    );
}

#[test]
fn unexpanded_series_are_expanded_here_and_unreadable_events_are_counted() {
    let f = fixture();
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let id = calendars(&h)[0].clone();
    f.lock().unwrap().events = [
        event("daily", "SUMMARY:Daily\r\nDTSTART:20260101T120000Z\r\nDURATION:PT1H\r\nRRULE:FREQ=DAILY"),
        event("nostart", "SUMMARY:No start"),
        event("zone", "SUMMARY:Unknown zone\r\nDTSTART;TZID=Unknown/Zone:20260101T120000"),
    ]
    .join("");
    let result = h.call("calendar.get_events", &[&id], range()).unwrap().unwrap();
    let starts: Vec<_> = result[&id]["events"].as_array().unwrap().iter().map(|e| e["start"].clone()).collect();
    assert_eq!(starts, [json!("2026-01-01T12:00:00+00:00"), json!("2026-01-02T12:00:00+00:00")]);
    // The status says what was left out instead of showing a quietly shorter schedule.
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let detail = h.attr(&h.find("sensor", "connection"), "detail");
    assert!(detail.as_str().unwrap().contains("2 events have an unreadable"), "{detail}");

    for response in [
        Resp::text(401, "private-account-secret"),
        Resp::text(207, "<bad>"),
        Resp::text(207, &format!("<!DOCTYPE x [<!ENTITY secret 'x'>]>{}", multi(""))),
        Resp::text(207, &multi(&row("/event.ics", "<c:calendar-data>bad</c:calendar-data>"))),
    ] {
        f.lock().unwrap().failure = Some(response);
        let error = h.call("calendar.get_events", &[&id], range()).unwrap_err();
        assert!(!error.contains("private-account-secret"));
    }
}

#[test]
fn oversized_or_partial_calendars_fail_without_pruning_or_truncating() {
    let f = fixture();
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let ids = calendars(&h);
    f.lock().unwrap().failure =
        Some(Resp::text(207, &multi(&row("/account/", "<d:displayname>Missing type</d:displayname>"))));
    assert!(h.call("calendars.test_connection", &[], json!({})).is_err());
    assert_eq!(calendars(&h), ids);
    f.lock().unwrap().failure = None;
    f.lock().unwrap().calendars = 65;
    assert!(h.call("calendars.test_connection", &[], json!({})).unwrap_err().contains("64"));
    assert_eq!(calendars(&h), ids);
    f.lock().unwrap().events =
        (0..2001).map(|n| event(&format!("event-{n}"), "DTSTART:20260101T120000Z\r\nDURATION:PT1H")).collect();
    assert!(h.call("calendar.get_events", &[&ids[0]], range()).unwrap_err().contains("2000"));
    f.lock().unwrap().failure = Some(Resp::text(207, &"x".repeat(1024 * 1024 + 1)));
    assert!(h.call("calendar.get_events", &[&ids[0]], range()).is_err());
}

#[test]
fn failed_event_refresh_backs_off_and_recovers_without_stale_previews() {
    let f = fixture();
    f.lock().unwrap().calendars = 1;
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let id = calendars(&h)[0].clone();
    assert_eq!(h.attr(&id, "message"), "Work, planning");
    f.lock().unwrap().failure = Some(Resp::text(503, "busy"));
    h.advance(Duration::from_secs(900)).unwrap();
    assert_eq!(h.state(&id).state, "unavailable");
    assert!(h.state(&id).attributes.get("message").is_none());
    let count = f.lock().unwrap().requests.len();
    h.advance(Duration::from_secs(55)).unwrap();
    assert_eq!(f.lock().unwrap().requests.len(), count);
    f.lock().unwrap().failure = None;
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&id).state, "off");
    assert_eq!(h.attr(&id, "message"), "Work, planning");
}

#[test]
fn inventory_failures_preserve_entities_and_successful_removal_prunes_them() {
    let f = fixture();
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    let ids = calendars(&h);
    h.restart().unwrap();
    assert_eq!(calendars(&h), ids);
    assert!(ids.iter().all(|id| h.state(id).state == "unavailable"));
    // Settings that can't be read keep the saved calendars for when they're fixed.
    let mut typo = config();
    typo["time_zone"] = json!("Not/AZone");
    h.reconfigure(typo).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    h.reconfigure(config()).unwrap();
    assert_eq!(calendars(&h), ids);
    f.lock().unwrap().failure = Some(Resp::text(503, "busy"));
    assert!(h.call("calendars.test_connection", &[], json!({})).is_err());
    assert_eq!(calendars(&h), ids);
    {
        let mut f = f.lock().unwrap();
        f.failure = None;
        f.calendars = 1;
    }
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    assert_eq!(calendars(&h).len(), 1);
    f.lock().unwrap().calendars = 0;
    assert_eq!(h.call("calendars.test_connection", &[], json!({})).unwrap().unwrap()["calendars"], 0);
    assert!(calendars(&h).is_empty());
}

#[test]
fn foreign_hrefs_and_redirects_do_not_receive_credentials() {
    let f = fixture();
    f.lock().unwrap().home = Some("https://other.example/home/".into());
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    assert!(h.call("calendars.test_connection", &[], json!({})).unwrap_err().contains("different CalDAV"));
    assert_eq!(f.lock().unwrap().requests.len(), 2);
    f.lock().unwrap().failure =
        Some(Resp { status: 302, headers: vec![("Location".into(), "https://other.example/".into())], body: vec![] });
    assert!(h.call("calendars.test_connection", &[], json!({})).unwrap_err().contains("redirects"));
    assert!(f.lock().unwrap().requests.iter().all(|r| r.url.starts_with("https://cal.example/")));
}

#[test]
fn direct_calendar_and_local_transport_keep_permissions_independent() {
    let f = fixture();
    let f2 = f.clone();
    let mut cfg = config();
    cfg["calendars"][0]["address"] = json!("http://192.168.1.9:5232/home/work/");
    cfg["local"] = json!(true);
    let mut h = Harness::new("calendars")
        .config(cfg)
        .revoke("network:http")
        .net(FakeNet::new().http("192.168.1.9", move |r: &Req| f2.lock().unwrap().reply(r)))
        .build()
        .unwrap();
    h.init().unwrap();
    h.call("calendars.test_connection", &[], json!({})).unwrap();
    assert_eq!(calendars(&h).len(), 1);
    assert_eq!(f.lock().unwrap().requests[0].method, "PROPFIND");
    let mut denied = Harness::new("calendars").config(config()).revoke("network:http").build().unwrap();
    denied.init().unwrap();
    assert!(denied.call("calendars.test_connection", &[], json!({})).unwrap_err().contains("permission"));
}

#[test]
fn production_host_admits_dav_methods_without_widening_permissions() {
    let h = Hosted::new("calendars").config(config()).build().unwrap();
    // The production bridge stub returns HTTP 200, not a DAV multistatus, so protocol
    // validation fails. Reaching the bridge proves PROPFIND passed the real host policy.
    assert!(h.call("calendars.test_connection", &[], json!({})).unwrap_err().contains("HTTP 200"));
    assert_eq!(h.bridge().http_requests()[0].1.method, "PROPFIND");
    let denied = Hosted::new("calendars").config(config()).revoke("network:http").build().unwrap();
    assert!(denied.call("calendars.test_connection", &[], json!({})).unwrap_err().contains("permission"));
    assert!(denied.bridge().http_requests().is_empty());
}

#[test]
#[ignore = "requires the disposable Radicale described in plugins/calendars/README.md"]
fn live_radicale_expands_exclusions_moved_occurrences_and_daylight_saving() {
    use std::io::{Read, Write};
    // Test-only transport maps an allowlisted fixture name to the loopback server. The
    // real plugin host continues to refuse loopback and this machine's addresses.
    let net = FakeNet::new().http("cal.example", |r: &Req| {
        let mut stream = std::net::TcpStream::connect("127.0.0.1:52329").unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut wire = format!(
            "{} {} HTTP/1.1\r\nHost: 127.0.0.1:52329\r\nConnection: close\r\nContent-Length: {}\r\n",
            r.method,
            r.path,
            r.body.len()
        );
        for (key, value) in &r.headers {
            wire.push_str(&format!("{key}: {value}\r\n"));
        }
        wire.push_str("\r\n");
        stream.write_all(wire.as_bytes()).unwrap();
        stream.write_all(&r.body).unwrap();
        let mut bytes = Vec::new();
        stream.take(2 * 1024 * 1024).read_to_end(&mut bytes).unwrap();
        let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&bytes[..end]);
        let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        assert!(!head.to_ascii_lowercase().contains("transfer-encoding: chunked"));
        Resp { status, headers: vec![], body: bytes[end + 4..].to_vec() }
    });
    let mut cfg = config();
    cfg["calendars"][0]["address"] = json!("https://cal.example/");
    let mut h = Harness::new("calendars").config(cfg).net(net).build().unwrap();
    h.init().unwrap();
    let setup = h.call("calendars.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(setup["calendars"], 1);
    let id = calendars(&h)[0].clone();
    let result = h
        .call(
            "calendar.get_events",
            &[&id],
            json!({"start_date_time":"2026-03-06T00:00:00Z","end_date_time":"2026-03-10T00:00:00Z"}),
        )
        .unwrap()
        .unwrap();
    let events = result[&id]["events"].as_array().unwrap();
    assert_eq!(events.len(), 3, "{events:?}");
    assert_eq!(events[0]["start"], "2026-03-06T14:00:00+00:00");
    assert_eq!(events[1]["start"], "2026-03-08T15:00:00+00:00");
    assert_eq!(events[1]["recurrence_id"], "2026-03-08T13:00:00+00:00");
    assert_eq!(events[2]["start"], "2026-03-09T13:00:00+00:00");
    let h = Arc::new(Mutex::new(h));
    assert_automation_occurrences(
        h.clone(),
        &id,
        "2026-03-06T14:00:00Z",
        &[("recurrence-test", "2026-03-06T14:00:00+00:00")],
    );
    assert_automation_occurrences(h.clone(), &id, "2026-03-07T14:00:00Z", &[]);
    assert_automation_occurrences(h.clone(), &id, "2026-03-08T13:00:00Z", &[]);
    assert_automation_occurrences(
        h.clone(),
        &id,
        "2026-03-08T15:00:00Z",
        &[("recurrence-test", "2026-03-08T13:00:00+00:00")],
    );
    assert_automation_occurrences(h, &id, "2026-03-09T13:00:00Z", &[("recurrence-test", "2026-03-09T13:00:00+00:00")]);
}

/// One plugin reads both kinds: a feed and an account side by side, each address classified
/// by its form, and an account address entered without a username said to need one.
#[test]
fn feeds_and_accounts_side_by_side_and_account_addresses_without_a_username() {
    let dav = fixture();
    let feeds = feed_fixture();
    let (d2, f2) = (dav.clone(), feeds.clone());
    let net = FakeNet::new()
        .http("cal.example", move |r: &Req| d2.lock().unwrap().reply(r))
        .http("calendar.example.com", move |r: &Req| f2.lock().unwrap().reply(r));
    let cfg = json!({
        "calendars":[
            {"name":"Family","address":FEED},
            {"name":"Work","address":"https://cal.example/account/","username":"alice","password":"app-secret"}
        ],
        "time_zone":"America/New_York"
    });
    let mut h = Harness::new("calendars").config(cfg).net(net).build().unwrap();
    h.init().unwrap();
    let result = h.call("calendars.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!((result["feeds"].as_u64(), result["accounts"].as_u64()), (Some(1), Some(1)));
    assert_eq!(result["calendars"], 3);
    let feed = h.find("calendar", "feed_1");
    assert_eq!(h.state(&feed).name.as_deref(), Some("Family"));
    assert_eq!(calendars(&h).len(), 3);
    // The feed's address is never sent the account's password.
    assert!(feeds.lock().unwrap().requests.iter().all(|r| r.header("Authorization").is_none()));
    let ids: Vec<_> = calendars(&h).into_iter().filter(|id| *id != feed).collect();
    let both = h.call("calendar.get_events", &[&feed, &ids[0]], range()).unwrap().unwrap();
    assert_eq!(both[&feed]["events"][0]["summary"], "Holiday, family");
    assert_eq!(both[&ids[0]]["events"][0]["summary"], "Work, planning");
    assert!(!visible(&h).contains(SECRET) && !visible(&h).contains("app-secret"));

    // Without a username an address that isn't plainly a feed is read as one, and when the
    // server answers with something else, the error says to enter the account's details.
    let mut h = harness(json!({"calendars":[{"name":"Work","address":"https://cal.example/account/"}]}), dav.clone());
    h.init().unwrap();
    let error = h.call("calendars.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("CalDAV account address") && error.contains("username"), "{error}");
    assert!(dav.lock().unwrap().requests.iter().any(|r| r.method == "GET"));
}

/// Each account signs in with its own login, and no server sees another account's.
#[test]
fn each_account_uses_its_own_login() {
    let (work, home) = (fixture(), fixture());
    let (w2, h2) = (work.clone(), home.clone());
    let net = FakeNet::new()
        .http("cal.example", move |r: &Req| w2.lock().unwrap().reply(r))
        .http("dav.example.org", move |r: &Req| h2.lock().unwrap().reply(r));
    let cfg = json!({
        "calendars":[
            {"name":"Work","address":"https://cal.example/account/","username":"alice","password":"app-secret"},
            {"name":"Home","address":"https://dav.example.org/account/","username":"bob","password":"other-secret"}
        ],
        "time_zone":"America/New_York"
    });
    let mut h = Harness::new("calendars").config(cfg.clone()).net(net).build().unwrap();
    h.init().unwrap();
    let result = h.call("calendars.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!((result["accounts"].as_u64(), result["calendars"].as_u64()), (Some(2), Some(4)));
    let ids = calendars(&h);
    assert_eq!(ids.len(), 4);
    h.advance(Duration::from_secs(5)).unwrap();
    h.call("calendar.get_events", &ids.iter().map(String::as_str).collect::<Vec<_>>(), range()).unwrap();
    let auth = |f: &Arc<Mutex<Fixture>>, expected: &str| {
        let f = f.lock().unwrap();
        assert!(!f.requests.is_empty());
        assert!(f.requests.iter().all(|r| r.header("Authorization") == Some(expected)), "{expected}");
    };
    auth(&work, "Basic YWxpY2U6YXBwLXNlY3JldA==");
    auth(&home, "Basic Ym9iOm90aGVyLXNlY3JldA==");
    assert!(!visible(&h).contains("app-secret") && !visible(&h).contains("other-secret"));

    // Names tell entries apart, so two with the same name are refused, and the same account
    // twice with the same login is too. Neither takes the saved calendars away.
    let mut twin = cfg.clone();
    twin["calendars"][1]["name"] = json!("work");
    h.reconfigure(twin).unwrap();
    let status = h.state(&h.find("sensor", "connection"));
    assert_eq!(status.state, "needs_setup");
    assert!(status.attributes["detail"].as_str().unwrap().contains("same name"), "{}", status.attributes);
    let mut repeat = cfg.clone();
    repeat["calendars"][1] =
        json!({"name":"Again","address":"https://cal.example/account/","username":"alice","password":"app-secret"});
    h.reconfigure(repeat).unwrap();
    let status = h.state(&h.find("sensor", "connection"));
    assert!(status.attributes["detail"].as_str().unwrap().contains("repeats"), "{}", status.attributes);
    assert_eq!(calendars(&h), ids);
}
