# Elgato lights

Elgato Key Light, Key Light Air, Key Light Mini, Ring Light and Light Strip over their local API: on and off, brightness, white temperature, the Light Strip's color, a button that makes a light blink, and the Key Light Mini's battery.

- Package id: `runewatt.elgato`
- Domain: `elgato` (service `elgato.discover`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. A real Key Light answered `accessory-info` as expected; control is not yet tried with one.
- **finding lights**: by mDNS (`_elg._tcp`) at start and every ten minutes, or the addresses you enter (port 9123 is assumed). A light that moves to a new address is followed by its serial number.
- **lights that stop announcing themselves**: some lights answer mDNS only now and then. Runewatt's discovery also asks the hosts on the network for `GET :9123/elgato/accessory-info` (since 0.1.1, on servers from v0.8.124), so such a light is still suggested, with its address; add that address under `hosts` and the plugin uses it whether or not mDNS hears the light.
- **entities**:
  - `light` per light: brightness and white temperature (2900-7000 K), or hue and saturation on a Light Strip.
  - `button` Identify: the light blinks.
  - `sensor` Battery (%) on a Key Light Mini, read every five minutes.
- **unavailable**: after three polls in a row the light doesn't answer.
- **contract**: `lan:discover:mdns:_elg._tcp.local.`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **settings**: `hosts`, `discover` (on), `poll_seconds` (10).
- **not yet**: power-on behavior, Light Strip scenes.

## Testing

Deterministic tests against fake lights: `cargo test -p runewatt-plugin-harness --test plugins elgato::`
