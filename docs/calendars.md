# Calendars

The calendar read API was added in v0.7.28. v0.7.29 bundles the read-only
[CalDAV provider](../plugins/caldav/README.md): account discovery, event reads, server-side
recurrence expansion, timezone handling and refresh/recovery. Live Radicale verification
covers exclusions, moved occurrences and daylight-saving changes. Other services remain
unverified; event creation/editing/deletion is not implemented.

v0.9.8 adds the read-only [calendar feed provider](../plugins/ics-calendar/README.md) for
subscribed iCal (`.ics`, `webcal://`) addresses, such as the private iCal address hosted
calendars publish. Feeds have no server-side expansion, so the plugin parses RFC 5545 and
expands recurrence, overrides, exclusions and timezones itself, then answers
`calendar.get_events` with the same event model as CalDAV. Real hosted feeds remain
unverified.

## Read events

`calendar.get_events` is registered when an integration claims a calendar entity. It requires
a target and response data. Select one or more calendar entities, or use normal device/area
target expansion. Each provider receives only its own entities in both the resolved targets
and service data. The action merges results from all providers; an absent, failed, timed-out,
or malformed answer fails the entire request rather than returning an incomplete agenda.

```yaml
action: calendar.get_events
target:
  entity_id: [calendar.home, calendar.work]
data:
  duration:
    hours: 24
response_variable: agenda
```

`start_date_time` defaults to now. Supply either `end_date_time` or a `duration` map using
days, hours, minutes, seconds, and/or milliseconds. Durations are elapsed time, including
across daylight-saving changes. Explicit timestamps accept RFC 3339 offsets; dates and
local timestamps use the home's configured timezone. Ambiguous or nonexistent local times
require an explicit offset. Providers receive normalized UTC start/end timestamps.

Ranges are positive and at most 366 elapsed days. A request may select up to 256 calendars
and return at most 10,000 events / 4 MiB across all providers. Exceeding a limit returns an
error asking for a shorter range; events are never silently truncated by the read API.

## REST

- `GET /api/calendars` lists readable calendar entities as `{entity_id, name}`, ordered by ID.
- `GET /api/calendars/calendar.home?start=2026-03-01T00:00:00Z&end=2026-04-01T00:00:00Z`
  reads events. Both timestamps require explicit offsets; URL-encode a positive offset's `+`.

These read endpoints require `states:read` for the calendar, without granting control or
arbitrary service calls. Unreadable/nonexistent calendars return 404, invalid ranges 400,
and unavailable providers 503. Provider errors are not echoed, since they can contain
credentials or private calendar contents. The generic action endpoint continues to require
`services:call:calendar.get_events` as well as readable targets.

## WebSocket

The web app's calendar cards read through one command, also with only `states:read`:

```json
{"id": 7, "type": "runewatt/calendars/events",
 "entity_ids": ["calendar.home", "calendar.work"],
 "start": "2026-03-01T00:00:00-05:00", "end": "2026-04-01T00:00:00-04:00"}
```

It takes 1 to 24 calendars and a range of at most 366 days, with the same RFC 3339 rules as
REST. The result is keyed by calendar: `{"events": [...]}` in the action's plain format, or
`{"error": "unavailable"}` when that calendar's provider couldn't answer, so one broken account
doesn't blank the rest. Any unreadable or missing calendar refuses the whole request with
`not_found`; past 4 MiB in all it answers `too_large`. Share links can use it for the calendars
their dashboard shows, since those are the calendars they may read.

## Dashboard cards

Two dashboard cards show calendars: `calendar` (month, week, day and list views) and
`coming-up` (now and next, the week ahead, and the big things further out). Both read through
the WebSocket command above, a bounded range at a time, and cache answers for a few minutes
across cards. [Dashboards](dashboards.md#calendar-cards) has their options and rules.

## Provider contract

Return an object keyed by exactly the requested entity IDs, each containing an `events`
array. An empty calendar must return an empty array, not omit its response. Each event has
string `summary`, `start`, and `end` fields; optional string/null fields include description,
location, UID, and recurrence identity. Expand recurring events into their occurrences before
returning them. The router validates, filters overlapping events, and sorts chronologically.

All-day events use `YYYY-MM-DD` start/end values, with an exclusive end date. Timed events
use ISO timestamps and are normalized to UTC. A zero-duration timed event is included when
its start is inside the range. Events ending at the range start or starting at its end are
excluded. Date-only event bounds use the calendar entity's `time_zone` attribute, falling back to
the home timezone when absent. An invalid declared timezone fails the request. Separate events with the same title and
start remain separate in the read response.

Action responses preserve date/time strings. REST wraps them in `{date: "YYYY-MM-DD"}` or
`{dateTime: "..."}` objects. Calendar automations fetch a 30-minute window every 15 minutes or when the calendar changes.
The requested window includes positive and negative trigger offsets; editing or enabling
an automation invalidates it, including when a prior read is still pending. The shared
10,000-event limit applies. UID and recurrence identity distinguish same-title events;
attribute previews and fetched occurrences are deduplicated. All-day triggers use the event's
`time_zone`, falling back to the home timezone. The engine is tested against the actual Wasm
provider: same-title occurrences fire separately, attribute previews do not duplicate actions,
and all-day events fire in their calendar timezone. A live Radicale check also drives actions
for ordinary and moved occurrences across DST, with no action for excluded occurrences or
a moved occurrence's original time. The full server's API/setup/permission path has separate
integration coverage; live verification of other CalDAV services remains outstanding.

References: [calendar action](https://www.home-assistant.io/actions/calendar.get_events/),
[REST API](https://contributors.home-assistant.io/core/internals/rest-api/).
