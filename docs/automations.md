# Automations

An automation is one JSON document in Home Assistant's syntax: when something happens
(**triggers**), if the house is in the right state (**conditions**), do these things
(**actions**). It is checked when you save it rather than failing when it fires, you can dry-run
it before turning it on, replay it against the last week of recorded history, and every run
leaves a trace. Saving never throws work away: a broken edit is kept as a pending version while
the version that works keeps running.

```json
{
  "id": "porch_at_sunset",
  "alias": "Porch at sunset",
  "description": "Porch light on at dusk when someone is home",
  "mode": "single",
  "triggers": [{"trigger": "sun", "event": "sunset", "offset": "-00:15:00"}],
  "conditions": [{"condition": "state", "entity_id": "person.ann", "state": "home"}],
  "actions": [
    {"action": "light.turn_on", "target": {"entity_id": "light.porch"}, "data": {"brightness_pct": 60}}
  ]
}
```

The engine is `crates/runewatt-automation`. The server side (storage, API, permissions) is
`crates/runewatt-server/src/automations.rs`. The web editor is `web/src/views/AutomationEditorView.vue`
(see "The web app" below).

## Syntax

HA's current syntax is used: `triggers` / `conditions` / `actions`, `trigger:`, and `action:` for
service calls. Older spellings also parse, so automations copied from HA keep working: `trigger`,
`condition` and `action` as top-level keys, `platform:` for `trigger:`, `service:` for `action:`,
`data_template`, and a single object where a list goes. They are stored in the current form.

**Durations** are a number of seconds, `"HH:MM:SS"` / `"HH:MM"`, or
`{"days", "hours", "minutes", "seconds", "milliseconds"}`, with a maximum of 7 days. **Times** are
`"HH:MM"` or `"HH:MM:SS"` in the home's time zone (Settings → home). **Offsets** are durations with
an optional leading `-`.

### Triggers

Every trigger takes an optional `id`, used by `condition: trigger`; without one, its index is its
id. `enabled: false` turns one trigger off.

