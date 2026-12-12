use runewatt_harness::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

fn xml(rows: &str) -> String {
    format!("<d:multistatus xmlns:d='DAV:' xmlns:c='urn:ietf:params:xml:ns:caldav'>{rows}</d:multistatus>")
}
fn row(href: &str, props: &str) -> String {
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{props}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}
fn task(uid: &str, fields: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Runewatt test//EN\r\nBEGIN:VTODO\r\nUID:{uid}\r\nDTSTAMP:20260101T000000Z\r\nSUMMARY:Buy milk\r\n{fields}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n"
    )
}
fn config() -> Value {
    json!({"server":"https://tasks.example/home/","username":"alice","password":"app-secret","time_zone":"America/New_York"})
}
#[derive(Default)]
struct Fixture {
    resources: BTreeMap<String, (String, String)>,
    requests: Vec<Req>,
    version: u32,
    conflict: bool,
    lost_ack: bool,
    absent: bool,
    failure: Option<Resp>,
}
impl Fixture {
    fn put(&mut self, path: &str, data: String) {
        self.version += 1;
        self.resources.insert(path.into(), (format!("\"{}\"", self.version), data));
    }
    fn writes(&self) -> usize {
        self.requests.iter().filter(|r| matches!(r.method.as_str(), "PUT" | "DELETE")).count()
    }
    fn reply(&mut self, req: &Req) -> Resp {
        self.requests.push(req.clone());
        if let Some(failure) = &self.failure {
            return failure.clone();
        }
        let header =
            |name: &str| req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
        if req.method == "PROPFIND" {
            let props = if req.path == "/home/" && header("Depth") == Some("0") {
                row("/home/", "<d:resourcetype/><c:calendar-home-set><d:href>/home/</d:href></c:calendar-home-set>")
            } else if self.absent {
                String::new()
            } else {
                row(
                    "/home/tasks/",
                    "<d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>Tasks</d:displayname><c:supported-calendar-component-set><c:comp name='VTODO'/></c:supported-calendar-component-set>",
                )
            };
            return Resp::text(207, &xml(&props));
        }
        if req.method == "REPORT" {
            assert!(String::from_utf8_lossy(&req.body).contains("name='VTODO'"));
            let rows: String = self
                .resources
                .iter()
                .map(|(path, (etag, data))| {
                    row(
                        path,
                        &format!("<d:getetag>{etag}</d:getetag><c:calendar-data><![CDATA[{data}]]></c:calendar-data>"),
                    )
                })
                .collect();
            return Resp::text(207, &xml(&rows));
        }
        assert!(matches!(req.method.as_str(), "PUT" | "DELETE"));
        if self.conflict {
            self.conflict = false;
            self.put(&req.path, task("one", "DESCRIPTION:Someone else's edit"));
            return Resp::text(412, "private-conflict-body");
        }
        let existing = self.resources.get(&req.path);
        let create = header("If-None-Match") == Some("*");
        if create && existing.is_some() || !create && existing.map(|(etag, _)| etag.as_str()) != header("If-Match") {
            return Resp::text(412, "stale");
        }
        assert!(create || header("If-Match").is_some());
        if req.method == "PUT" {
            self.put(&req.path, String::from_utf8(req.body.clone()).unwrap());
        } else {
            self.resources.remove(&req.path);
        }
        if self.lost_ack {
            self.lost_ack = false;
            return Resp::text(503, "private-error-body");
        }
        Resp::text(if create { 201 } else { 204 }, "")
    }
}
fn setup() -> (Harness, Arc<Mutex<Fixture>>, String) {
    let mut f = Fixture::default();
    f.put("/home/tasks/one.ics", task("one", "STATUS:NEEDS-ACTION\r\nX-PRIVATE:keep-me\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT10M\r\nDESCRIPTION:Alarm unchanged\r\nEND:VALARM"));
    let f = Arc::new(Mutex::new(f));
    let fixture = f.clone();
    let mut h = Harness::new("caldav-todo")
        .config(config())
        .net(FakeNet::new().http("tasks.example", move |r: &Req| fixture.lock().unwrap().reply(r)))
        .build()
        .unwrap();
    h.init().unwrap();
    let setup = h.call("caldav_todo.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(setup["lists"], 1);
    let id = h.host().entities.keys().find(|id| id.starts_with("todo.")).unwrap().clone();
    (h, f, id)
}
fn read(h: &mut Harness, id: &str) -> Vec<Value> {
    h.call("todo.get_items", &[id], json!({"status":["needs_action","completed"]})).unwrap().unwrap()[id]["items"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn crud_preserves_identity_alarms_unknown_fields_and_unicode() {
    let (mut h, f, id) = setup();
    assert_eq!(h.state(&id).state, "1");
    let first = read(&mut h, &id).remove(0);
    h.call("todo.update_item", &[&id], json!({"item":"one","rename":"Milk, bread; tea","description":"First\nSecond","due_datetime":"2026-03-08T09:00:00-04:00","expected_revision":first["revision"]})).unwrap();
    let changed = read(&mut h, &id).remove(0);
    assert_eq!(changed["uid"], "one");
    assert_eq!(changed["due"], "2026-03-08T13:00:00+00:00");
    assert_eq!(changed["description"], "First\nSecond");
    assert_ne!(changed["revision"], first["revision"]);
    let raw = f.lock().unwrap().resources["/home/tasks/one.ics"].1.clone();
    assert!(raw.contains("X-PRIVATE:keep-me\r\n"));
    assert!(raw.contains("DESCRIPTION:Alarm unchanged\r\n"));
    assert!(raw.contains("SEQUENCE:1\r\n"));
    h.call("todo.update_item", &[&id], json!({"item":"one","status":"completed"})).unwrap();
    assert_eq!(h.state(&id).state, "0");
    assert_eq!(h.call("todo.get_items", &[&id], json!({})).unwrap().unwrap()[&id]["items"], json!([]));
    h.call(
        "todo.update_item",
        &[&id],
        json!({"item":"one","status":"needs_action","due_date":null,"description":null}),
    )
    .unwrap();
    assert_eq!(h.state(&id).state, "1");
    let title = "🍵 café, tea; ".repeat(12);
    h.call(
        "todo.add_item",
        &[&id],
        json!({"item":title,"due_date":"2026-12-25","description":"Slash \\ and newline\n"}),
    )
    .unwrap();
    let items = read(&mut h, &id);
    let added = items.iter().find(|i| i["uid"] != "one").unwrap();
    assert_eq!(added["summary"], title);
    assert_eq!(added["due"], "2026-12-25");
    assert_eq!(added["description"], "Slash \\ and newline\n");
    assert!(f.lock().unwrap().resources.values().all(|(_, raw)| raw.split("\r\n").all(|line| line.len() <= 75)));
    h.call("todo.remove_item", &[&id], json!({"item":added["uid"],"expected_revision":added["revision"]})).unwrap();
    h.call("todo.update_item", &[&id], json!({"item":"one","status":"completed"})).unwrap();
    h.call("todo.remove_completed_items", &[&id], json!({})).unwrap();
    assert!(read(&mut h, &id).is_empty());
}

#[test]
fn stale_edit_and_concurrent_write_do_not_overwrite_remote_changes() {
    let (mut h, f, id) = setup();
    let initial = read(&mut h, &id).remove(0);
    f.lock().unwrap().put("/home/tasks/one.ics", task("one", "DESCRIPTION:Remote edit"));
    assert!(
        h.call(
            "todo.update_item",
            &[&id],
            json!({"item":"one","rename":"Stale","expected_revision":initial["revision"]})
        )
        .is_err()
    );
    assert_eq!(f.lock().unwrap().writes(), 0);
    f.lock().unwrap().conflict = true;
    let error = h.call("todo.remove_item", &[&id], json!({"item":"one"})).unwrap_err();
    assert!(!error.contains("private-conflict-body"));
    assert_eq!(f.lock().unwrap().writes(), 1);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(read(&mut h, &id)[0]["description"], "Someone else's edit");
    assert_eq!(f.lock().unwrap().writes(), 1);
}

#[test]
fn lost_acknowledgment_refreshes_without_repeating_creation() {
    let (mut h, f, id) = setup();
    f.lock().unwrap().lost_ack = true;
    let error = h.call("todo.add_item", &[&id], json!({"item":"Added once"})).unwrap_err();
    assert!(!error.contains("private-error-body"));
    assert_eq!(f.lock().unwrap().writes(), 1);
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(read(&mut h, &id).iter().filter(|i| i["summary"] == "Added once").count(), 1);
    h.advance(Duration::from_secs(90)).unwrap();
    assert_eq!(f.lock().unwrap().writes(), 1);
}

#[test]
fn duplicate_titles_require_uid_and_invalid_edits_never_write() {
    let (mut h, f, id) = setup();
    f.lock().unwrap().put("/home/tasks/two.ics", task("two", "STATUS:NEEDS-ACTION"));
    assert_eq!(read(&mut h, &id).len(), 2);
    for (service, data) in [
        ("todo.remove_item", json!({"item":"Buy milk"})),
        ("todo.update_item", json!({"item":"one","rename":"Injected\r\nUID:bad"})),
        ("todo.update_item", json!({"item":"one","status":"bogus"})),
        ("todo.update_item", json!({"item":"one","due_date":"2026-02-30"})),
        ("todo.update_item", json!({"item":"one","due_datetime":"2026-01-01T10:00:00.123Z"})),
        ("todo.update_item", json!({"item":"one","due_date":"2026-01-01","due_datetime":"2026-01-01T00:00:00Z"})),
        ("todo.remove_completed_items", json!({"typo":true})),
    ] {
        assert!(h.call(service, &[&id], data).is_err(), "{service}");
    }
    assert!(h.call("todo.add_item", &[&id, &id], json!({"item":"Duplicate target"})).is_err());
    assert_eq!(f.lock().unwrap().writes(), 0);
    h.call("todo.remove_item", &[&id], json!({"item":"two"})).unwrap();
    assert_eq!(read(&mut h, &id).len(), 1);
}

#[test]
fn restart_retains_only_inventory_and_failed_discovery_never_prunes() {
    let (mut h, f, id) = setup();
    for bytes in h.host().storage.values() {
        let data = String::from_utf8_lossy(bytes);
        assert!(!data.contains("app-secret") && !data.contains("Buy milk") && !data.contains("keep-me"));
    }
    h.restart().unwrap();
    assert_eq!(h.state(&id).state, "unavailable");
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(h.state(&id).state, "1");
    f.lock().unwrap().failure = Some(Resp::text(401, "private-server-body"));
    assert!(h.call("caldav_todo.test_connection", &[], json!({})).is_err());
    assert!(h.host().entities.contains_key(&id));
    assert_eq!(h.state(&id).state, "unavailable");
    f.lock().unwrap().failure = None;
    f.lock().unwrap().absent = true;
    h.call("caldav_todo.test_connection", &[], json!({})).unwrap();
    assert!(!h.host().entities.contains_key(&id));
}

#[test]
fn foreign_resources_weak_revisions_and_partial_lists_fail_closed() {
    let (mut h, f, id) = setup();
    for (path, etag, data) in [
        ("/other/one.ics", "\"1\"", task("one", "")),
        ("https://evil.example/home/tasks/one.ics", "\"1\"", task("one", "")),
        ("/home/tasks/one.ics", "W/\"1\"", task("one", "")),
        ("/home/tasks/one.ics", "\"1\"", task("one", "RECURRENCE-ID:20260101T000000Z")),
        ("/home/tasks/one.ics", "\"1\"", task("one", "DUE;VALUE=DATE:20260101\r\nDTSTART:20260101T010000Z")),
    ] {
        {
            let mut f = f.lock().unwrap();
            f.resources.clear();
            f.resources.insert(path.into(), (etag.into(), data));
        }
        assert!(h.call("todo.get_items", &[&id], json!({})).is_err(), "{path} {etag}");
        assert_eq!(h.state(&id).state, "unavailable");
    }
    f.lock().unwrap().failure = Some(Resp::text(207, &"x".repeat(1024 * 1024 + 1)));
    assert!(h.call("todo.get_items", &[&id], json!({})).is_err());
    assert_eq!(f.lock().unwrap().writes(), 0);
}

#[test]
fn local_and_internet_task_permissions_are_independent() {
    let f = Arc::new(Mutex::new(Fixture::default()));
    let fixture = f.clone();
    let mut cfg = config();
    cfg["server"] = json!("http://192.168.1.9:5232/home/");
    cfg["local"] = json!(true);
    let mut h = Harness::new("caldav-todo")
        .config(cfg)
        .revoke("network:http")
        .net(FakeNet::new().http("192.168.1.9", move |r: &Req| fixture.lock().unwrap().reply(r)))
        .build()
        .unwrap();
    h.init().unwrap();
    h.call("caldav_todo.test_connection", &[], json!({})).unwrap();
    let id = h.host().entities.keys().find(|id| id.starts_with("todo.")).unwrap().clone();
    h.call("todo.add_item", &[&id], json!({"item":"Local task"})).unwrap();
    assert_eq!(read(&mut h, &id).len(), 1);
    let mut denied = Harness::new("caldav-todo").config(config()).revoke("network:http").build().unwrap();
    denied.init().unwrap();
    assert!(denied.call("caldav_todo.test_connection", &[], json!({})).unwrap_err().contains("permission"));
}

#[test]
fn bulk_deletes_and_large_reports_fail_before_any_write() {
    let (mut h, f, id) = setup();
    {
        let mut f = f.lock().unwrap();
        for n in 0..65 {
            f.put(&format!("/home/tasks/{n}.ics"), task(&format!("bulk-{n}"), "STATUS:COMPLETED"));
        }
    }
    assert!(h.call("todo.remove_completed_items", &[&id], json!({})).unwrap_err().contains("64"));
    assert_eq!(f.lock().unwrap().writes(), 0);
    {
        let mut f = f.lock().unwrap();
        for n in 65..2001 {
            f.put(&format!("/home/tasks/{n}.ics"), task(&format!("bulk-{n}"), ""));
        }
    }
    assert!(h.call("todo.get_items", &[&id], json!({})).is_err());
    assert_eq!(f.lock().unwrap().writes(), 0);
}

fn live_request(method: &str, path: &str, headers: &[(String, String)], body: &[u8]) -> Resp {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect("127.0.0.1:52329").unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut wire = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:52329\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (key, value) in headers {
        wire.push_str(&format!("{key}: {value}\r\n"));
    }
    wire.push_str("\r\n");
    stream.write_all(wire.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut bytes = Vec::new();
    stream.take(2 * 1024 * 1024).read_to_end(&mut bytes).unwrap();
    let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&bytes[..end]);
    assert!(!head.to_ascii_lowercase().contains("transfer-encoding: chunked"));
    Resp {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        headers: vec![],
        body: bytes[end + 4..].to_vec(),
    }
}

#[test]
#[ignore = "requires disposable Radicale; see plugins/caldav-todo/README.md"]
fn live_radicale_crud_and_external_edit_conflicts() {
    let mut cfg = config();
    cfg["server"] = json!("https://tasks.example/alice/tasks/");
    let mut h = Harness::new("caldav-todo")
        .config(cfg)
        .net(FakeNet::new().http("tasks.example", |r: &Req| live_request(&r.method, &r.path, &r.headers, &r.body)))
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(h.call("caldav_todo.test_connection", &[], json!({})).unwrap().unwrap()["lists"], 1);
    let id = h.host().entities.keys().find(|id| id.starts_with("todo.")).unwrap().clone();
    let title =
        format!("Live task {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    h.call("todo.add_item", &[&id], json!({"item":title,"due_date":"2026-12-25","description":"Live\ncheck"})).unwrap();
    let initial = read(&mut h, &id).into_iter().find(|item| item["summary"] == title).unwrap();
    assert_eq!(initial["due"], "2026-12-25");
    let uid = initial["uid"].as_str().unwrap();
    let path = format!("/alice/tasks/{uid}.ics");
    let mut headers = vec![("Authorization".into(), "Basic YWxpY2U6YXBwLXNlY3JldA==".into())];
    let response = live_request("GET", &path, &headers, &[]);
    assert_eq!(response.status, 200);
    let raw = String::from_utf8(response.body).unwrap();
    let changed = raw.replace(&format!("SUMMARY:{title}"), "SUMMARY:External edit");
    assert_ne!(raw, changed);
    headers.push(("Content-Type".into(), "text/calendar".into()));
    headers.push(("If-Match".into(), initial["revision"].as_str().unwrap().into()));
    assert_eq!(live_request("PUT", &path, &headers, changed.as_bytes()).status, 204);
    assert!(
        h.call(
            "todo.update_item",
            &[&id],
            json!({"item":uid,"rename":"Stale edit","expected_revision":initial["revision"]})
        )
        .is_err()
    );
    let latest = read(&mut h, &id).into_iter().find(|item| item["uid"] == uid).unwrap();
    assert_eq!(latest["summary"], "External edit");
    h.call("todo.update_item", &[&id],json!({"item":uid,"status":"completed","due_datetime":"2026-12-25T09:00:00-05:00","expected_revision":latest["revision"]})).unwrap();
    let completed = read(&mut h, &id).into_iter().find(|item| item["uid"] == uid).unwrap();
    assert_eq!(completed["status"], "completed");
    assert_eq!(completed["due"], "2026-12-25T14:00:00+00:00");
    h.call("todo.remove_item", &[&id], json!({"item":uid,"expected_revision":completed["revision"]})).unwrap();
    assert!(read(&mut h, &id).iter().all(|item| item["uid"] != uid));
}
