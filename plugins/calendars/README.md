# Calendars

Read any calendar by its address and use its events on dashboards and in automations: the
private iCal address a hosted calendar publishes, or a CalDAV account on a server such as
Nextcloud or Radicale. Requires Runewatt 0.9.8. Calendars are read-only: change events in
the calendar app itself.

This plugin replaced the separate CalDAV and Calendar feed (iCal) plugins in v0.9.76.

## Setup

Add an entry for each calendar, up to eight, then save and allow the internet permission.
Each entry has a name, an address and, for a CalDAV account, that account's own username and
app password, so accounts on different servers or for different people sit side by side.
Addresses are told apart by their form:

- **iCal feeds.** Most hosted calendars publish a private (secret) address in iCal format in
  their sharing or integration settings. It ends in `.ics` or starts with `webcal://`, and
  it is always read as a feed. Each feed becomes one calendar.
- **CalDAV accounts.** Any other address is a CalDAV account when the entry has a username.
  Enter the account's CalDAV address, a calendar-home address or one calendar's address,
  with its path and trailing slash, and an app password when the provider requires one.
  Every event calendar in the account is found and shown, and the list is refreshed hourly.
  Basic authentication is supported; OAuth and digest authentication are not.
- **Google Calendar share links.** A link like
  `https://calendar.google.com/calendar/u/0?cid=…` is read as the calendar's public feed,
  even with a username. That works for public calendars, such as holidays. A private calendar has no public feed:
  use its **Secret address in iCal format** instead. In Google Calendar on a computer, open
  Settings, choose the calendar under **Settings for my calendars**, and copy that address
  from **Integrate calendar**.

With no username, an address that is neither is read as a feed. If its server answers with
something other than a calendar, or asks to sign in, the error says to enter the account's
username and password.

Anyone who has a feed's private address can read the calendar, so Runewatt keeps addresses
and passwords like passwords: they aren't shown again after saving, and leaving them empty
keeps the saved ones. Entries are matched by name for that, so each needs its own name;
after renaming one, enter its address and password again. They never appear in logs, entity
attributes or error messages; those name only the server.

A feed's name names its calendar. A CalDAV account's calendars keep their own names unless
the account has only one. The optional color is shown as the calendar's `color` attribute.

Internet addresses must use HTTPS; `webcal://` addresses are read over HTTPS. Select "Some
calendars are on my local network" for a server at home: it may then use `http://`, or HTTPS
with a trusted certificate, and needs the local network permission instead. Feed redirects
are followed only within the feed's own server. A CalDAV account's redirects and links to
another server are refused, and its password is sent only to its own server; providers
that send discovery to another server need that final address entered.

The optional timezone follows your home's setting by default. An explicit IANA name such as
`America/New_York` overrides it for all-day and floating-time events. Timed events with
their own timezone keep their instant.

**Check connection** reads every feed, lists every account's calendars and reads the first
calendar of each account, within about eight seconds. The status sensor shows how many
calendars have been read and which failed.

## Refreshes and recovery

Each calendar is read every 15 minutes by default (5 minutes to a day), one read per
five-second tick. Feed downloads are conditional, so an unchanged feed costs the server
little. Many hosted calendars update their feeds only every few hours, so a short interval
rarely shows changes sooner.

A failed feed download is retried after a minute, then after twice as long each time, up to
the refresh interval or an hour, whichever is longer; a server's `Retry-After` is honored.
The events read last keep serving for a day, with `refresh_error` shown beside them; after
that the calendar becomes unavailable. A failed CalDAV read backs off from a minute to 16
minutes, and the calendar is unavailable until a read succeeds again.

A failed account listing never removes calendars; a complete one removes calendars that are
gone from the server. An account's calendar list is kept across restarts, so its calendars
show at once; events are read again after a restart. Changing an account's address or
username gives its calendars new identities; changing the password keeps them.

## Events

Each calendar is a `calendar` entity showing the current or next event within seven days.
Use [`calendar.get_events`](../../docs/calendars.md) for ranges up to 366 days; calendar
triggers in automations work as for any calendar.

Recurring events are expanded by the plugin, for feeds and CalDAV calendars alike, so CalDAV
servers that can't expand recurring events themselves work too: daily, weekly, monthly and
yearly rules with intervals, counts, end dates and BY* parts (BYWEEKNO excepted), extra
dates, excluded dates, moved or cancelled occurrences, and timezone definitions from the
calendar, IANA names or Windows zone names. Free/busy transparency is kept as
`transparency: transparent`. Repeat rules more often than daily, BYWEEKNO rules and
non-Gregorian calendars show only their first occurrence; events whose start or timezone
can't be read are skipped. Both are counted in the status. All-day ends are exclusive, and
event UIDs and recurrence identities tell apart different events that share a title and
start time.

## Limits

A feed may be at most 4 MiB with 20,000 events and 256 timezone definitions. An account may
have at most 64 calendars, and a CalDAV answer may be at most 1 MiB. A read returns at most
2,000 events and 512 KiB, and recurrence expansion has a fixed work budget per read. Going
past a limit fails the read with a message asking for a shorter range; the agenda is never
silently cut short.

## Verification

Unit tests run fixture feeds through the parser and expander: daylight-saving gaps and
overlaps, custom and Windows zones, floating and UTC times, all-day spans and leap-day
yearly events, exclusions, extra dates, moved and cancelled occurrences, escaped and folded
text, unreadable events and hostile rules.

Harness tests run the Wasm plugin against a fake feed server and a fake CalDAV server:
setup refusal, expansion, conditional refreshes, backoff, stale data, web pages and foreign
redirects, the secret address kept out of everything visible, local feeds, account
discovery, series returned unexpanded and expanded here, limits, inventory kept on failure,
foreign links refused, permissions, feeds and accounts side by side, and the production host
admitting each configured host and the WebDAV methods. The real automation engine queries
the Wasm plugin and runs actions for separate same-title occurrences and all-day events.
Real hosted feeds and CalDAV servers other than Radicale are not yet verified.

To repeat the isolated live Radicale check, install `radicale==3.9.0` and `requests` in a
test-only Python environment. Configure Radicale to listen **only on 127.0.0.1:52329**, with
a disposable data directory and an htpasswd user `alice:app-secret` using plain
authentication. Start it, run `tests/seed_radicale.py`, then from the repository root run:

```sh
cargo test -p runewatt-plugin-harness --test plugins calendars::live_radicale -- --ignored
```

The test maps its synthetic allowed server to that loopback fixture through the harness;
production network policy is unchanged. Stop Radicale afterward. This server and its
test-only Python dependencies are not shipped with Runewatt.
