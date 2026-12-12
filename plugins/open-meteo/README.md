# Open-Meteo

`runewatt.open-meteo` provides current model weather, seven daily forecasts and up to
48 hourly forecasts. Install it, save latitude and longitude, allow its internet
permission, then use **Test connection**. Add its weather entity to a weather card.
The forecast location's time zone is resolved by the provider; zero coordinates are valid.

The free endpoint needs no account for personal, non-commercial home automation.
For commercial use, enter a paid Open-Meteo API key; it is sent only to the customer
endpoint. See the [provider's terms](https://open-meteo.com/en/terms).
Coordinates are rounded to four decimal places. Only `api.open-meteo.com` and
`customer-api.open-meteo.com` are allowed; no arbitrary server URL is accepted.

Temperatures in entity states, dashboards and forecast subscriptions follow the home's
°C / °F setting. Select wind and precipitation units separately in plugin settings.
Current weather is a model estimate, not a reading from a local weather station.
Values unavailable from the provider stay absent rather than becoming zero.

The first automatic request runs within a minute. Refreshes run about hourly with a
small scheduling offset. **Test connection** reuses fresh cached data during that interval;
the setup detail says when a forecast is cached. The cache and retry schedule survive
restarts. Location, unit or credential changes discard the previous location's cache.
Failed requests retain usable readings with a visible refresh warning; readings over
six hours old become unavailable and their forecasts are cleared. Invalid JSON, wrong
units, malformed arrays, oversized data and invalid readings cannot replace good data.
Retries back off from 15 minutes to three hours and honor `Retry-After` and `Expires`.

Automations can call `open_meteo.get_forecasts` with `type: daily` or `type: hourly`
and a response variable. It accepts no entity targets and returns the configured weather
entity's forecast and units. This plugin-specific service returns native Celsius values
with `temperature_unit: °C`; browser forecast subscriptions use the home's units.
The generic `weather.get_forecasts` automation action is not implemented by this package.
The read service obeys the same cache/backoff rules and reports errors when refresh fails.

Hourly timestamps are UTC instants. Daily dates retain the provider's calendar-day
boundaries: Open-Meteo uses the offset at request time for all daily aggregates, so a
DST transition within the forecast range is not reaggregated into a 23/25-hour local day.
The card displays date-only daily labels without shifting them into yesterday.
Forecast attributes stay below the host's size limit; an unusually large forecast may
contain fewer than 48 hourly entries. One configured location is supported per installation.

Weather data by [Open-Meteo.com](https://open-meteo.com/), licensed under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Runewatt maps weather codes
to its condition names and converts displayed temperatures. Weather cards show source
and license links. Plugin code is MIT-0; it calls the public API and does not bundle
Open-Meteo server code.

Tests exercise the actual Wasm component with synthetic responses, setup and independent
permissions, free/paid endpoints, nullable values, dates, cache/restoration, backoff,
malformed/full-size data, stale states and recovery. A real-server test covers cached
forecasts through the browser API in Fahrenheit. The optional live test makes one request
using Berlin's public example coordinates:

```sh
cargo test -p runewatt-plugin-harness --test plugins open_meteo::
cargo test -p runewatt-plugin-harness --test plugins open_meteo::live_public_forecast_smoke_check -- --ignored
```

Protocol references checked 2026-12-11: [forecast API](https://open-meteo.com/en/docs),
[data license](https://open-meteo.com/en/licence). Paid-account verification remains separate.
