# Unfolded Circle Remote

Unfolded Circle Remote Two and Remote 3 over their local API: the battery, whether it's charging and on its charger, and your activities as switches you can start and stop from automations.

- Package id: `dev.runewatt.examples.unfolded-circle`
- Domain: `unfolded_circle`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Controlling Runewatt from the remote

This plugin brings the remote into Runewatt. The other direction, the remote showing and controlling Runewatt's lights, players, covers and climate, needs no plugin: Runewatt speaks the same WebSocket API as Home Assistant, so the remote's built-in Home Assistant integration connects to it.

1. In Runewatt, open **Settings › Access tokens** and make a token for the remote.
2. In the remote's web configurator, add the **Home Assistant** integration. For the address, use `ws://<Runewatt's address>:9288/api/websocket`; for the token, paste the one you made.
3. Pick the entities to add, as you would with Home Assistant.

If something doesn't show or doesn't work, report it: it's a gap in Runewatt's Home Assistant compatibility, and those get fixed.

## Notes

- **status**: functional prototype. Not tried with a real remote yet.
- **sign-in**: the web configurator PIN the remote shows (sent as HTTP basic auth, user `web-configurator`), or an API key made on the remote (a bearer token). A key that's all digits is taken as a PIN.
- **API**: the remote's Core REST API. `GET /api/pub/version` (no sign-in) names the remote, `GET /api/system/power/battery` is the battery, `GET /api/activities` the activities, and `PUT /api/entities/{id}/command` with `activity.on` or `activity.off` starts and stops one.
- **entities**: Battery (`sensor`, %), Charging and On the charger (`binary_sensor`), and a `switch` per activity (on while it runs). New activities show up at the next poll; deleted or disabled ones show as unavailable.
- **IR**: the remote's own IR emitter and its docks are blasters in the [IR Blasters](../ir/README.md) plugin, with its remote catalog and air conditioners.
- **unavailable**: after four polls in a row the remote doesn't answer; a remote asleep off its dock may not answer for a while.
- **found on the network**: Runewatt hears `_uc-remote._tcp` over mDNS, suggests this plugin, and offers the address in its settings.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `key`, `poll_seconds` (30).

## Testing

Deterministic tests against a fake remote: `cargo test -p runewatt-plugin-harness --test plugins unfolded_circle::`
