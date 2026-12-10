# Bond

The ceiling fans, shades, fireplaces and lights a Bond Bridge (or Bond Bridge Pro, or a Smart by Bond fan) controls by RF, over the bridge's local API: fan speed, direction and light, shade position, flame height, any other action a device takes, and a way to correct what Bond believes after someone used the device's own remote.

- Package id: `dev.runewatt.examples.bond`
- Domain: `bond` (services `bond.send_action` with `action` and optional `argument`, `bond.set_belief` with `state`, and `bond.discover`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Not tried with a real bridge yet.
- **finding bridges**: mDNS (`_bond._tcp`) every 10 minutes, plus any addresses typed in `hosts`. A bridge that doesn't answer is tried again every minute.
- **token**: in the Bond Home app, open the bridge's settings and copy Local Token (under Advanced). Or leave it empty, power the bridge off and on, and start the plugin within 10 minutes: the bridge hands the token out then, and it's kept for next time. Write-only; it never shows up in an attribute.
- **entities** (per device the bridge knows):
  - ceiling fan: `fan` (on, off, speed as a percentage of its speeds, direction) and, with a light kit, `light` (brightness when it dims).
  - shade: `cover` (open, close, stop, position when it takes one; Bond counts 0 as open, Runewatt as closed).
  - fireplace: `switch` for power and `number` for flame height, plus `light` when it has one.
  - light: `light`. Generic and bidet devices: `switch`.
- **one-way radios**: Bond can't hear the fan's own remote, so what it shows is what it last sent. When it's wrong, `bond.set_belief` with `state: {"power": 0}` (or `speed`, `direction`, `light`, `brightness`, `open`, `flame`) corrects it without sending anything.
- **other actions**: `bond.send_action` sends any action the device lists, like `StartDimmer`, `Stop`, `Preset` or `IncreaseSpeed`.
- **unavailable**: after three polls in a row the bridge doesn't answer.
- **contract**: `lan:discover:mdns:_bond._tcp.local.`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **settings**: `token`, `hosts`, `discover` (on), `poll_seconds` (10).
- **not yet**: BPUP push updates (UDP 30007), up and down lights, timers.

## Testing

Deterministic tests against a fake bridge: `cargo test -p runewatt-plugin-harness --test plugins bond::`