| `trigger` | Fields | Fires when |
|---|---|---|
| `state` | `entity_id` (one or a list), `from`, `to`, `not_from`, `not_to`, `attribute`, `for` | The state value changes and matches. Attribute-only updates don't count unless `attribute` is set (HA fires on those too; Runewatt doesn't, so "any change" triggers aren't flooded by sensor attributes). With `for`, it fires once the new value has lasted that long. With `to`, any value that still matches `to` keeps the timer going; without `to`, any change cancels it. |
| `numeric_state` | `entity_id`, `above`, `below`, `attribute`, `for` | The value goes into the range (strictly above / below) from outside it. `unavailable` and non-numbers are outside. |
| `time` | `at`: one or a list of times (`"07:30"`), entities that hold a time (`input_datetime.wake_up`), or `{entity_id, offset}` | The local time reaches `at`. A date and time helper with only a time fires every day at that time; with a date and a time, once then; with only a date, at midnight that day. A sensor whose `device_class` is `timestamp` fires once at the moment it holds. The offset (`"-00:30:00"` or seconds) moves an entity's moment earlier or later. Changing the entity moves the trigger; while it's `unavailable` or `unknown` it fires nothing, and a moment that was already past when the entity got it doesn't fire. The run sees `trigger.entity_id`. |
| `time_pattern` | `hours`, `minutes`, `seconds`: `"*"`, a number, or `"/N"` (every N) | Every matching second. As in HA, units smaller than the largest one you set default to 0, so `{"minutes": "/15"}` is every quarter hour at :00 seconds. |
| `sun` | `event` (`sunrise` / `sunset`), `offset` | The sun event plus the offset, at the home's latitude and longitude. |
| `event` | `event_type` (one or a list), `event_data` | An event of that type fires whose data contains every key and value in `event_data`. |
| `tag` | `tag_id` (one or a list), `device_id` (one or a list; any device when left out) | One of the NFC tags is scanned (`tag_scanned`), by Home Assistant's phone apps or Runewatt's own app (docs/ui.md#nfc-tags). The run sees `trigger.tag_id`, `trigger.device_id` and `trigger.event`. Saving one needs `events:subscribe:tag_scanned`. |
| `persistent_notification` | `notification_id` (any when left out), `update_type` (any of `added`, `updated`, `removed`; one or a list; any when left out) | A notification in the app is shown, replaced or dismissed (docs/notifications.md#notifications-in-the-app). Dismissing them all counts as removing each. The run sees `trigger.notification` (`notification_id`, `title`, `message`, `created_at`) and `trigger.update_type`. `current`, which Home Assistant's apps get when they connect, is accepted and never starts a run. **A notification in the app changes** in the editor. |
| `conversation` | `command`: a sentence or a list of them, with `[optional words]`, `(this\|that)` and `{slots}` that take any words | One of the sentences is said to the conversation agent (docs/voice.md): typed in quick actions, sent to `conversation.process` or the REST and WebSocket APIs. Case and punctuation don't matter. These come before the agent's own sentences. The run sees `trigger.sentence`, `trigger.slots` (`{"room": "living room"}`), `trigger.details` and `trigger.user_input`; Said on a voice satellite, `trigger.device_id` is its device and `trigger.satellite_id` its `assist_satellite` entity; otherwise both are null. From a token, a sentence starts automations only if the token may call `automation.trigger`. |
| `template` | `value_template`, `for` | The template's result turns true (from false). It is rendered again whenever an entity it reads changes, and once a minute if it uses `now()`. At startup and on save it is only rendered, so a template that is already true doesn't fire until it has been false. |
| `webhook` | `webhook_id`, `allowed_methods` (default `POST`, `PUT`), `local_only` (default true) | Someone calls `/api/webhook/<webhook_id>` (see "Webhooks"). |
| `mode` | `to`, `from`, `for` | The home mode changes (see "Home mode"). Shorthand for a `state` trigger on `select.home_mode`. |
| `zone` | `entity_id` (people or trackers), `zone` (one `zone.*`), `event` (`enter`, the default, or `leave`) | One of them goes into, or out of, the zone (see "Zones"). The run sees `trigger.zone` and `trigger.event`. |
| `calendar` | `entity_id` (one `calendar.*`), `event` (`start` / `end`), `offset` | The calendar's event starts or ends, plus the offset (see "Calendars"). The run sees `trigger.calendar_event`. |
| `device` | `device_id`, `entity_id`, `domain`, `type`, `for` | Shorthand for a `state` trigger on one of the device's entities (see "Devices"). `type` is `turned_on`, `turned_off`, `changed_states`, `opened`, `closed`, `locked` or `unlocked`. |

Time-based triggers that were missed while the server was down don't fire late.

### Conditions

All top-level conditions must pass. Evaluation stops at the first one that fails, as in HA.

| `condition` | Fields | True when |
|---|---|---|
| `state` | `entity_id` (all of them), `state` (one or a list), `attribute`, `for` | Each entity is in one of the states (for at least `for`). |
| `numeric_state` | `entity_id`, `above`, `below`, `attribute` | Each value is in the range. |
| `time` | `after`, `before`, `weekday` (`mon` … `sun`, one or a list) | Now is in the window. `after: "22:00", before: "06:00"` wraps past midnight. |
| `sun` | `after`, `before` (`sunrise` / `sunset`), `after_offset`, `before_offset` | Compared with today's sunrise and sunset. Both sides must hold, so for "after sunset or before sunrise" use an `or`. |
| `trigger` | `id` (one or a list) | The run was started by that trigger. |
| `template` | `value_template` | The template renders true (`true`, `yes`, `on`, `enable`, `1` or a non-zero number). A bare template string in a condition list works as a shorthand. |
| `mode` | `mode` (one or a list), `for` | The home is in one of the modes. |
| `zone` | `entity_id` (all of them), `zone` (one or a list) | Each person or tracker is in one of the zones. |
| `device` | `device_id`, `entity_id`, `domain`, `type`, `for` | Shorthand for a `state` condition on one of the device's entities. `type` is `is_on`, `is_off`, `is_open`, `is_closed`, `is_locked` or `is_unlocked`. |
| `and`, `or`, `not` | `conditions` | `{"or": [...]}` works as a shorthand. |

### Actions

Every action takes `alias` and `enabled: false`. Service calls also take `continue_on_error`.

| Action | Example | |
|---|---|---|
| Service call | `{"action": "light.turn_on", "target": {"entity_id": "light.porch"}, "data": {...}}` | Targets can be `entity_id`, `area_id` or `device_id`. |
| Delay | `{"delay": "00:05:00"}` | The delay can be a template that gives a duration. |
| Wait for trigger | `{"wait_for_trigger": [{"trigger": "state", ...}], "timeout": 60, "continue_on_timeout": false}` | `state`, `numeric_state`, `event`, `tag`, `persistent_notification`, `zone`, `mode` and `device` triggers, without `for`. On a timeout the run stops without an error, unless `continue_on_timeout` (the default) is true. Afterwards `wait.trigger` and `wait.remaining` say what happened. |
| Wait for a template | `{"wait_template": "{{ is_state('lock.front', 'locked') }}", "timeout": "00:10:00"}` | Waits until the template is true, re-rendering it when an entity it reads changes. `wait.completed` says whether it did. |
| Variables | `{"variables": {"level": "{{ 80 if is_state('sun.sun', 'below_horizon') else 30 }}"}}` | Sets variables for the steps after it. |
| Set the mode | `{"set_mode": "night"}` | Shorthand for `select.select_option` on `select.home_mode`. |
| Scene | `{"scene": "scene.movie_night"}` | Shorthand for `scene.turn_on`. |
| Device | `{"device_id": "…", "domain": "light", "entity_id": "light.porch", "type": "turn_on"}` | Shorthand for a service call on one of the device's entities. `type` is `turn_on`, `turn_off`, `toggle`, `open`, `close`, `lock` or `unlock`; `open` and `close` become `cover.open_cover` (or the valve's), `lock` and `unlock` work only on locks. |
| Condition | `{"condition": "state", ...}` | A gate: the run stops there, without an error, when it is false. |
| Choose | `{"choose": [{"conditions": [...], "sequence": [...]}], "default": [...]}` | The first option whose conditions pass runs. |
| If | `{"if": [...], "then": [...], "else": [...]}` | |
| Repeat | `{"repeat": {"count": 3, "sequence": [...]}}`, or `while` / `until` with conditions, or `for_each` with a list (or a template giving one) | At most 10,000 passes. Inside, `repeat.index`, `repeat.first`, `repeat.last` and (with `for_each`) `repeat.item`. |
| Event | `{"event": "porch_lit", "event_data": {...}}` | Can't fire `state_changed` or `call_service`. |
| Stop | `{"stop": "reason", "error": false}` | |
| Answer the sentence | `{"set_conversation_response": "Party in the {{ trigger.slots.room }}!"}` | What the conversation agent answers when a `conversation` trigger started the run (a template). The agent waits up to 10 seconds for the run, then answers with what was set so far; with nothing set, it says "Done." |
| Sequence | `{"sequence": [...]}` | |
| Do at once | `{"parallel": [{...}, {"sequence": [...]}]}` | Runs every branch at the same time and waits for all of them (at most 100). Each branch keeps its own variables. The first branch that fails or stops ends the others. In the trace, branch steps are under `…/parallel/<i>`. |

**Modes** say what happens when a trigger fires while the automation is still running:
- `single` (the default) ignores the new trigger.
- `restart` stops the running one and starts again.
- `queued` runs afterwards, with up to `max` (default 10) waiting.
- `parallel` runs alongside, up to `max` at once.

The top-level `variables` (an object) are set when a run starts, before the conditions.

Triggers HA has that Runewatt doesn't (such as `mqtt`, `geo_location` or `homeassistant`)
are errors at the field that uses them, and unknown keys are warnings, so an imported automation
tells you what to rewrite; nothing is silently dropped.

### Zones

A zone is a `zone.*` entity with `latitude`, `longitude` and `radius` (meters). Runewatt owns
`zone.home`: its position is Settings → Home → Coordinates, its radius is **Home
radius**, and it follows changes there. As in HA, its state is how many people (`person.*`) are in
it, and `persons` lists them (docs/people.md). Other zones are made in Settings › Zones
(docs/people.md, Zones) or come from plugins; all of them work here.

Whether a person or tracker is in a zone:
- with `latitude` and `longitude` attributes, by distance: within the radius, allowing for the
  reading's `gps_accuracy`;
- otherwise by its state: `home` for `zone.home`, or the zone's name (`work` or its friendly name
  for `zone.work`). This is how trackers that only report home / away work.

