//! Bounded CalDAV discovery, event reads (RFC 4791) and task edits.
pub mod event;
pub mod values;
use base64::Engine;
use chrono::{DateTime, Timelike, Utc};
use roxmltree::{Document, Node};
use runewatt_plugin_sdk::{lan::Trust, prelude::*};
use serde::{Deserialize, Serialize};
use url::Url;

pub const DAV: &str = "DAV:";
pub const CAL: &str = "urn:ietf:params:xml:ns:caldav";
pub const MAX_CALENDARS: usize = 64;
pub const MAX_BODY: usize = 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
pub struct Calendar {
    pub url: String,
    pub name: String,
}

#[derive(Clone)]
pub struct TaskResource {
    pub url: String,
    pub etag: String,
    pub data: String,
}

pub fn strong_etag(value: &str) -> bool {
    value.len() >= 2
        && value.len() <= 256
        && value.starts_with('"')
        && value.ends_with('"')
        && value[1..value.len() - 1].bytes().all(|b| b == 0x21 || (0x23..=0x7e).contains(&b))
}

pub struct Client {
    pub base: Url,
    pub local: bool,
    pub authorization: String,
    deadline: std::cell::Cell<u64>,
}

pub fn bad() -> Error {
    Error::msg("The CalDAV server returned invalid or incomplete calendar data")
}

pub fn xml(body: &str) -> Result<Document<'_>> {
    if body.len() > MAX_BODY {
        return Err(Error::msg("Calendar response is too large; request a shorter range"));
    }
    Document::parse_with_options(body, roxmltree::ParsingOptions { nodes_limit: 30_000, ..Default::default() })
        .map_err(|_| bad())
}

fn child<'a, 'b>(node: Node<'a, 'b>, ns: &str, name: &str) -> Option<Node<'a, 'b>> {
    node.children().find(|n| n.has_tag_name((ns, name)))
}

fn status_ok(node: Node<'_, '_>) -> bool {
    node.text().and_then(|s| s.split_whitespace().nth(1)).is_some_and(|s| s == "200")
}

fn responses<'a>(doc: &'a Document<'a>) -> Result<Vec<Node<'a, 'a>>> {
    let root = doc.root_element();
    if !root.has_tag_name((DAV, "multistatus")) {
        return Err(bad());
    }
    let rows: Vec<_> = root.children().filter(|n| n.has_tag_name((DAV, "response"))).collect();
    if rows.len() > 2000 {
        return Err(bad());
    }
    Ok(rows)
}

fn properties<'a>(response: Node<'a, 'a>) -> Result<Vec<Node<'a, 'a>>> {
    if child(response, DAV, "status").is_some_and(|n| !status_ok(n)) {
        return Err(bad());
    }
    let mut props = Vec::new();
    for ps in response.children().filter(|n| n.has_tag_name((DAV, "propstat"))) {
        let status = child(ps, DAV, "status").ok_or_else(bad)?;
        if status_ok(status) {
            props.extend(child(ps, DAV, "prop").ok_or_else(bad)?.children().filter(Node::is_element));
        }
    }
    Ok(props)
}

fn prop<'a>(props: &[Node<'a, 'a>], ns: &str, name: &str) -> Result<Option<Node<'a, 'a>>> {
    let found: Vec<_> = props.iter().copied().filter(|n| n.has_tag_name((ns, name))).collect();
    if found.len() > 1 {
        return Err(bad());
    }
    Ok(found.first().copied())
}

