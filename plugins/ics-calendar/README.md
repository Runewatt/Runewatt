# Calendar feed (iCal)

Subscribe to calendar feeds in iCal format and use their events on dashboards and in
automations. Requires Runewatt 0.9.8. Feeds are read-only: change events in the calendar
that publishes them.

## Setup

Most hosted calendars publish a private (secret) address in iCal format in their sharing or
integration settings. It ends in `.ics` or starts with `webcal://`. Paste one address per
line, up to eight, then save and allow the internet permission. Anyone who has the address
can read the calendar, so Runewatt keeps it like a password: it isn't shown again after
saving, and leaving the field empty keeps the saved addresses. It never appears in logs,
entity attributes or error messages; those name only the feed's server.

Optional names and colors go one per line in the same order as the addresses. Write `-` to
keep a feed's default name or to leave it without a color. The color is shown as the
calendar's `color` attribute.

`webcal://` addresses are read over HTTPS. Feeds on the internet must use HTTPS. Select
"Some feeds are on my local network" for a feed served at home: it may then use `http://`,
or HTTPS with a trusted certificate, and needs the local network permission instead.
Redirects are followed only within the feed's own server.

The optional timezone follows your home's setting by default. An explicit IANA name such as
`America/New_York` overrides it for all-day and floating-time events. Timed events with
their own timezone keep their instant.

## Refreshes and recovery

Each feed is downloaded every 15 minutes by default (5 minutes to a day), one feed per
five-second tick, and **Check connection** reads them all at once. Downloads are
conditional, so an unchanged feed costs the server little. Many hosted calendars update
their feeds only every few hours, so a short interval rarely shows changes sooner.

A failed download is retried after a minute, then after twice as long each time, up to the
refresh interval or an hour, whichever is longer; a server's `Retry-After` is honored. The
events read last keep serving for a day, with `refresh_error` shown beside them, and the
`connection` status sensor names the failing feed. After a day without a successful read
the calendar becomes unavailable. Nothing is cached across restarts.

## Events

Each feed is a `calendar` entity showing the current or next event within seven days, with
`event_count` and `last_success`. Use [`calendar.get_events`](../../docs/calendars.md) for
ranges up to 366 days; calendar triggers in automations work as for any calendar.

Recurring events are expanded by the plugin: daily, weekly, monthly and yearly rules with
intervals, counts, end dates and BY* parts (BYWEEKNO excepted), extra dates, excluded
dates, moved or cancelled occurrences, and timezone definitions from the feed, IANA names
or Windows zone names. Free/busy transparency is kept as `transparency: transparent`.
Repeat rules more often than daily, BYWEEKNO rules and non-Gregorian calendars show only
their first occurrence; events whose start or timezone can't be read are skipped. Both are
counted in the `unsupported_rules` and `skipped_events` attributes and in the status.

## Limits

A feed may be at most 4 MiB with 20,000 events and 256 timezone definitions. A read returns
at most 2,000 events and 512 KiB, and recurrence expansion has a fixed work budget per
read. Going past a limit fails the read with a message asking for a shorter range; the
agenda is never silently cut short.

## Verification

Unit tests run fixture feeds through the parser and expander: daylight-saving gaps and
overlaps, custom and Windows zones, floating and UTC times, all-day spans and leap-day
yearly events, exclusions, extra dates, moved and cancelled occurrences, escaped and folded
text, unreadable events and hostile rules. Harness tests run the Wasm plugin against a fake
feed server: setup refusal, expansion, conditional refreshes, backoff, stale data, web
pages and foreign redirects, the secret address kept out of everything visible, local
feeds, and the production host admitting each configured feed's host. Real hosted feeds
are not yet verified.