### The sun

`sun` triggers and conditions, and `sun.sun`, use the home's latitude and longitude (Settings →
Home, where **Use where this device is** fills them in). Runewatt works the times out itself; it
asks no outside service. A new server starts in Amsterdam on UTC, as Home Assistant does, and the
web app reminds you to set it.

`sun.sun` is as in Home Assistant: `above_horizon` or `below_horizon`, with `next_dawn`,
`next_dusk`, `next_rising`, `next_setting`, `next_noon` and `next_midnight` (UTC), `elevation`
and `azimuth` in degrees, and `rising`. It changes state at sunrise and sunset, and its position
updates every five minutes. So `{"condition": "state", "entity_id": "sun.sun", "state":
"below_horizon"}` and `{"trigger": "numeric_state", "entity_id": "sun.sun", "attribute":
"elevation", "below": 3}` work as they do there.

### Calendars

A `calendar` trigger reads the calendar entity's current event from its attributes (`message`,
`start_time`, `end_time`, `all_day`, `description`, `location`), as HA's calendar entities show
it. Times are RFC 3339, local `YYYY-MM-DD HH:MM:SS`, or a date (an all-day event, from local
midnight). It is checked every second, and an event that ends just as the calendar moves on to the
next one still fires its `end`.

If the calendar answers `calendar.get_events` (as Home Assistant's calendars do through the
bridge), the trigger also asks it for every event in the next 30 minutes. It asks again every 15
minutes, and whenever the calendar entity changes. Overlapping events then each fire, as does
an event that never appears in the attributes. An event that shows up in both fires once.
Calendars that can't answer only see the event in their attributes, so of two overlapping
events only the current one fires. An event added less than 15 minutes before it starts
may be missed until the next refresh (Home Assistant has the same limit). Like other time-based triggers, a calendar trigger missed while the server was down doesn't
fire late. `trigger.calendar_event` has `summary`, `start`, `end`, `all_day`, `description` and
`location`.

