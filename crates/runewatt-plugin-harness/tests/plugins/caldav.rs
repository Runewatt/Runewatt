use runewatt_harness::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    json!({"server":"https://cal.example/account/","username":"alice","password":"app-secret","time_zone":"America/New_York"})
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
    Harness::new("caldav")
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
            "actions":[{"event":"caldav_triggered","event_data":{
                "uid":"{{ trigger.calendar_event.uid }}", "recurrence_id":"{{ trigger.calendar_event.recurrence_id }}"
            }}]
        }));
        assert!(problems.iter().all(|p| p.severity != runewatt_automation::Severity::Error), "{problems:?}");
        engine.set(automation.unwrap(), true);
        let mut events = home.bus.subscribe(Some("caldav_triggered"));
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
    h.call("caldav.test_connection", &[], json!({})).unwrap();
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
fn account_discovery_setup_and_expanded_event_reads() {
    let f = fixture();
    let mut h = harness(json!({}), f.clone());
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    assert!(h.call("caldav.test_connection", &[], json!({})).is_err());
    assert!(f.lock().unwrap().requests.is_empty());
    h.reconfigure(config()).unwrap();
    let result = h.call("caldav.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["calendars"], 2);
    assert_eq!(result["checked_calendars"], 1);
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
    let request = f.requests.iter().find(|r| r.method == "REPORT").unwrap();
    assert!(String::from_utf8_lossy(&request.body).contains("<c:expand"));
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
    h.call("caldav.test_connection", &[], json!({})).unwrap();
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
fn bad_server_data_and_unexpanded_recurrence_never_become_an_empty_schedule() {
    let f = fixture();
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    h.call("caldav.test_connection", &[], json!({})).unwrap();
    let id = calendars(&h)[0].clone();
    for fields in [
        "DTSTART:20260101T120000Z\r\nRRULE:FREQ=DAILY",
        "DTSTART:20260101T120000Z\r\nDTEND:20260101T110000Z",
        "DTSTART;VALUE=DATE:20260101\r\nDTEND:20260102T000000Z",
        "DTSTART:20260101T120000Z\r\nDURATION:PT1H\r\nDTEND:20260101T130000Z",
        "DTSTART:20260101T120000Z\r\nDURATION:P1M",
        "DTSTART;TZID=Unknown/Zone:20260101T120000",
        "DTSTART;TZID=America/New_York:20261101T013000",
    ] {
        f.lock().unwrap().events = event("one", fields);
        assert!(h.call("calendar.get_events", &[&id], range()).is_err(), "{fields}");
    }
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
    h.call("caldav.test_connection", &[], json!({})).unwrap();
    let ids = calendars(&h);
    f.lock().unwrap().failure =
        Some(Resp::text(207, &multi(&row("/account/", "<d:displayname>Missing type</d:displayname>"))));
    assert!(h.call("caldav.test_connection", &[], json!({})).is_err());
    assert_eq!(calendars(&h), ids);
    f.lock().unwrap().failure = None;
    f.lock().unwrap().calendars = 65;
    assert!(h.call("caldav.test_connection", &[], json!({})).unwrap_err().contains("64"));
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
    h.call("caldav.test_connection", &[], json!({})).unwrap();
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
    h.call("caldav.test_connection", &[], json!({})).unwrap();
    let ids = calendars(&h);
    h.restart().unwrap();
    assert_eq!(calendars(&h), ids);
    assert!(ids.iter().all(|id| h.state(id).state == "unavailable"));
    f.lock().unwrap().failure = Some(Resp::text(503, "busy"));
    assert!(h.call("caldav.test_connection", &[], json!({})).is_err());
    assert_eq!(calendars(&h), ids);
    {
        let mut f = f.lock().unwrap();
        f.failure = None;
        f.calendars = 1;
    }
    h.call("caldav.test_connection", &[], json!({})).unwrap();
    assert_eq!(calendars(&h).len(), 1);
    f.lock().unwrap().calendars = 0;
    assert_eq!(h.call("caldav.test_connection", &[], json!({})).unwrap().unwrap()["calendars"], 0);
    assert!(calendars(&h).is_empty());
}

#[test]
fn foreign_hrefs_and_redirects_do_not_receive_credentials() {
    let f = fixture();
    f.lock().unwrap().home = Some("https://other.example/home/".into());
    let mut h = harness(config(), f.clone());
    h.init().unwrap();
    assert!(h.call("caldav.test_connection", &[], json!({})).unwrap_err().contains("different CalDAV"));
    assert_eq!(f.lock().unwrap().requests.len(), 2);
    f.lock().unwrap().failure =
        Some(Resp { status: 302, headers: vec![("Location".into(), "https://other.example/".into())], body: vec![] });
    assert!(h.call("caldav.test_connection", &[], json!({})).unwrap_err().contains("redirects"));
    assert!(f.lock().unwrap().requests.iter().all(|r| r.url.starts_with("https://cal.example/")));
}

#[test]
fn direct_calendar_and_local_transport_keep_permissions_independent() {
    let f = fixture();
    let f2 = f.clone();
    let mut cfg = config();
    cfg["server"] = json!("http://192.168.1.9:5232/home/work/");
    cfg["local"] = json!(true);
    let mut h = Harness::new("caldav")
        .config(cfg)
        .revoke("network:http")
        .net(FakeNet::new().http("192.168.1.9", move |r: &Req| f2.lock().unwrap().reply(r)))
        .build()
        .unwrap();
    h.init().unwrap();
    h.call("caldav.test_connection", &[], json!({})).unwrap();
    assert_eq!(calendars(&h).len(), 1);
    assert_eq!(f.lock().unwrap().requests[0].method, "PROPFIND");
    let mut denied = Harness::new("caldav").config(config()).revoke("network:http").build().unwrap();
    denied.init().unwrap();
    assert!(denied.call("caldav.test_connection", &[], json!({})).unwrap_err().contains("permission"));
}

#[test]
fn production_host_admits_dav_methods_without_widening_permissions() {
    let h = Hosted::new("caldav").config(config()).build().unwrap();
    // The production bridge stub returns HTTP 200, not a DAV multistatus, so protocol
    // validation fails. Reaching the bridge proves PROPFIND passed the real host policy.
    assert!(h.call("caldav.test_connection", &[], json!({})).unwrap_err().contains("HTTP 200"));
    assert_eq!(h.bridge().http_requests()[0].1.method, "PROPFIND");
    let denied = Hosted::new("caldav").config(config()).revoke("network:http").build().unwrap();
    assert!(denied.call("caldav.test_connection", &[], json!({})).unwrap_err().contains("permission"));
    assert!(denied.bridge().http_requests().is_empty());
}

#[test]
#[ignore = "requires the disposable Radicale described in plugins/caldav/README.md"]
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
    cfg["server"] = json!("https://cal.example/");
    let mut h = Harness::new("caldav").config(cfg).net(net).build().unwrap();
    h.init().unwrap();
    let setup = h.call("caldav.test_connection", &[], json!({})).unwrap().unwrap();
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
