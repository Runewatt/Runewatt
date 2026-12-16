# Solar forecast (Forecast.Solar)

`runewatt.forecast-solar` estimates how much your solar panels will make today and
tomorrow, hour by hour, from [Forecast.Solar](https://forecast.solar/)'s free public API.
No account or key is needed.

Install it, add each array (a group of panels facing one way) with a name, its tilt, its
direction and its size in kWp, allow it to read the home location and to use the internet,
then use **Check solar forecast connection**. To draw the forecast on the Energy page,
choose **Solar forecast today** as the solar forecast in the energy settings.

## Settings

- **Solar arrays**: up to four, each with
  - **Name**, e.g. South roof;
  - **Tilt**: 0 lies flat, 90 stands upright (Forecast.Solar's `declination`);
  - **Direction**: −180 to 180 degrees, −90 east, 0 south, 90 west, 180 north
    (Forecast.Solar's `azimuth`; south is 0 in both hemispheres);
  - **Size**: the array's peak power in kWp.
- **Refresh every (minutes)**: 60 by default, at least 30, and at least ten minutes per
  array.

The location is the home's (`zone.home`), rounded to two decimals, about a kilometer.

## Requests and limits

One `GET https://api.forecast.solar/estimate/:lat/:lon/:dec/:az/:kwp?time=iso8601` per
array (the public API takes one plane per request), and arrays with the same settings share
one. The free plan allows 12 requests in a rolling hour per internet address, gives today
and tomorrow in one-hour steps, and updates its data at most every 15 minutes. So:

- refreshes are at least ten minutes per array apart, six requests an hour at most;
- the plugin reads `X-Ratelimit-Remaining` and `X-Ratelimit-Period` (or `message.ratelimit`
  in the body); when none are left it waits a whole period before the next request;
- HTTP 429 waits for `Retry-After` or `X-Ratelimit-Reset` when given, otherwise a whole
  period;
- other failures back off from 15 minutes to three hours;
- forecasts are kept with their age across restarts, so a restart asks nothing new.

Other things at home using Forecast.Solar from the same internet address share the limit.

## Entities

- **Solar forecast today** (kWh): its `forecast` attribute is the hourly forecast for today
  and tomorrow, `[{"datetime": "2026-12-16T09:00:00+01:00", "energy": 0.215}, …]` in kWh
  by the hour's local start; also `energy_remaining_today`, each array's totals, when the
  forecast was fetched and the attribution. The Energy page reads the `forecast` attribute.
- **Solar forecast tomorrow** (kWh).
- **Solar forecast power now** (W), interpolated between the forecast's points.
- **Solar peak time today** (timestamp), with `peak_power` in W.
- **Connection** (diagnostic), with the requests left in the current window.

Forecast sensors carry no `state_class`, so they never count as meters. While an array has
no forecast younger than a day, the totals are `unknown` rather than too low.

## Tests

Unit tests read a real `/estimate` answer (Berlin, saved 2026-12-16) into hours, days and
power, add arrays up, and check the remaining energy, running totals in place of periods,
error answers and half-hour time zones. Harness tests run the Wasm component against a
fake Forecast.Solar: requests per array, totals and the hourly attribute, power through the
day, the day changing, restarts, the request limit (both `X-Ratelimit-Remaining: 0` and
HTTP 429), backoff, refused arrays, and setup problems.

```sh
cd plugins && cargo test -p forecast-solar --lib --target x86_64-unknown-linux-gnu
cargo test -p runewatt-plugin-harness --test plugins forecast_solar::
```

The answer format was checked once against the live public API (2026-12-16); everything
else is tested against the fake. `X-Ratelimit-Reset` and `Retry-After` on a 429 were not
seen live, so the plugin falls back to waiting a whole period.

References (checked 2026-12-16): [API overview](https://doc.forecast.solar/api),
[estimate](https://doc.forecast.solar/api:estimate),
[rate limits and plans](https://doc.forecast.solar/account_models).
Solar forecast by [Forecast.Solar](https://forecast.solar/).
