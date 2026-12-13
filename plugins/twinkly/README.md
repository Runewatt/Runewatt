# Twinkly

Twinkly smart lights over their local API: on and off, brightness, one color for every light on firmware that has it, and the light's saved movies and built-in effects, with the LED count, firmware and Wi-Fi signal.

- Package id: `runewatt.twinkly`
- Domain: `twinkly` (service `twinkly.discover`)
- Needs the `runewatt:lan@0.1.0` and `runewatt:udp@0.1.0` extensions (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Its read-only and sign-in requests were checked against a real 600-LED string (firmware 2.9.1); changing a real light's state is not yet tried.
- **signing in**: the light hands out a token for a challenge (`POST /xled/v1/login`, then `verify`), good for four hours. The plugin signs in again five minutes before it runs out, and when the light refuses the token (another app signed in, or the light restarted) it signs in and tries once more. Nothing to set up: Twinkly lights have no password.
- **finding lights**: Twinkly's own discovery (`\x01discover` broadcast to UDP 5555) at start and every 10 minutes, plus any addresses typed in `hosts`. Lights are told apart by MAC address, so a light that moves to a new address is followed.
- **entities** (per light):
  - `light`: on and off, brightness, an RGB (or RGBW) color on firmware with `led/color` (2.7 and later), and effects: the saved movies by name, then the built-in effects as Effect 1 to N. Turning on with nothing given goes back to the mode it was last in; a color picks color mode, an effect movie or effect mode.
  - `sensor` (diagnostic): LEDs, Firmware, Wi-Fi signal (dBm, every five minutes).
- **unavailable**: after three polls in a row the light doesn't answer.
- **contract**: `lan:udp-broadcast:5555`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **settings**: `hosts`, `discover` (on), `poll_seconds` (10).
- **not yet**: playlists, real-time per-LED frames, music mode, layouts and uploading movies.

## Testing

Deterministic tests against fake lights: `cargo test -p runewatt-plugin-harness --test plugins twinkly::`