impl Client {
    pub fn new(server: &str, local: bool, username: &str, password: &str) -> Result<Self> {
        let base = Url::parse(server).map_err(|_| Error::invalid("Enter your CalDAV server or calendar URL"))?;
        if server.len() > 2048
            || server.chars().any(char::is_control)
            || !(base.scheme() == "https" || (local && base.scheme() == "http"))
            || base.host_str().is_none_or(|h| h.contains('*'))
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || username.is_empty()
            || username.len() > 512
            || username.contains(':')
            || username.chars().any(char::is_control)
            || password.is_empty()
            || password.len() > 2048
            || password.chars().any(char::is_control)
        {
            return Err(Error::invalid(
                "Use an HTTPS CalDAV URL and a username/app password. Local servers may use HTTP. Keep credentials out of the URL",
            ));
        }
        let authorization =
            format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}")));
        Ok(Self { base, local, authorization, deadline: std::cell::Cell::new(0) })
    }

    pub fn begin(&self) {
        self.begin_within(7500);
    }

    /// Start a run of requests that must all finish within `ms`.
    pub fn begin_within(&self, ms: u64) {
        self.deadline.set(timers::now_ms().saturating_add(ms));
    }

    /// Never forward account credentials to another origin, including a changed port.
    pub fn resolve(&self, current: &Url, href: &str) -> Result<Url> {
        let url = current.join(href).map_err(|_| bad())?;
        if href.len() > 2048
            || href.chars().any(char::is_control)
            || url.origin() != self.base.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::msg(
                "The server points to a different CalDAV address. Enter that server URL explicitly in settings",
            ));
        }
        Ok(url)
    }

    fn exchange(
        &self,
        method: &str,
        url: &Url,
        depth: Option<&str>,
        content_type: &str,
        body: String,
        condition: Option<(&str, &str)>,
    ) -> Result<Response> {
        let remaining = self.deadline.get().saturating_sub(timers::now_ms());
        if remaining < 250 {
            return Err(Error::msg("Calendar requests took too long; try fewer calendars or a shorter range"));
        }
        let url = self.resolve(&self.base, url.as_str())?;
        let mut request = Request::new(method, url.as_str())
            .header("Authorization", &self.authorization)
            .header("Content-Type", content_type)
            .body(body)
            .timeout(Duration::from_millis(remaining.min(2000)));
        if let Some(depth) = depth {
            request = request.header("Depth", depth);
        }
        if let Some((name, value)) = condition {
            request = request.header(name, value);
        }
        let reply = if self.local { request.send_lan(Trust::PublicRoots) } else { request.send() };
        let reply = reply.map_err(|e| match e {
            Error::Host(HostError::Denied(_)) => {
                Error::msg("Allow the selected internet or local-network permission, then check again")
            }
            _ => Error::msg("Could not reach the CalDAV server. Check its URL, certificate and network connection"),
        })?;
        match reply.status {
            200..=299 => {}
            401 | 403 => {
                return Err(Error::msg(
                    "CalDAV sign-in or calendar access was refused. Check the username and app password",
                ));
            }
            301 | 302 | 303 | 307 | 308 => {
                return Err(Error::msg(
                    "The CalDAV URL redirects. Enter the final account or calendar URL in settings",
                ));
            }
            404 => {
                return Err(Error::msg("The CalDAV account or item was not found. Refresh the list and check the URL"));
            }
            409 | 412 => {
                return Err(Error::Host(HostError::Conflict(
                    "The item changed on the server. Refresh before editing again".into(),
                )));
            }
            429 | 503 => {
                return Err(Error::msg("The CalDAV server is busy or rate-limiting requests. Try again later"));
            }
            _ => {
                return Err(Error::msg(format!(
                    "The CalDAV server could not answer this request (HTTP {})",
                    reply.status
                )));
            }
        }
        if reply.body.len() > MAX_BODY {
            return Err(Error::msg("Calendar response exceeds 1 MiB; request a shorter range"));
        }
        Ok(reply)
    }

    pub fn request(&self, method: &str, url: &Url, depth: &str, body: String) -> Result<String> {
        let reply = self.exchange(method, url, Some(depth), "application/xml; charset=utf-8", body, None)?;
        if reply.status != 207 {
            return Err(Error::msg(format!("The CalDAV server could not answer this request (HTTP {})", reply.status)));
        }
        String::from_utf8(reply.body).map_err(|_| bad())
    }

    fn probe(&self, url: &Url, depth: &str) -> Result<String> {
        self.request("PROPFIND", url, depth, format!(
            "<d:propfind xmlns:d='{DAV}' xmlns:c='{CAL}'><d:prop><d:resourcetype/><d:displayname/><d:current-user-principal/><c:calendar-home-set/><c:supported-calendar-component-set/></d:prop></d:propfind>"))
    }

    pub fn discover(&self) -> Result<Vec<Calendar>> {
        self.discover_kind("VEVENT")
    }

    pub fn discover_tasks(&self) -> Result<Vec<Calendar>> {
        self.discover_kind("VTODO")
    }

    fn discover_kind(&self, component: &str) -> Result<Vec<Calendar>> {
        let mut at = self.base.clone();
        let mut visited = std::collections::HashSet::new();
        for _ in 0..2 {
            if !visited.insert(at.to_string()) {
                return Err(bad());
            }
            let body = self.probe(&at, "0")?;
            let doc = xml(&body)?;
            let rows = responses(&doc)?;
            if rows.len() != 1 {
                return Err(bad());
            }
            let row = rows[0];
            let props = properties(row)?;
            if let Some(calendar) = self.calendar(&at, row, &props, component)? {
                return Ok(vec![calendar]);
            }
            if let Some(home) = prop(&props, CAL, "calendar-home-set")? {
                let href = child(home, DAV, "href").and_then(|n| n.text()).ok_or_else(bad)?;
                let home = self.resolve(&at, href)?;
                return self.list(&home, component);
            }
            if let Some(principal) = prop(&props, DAV, "current-user-principal")? {
                let href = child(principal, DAV, "href").and_then(|n| n.text()).ok_or_else(bad)?;
                let next = self.resolve(&at, href)?;
                if next != at {
                    at = next;
                    continue;
                }
            }
            // An explicitly entered calendar-home collection often has no home-set property.
            return self.list(&at, component);
        }
        Err(Error::msg("Could not find the calendar home. Enter its CalDAV URL directly"))
    }

    fn list(&self, url: &Url, component: &str) -> Result<Vec<Calendar>> {
        let body = self.probe(url, "1")?;
        let doc = xml(&body)?;
        let mut out = std::collections::BTreeMap::new();
        for row in responses(&doc)? {
            if let Some(calendar) = self.calendar(url, row, &properties(row)?, component)?
                && out.insert(calendar.url.clone(), calendar).is_some()
            {
                return Err(bad());
            }
        }
        if out.len() > MAX_CALENDARS {
            return Err(Error::msg("More than 64 calendars found. Configure a specific calendar URL"));
        }
        Ok(out.into_values().collect())
    }

    fn calendar(
        &self,
        at: &Url,
        row: Node<'_, '_>,
        props: &[Node<'_, '_>],
        component: &str,
    ) -> Result<Option<Calendar>> {
        // A failed/missing required property is an incomplete inventory, not a removed calendar.
        let kind = prop(props, DAV, "resourcetype")?.ok_or_else(bad)?;
        if child(kind, CAL, "calendar").is_none() {
            return Ok(None);
        }
        if prop(props, CAL, "supported-calendar-component-set")?.is_some_and(|n| {
            !n.children().any(|n| n.has_tag_name((CAL, "comp")) && n.attribute("name") == Some(component))
        }) {
            return Ok(None);
        }
        let href = child(row, DAV, "href").and_then(|n| n.text()).ok_or_else(bad)?;
        let url = self.resolve(at, href)?;
        let name = prop(props, DAV, "displayname")?.and_then(|n| n.text()).unwrap_or("Calendar");
        if name.len() > 512 || name.chars().any(char::is_control) {
            return Err(bad());
        }
        Ok(Some(Calendar { url: url.to_string(), name: name.to_owned() }))
    }

    /// The calendar objects with an event in `start..end`, as the server stores them: recurring
    /// series whole, with their rules, overrides and timezone definitions. Expanding them is
    /// the reader's work, so servers that don't expand on request read the same.
    pub fn events(&self, calendar: &Calendar, start: DateTime<Utc>, end: DateTime<Utc>) -> Result<Vec<String>> {
        if end <= start || end - start > chrono::Duration::days(366) {
            return Err(Error::invalid("Select a positive range of at most 366 days"));
        }
        let url = self.resolve(&self.base, &calendar.url)?;
        let start = start.format("%Y%m%dT%H%M%SZ");
        let end = if end.nanosecond() != 0 {
            end.checked_add_signed(chrono::Duration::seconds(1)).ok_or_else(bad)?
        } else {
            end
        };
        let end = end.format("%Y%m%dT%H%M%SZ");
        let body = self.request("REPORT", &url, "1", format!(
            "<c:calendar-query xmlns:d='{DAV}' xmlns:c='{CAL}'><d:prop><c:calendar-data/></d:prop><c:filter><c:comp-filter name='VCALENDAR'><c:comp-filter name='VEVENT'><c:time-range start='{start}' end='{end}'/></c:comp-filter></c:comp-filter></c:filter></c:calendar-query>"))?;
        let doc = xml(&body)?;
        let mut out = Vec::new();
        let mut hrefs = std::collections::HashSet::new();
        for row in responses(&doc)? {
            let href = child(row, DAV, "href").and_then(|n| n.text()).ok_or_else(bad)?;
            let href = self.resolve(&url, href)?;
            if !hrefs.insert(href.to_string()) {
                return Err(bad());
            }
            let props = properties(row)?;
            let data = prop(&props, CAL, "calendar-data")?.and_then(|n| n.text()).ok_or_else(bad)?;
            out.push(data.to_owned());
        }
        Ok(out)
    }

    fn task_url(&self, calendar: &Calendar, href: &str) -> Result<Url> {
        let collection = self.resolve(&self.base, &calendar.url)?;
        let url = self.resolve(&collection, href)?;
        let lower = url.path().to_ascii_lowercase();
        if !collection.path().ends_with('/')
            || url.path() == collection.path()
            || !url.path().starts_with(collection.path())
            || lower.contains("%2f")
            || lower.contains("%5c")
        {
            return Err(Error::msg("The task URL is outside the selected list"));
        }
        Ok(url)
    }

    pub fn tasks(&self, calendar: &Calendar) -> Result<Vec<TaskResource>> {
        let url = self.resolve(&self.base, &calendar.url)?;
        let body = self.request("REPORT", &url, "1", format!(
            "<c:calendar-query xmlns:d='{DAV}' xmlns:c='{CAL}'><d:prop><d:getetag/><c:calendar-data/></d:prop><c:filter><c:comp-filter name='VCALENDAR'><c:comp-filter name='VTODO'/></c:comp-filter></c:filter></c:calendar-query>"))?;
        let doc = xml(&body)?;
        let mut out = Vec::new();
        let mut hrefs = std::collections::HashSet::new();
        for row in responses(&doc)? {
            let href = child(row, DAV, "href").and_then(|n| n.text()).ok_or_else(bad)?;
            let url = self.task_url(calendar, href)?.to_string();
            if !hrefs.insert(url.clone()) {
                return Err(bad());
            }
            let props = properties(row)?;
            let etag =
                prop(&props, DAV, "getetag")?.and_then(|n| n.text()).filter(|s| strong_etag(s)).ok_or_else(|| {
                    Error::msg("This server must provide strong item revisions (ETags) for conflict-safe task editing")
                })?;
            let data = prop(&props, CAL, "calendar-data")?.and_then(|n| n.text()).ok_or_else(bad)?;
            out.push(TaskResource { url, etag: etag.into(), data: data.into() });
        }
        Ok(out)
    }

    /// Every mutation is conditional and is sent once. A lost acknowledgment is an
    /// unconfirmed write; callers must refresh instead of automatically repeating it.
    pub fn write_task(
        &self,
        calendar: &Calendar,
        resource: &TaskResource,
        body: Option<String>,
        create: bool,
    ) -> Result<()> {
        let url = self.task_url(calendar, &resource.url)?;
        let condition = if create {
            ("If-None-Match", "*")
        } else {
            if !strong_etag(&resource.etag) {
                return Err(Error::invalid("The item needs a strong revision before editing"));
            }
            ("If-Match", resource.etag.as_str())
        };
        let method = if body.is_some() { "PUT" } else { "DELETE" };
        let response = self.exchange(
            method,
            &url,
            None,
            "text/calendar; charset=utf-8",
            body.unwrap_or_default(),
            Some(condition),
        )?;
        if !matches!(response.status, 200 | 201 | 204) {
            return Err(Error::msg(
                "The CalDAV server did not confirm the task change. Refresh the list before retrying",
            ));
        }
        Ok(())
    }
}
