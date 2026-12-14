# Migrating from Home Assistant

There are two ways to move over, and they can be combined:

- **Bridge mode** ([ha-bridge.md](ha-bridge.md)) keeps Home Assistant running and mirrors its
  entities live, so you can switch gradually with nothing to lose.
- **The importer** (below) copies Home Assistant's floors, labels, areas, devices, entities, helpers,
  automations, scripts, scenes and energy settings into Runewatt, for when you want Runewatt to
  own them.

## The importer

In the web app, open **Settings → Home Assistant** and, under **Bring over a Home Assistant
setup**, choose Home Assistant's config folder: the one with `configuration.yaml` and `.storage`
in it. Runewatt shows what would come over and what would be left out, and why. Nothing changes
until you press **Bring it over**, and then it all appears at once, with no restart.

The browser sends Runewatt only the files the import reads:

- `.storage/core.floor_registry`, `core.label_registry`, `core.area_registry`,
  `core.device_registry`, `core.entity_registry` and `core.restore_state`
- `.storage/` files for each kind of helper (`input_boolean`, `counter`, `timer` and the rest)
- `automations.yaml`, `scripts.yaml` and `scenes.yaml`

Home Assistant's database, logs, `secrets.yaml` and everything else in the folder stay on your
computer. Runewatt reads the files and then deletes them. Only an admin can import.

The folder has to be one this browser can open. Home Assistant in Docker keeps it in the folder
mapped to `/config` on the machine running Docker. Home Assistant OS shares it over the Samba
add-on as `config`. Choosing a folder that holds it, such as a copy's parent, works too.

### From a running Home Assistant

No folder to hand? Under **Or from a running Home Assistant**, give Home Assistant's address
(`http://homeassistant.local:8123`) and a long-lived access token from an administrator's
account (in Home Assistant, your profile › Security › Long-lived access tokens), then **Read
it**. If the bridge ([ha-bridge.md](ha-bridge.md)) is set up, **Use the bridge's** takes its
address and token instead.

Runewatt asks Home Assistant for the same things over its WebSocket API: the area, device and
entity registries, every helper, the current states, and each automation's and script's config.
Each scene made in Home Assistant's editor comes over its REST API. What follows is the same as
from the folder: a preview first, then **Bring it over**. The token is used for this and not
kept.

Two differences from the folder:

- Automations, scripts and scenes come as Home Assistant has loaded them, so ones from YAML
  packages and `!include`s come too. Ones with an error Home Assistant couldn't load don't.
- States are the current ones rather than the last saved.

The address can be `http` or `https`, with a path if Home Assistant sits behind a proxy under
one. Runewatt connects from the server, so it's the address the server can reach.

### For scripts

Scripts can do the same with `POST /api/runewatt/import_ha` and an admin token. The body is
`{"files": {"<path in HA's folder>": "<its text>", ...}, "apply": false}`, and the answer is
`{"applied", "report"}`. The report lists what came over (or would) and what was left out, and
why. Files other than the ones above are ignored, and a request can be up to 128 MiB with at
most 256 files. Whatever the source, a file can be up to 128 MiB (YAML files 16 MiB) and all the
files an import reads up to 256 MiB together, far more than a large home's. Instead
of `files`, `"from": {"url": "<HA's address>", "token": "<an admin's long-lived token>"}` reads a
running Home Assistant, and `"from": "bridge"` uses the bridge's address and token. A wrong
token or an address that doesn't answer gets a 400 with the reason in `message`.

### From the command line

Running Runewatt outside Docker? The same import works with the server stopped:

```sh
runewatt -c ./runewatt-config import-ha /path/to/homeassistant/config
```

On its own it only reports what it would bring over:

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
| Helpers made in Home Assistant's UI | `input_boolean`, `input_number`, `input_select`, `input_text`, `input_datetime`, `input_button`, `counter`, `timer` and `schedule` ([helpers.md](helpers.md)), working at once with their last values |
| `automations.yaml` | Each automation, turned **off** ([automations](automations.md)) |
| `scripts.yaml` | Each script, ready to run ([scripts.md](scripts.md)) |
| `scenes.yaml` | Each scene, ready to turn on ([scenes.md](scenes.md)) |
| Energy settings | The meters chosen for the energy dashboard, with their prices ([energy.md](energy.md)), unless Runewatt has its own already |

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
- **Floors and labels** come over, with the floors of areas and the labels of areas, devices and
  entities. One with the same id or name as a floor or label here is that one.

If you also use bridge mode, don't import the same entities: the bridge brings them live, and an
imported placeholder holding an entity id makes the bridge's copy take `_2`.

### Not yet

- Helpers defined in YAML, automations, scripts and scenes kept outside the three files above,
  zones and people.
- History and long-term statistics. The energy page starts counting from the import.
- Dashboards.

Home Assistant backup archives aren't read, and won't be. To import from one, open it (it's a
`.tar` file), open the `homeassistant.tar.gz` inside, and point the importer at the folder that has
`configuration.yaml` and `.storage` in it.

Tokens, users and secrets are never imported. Make new tokens with only the scopes each one
needs ([api.md](api.md#tokens)).
