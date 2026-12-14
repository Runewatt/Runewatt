# Helpers

Helpers are entities that hold a value you set: a "guest mode" switch, a target temperature, a
list of scenes, an alarm time, a counter, a timer, heating hours, all the downstairs lights, a home alarm. Automations, dashboards and agents use them like any other entity.
They work as in Home Assistant, with the same services, attributes and storage.

| Kind | State | Services |
| --- | --- | --- |
| `input_boolean` | `on` / `off` | `turn_on`, `turn_off`, `toggle` |
| `input_number` | a number between `min` and `max` | `set_value`, `increment`, `decrement` (by `step`) |
| `input_select` | one of `options` | `select_option`, `select_next`, `select_previous` (`cycle`, default true), `select_first`, `select_last`, `set_options` |
| `input_text` | text of `min` to `max` characters (at most 255), matching `pattern` if set | `set_value` |
| `input_button` | when it was last pressed | `press` |
| `input_datetime` | a date and time (`2026-12-24 07:30:00`), a date (`2026-12-24`) or a time (`07:30:00`) | `set_datetime` |
| `counter` | a whole number, kept within `minimum` and `maximum` if set | `increment`, `decrement` (by `step`), `reset` (to `initial`), `set_value` |
| `timer` | `idle`, `active` or `paused` | `start` (`duration` for this run), `pause`, `cancel`, `finish`, `change` (add or take away `duration`) |
| `schedule` | `on` during its times for the day, `off` between them | `get_schedule` (answers with each one's week) |
| `template` | a `sensor.*` with what its template works out, or a `binary_sensor.*` that's `on` or `off` | none |
| `group` | an entity like its members (`light.*`, `switch.*`, `fan.*`, `binary_sensor.*` or `sensor.*`) showing them together | a light, switch or fan group's services go to its members |
| `alarm` | an `alarm_control_panel.*`: `disarmed`, `arming`, `armed_home` and the other modes, `pending`, `triggered` ([Alarm](alarm.md)) | `alarm_arm_<mode>` (`code`, `force`), `alarm_disarm` (`code`), `alarm_trigger` |

A value that doesn't fit (a number out of range, an option that isn't listed, text that's too
long) is refused with an error, and the helper keeps its value. `input_select.set_options`
changes the options until the next restart or edit, as in Home Assistant.

`input_datetime.set_datetime` takes a `date` and/or a `time`, or a `datetime` (with or without an
offset; without one it's the home's local time), or a Unix `timestamp`. A part the helper
doesn't hold is refused; a part it holds but isn't given stays as it was. Its attributes give
the parts (`year` to `second`) and a `timestamp`: seconds since 1970 for a date, seconds since
midnight for a time alone.

A timer counts down by itself. While it runs, its attributes say how long this run is
(`duration`), how much was left at the last change (`remaining`) and when it ends
(`finishes_at`). It fires `timer.started`, `timer.restarted`, `timer.paused`, `timer.changed`,
`timer.cancelled` and `timer.finished`, with its `entity_id`, for automations to listen for.
`timer.cancelled` is Home Assistant's spelling, and events carry it; `timer.canceled` works
too, in triggers, subscriptions and when firing it. Starting a paused timer carries on from
where it was. `change` can't leave it with more than its duration.

A schedule is on during the times you give each weekday, in the home's time zone, and turns on
and off by itself at their starts and ends. `next_event` says when it next changes. A time can
carry `data` (`{"temperature": 21}`), which shows as attributes while it's on, so an automation
can set the heating to `{{ state_attr('schedule.heating', 'temperature') }}`. A time ending at
`24:00:00` followed by one starting at `00:00:00` the next day keeps it on through midnight.
`schedule.get_schedule` (with `return_response`) answers
`{"schedule.heating": {"monday": [{"from": "07:00:00", "to": "09:00:00"}], ...}}`.

A template sensor's state is a template in Home Assistant's language
([automations.md](automations.md), Templates), like
`{{ states('sensor.outside') | float(0) + 1 }}`. A value one (`template_type: sensor`) is a
`sensor.*` showing the result; an on-or-off one (`binary_sensor`) is a `binary_sensor.*`, on
when the result is true, `on`, `yes` or a number other than 0. It's worked out again whenever an
entity it read changes, at most once a second, and each minute if it uses `now()` or goes
through every state. It never follows itself. A template that fails, or a result over 255
characters, makes it `unavailable`. Its entity belongs to the `template` platform, with the
helper's id as its unique id, as in Home Assistant.

A template sensor reads every entity, whoever made it, so anyone who can see the sensor sees what
it works out. Only admins make them.

A group puts entities of one kind together, as Home Assistant's group helpers do. A light,
switch, fan or binary sensor group is `on` when any member is, or with `all` only when every one
is; it's `unavailable` when every member is, and `unknown` when none has a state yet. Turning a
light, switch or fan group on or off does it to every member, passing the call's settings
(`brightness` and so on) along; `toggle` turns them all off if the group is on, else all on.
A sensor group shows its members' `mean` (the default), `median`, `min`, `max`, `range`, `sum` or
`last` (the one that changed most recently), to two places; `min`, `max` and `last` add which
member it came from (`max_entity_id`). A member that isn't a number makes it `unknown`, unless
`ignore_non_numeric` leaves it out. It takes its members' unit unless given one. The `entity_id`
attribute lists the members. A group can hold groups, but never itself, however deep. Lock,
cover and media player groups aren't here.

