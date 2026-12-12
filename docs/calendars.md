# Calendars

The calendar read API is implemented in v0.7.28. A bundled calendar provider is still
pending: these endpoints alone do not connect an account or expand recurring events.
The next provider work is CalDAV setup, discovery, bounded recurrence expansion, timezone
handling, refresh/recovery, and tests that drive calendar automations through the real provider.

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

## Provider contract

Return an object keyed by exactly the requested entity IDs, each containing an `events`
array. An empty calendar must return an empty array, not omit its response. Each event has
string `summary`, `start`, and `end` fields; optional string/null fields include description,
location, UID, and recurrence identity. Expand recurring events into their occurrences before
returning them. The router validates, filters overlapping events, and sorts chronologically.

All-day events use `YYYY-MM-DD` start/end values, with an exclusive end date. Timed events
use ISO timestamps and are normalized to UTC. A zero-duration timed event is included when
its start is inside the range. Events ending at the range start or starting at its end are
excluded. Date-only bounds are interpreted in the home timezone; provider-specific all-day
timezone semantics remain part of the provider work. Separate events with the same title and
start remain separate in the read response.

Action responses preserve date/time strings. REST wraps them in `{date: "YYYY-MM-DD"}` or
`{dateTime: "..."}` objects. Provider retrieval and existing automation scheduling are separate:
the automation fetch cap, event identity deduplication and trigger coverage still need review
with the new provider before calendar support is considered complete.

References: [calendar action](https://www.home-assistant.io/actions/calendar.get_events/),
[REST API](https://contributors.home-assistant.io/core/internals/rest-api/).
