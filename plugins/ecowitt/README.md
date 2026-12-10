# Ecowitt

Ecowitt weather stations through their Wi-Fi gateway or console (GW1100, GW1200, GW2000, GW3000, WS3900, WN1980 and others), over the gateway's local HTTP API: the outdoor array's temperature, humidity, wind, rain, sun and UV, the indoor sensor, and each add-on sensor the gateway hears.

- Package id: `dev.runewatt.examples.ecowitt`
- Domain: `ecowitt` (service `ecowitt.discover`)
- Needs the `runewatt:lan@0.1.0` and `runewatt:udp@0.1.0` extensions (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Written from Ecowitt's published HTTP API (V1.0.6) and checked against real gateway answers others have posted; not tried with a real gateway yet.
- **finding gateways**: Ecowitt's own discovery broadcast (UDP 46000) at start and every 10 minutes, plus any addresses typed in `hosts`. A gateway that doesn't answer is tried again every minute.
- **no password**: the read-only pages it uses (`/get_version`, `/get_network_info`, `/get_livedata_info`) answer whether or not the gateway has a password; the password only guards its settings.
- **units**: readings keep the units chosen in the gateway's settings (°C or °F, hPa or inHg, m/s, km/h or mph, mm or in). Kilolux and kilo-foot-candles are shown as lux.
- **entities** (per gateway, keyed by its MAC):
  - outdoor: temperature, humidity, feels like, dew point, wind speed, gust, strongest gust today, direction, solar radiation, UV index, and wind chill, heat index or VPD when the gateway sends them.
  - rain (tipping or piezo gauge): rate, event, last hour, last 24 hours, today, week, month, year; a piezo gauge also says when it's raining.
  - indoor: temperature, humidity, absolute and relative pressure.
  - add-ons: WH31 thermo-hygrometers, WN34 thermometers, WH51 soil moisture, WN35 leaf wetness, WH55 leak (`binary_sensor` moisture), WH41/43 PM2.5, WH45/46 air quality, WH57 lightning, WH54 depth. Named as in the gateway, else by channel.
  - batteries: a diagnostic `binary_sensor` (battery class) per sensor, on when low.
- **unavailable**: after three polls in a row the gateway doesn't answer.
- **contract**: `lan:udp-broadcast:46000`, `lan:http:{discovered}`, `lan:http:{config.hosts}`.
- **settings**: `hosts`, `discover` (on), `poll_seconds` (30).
- **not yet**: the gateway's push upload ("Customized" server), sensor signal strength from `/get_sensors_info`.

## Testing

Deterministic tests against a fake gateway: `cargo test -p runewatt-plugin-harness --test plugins ecowitt::`
