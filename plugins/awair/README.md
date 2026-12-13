# Awair

Awair air quality monitors over their Local API, without the cloud: the Awair score, temperature, humidity, CO₂, VOCs, PM2.5 and PM10, dew point and absolute humidity, plus light and sound level on an Omni. Finds monitors on the network by themselves, or uses the addresses you enter.

- Package id: `runewatt.awair`
- Domain: `awair` (service `awair.discover` looks for new monitors)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Awair ships the Local API off, and a monitor without it refuses connections. Turn it on once per monitor: in the Awair Home app, open the monitor's settings, choose Awair+ › Awair APIs › Local API, then Enable Local API. Then choose **Test connection** in the plugin's setup panel. Until then the panel says which monitors are still waiting, by name and address. Element, Omni, Mint and the 2nd Edition have the Local API; the first Awair and the Glow don't.

## Notes

- **status**: functional prototype. Not tried on a real monitor yet.
- **protocol**: HTTP JSON on port 80. `GET /air-data/latest` for the readings, `GET /settings/config/data` for the device id (`awair-element_5366` and so on), MAC and firmware. Polled every 30 seconds (the monitors update about every 10); three missed polls and the sensors show as unavailable. Found by mDNS every 10 minutes: monitors announce an `_http._tcp` service named `AWAIR-...`, and other HTTP services are ignored.
- **setup status**: the diagnostic `connection` sensor. `needs_setup` until a monitor answers, naming the ones that look like monitors but don't (Local API off); `connected` while any answers; `unavailable` when every known monitor has stopped. `awair.discover` is the connection test.
- **entities**: a sensor per reading the monitor reports, keyed by device id, so a monitor that gets a new address keeps its sensors. Named after the model and the number in its device id (`Awair Element 5366`); rename them as you like.
- **contract**: `lan:discover:mdns:_http._tcp.local.`, `lan:http:{discovered}` and `lan:http:{config.hosts}`.
- **not yet**: display and LED settings, the Awair cloud API (for monitors without the Local API, such as the first-generation Awair and the Glow), the raw VOC and estimated CO₂ values.
- **reference**: Awair, "Local API" (support.getawair.com)

## Testing

Deterministic tests against fake monitors: `cargo test -p runewatt-plugin-harness --test plugins awair::`