### Devices

`device` triggers, conditions and actions are what HA's UI writes. Each names a device and one of
its entities, and is stored as written but runs as the `state` trigger, `state` condition or
service call it stands for. So scopes, checks and traces work as for those. An entity that isn't
one of the device's (in the entity registry) is a warning, and so is a device that doesn't exist.

## Templates

Templates are a sandboxed subset of Home Assistant's Jinja (on minijinja), for values the
structured fields can't express and so imported automations keep working.

**Where.** In any value of an action's `data` and `target`, `delay`, `event_data`, `variables`,
`repeat.for_each`, `set_mode`, and in `template` triggers and conditions and
`wait_template`. Not in other trigger or condition fields (a `template` trigger or condition can
read anything they could), not as an action's name (use `choose` or `if`), and not as an event
type. A value that is only a template keeps its type: `"{{ 40 + 20 }}"` is the number 60, and
`"{{ ['light.a', 'light.b'] }}"` is a list.

**What they can use:**
- states: `states('light.porch')`, `states.light.porch.state` / `.attributes` / `.last_changed`,
  `is_state`, `state_attr`, `is_state_attr`, `has_value`, and iterating `states` or
  `states.light`;
- time: `now()`, `utcnow()`, `today_at('07:30')`, `as_datetime`, `as_timestamp`, `as_local`,
  `timestamp_local`, `timestamp_utc`, `timestamp_custom`. Datetimes compare with each other; for
  arithmetic use `as_timestamp(now()) - as_timestamp(x)` (seconds);
- values: `float`, `int` and `bool` with defaults (`| float(0)`), `is_number`, `iif`,
  `from_json`, `tojson`, `regex_match`, `regex_search`, `regex_replace`, and minijinja's built-in
  filters and tests;
- areas, floors, labels and devices: `areas()`, `area_id`, `area_name`, `area_entities`,
  `area_devices`, `floors()`, `floor_id`, `floor_name`, `floor_areas`, `floor_entities`,
  `labels()` (all, or those on an entity, device or area), `label_id`, `label_name`,
  `label_areas`, `label_devices`, `label_entities`, `device_id`, `device_entities`,
  `device_attr` and `is_device_attr`. They take a name or an id, and `area_*` and `floor_*`
  lookups also take an entity or a device (`area_name('light.porch')`); something that isn't
  there gives none, or an empty list;
- variables: `trigger` (what started the run: `trigger.entity_id`, `trigger.to_state`,
  `trigger.json` for webhooks, …), `this` (the automation's own entity), the automation's
  `variables`, and `repeat` and `wait` where they apply.

**Checked when you save.** Syntax errors and unknown functions, filters and tests are errors at
the template's path. Mistakes that depend on the house (a state that isn't a number yet) show up
when it runs, in the trace.

**Bounded.** Each render has an instruction budget, a recursion limit and a 16 KiB output cap.
Compiling and running a regex come out of the same budget, by how long they take (about a tenth
of a second of regex work uses it all up), and a pattern used again isn't compiled again. There
are no loaders, so `include` and `import` fail. Templates have no side effects. A WebSocket
connection holds at most 1024 subscriptions (`render_template` and the rest) at once, and
subscriptions render again on two background threads shared by every connection, so a busy one
waits its turn instead of holding up the rest of the server.

