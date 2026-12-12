# CalDAV calendars

Read calendars and use their events in automations. Requires Runewatt 0.7.29 for internet
servers. This integration does not create, edit or delete calendar events.

## Setup

Install CalDAV, enter your provider's final CalDAV endpoint and username, and supply an
app password when required. Select local network access only for a local server. Grant
the matching internet or local permission; checking the connection never grants either.
Basic authentication is supported. OAuth and digest authentication are not implemented.

**Check connection** discovers calendars and reads the first calendar. The remaining
calendars refresh automatically, one every five seconds. The status shows pending or
failed calendars. A successful check with no calendars means the account is reachable;
create a calendar on the server. Use an account endpoint, calendar-home URL, or one
calendar's URL, including its path and trailing slash. Only event calendars are imported.

Internet endpoints require HTTPS. Local endpoints allow HTTP or HTTPS with a trusted
certificate. Redirects and links to another origin are refused; use the final server URL.
Providers that require cross-server discovery need that URL supplied explicitly.
Live verification covers Radicale 3.9.0. Nextcloud and other services remain unverified.

The optional timezone follows your home's setting by default. An explicit IANA name such
as `America/New_York` overrides it for all-day and floating-time events. Timed events with
their own offset or IANA timezone keep their instant. Ambiguous local times require an
unambiguous server response.

## Events and recovery

The server must support the CalDAV `calendar-query` report with `calendar-data/expand`.
Recurrence rules, exclusions and moved occurrences are expanded by the server. Runewatt
rejects unexpanded recurrence data instead of presenting an incomplete schedule.
All-day ends are exclusive. Event UIDs and recurrence identities distinguish occurrences,
including different events that share a title and start time.

Use [`calendar.get_events`](../../docs/calendars.md) for ranges up to 366 days. Requests
are bounded to 64 calendars in inventory, 2,000 event resources/occurrences, a 1 MiB server
response, and 512 KiB of returned event data. Exceeding a limit fails the request and asks
for a shorter range; it never silently truncates the agenda. A call has a shared 7.5-second
network budget, with at most two seconds per request.

Entity previews show the current or next event within seven days, refreshing every 15
minutes and after an event ends. Automations fetch their own event windows, including
offsets. Inventory refreshes hourly. Failed event refreshes back off from one minute to
16 minutes. Failures mark calendars unavailable and preserve their registry entries.
A complete successful inventory removes calendars that no longer exist. Account changes
use separate identities; password changes retain identities. Only calendar inventory is
persisted, so restart requires a fresh event read.

## Verification

The Wasm tests cover discovery, transport permissions, authentication failures, bounded
parsing, dates/timezones, recurrence identities, folded text, recovery and removal.
Production-host and server tests cover WebDAV methods, setup, secrets and denied grants.
The real automation engine queries the Wasm plugin and executes actions for separate
same-title occurrences and all-day events. Live Radicale testing verifies exclusions,
a moved occurrence and daylight-saving changes, including actions at the resulting times
and no action for excluded or moved-away occurrences.

To repeat the isolated live check, install `radicale==3.9.0` and `requests` in a test-only
Python environment. Configure Radicale to listen **only on 127.0.0.1:52329**, with a
disposable data directory and an htpasswd user `alice:app-secret` using plain authentication.
Start it, run `tests/seed_radicale.py`, then from the repository root run:

```sh
cargo test -p runewatt-plugin-harness --test plugins caldav::live_radicale -- --ignored
```

The test maps its synthetic allowed server to that loopback fixture through the harness;
production network policy is unchanged. Stop Radicale afterward. This server and its
test-only Python dependencies are not shipped with Runewatt.
