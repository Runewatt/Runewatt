# Unfolded Circle Remote

Unfolded Circle Remote Two and Remote 3 over their local API: the battery, whether it's charging and on its charger, and your activities as switches you can start and stop from automations.

- Package id: `dev.runewatt.examples.unfolded-circle`
- Domain: `unfolded_circle`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real remote yet.
- **sign-in**: the web configurator PIN the remote shows (sent as HTTP basic auth, user `web-configurator`), or an API key made on the remote (a bearer token). A key that's all digits is taken as a PIN.
- **API**: the remote's Core REST API. `GET /api/pub/version` (no sign-in) names the remote, `GET /api/system/power/battery` is the battery, `GET /api/activities` the activities, and `PUT /api/entities/{id}/command` with `activity.on` or `activity.off` starts and stops one.
- **entities**: Battery (`sensor`, %), Charging and On the charger (`binary_sensor`), and a `switch` per activity (on while it runs). New activities show up at the next poll; deleted or disabled ones show as unavailable.
- **IR**: the remote's own IR emitter and its docks are blasters in the [IR Blasters](../ir/README.md) plugin, with its remote catalog and air conditioners.
- **unavailable**: after four polls in a row the remote doesn't answer; a remote asleep off its dock may not answer for a while.
- **contract**: `lan:http:{config.host}`.
- **settings**: `host`, `key`, `poll_seconds` (30).

## Testing

Deterministic tests against a fake remote: `cargo test -p runewatt-plugin-harness --test plugins unfolded_circle::`