## Making them

In the web app, **Settings → Helpers** makes, changes and deletes them. The pencil by a helper
opens it in the form to change its name, icon and settings: a number's range, step, unit and
slider or box, a dropdown's options, text's length, pattern and whether it's hidden like a
password, whether a date and time holds a date, a time or both, a counter's step and limits, a
timer's length, a schedule's times, a template sensor's template, a group's members, and what
each starts as after a restart. What kind it is (and what a template sensor or group gives) stays.
Its entity id stays too, so automations and dashboards keep finding it. Open a helper's entity
to rename it there, give it an area, or change its entity id.

Over the WebSocket API, with an admin token, Home Assistant's commands do the same. For each
kind:

| Command | Does |
| --- | --- |
| `input_boolean/list` | Every helper of the kind, with its settings |
| `input_boolean/create` | Make one: `name`, `icon`, and the kind's settings. The id comes from the name (`Guest mode` → `guest_mode`) |
| `input_boolean/update` | Change settings: `input_boolean_id` and the fields to change |
| `input_boolean/delete` | Delete one: `input_boolean_id` |

Settings, with their defaults:

| Kind | Settings |
| --- | --- |
| `input_boolean` | `initial` (true or false) |
| `input_number` | `min`, `max` (required), `step` (1), `mode` (`slider` or `box`), `unit_of_measurement`, `initial` |
| `input_select` | `options` (required, no repeats), `initial` |
| `input_text` | `min` (0), `max` (100), `pattern`, `mode` (`text` or `password`), `initial` |
| `input_datetime` | `has_date`, `has_time` (at least one true), `initial` |
| `counter` | `initial` (0), `step` (1), `minimum`, `maximum`, `restore` (true) |
| `timer` | `duration` (`0:00:00`; `H:MM:SS` or a number of seconds, at most a year), `restore` (false) |
| `group` | `group_type` (required: `light`, `switch`, `fan`, `binary_sensor` or `sensor`; can't change later), `entities` (required, 1 to 500 of that kind), `all` (false; not for `sensor`), and for `sensor`: `aggregate` (`mean`), `ignore_non_numeric` (false), `unit_of_measurement`, `device_class`, `state_class` |
| `template` | `state` (required, the template), `template_type` (`sensor` or `binary_sensor`; can't change later), `unit_of_measurement`, `device_class`, `state_class` (`measurement`, `total` or `total_increasing`; not for `binary_sensor`) |
| `schedule` | `monday` to `sunday`: each a list of `{from, to, data}` (`07:00:00`; `to` up to `24:00:00`), none overlapping; up to 100 a day |
| `alarm` | `code`, `code_arm_required` (true), `disarm_after_trigger` (false), `trigger_again` (true), `trigger_time` (120), `modes` (required; each with `arming_time`, `delay_time`, `trigger_time`, `sensors`): see [Alarm](alarm.md) |

`<kind>/update` checks the settings as `<kind>/create` does, and keeps the helper's id and
entity id. Its value stays if it still fits the new settings. If not:

- a number or a counter is brought within its new range (lowering a counter's `maximum` brings
  its count down to it);
- a date and time keeps the parts it still holds: one that now holds only a time keeps its time,
  and one that now holds a date as well gets today's date (or midnight, for a time it didn't have);
- anything else starts over from `initial`, or the kind's default: a dropdown whose current option
  was taken away goes to its `initial` option, or else the first one, and text that's now too long
  or doesn't match a new pattern starts empty (`unknown`).

A schedule's times keep the `data` they carry when the web app changes them, as long as a time's
start and end stay the same.

## After a restart

A helper with an `initial` value starts with it. Otherwise it keeps its last value. A counter
keeps its count unless `restore` is false.

A timer starts idle, unless `restore` is true: then a running timer carries on with the time it
had left, a paused one stays paused, and one whose time ran out while Runewatt was stopped
finishes (firing `timer.finished`) as Runewatt starts.

## Where they're kept

Each kind in `.storage/<kind>` (`.storage/input_boolean`, ...), in Home Assistant's format. A
helper's entity has the kind as its platform and the helper's id as its unique id, as in Home
Assistant. Renaming the entity (a new entity id, name or icon in the registry) keeps the helper
working under its new id.

Importing from Home Assistant (Settings → Home Assistant) brings its helpers over, with their
entity ids, names and last values ([migrating-from-home-assistant.md](migrating-from-home-assistant.md)).

## Not yet

- Bringing template sensors and groups over from Home Assistant: it keeps them with its
  integrations' settings and passwords, which an import doesn't read. Make them again here.
- Lock, cover, media player and other kinds of groups.
- Helpers defined in Home Assistant's YAML (`input_boolean:` in `configuration.yaml`).
