# SofaBaton X2

SofaBaton X2 universal remote hubs through your MQTT broker: start and stop activities, press macros, favorites and any remote key, and see activity changes made on the remote. The hub is the one sending the infrared, so this is how Runewatt controls the TV and AV gear behind it.

- Package id: `dev.runewatt.examples.sofabaton`
- Domain: `sofabaton` (services `sofabaton.send_key` and `sofabaton.refresh`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

1. In the SofaBaton app, open the X2 hub's settings, turn on the Home Assistant link (MQTT) and enter the address of the machine Runewatt runs on, port 1883, and the user name and password from Runewatt's Settings › Local network › MQTT broker.
2. Install this plugin and leave its broker as `runewatt` (Runewatt's own broker, no login needed).
3. Using a broker of your own instead: point the hub at it, and give this plugin the same address and login. The hub's MAC is optional: a hub is added as soon as it says anything on the broker, but entering it (as shown in the SofaBaton app) means it's asked for its activities right away.

## Notes

- **status**: functional prototype, built from the community's reading of the X2's MQTT messages (SofaBaton hasn't published them). Not tried with a real hub yet.
- **protocol**: MQTT 3.1.1 to your broker (the packet code is shared with the `mqtt` plugin). Topics are `activity/<hub MAC>/...`: `list_request` and `list` for the activities, `keys_request`, `macro_keys_request` and `favorites_keys_request` with their `*_list` answers, `activity_control_down` to start and stop activities, `activity_control_up` for changes (including ones made on the remote), and `keys_control`, `macro_keys_control` and `favorites_keys_control` to press keys. The hub answers one request at a time, so requests are queued.
- **entities**: per hub, an Activity select (Off plus each activity); a switch per activity; a button per macro and per favorite, named after its activity. Keyed by hub MAC and the ids the hub gives them.
- **keys**: `sofabaton.send_key` with `key` (up, down, left, right, ok, back, home, menu, volume_up, volume_down, mute, channel_up, channel_down, guide, dvr, exit, play, pause, rewind, fast_forward, red, green, yellow, blue, a, b, c, or a key number) and optionally `activity` (name or id; otherwise the one that's on).
- **availability**: the activities are asked for every 5 minutes; a hub that misses two answers in a row shows as unavailable, and comes back with the next message it sends.
- **contract**: `lan:tcp:{config.broker}:1883` and `lan:tcp:{config.broker}:8883`.
- **not yet**: X1 and X1S hubs (no MQTT; they need the hub's own local protocol), single device commands outside an activity, buttons pressed on the remote as automation triggers.
- **reference**: the community Home Assistant integration for the X2 hub (ha-sofabaton-hub)

## Testing

Deterministic tests against a fake broker with a fake hub on it: `cargo test -p runewatt-plugin-harness --test plugins sofabaton::`
