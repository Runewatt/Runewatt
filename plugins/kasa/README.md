# TP-Link Kasa and Tapo

TP-Link Kasa and Tapo plugs, power strips, wall switches, dimmers, bulbs and light strips on your local network, without the cloud: on/off, brightness, color temperature and color, and power and energy for plugs that measure it. Finds devices by itself, or uses the addresses you enter.

- Package id: `dev.runewatt.examples.kasa`
- Domain: `kasa` (service `kasa.discover` asks the network again and says what answered, what couldn't be added and why)
- Needs the `runewatt:udp@0.1.0` and `runewatt:lan@0.1.0` extensions (see [docs/plugins.md](../../docs/plugins.md#udp-runewattudp))

## Notes

- **status**: functional prototype. Not tried on real devices yet.
- **protocols**: two, and the plugin picks per device from how it answered (shared crate `runewatt-kasa`).
  - Older Kasa firmware ("IOT"): JSON scrambled with TP-Link's rolling XOR, answered on UDP 9999 to a broadcast `get_sysinfo` and taken as length-framed requests on TCP 9999. No account needed.
  - Tapo, and newer Kasa firmware ("SMART" JSON over KLAP): devices answer a 16-byte query on UDP 20002 with their model and handshake. Requests go over HTTP after a two-step handshake keyed by the TP-Link account the device was set up with, then each is AES-128-CBC encrypted and signed with keys from both sides' random seeds. KLAP v1 and v2 are both handled. A device set up without an account (or with a factory default) needs nothing; otherwise enter that account's email and password. They are used only in the handshake with the device, never sent to TP-Link.
  - A few Tapo devices on old firmware use an earlier RSA/AES handshake instead of KLAP; those are listed by `kasa.discover` as not supported yet.
- **entities**: a `switch` (device class `outlet`) for a plug or switch, one per outlet of a power strip (HS300, KP303, EP40...), named after the outlet; a `light` for a dimmer (brightness), bulb or light strip (brightness, color temperature with the bulb's range, hue and saturation). Plugs that meter (HS110, KP115, EP25, P110, P115...) add power (W) and energy (kWh: lifetime on Kasa, today on Tapo) sensors, plus voltage and current as diagnostics on Kasa.
- **polling**: devices don't push changes, so each is read every 15 s (`poll_seconds`); three polls in a row without an answer mark it unavailable until it answers again. A KLAP session is kept and signed in again when the device forgets it (a restart, or a day later).
- **discovery**: both broadcasts are sent at start, on `kasa.discover` (at most once a minute) and every ten minutes; typed addresses are asked directly every time. A device that moves to a new address is followed by its MAC address. The server's own network scan runs the same two queries (the `kasa` discovery probe), so devices show up under Plugins, Network before the plugin is installed.
- **contract**: `lan:udp-broadcast:9999` and `:20002`, `lan:udp:{config.hosts}` on both ports, `lan:tcp:{discovered}:9999` and `lan:tcp:{config.hosts}:9999` for IOT devices, `lan:http:{discovered}` and `lan:http:{config.hosts}` for KLAP devices.
- **settings**: `hosts`, `discover` (on by default), `email` and `password` (only for devices set up with a TP-Link account on newer firmware; the password is write-only), `poll_seconds`.
- **not yet**: per-outlet energy on metering power strips, Tapo hubs and their sensors, Tapo cameras, light effects and scenes.

## Testing

Deterministic tests against a fake Kasa plug (scrambled JSON) and a fake Tapo bulb (KLAP v2, with and without an account): `cargo test -p runewatt-plugin-harness --test plugins kasa::`
