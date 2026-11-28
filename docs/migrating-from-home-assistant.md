# Migrating from Home Assistant

There are two ways to move over, and they can be combined:

- **Bridge mode** ([ha-bridge.md](ha-bridge.md)) keeps Home Assistant running and mirrors its
  entities live, so you can switch gradually with nothing to lose.
- **The importer** (`runewatt import-ha`, below) copies Home Assistant's areas, devices,
  entities, helpers, automations, scripts and scenes into Runewatt, for when you want Runewatt
  to own them.

## The importer

```sh
runewatt -c ./runewatt-config import-ha /path/to/homeassistant/config
```

Give it the folder that holds Home Assistant's `configuration.yaml` and `.storage`. On its own it
only reports what it would bring over:

```
Home Assistant has 12 areas, 87 devices and 640 entities.
Would add 12 areas, 87 devices and 640 entities to ./runewatt-config.
598 entities would show as unavailable, with names, icons and units, until an integration or
plugin that provides them starts (31 from Home Assistant's last saved state).

By integration:
  zwave_js                 212
  esphome                  140
  ...

Nothing has changed. Stop the server and run again with --apply to add them.
```

Stop the Runewatt server, then run it again with `--apply`. `--verbose` lists every entry that
was left out, and why.

### What it brings over

| From Home Assistant | Into Runewatt |
| --- | --- |
| Areas | Kept with their ids, names, icons and aliases |
| Devices | Kept with their ids, names (including names you gave them), areas, models and identifiers |
| Entities | Kept with their entity ids, names, icons, areas, units, and disabled and hidden flags |
| Last states | Each enabled entity shows as `unavailable` with its name, icon and unit, or Home Assistant's own last state where it saved one |
| Helpers made in Home Assistant's UI | `input_boolean`, `input_number`, `input_select`, `input_text`, `input_datetime`, `input_button`, `counter` and `timer` ([helpers.md](helpers.md)), working at once with their last values |
| `automations.yaml` | Each automation, turned **off** ([automations](automations.md)) |
| `scripts.yaml` | Each script, ready to run ([scripts.md](scripts.md)) |
| `scenes.yaml` | Each scene, ready to turn on ([scenes.md](scenes.md)) |

An imported entity stays `unavailable` until an integration or plugin that provides it starts.
That one takes the entry over: Runewatt matches an entity on its integration and unique id, as
Home Assistant does. The entity keeps its id, so dashboards and automations that use it carry on
working, and so do the names and areas you set.

The placeholders show up in dashboards, the automation editor and the entity list right away, so
you can rebuild dashboards and automations before every integration is in place.

### Automations, scripts and scenes

These are the files Home Assistant's editors write, and Runewatt reads them as Home Assistant
does (YAML 1.1, anchors and merges included). Each is checked as if you'd saved it yourself,
with the same least-privilege permissions, and saved by "Home Assistant import".

- **Automations come over turned off**, so nothing runs twice while Home Assistant still runs
  them. Turn each one on in Runewatt when you turn it off in Home Assistant. One Runewatt can't
  run yet (a trigger it doesn't know, say) is kept as a draft, with its problems shown in the
  automation editor; fix it there and save.
- **Scripts and scenes** work straight away. One with problems is left out, and the report says
  why.
- **Ids stay the same.** An automation keeps the entity id Home Assistant gave it
  (`automation.wake_up`), a script keeps its key and a scene keeps its entity id, so anything
  that calls `script.dim` or `scene.movie_night` carries on working.
- **`!secret` and `!include`** aren't followed: an entry that uses one is left out with that
  reason, so a secret never ends up in Runewatt's files. Bring those over by hand.
- Only `automations.yaml`, `scripts.yaml` and `scenes.yaml` are read. Ones kept elsewhere, under
  `packages` or with `!include_dir_*`, aren't.

### What it leaves alone

- **Home Assistant's folder** is only read.
- **What Runewatt already has** doesn't change. An area with the same id or name, a device with
  the same id or a shared identifier (the same Hue bulb, say), an entity with the same entity
  id or unique id, and an automation, script or scene with the same id are left out, and
  imported entries point at the one already here. Running the importer again adds only what's
  new.
- **Config entries** (integration setups) aren't copied: Runewatt has none of Home Assistant's.
  The integration or plugin that takes an entity over sets its own.
- **Floors and labels** aren't imported yet (Runewatt has no floor or label registry). An area's
  floor is kept on the area for when it does.

If you also use bridge mode, don't import the same entities: the bridge brings them live, and an
imported placeholder holding an entity id makes the bridge's copy take `_2`.

### Not yet

- Helpers defined in YAML, automations, scripts and scenes kept outside the three files above,
  zones and people.
- Reading a Home Assistant backup archive, and importing over the network from a running Home
  Assistant.
- History and long-term statistics.
- Dashboards.

Tokens, users and secrets are never imported. Make new tokens with only the scopes each one
needs ([api.md](api.md#tokens)).
