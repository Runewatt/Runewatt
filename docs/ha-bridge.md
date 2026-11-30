# Bridge mode: running beside Home Assistant

Bridge mode connects Runewatt to a running Home Assistant and mirrors its entities. States flow
in as they change. Controlling a mirrored entity in Runewatt asks Home Assistant to do it. You can
keep Home Assistant's integrations (a Zigbee stick, a device Runewatt has no plugin for yet) while
you move dashboards, automations and agents over to Runewatt. When a Runewatt plugin covers a
device, take it out of the bridge.

```
Home Assistant ──WebSocket (your token)──▶ runewatt-server
   states, devices, rooms  ───────────────▶  mirrored entities (platform ha_bridge)
   call_service            ◀───────────────  light.turn_on, notify.phone, ...
```

The bridge is a client of Home Assistant's own WebSocket API. Nothing is installed in Home
Assistant.

## Setting it up

1. In Home Assistant, open your profile, then **Security**, then **Create token** under
   Long-lived access tokens. An administrator's token also brings over devices and rooms. Any
   other token mirrors the entities without them.
2. In Runewatt, open **Settings → Home Assistant**:
   - turn on **Bridge to Home Assistant**;
   - give **Home Assistant address**, such as `http://homeassistant.local:8123`. `https://` works.
     Behind a reverse proxy, give the address you open Home Assistant at, with its path if it has
     one;
   - paste the token into **Access token**.
3. The card at the top of the page shows the connection. When it says **Connected to Home
   Assistant**, it also says how many entities are mirrored and how many actions are offered.

Every setting applies as soon as it's saved. Nothing restarts.

### The token

The token is saved in `.storage/runewatt.settings` in the config folder, which only the server's
user can read (0600). After you save it, it is never sent back. The settings API returns an
empty value and `saved: true`, and the field says **Saved (hidden)**. To replace it, paste a new
one. To clear it, use **Remove**. It isn't logged.

## What gets mirrored

| Setting | Default | Effect |
|---|---|---|
| Entities to mirror (`ha_include`) | `*` | Entity id patterns, one per line. `*` matches anything: `light.*`, `sensor.kitchen_*`. |
| Entities to leave out (`ha_exclude`) | `zone.*` | Checked after the list above. Zones are left out because Runewatt has its own. |
| Diagnostic entities (`ha_diagnostic`) | off | Off leaves out what Home Assistant files under Diagnostic and Configuration (signal strength, firmware, device settings). Telling them apart needs an administrator's token. |

Each mirrored entity:

- **keeps Home Assistant's entity id** when Runewatt doesn't already use it, so automations
  written for Home Assistant work unchanged. When it's taken, Runewatt adds a suffix (`_2`);
- **is an ordinary registry entry** with platform `ha_bridge` and Home Assistant's entity id as
  its unique id. A name, room, icon or hiding you set in Runewatt sticks across restarts and
  reconnects;
- **gets its device and room** when the token can read Home Assistant's registries. Devices are
  created in Runewatt with Home Assistant's name, maker and model. Rooms are matched by name and
  created when missing. Room and hiding are copied only when the entity first appears, so
  changing them in Runewatt wins;
- **is `unavailable` while Home Assistant is away**, and comes back on reconnect;
- **reads in Runewatt's temperature unit** when the two homes use different ones: a thermostat
  at 20 °C in Home Assistant shows 68 °F, and setting 72 °F sends 22.2 °C (docs/core.md).

Taking an entity out of the lists removes it from Runewatt on the next save. An entity that
disappears from Home Assistant becomes `unavailable` rather than being deleted, so its settings
survive Home Assistant being reconfigured.

## Controlling mirrored entities

Any service call aimed at a mirrored entity goes to Home Assistant: `light.turn_on` with
`brightness`, `climate.set_temperature`, `media_player.play_media`, and so on. Runewatt turns its
entity ids back into Home Assistant's, so it works for an entity that got a suffix too. A call
Home Assistant rejects shows its reason, prefixed `Home Assistant:`. A call made while it's
disconnected fails at once, saying so.

## Offering Home Assistant's actions

Some Home Assistant actions aren't aimed at an entity: `notify.mobile_app_phone`,
`script.goodnight`, `timer.start`. **Actions to offer** (`ha_actions`) lists the ones Runewatt
should offer as its own actions, which forward the call. Automations, dashboards and Home
Assistant clients can then use them. Patterns are `domain.service`. The default is:

```
notify.*
script.*
automation.*
input_*.*
timer.*
counter.*
```

- An action Runewatt already has (its own, or a plugin's) is never replaced.
- Actions that restart or change Home Assistant itself are never offered by a pattern with a
  wildcard in the domain part. These are `homeassistant`, `hassio`, `backup`, `recorder`, `logger`,
  `system_log`, `shell_command`, `python_script`, `pyscript`, `rest_command`, `command_line`,
  `update`, `frontend` and `cloud`. To offer one, write its domain out, such as
  `homeassistant.restart` or `shell_command.*`.
- Actions that return data (`return_response`) return Home Assistant's answer.

## Connection and status

- The bridge reconnects on its own after a network drop or a Home Assistant restart. The delay
  starts at 1 second and doubles up to a minute. A refused token, or an address that turns out to
  be this Runewatt server, won't fix itself, so the bridge retries every 5 minutes. **Try now** on
  the status card retries immediately.
- A ping every 30 seconds notices a connection that went quiet.
- On each connect, the bridge reads Home Assistant's registries, states and actions again, so
  changes made in Home Assistant while it was away are picked up.
- The bridge refuses to connect to this Runewatt server (same config folder) and skips entities
  that another Runewatt bridge mirrored into that Home Assistant, so the two can't feed each other.

For tools and agents, two WebSocket commands report the same thing as the card. Both need an
administrator's token:

| Command | Answer |
|---|---|
| `runewatt/ha_bridge/status` | `state` (`off`, `connecting`, `connected` or `error`), `enabled`, `url`, `ha_version`, `location_name`, `entities`, `actions`, `error`, `since`, `retry_at` |
| `runewatt/ha_bridge/reconnect` | Retries now and returns the status |

## Moving a device to a Runewatt plugin

1. Install and set up the Runewatt plugin. Its entities appear beside the mirrored ones.
2. Add the mirrored entities to **Entities to leave out** (for example `light.hue_*`). They're
   removed from Runewatt, which frees their ids.
3. If automations or dashboards use the old ids, give the plugin's entities those ids in
   **Entities**.
4. When nothing is left in Home Assistant that you need, turn the bridge off.

## Limitations

- **Cameras** are mirrored as entities, but their video doesn't play. Runewatt plays RTSP streams
  from its own camera plugins (docs/cameras.md), and the bridge doesn't relay Home Assistant's
  streams.
- **Only state changes come over.** Events that aren't state changes, such as `zha_event`,
  `deconz_event` or remote button presses, aren't forwarded. Automations that need them should
  stay in Home Assistant for now.
- **Registry changes made in Home Assistant** (a new device, a renamed room) are picked up on the
  next reconnect, not while connected. New entities show up straight away.
- **Renaming an entity id in Home Assistant** creates a new entity in Runewatt, because Home
  Assistant's entity id is the mirrored entity's unique id. The old one becomes `unavailable`.
  You can remove it from **Entities**.
- **History** starts when the bridge does. Home Assistant's recorder isn't imported.
- **Not tested against a real Home Assistant yet.** The tests run against a Runewatt server, which
  speaks the same WebSocket protocol (`crates/runewatt-server/tests/integration/ha_bridge.rs`).
