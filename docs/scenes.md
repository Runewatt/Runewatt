# Scenes

A scene is how a set of entities should be: "movie time" dims the lamp, turns the coffee maker
off and closes the blinds. Turning the scene on sets each of them. Scenes use Home Assistant's
syntax, and each is an entity, `scene.<id>`, whose state is when it was last turned on.

```json
{
  "name": "Movie time",
  "icon": "mdi:movie-open",
  "entities": {
    "light.living_room_lamp": {"state": "on", "brightness": 40, "color_temp_kelvin": 2700},
    "switch.coffee_maker": "off",
    "cover.living_room_blinds": {"state": "open", "current_position": 20}
  }
}
```

Each entity's value is its state (`"off"`), or its state with attributes. Only attributes the
entity's services can set are used, so a state copied from the entity, with `friendly_name` and
the rest, works as is:

| Kind | State | Attributes used |
| --- | --- | --- |
| `light` | `on`, `off` | `brightness`, `effect`, and the color `color_mode` names (`color_temp_kelvin`, `hs_color`, `rgb_color`, `xy_color`, ...) |
| `switch`, `input_boolean`, `siren`, `remote` | `on`, `off` | |
| `fan` | `on`, `off` | `percentage`, `preset_mode`, `oscillating`, `direction` |
| `humidifier` | `on`, `off` | `humidity`, `mode` |
| `media_player` | `off`, `on`, `playing`, `paused`, ... | `volume_level`, `is_volume_muted`, `source` |
| `climate` | the HVAC mode (`heat`, `cool`, `off`, ...) | `temperature` (or `target_temp_high` and `target_temp_low`), `preset_mode`, `fan_mode`, `humidity`, `swing_mode` |
| `cover`, `valve` | `open`, `closed` | `current_position` |
| `lock` | `locked`, `unlocked`, `open` | |
| `input_number`, `number`, `counter` | the number | |
| `input_select`, `select` | the option | |
| `input_text`, `text` | the text | |
| `input_datetime` | the date, time or both | |
| `alarm_control_panel` | `disarmed`, `armed_home`, `armed_away`, `armed_night` | |
| `vacuum` | `cleaning`, `docked`, `paused`, `idle` | |
| `water_heater` | the operation mode | `temperature` |

## Turning scenes on

- **`scene.turn_on`** sets every entity in the targeted scenes at once, with `transition` passed
  to lights. Entities already as the scene has them are left alone, and ones that aren't in the
  house are skipped. If an entity can't be set, the others still are, and the call fails saying
  which.
- **`scene.apply`** sets the `entities` given in the call, without a scene.
- **`scene.create`** makes `scene.<scene_id>` until the next restart, from `entities`, from
  `snapshot_entities` as they are now, or both. Take a snapshot before an automation changes
  things, then turn it on to put them back.
- **`scene.delete`** removes a scene made by `scene.create`. **`scene.reload`** reads the saved
  scenes again.

## Saving

`PUT /api/runewatt/scenes/<id>` with the scene, or `runewatt/scenes/save` over WebSocket
(`scene_id`, `scene`). It's checked first: one with problems isn't saved, and the problems come
back with their JSON pointers (`/entities/light.living_room_lamp`). `POST
/api/runewatt/scenes/validate` checks without saving. An id is lowercase letters, digits and
`_`; `turn_on`, `apply`, `create`, `delete` and `reload` are taken by the shared services.

`POST /api/runewatt/scenes/capture` with `{"entity_ids": [...]}` (or `runewatt/scenes/capture`)
returns those entities as they are now, written as a scene's `entities`: the easy way to make
one is to set the room up, capture it, and save that.

Also: `GET /api/runewatt/scenes` (list), `GET` and `DELETE /api/runewatt/scenes/<id>`, and over
WebSocket `runewatt/scenes/list`, `get`, `delete` and `validate`. Scenes are stored in
`.storage/runewatt.scenes`.

## Permissions

A scene needs the calls that set its entities (`services:call:light.turn_on`,
`services:call:switch.turn_off`, ...) and to read each of them. Whoever saves it must hold all
of that, and managing scenes takes `automations:read` and `automations:write`. Turning one on
takes permission to call `scene.turn_on` on it, so a token that may turn on `scene.movie_time`
can set the house the way that scene does, and nothing more.

`scene.apply` and `scene.create` set what's in the call, so a token may only use them on
entities it could set itself: it must be able to read each and make each call setting it takes.
For a snapshot, that's the calls that would put the entity back as it is now, since anyone
allowed to turn the new scene on can do that. An automation or script that applies a scene
runs with the same permissions, worked out when it's saved.

## Not yet

- A Scenes page in the web app.
- Bringing scenes over from Home Assistant with `runewatt import-ha`.
- When a scene was last turned on, kept across a restart.
