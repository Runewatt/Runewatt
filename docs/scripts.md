# Scripts

A script is a named list of actions you can start from an automation, a dashboard, an agent or
another script: "movie time", "goodnight", "dim the lamp to a level". Scripts use Home
Assistant's syntax, and each is an entity, `script.<id>`, that's `on` while it runs.

```json
{
  "alias": "Dim the lamp",
  "icon": "mdi:lamp",
  "mode": "restart",
  "fields": {
    "level": {"description": "Brightness", "example": 40, "selector": {"number": {"min": 1, "max": 255}}}
  },
  "sequence": [
    {"action": "light.turn_off", "target": {"entity_id": "light.living_room_lamp"}},
    {"delay": {"seconds": 2}},
    {"action": "light.turn_on", "target": {"entity_id": "light.living_room_lamp"}, "data": {"brightness": "{{ level }}"}}
  ]
}
```

| Key | What it does |
| --- | --- |
| `alias`, `description`, `icon` | How it's shown. The alias is its name, and the name of its service. |
| `sequence` | The actions, as in an [automation](automations.md): calls, delays, waits, `choose`, `if`, `repeat`, `parallel`, `stop`, variables. |
| `fields` | What it takes when started, as Home Assistant describes them (`name`, `description`, `required`, `default`, `example`, `selector`). Each field given is a variable in the sequence. |
| `variables` | Variables set when it starts, after the fields. Values may be templates. |
| `mode`, `max` | What happens when it's started while running: `single` (the default; the new start is skipped), `restart`, `queued` or `parallel`, up to `max` runs. |

## In the web app

The **Scripts** page lists them, with a Run button (it asks for the script's fields first, if
it has any, starting from their defaults) and Stop while one runs. The editor shows the steps as
the same cards automations use, or as JSON or YAML (as in the automation editor); problems show
as you type, and a script with problems can't be saved, so the saved version always runs. Its
recent runs are on the Runs tab.
The source is `web/src/views/ScriptsView.vue` and `ScriptEditorView.vue`.

## Running a script

- **`script.<id>`** runs it with the call's data as its fields, and returns when it ends. If a
  step fails, or it stops with `error: true`, the call fails with that message.
- **`script.turn_on`** starts the targeted scripts without waiting. Fields go in `variables`.
- **`script.turn_off`** stops them. **`script.toggle`** stops the running ones and starts the
  rest. **`script.reload`** loads them from storage again.

While a script runs, its entity is `on`, with HA's attributes: `last_triggered`, `mode`,
`current` (how many runs) and `max` for `queued` and `parallel`. A script that calls itself
ends when its mode refuses more runs, and chains of scripts and automations setting each other
off are stopped past a fixed depth, as for automations.

## Saving

`PUT /api/runewatt/scripts/<id>` with the script, or `runewatt/scripts/save` over WebSocket
(`script_id`, `script`). It's checked first: a script with problems isn't saved, and the
problems come back with their JSON pointers (`/sequence/1/delay`). `POST
/api/runewatt/scripts/validate` checks without saving. An id is lowercase letters, digits and
`_`; `turn_on`, `turn_off`, `toggle` and `reload` are taken by the shared services.

Also: `GET /api/runewatt/scripts` (list), `GET` and `DELETE /api/runewatt/scripts/<id>`, and
recent runs at `/api/runewatt/scripts/<id>/traces` (kept until a restart). Over WebSocket:
`runewatt/scripts/list`, `get`, `delete`, `validate`, `traces`, `trace`, `trash`, `restore`,
`purge`, and Home Assistant's `script/config`. Scripts are stored in `.storage/runewatt.scripts`.

**Recently deleted.** A deleted script is kept for 30 days (at most 200) in
`.storage/runewatt.trash.scripts`, which nothing reads at startup. `GET
/api/runewatt/script_trash` lists them, `POST /api/runewatt/script_trash/<id>/restore` puts one
back (it needs the script's scopes, and fails while a script or `script.<id>` entity has the id),
and `DELETE /api/runewatt/script_trash/<id>` deletes it for good; restore and delete for good need
`automations:write`. Saving a new script under a deleted one's id replaces the deleted one. In the
app a delete shows Undo, and **Duplicate** in the editor saves a "… copy" under a new id.

## Permissions

As for automations: a script runs with the least scopes its actions need
(`services:call:light.turn_on`, `states:read:light.living_room_lamp`, ...), whoever saves it
must hold all of them, and every call a run makes is checked against them again. Managing
scripts takes `automations:read` and `automations:write`. Running one takes permission to call
its service, so a token that may call `script.goodnight` can have the house do what that
script does, and nothing more. Changes a script makes show in the activity log as that script
(`token_id: "script.<id>"`), for whoever last saved it.

## Not yet

- `response_variable` (a script returning a value to its caller).
- Runs kept on disk across restarts, as automation runs are.
