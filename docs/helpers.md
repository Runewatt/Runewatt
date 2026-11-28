# Helpers

Helpers are entities that hold a value you set: a "guest mode" switch, a target temperature, a
list of scenes, a counter. Automations, dashboards and agents use them like any other entity.
They work as in Home Assistant, with the same services, attributes and storage.

| Kind | State | Services |
| --- | --- | --- |
| `input_boolean` | `on` / `off` | `turn_on`, `turn_off`, `toggle` |
| `input_number` | a number between `min` and `max` | `set_value`, `increment`, `decrement` (by `step`) |
| `input_select` | one of `options` | `select_option`, `select_next`, `select_previous` (`cycle`, default true), `select_first`, `select_last`, `set_options` |
| `input_text` | text of `min` to `max` characters (at most 255), matching `pattern` if set | `set_value` |
| `input_button` | when it was last pressed | `press` |
| `counter` | a whole number, kept within `minimum` and `maximum` if set | `increment`, `decrement` (by `step`), `reset` (to `initial`), `set_value` |

A value that doesn't fit (a number out of range, an option that isn't listed, text that's too
long) is refused with an error, and the helper keeps its value. `input_select.set_options`
changes the options until the next restart or edit, as in Home Assistant.

## Making them

In the web app, **Settings → Helpers** makes and deletes them; open one to rename it, give it an
icon or area, or change its entity id.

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
| `counter` | `initial` (0), `step` (1), `minimum`, `maximum`, `restore` (true) |

Lowering a counter's `maximum` brings its count down to it. Changing other settings keeps the
value if it still fits, and otherwise starts the helper over.

## After a restart

A helper with an `initial` value starts with it. Otherwise it keeps its last value. A counter
keeps its count unless `restore` is false.

## Where they're kept

Each kind in `.storage/<kind>` (`.storage/input_boolean`, ...), in Home Assistant's format. A
helper's entity has the kind as its platform and the helper's id as its unique id, as in Home
Assistant. Renaming the entity (a new entity id, name or icon in the registry) keeps the helper
working under its new id.

`runewatt import-ha` brings Home Assistant's helpers over, with their entity ids, names and last
values ([migrating-from-home-assistant.md](migrating-from-home-assistant.md)).

## Not yet

- Changing a helper's settings (its range, options and so on) from the web app. Delete and make it
  again, or use `<kind>/update`.
- `timer`, `input_datetime`, `schedule`, template sensors and groups.
- Helpers defined in Home Assistant's YAML (`input_boolean:` in `configuration.yaml`).