**Trying one.** `render_template` and `POST /api/template` render a template from outside, as in
Home Assistant ([api.md](api.md#templates)).

**Permissions.** Every state a template reads goes through the automation's scopes: reading an
entity it can't read is an error, and iterating a domain skips what it can't read. Entities
named literally (`states('sensor.temp')`) become part of its least scopes. A template that
iterates `states.light` needs `states:read:light.*`; one that iterates everything, looks up an
entity only known when it runs (`states(trigger.entity_id)`), or uses an area, floor, label or
device function, needs `states:read:*`. Those functions show only what the reader may know about,
like the registry commands: the entities it can read, and the devices, areas, floors and labels
they are on, in or have (all of them with `registry:read` or `states:read:*`). Naming an entity
it can't read is an error, as with `states()`; any other thing it can't see looks like it isn't
there. A dry run or a replay sees what its entities are in, as whoever started it.

## Webhooks

A `webhook` trigger starts the automation when someone calls `/api/webhook/<webhook_id>`.

- As in Home Assistant, the route needs no token: the id is the secret, so use a long random one.
  The editor makes one for you, and an id shorter than 16 characters is a warning.
- `allowed_methods` lists the methods it accepts (`GET`, `HEAD`, `POST`, `PUT`; default `POST` and
  `PUT`).
- `local_only` (default true) accepts calls only from the local network.
- The answer is always `200` with an empty body, so callers can't probe which ids exist. What
  happened is in the automation's traces.
- Bodies are limited to 64 KiB. Each id answers at most 30 calls per 10 seconds, then `429`.
- The run sees `trigger.webhook_id`, `trigger.json` (a JSON body), `trigger.data` (a form body) and
  `trigger.query`.

## Home mode

`select.home_mode` holds what the house is doing: `home`, `away`, `night`, `guests` or
`vacation`. Runewatt owns the entity, and the choice survives restarts. Change it with
`select.select_option` from a dashboard, an agent, the switcher on the web app's Automations page,
or an automation's `set_mode` action. Automations react with a `mode` trigger and check it with a
`mode` condition:

```json
{"triggers": [{"trigger": "mode", "to": "away"}],
 "conditions": [{"condition": "mode", "mode": ["away", "vacation"]}],
 "actions": [{"action": "climate.set_temperature", "target": {"entity_id": "climate.living_room"}, "data": {"temperature": 16}}]}
```

A mode that isn't one of the five is a warning.

## Checks when you save

Every problem is reported at once. Each one has a JSON pointer into the stored (normalized)
document and a severity.

- **Errors** mean this version can't run. It is still saved, as the automation's **pending
  version** (see below). Examples: a malformed duration or time, an unknown
  trigger, condition or action type, `above` ≥ `below`, a missing required field, a service
  missing a field its description marks `required`, a template, a bad id (lowercase letters,
  digits and `_`, up to 64), `max` outside 1–100, nesting deeper than 16.
- **Warnings** are saved but worth a look:
  - an entity that doesn't exist (yet), with "Did you mean light.porch?" when one is close;
  - an `area_id`, `device_id`, `floor_id` or `label_id` target that doesn't exist (yet), with the
    id suggested when the target gives a name instead ("area Kitchen doesn't exist (yet). Did you
    mean kitchen?"); templated ones are only known when it runs;
  - a service that doesn't exist (yet), for example from a plugin that is stopped;
  - a field the service doesn't take;
  - an action for one domain targeting another domain's entity (`light.turn_on` on `switch.fan`);
  - no triggers;
  - duplicate trigger ids;
  - keys that are ignored.

```json
{"path": "/actions/0/target/entity_id", "severity": "warning",
 "message": "light.porhc doesn't exist (yet). Did you mean light.porch?"}
```

### Live and pending versions

An automation has up to two versions: the **live** one, which runs, and a **pending** one, which
never runs.

- A save without errors becomes the live version. It replaces any pending version, and the old
  live version goes to the version history.
- A save with errors becomes the pending version, replacing any earlier pending version. The live
  version keeps running unchanged, so you can leave a half-finished edit and come back to it.
  The response says `"live": false, "pending": true`, with the problems.
- So does a save that needs permissions the saving token doesn't have (see Permissions).
  Someone who has them can open it and save it to make it live.
- `?pending=true` parks a version that has no errors without making it live.
- A new automation saved with errors has only a pending version. It has no `automation.<id>`
  entity, and can't be turned on or run, until it is saved without errors.
- `DELETE …/{id}/pending` throws the pending version away. An automation with nothing live is
  deleted.
- `GET …/{id}` returns `pending: {config, edited, problems}`. The problems are checked again
  each time, so one caused by a device that wasn't set up yet clears once it is.

Pending versions aren't added to the version history; only live versions are. A pending version
may be too broken to work out the permissions it needs. So it is shown only to the token that
saved it, admins, and tokens that can read every existing entity it names. Others see that one
exists and who saved it, but not its content.

## Permissions

Each automation runs with **the least scopes it needs**, worked out from what it touches:

| It… | Needs |
|---|---|
| calls `light.turn_on` | `services:call:light.turn_on` |
| reads or targets `light.porch` (trigger, condition, explicit target) | `states:read:light.porch` |
| targets an area, a floor, a label, a device or `entity_id: all` | `states:read:*` (which entities it reaches is only known when it runs) |
| fires `porch_lit` | `events:fire:porch_lit` |
| listens for `doorbell` | `events:subscribe:doorbell` |

The token that makes a version live must hold every one of them. Otherwise the version is kept
as pending, with an error naming the missing scope, and it never runs. So no token can use an automation to do, or find out, more than it could itself.
That includes the owner's automations, which also run with only what they need. Every call a run
makes is checked against those scopes again, through the same check as a token's service call.

| Scope | Can |
|---|---|
| `automations:read` | List and read automations, traces and versions, validate and dry-run, for automations whose entities (and listened events) the token can read itself. Others are invisible. |
| `automations:propose` | Everything above, and save **drafts**. A draft is saved off and marked `proposed`, and the proposer can change or delete it while it is a draft. It can't be turned on, run, or turned on through `automation.turn_on`. Meant for AI agents. |
| `automations:write` | Save, turn on and off, run and delete. Turning a draft on approves it, and needs a token that holds the draft's scopes too. |

## API

The routes are declared once, so they are in OpenAPI (area `automations`) and available to MCP
agents through `read_api` / `run_api`. Each also exists as a WebSocket command
(`runewatt/automations/<name>`, with `automation_id` for the id).

| Route | Scope | |
|---|---|---|
| `GET /api/runewatt/automations` | read | id, alias, enabled, proposed, live, pending, mode, running, last_triggered, who edited it last, `missing` |
| `GET /api/runewatt/automations/{id}` | read | live config, pending version, scopes, created / edited by (person, token, transport), engine status, `missing` |
| `PUT /api/runewatt/automations/{id}?enabled=&pending=` | propose | Save: `{live, pending, message, problems, scopes, enabled, proposed}`. A version with errors is kept as pending. An automation is on the first time a version goes live unless `enabled=false`; drafts are always off |
| `DELETE /api/runewatt/automations/{id}` | propose | Move it to Recently deleted (drafts only, with propose). `{id, deleted, restorable}` |
| `DELETE /api/runewatt/automations/{id}/pending` | propose | Throw the pending version away |
| `POST /api/runewatt/automations/validate` | read | `{valid, problems, scopes, missing_scopes}` without saving |
| `POST /api/runewatt/automations/dry_run` | read | See below |
| `POST /api/runewatt/automations/replay` | read, plus `history:read` | See "Replay" below |
| `POST /api/runewatt/automations/{id}/enable` | write | `{"enabled": true}` |
| `POST /api/runewatt/automations/{id}/trigger` | write | `{"skip_conditions": false}` → `{run_id}` |
| `GET /api/runewatt/automations/{id}/traces?before=&limit=` | read | Runs, newest first: `limit` (default 50, at most 500) runs older than the run id `before` |
| `GET /api/runewatt/automations/{id}/traces/{run_id}` | read | One run, step by step |
| `GET /api/runewatt/automations/{id}/versions` | read | The last 20 earlier configs, with who saved each |
| `GET /api/runewatt/automation_trash` | read | Recently deleted: id, name, who deleted it and when, `expires`, `enabled`, `versions` |
| `POST /api/runewatt/automation_trash/{id}/restore` | propose | Put it back as it was (drafts only, with propose). Needs its scopes, like saving it; refused while another automation has the id |
| `DELETE /api/runewatt/automation_trash/{id}` | propose | Delete it for good, with its runs (drafts only, with propose) |

**Recently deleted.** Deleting doesn't throw an automation away: it's kept, with its versions,
created / edited by, on or off, and its runs, for 30 days in `.storage/runewatt.trash.automations`
(at most 200; past that the oldest goes). Nothing reads that file at startup, so a deleted
automation never runs. Restoring puts it back with the same id and turns it on again if it was
on. Saving a new automation under a deleted one's id replaces the deleted one for good. Expired
ones go at startup, every hour, and whenever the list is used; their runs go with them. In the
app, a delete shows Undo for a few seconds, and Recently deleted sits at the bottom of the list.
**Duplicate** in the editor saves a copy named "… copy" under a new id, turned off.

Each automation is also an `automation.<id>` entity (`on` / `off`, with `last_triggered`,
`current`, `mode` and `friendly_name`). It has HA's services: `automation.turn_on`, `turn_off`,
`toggle` and `trigger` (`skip_condition`, default true). `turn_on` refuses drafts.

`/api/webhook/{webhook_id}` (no token; see "Webhooks") starts automations with a matching
`webhook` trigger.

Automations are stored in `.storage/runewatt.automations`, and the home mode in
`.storage/runewatt.home_mode`.

### Needs attention

`missing` (in the list and in `GET …/{id}`) names what the live version uses that the house
doesn't have any more: `entities`, `devices`, `areas`, `floors`, `labels` and `services`. It is worked out each time,
so it clears when a plugin that was stopped comes back, and it is `null` when nothing is missing.
The automation keeps running; a call that reaches nothing does nothing, and one to a missing
service fails in the trace.

```json
"missing": {"entities": ["light.old_porch"], "services": ["hue.activate_scene"]}
```

### Dry runs

```json
POST /api/runewatt/automations/dry_run
{"id": "porch_at_sunset",
 "trigger": {"index": 0},
 "states": {"person.ann": {"state": "home", "changed_seconds_ago": 600}}}
```

Pass a saved automation's `id` (with `"pending": true` for its pending version), or an
unsaved `automation` document. A version with errors can't be dry-run; the response lists its
problems. The dry run runs it as if
the trigger had fired, against the current house plus the pretend `states`:
- Conditions are evaluated for real, so the result says whether it would run now.
- The triggering entity is taken to be in its new state (`trigger.to`).
- Service calls are listed with the entities they would reach, but not called. A service that
  doesn't exist is an error.
- Events aren't fired, and delays and waits are skipped.
- A `repeat` shows one pass.

A dry run needs the same scopes as saving, because it shows states. Dry runs aren't stored.

### Replay

"What would this have done?" A replay walks recorded history through the automation on a
simulated clock and dry-runs it every time a trigger would have fired. Nothing is switched.

```json
POST /api/runewatt/automations/replay
{"id": "hallway_motion", "start": "2026-11-19T00:00:00Z", "end": "2026-11-26T00:00:00Z"}
```

Pass a saved automation's `id` (with `"pending": true` for its pending version), or an unsaved
`automation`. Over WebSocket the id is `automation_id`. The window is at most 7 days.

```json
{"report": {"start": "…", "end": "…", "fired": 9, "would_run": 4, "changes": 1830, "simulated": 6,
            "truncated": false, "runs": [ /* traces */ ], "notes": []},
 "entities": ["binary_sensor.hallway_motion", "light.hallway", "sun.sun"],
 "problems": [], "scopes": ["…"]}
```

- `fired` is how often a trigger matched; `would_run` is how many of those passed the conditions.
  `runs` holds a trace for each (the first 200), with the simulated time as `started`.
- It reads the history of every entity the automation reads (at most 500), and conditions and
  templates see the house as it was at that moment.
- `state`, `numeric_state` (with `for`), `time`, `time_pattern`, `sun`, `mode` and `template`
  triggers are replayed. `event` and `webhook` triggers weren't recorded, so they are listed in
  `notes` instead.
- Its own effects are simulated. What each run's calls would have done joins the replayed
  history, so a light it turns on is on for its next run, and its own triggers see the change.
  `simulated` counts these changes. A predicted state lasts until history records the entity's
  next real change. A fixed `delay` moves the effects after it. Effects after a wait aren't
  simulated, because a replay can't tell when the wait would have ended. Only states are
  simulated, for these calls: `turn_on`, `turn_off` and `toggle` (lights, switches, fans,
  input booleans and the like), locks, covers and valves, setting a select, number or text, a
  climate's HVAC mode, alarm panels, media play and pause, and button presses. Other calls are
  listed in `notes`. Pass `"simulate_effects": false` to replay history exactly as recorded.
- At most 5,000 fires are dry-run per replay; `would_run` counts those.
- It needs `history:read` and the automation's scopes, and only reads entities both allow.
- `409` when history isn't being recorded; a note when it is kept only in memory (the last 48
  hours) because history on disk is off.

History is kept on disk in `history.db` in the config directory, so replays reach back past a
restart. Settings → Server → History: **Keep history for** (days; default 10, 0 keeps it in
memory only) and **History size limit** (MiB; default 1024). Both apply after a restart.

### Traces

```json
{"run_id": "01M…", "outcome": "finished", "dry_run": false, "context_id": "01M…",
 "trigger": {"kind": "state", "id": "door", "description": "binary_sensor.door changed from off to on",
             "entity_id": "binary_sensor.door", "from": "off", "to": "on"},
 "conditions": [{"path": "/conditions/0", "kind": "condition", "result": true,
                 "detail": {"states": {"person.ann": "home"}}}],
 "steps": [{"path": "/actions/0", "kind": "call",
            "detail": {"action": "light.turn_on", "resolved": ["light.porch"]}}]}
```

`outcome` is one of:
- `running`
- `finished`, which includes a `stop` without an error
- `condition_failed`
- `error`
- `aborted`: restarted, turned off, changed or deleted
- `refused`: loop protection

Paths point into the automation, so an editor or agent can show each result next to its step.
At most 1,000 steps are kept per trace (`truncated` says if more ran).

**Kept on disk.** Every finished run is saved to `traces.db` in the config directory, so runs
survive restarts and go back further than the last 20 kept in memory. Settings → Server →
Automation runs: **Keep automation runs for** (days; default 30, 0 keeps only the last 20 in
memory) and **Automation runs size limit** (MiB; default 256). Both apply after a restart. At
most 1,000 runs are kept per automation, a trace bigger than 512 KiB keeps fewer steps (and says
`truncated`), and an automation's runs go when it's deleted for good (see Recently deleted). Page back with `before` (the oldest
`run_id` you have) and `limit`.

**Searching runs.** `GET /api/runewatt/automation_runs` (`search_automation_runs`; WebSocket
`runewatt/automations/search_runs`) lists runs across every automation you can see, newest
first. The filters:
- `start` and `end` (RFC 3339; default the last day, at most 31 days);
- `outcome`;
- `entity_id`;
- `limit` (default 100, up to 500).

With `entity_id` it answers "why didn't the porch light come on last night?":

```json
{"entity_id": "light.porch", "start": "…", "end": "…", "truncated": false,
 "runs": [{"automation_id": "porch_sunset", "alias": "Porch at sunset", "run_id": "01M…",
           "outcome": "condition_failed", "message": "…", "trigger": {…}, …}],
 "automations": [
   {"id": "porch_sunset", "alias": "Porch at sunset", "enabled": true, "uses": true, "runs": 1,
    "triggers": […], "trigger_changes": {}},
   {"id": "porch_motion", "alias": "Porch motion", "enabled": true, "uses": true, "runs": 0,
    "triggers": […], "trigger_changes": {"binary_sensor.porch_motion": 0}}]}
```

The fields:
- `runs`: the runs of automations that name the entity (`uses`), and runs whose trace mentions
  it, such as a call that targeted its area.
- `automations`: every automation that uses the entity, so one that never fired shows up with
  `runs: 0`.
- `trigger_changes`: how often each entity its triggers watch changed in the window, from
  history. In the example, the motion sensor never changed, so its automation had nothing to
  react to.

Asking about an entity needs a token that can read it.

**Attribution.** Every change a run makes carries the run's context (`context_id`). The activity
log records those changes under the automation: `actor.via: "automation"`,
`token_id: "automation.<id>"`, `token_name` is its alias, and the user is whoever last saved it.
`GET /api/runewatt/activity?via=automation` lists what automations did.

**Loops.** An automation whose change triggers another automation (or itself) is fine. A chain
more than 10 deep is refused and leaves a `refused` trace, so A-triggers-B-triggers-A can't spin
forever.

## The web app

Automations in the web app's navigation lists every automation with a switch, what state it is in
and when it last ran, and the home-mode switcher.

- **Waiting for your review** lists drafts proposed with `automations:propose` (usually by an
  agent over MCP) and changes saved over live automations through the API. Review opens a sheet
  that says in plain sentences what it does, shows the permissions it would run with as a consent
  sheet, lists its problems and, for a change, a line diff against the live version. Approve
  makes it live (and turns a draft on), with the reviewer's permissions; or discard it.
- **The editor** shows When / And if / Then as cards that read as sentences ("When Hallway motion
  changes to “on” for 2 min"). Each card opens into a form for its kind, or its JSON. The whole
  automation can be edited as JSON or YAML too, in a monospace box with line numbers where Tab
  indents (Esc, then Tab, moves on). It is checked as you type: problems appear on the card and
  field they belong to, and the permissions it would run with are shown next to it.
- **The YAML tab** shows the same document the visual editor saves, with text that older YAML
  readers would take for something else (`"on"`, `"07:00:00"`) quoted. What's typed goes into the
  document as soon as it parses. A mistake (bad indentation, a repeated key, an unknown tag such
  as `!secret`, a value JSON can't hold) is shown under the box with its line and column, and
  until it's fixed the automation can't be saved and the editor stays on that tab, keeping the
  last version that worked. Saving sends the document itself, so it is checked exactly as a
  visual edit is; there is no separate YAML command. **Copy YAML** copies the text.
- **Save** always saves. With problems, the button says "Save as pending" and the live version
  keeps running; a banner says when you are editing a pending version, and lets you switch to the
  live one or discard it.
- Side panels: **Check** (problems and permissions), **Test** (a dry run with a pretend trigger,
  and replay over the last 24 hours, 3 days or 7 days, each run expandable into its trace),
  **Runs** (newest first, with "Load more" going back as far as runs are kept) and **Versions**
  (compare with the editor's version, or restore).
- An automation whose entities, devices, areas, floors, labels or actions have gone is marked
  **Needs attention** in the list, and the editor says what is missing.

The demo house (no server) has sample automations, one agent proposal and a home mode, with a
much simpler engine.

## For AI agents

The workflow the MCP instructions suggest:
1. `find_entities` to get exact ids.
2. `validate_automation` until there are no errors and the warnings are understood.
3. `dry_run_automation` with the states that matter, and a replay over the last few days
   (`run_api` with `replay_automation`) to see how often it would really have fired.
4. `save_automation`. With `automations:propose`, this leaves a draft for the owner to review and
   turn on. If the response says `"live": false`, the version was kept as pending because of the
   problems listed. Whatever was live before is still running.
5. Afterwards, `search_automation_runs` with an `entity_id` lists the automations that use it,
   what each run did and how often their triggers' entities changed. Together with
   `get_automation_trace` and the activity log, that answers "why did (or didn't) it run?".
