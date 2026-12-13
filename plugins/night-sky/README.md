# Night sky forecast

`runewatt.night-sky` tells you whether tonight, or one of the next six nights, is good for
stargazing and astrophotography, and when the best stretch of dark sky is. It combines
local astronomy with a cloud forecast and gives each night a score from 0 to 100.

Install it, allow it to read the home location (or enter coordinates in its settings),
allow its internet permission, then use **Check forecast connection**. Darkness and Moon
times work without internet access; only the forecast needs it.

## Providers

- **Open-Meteo** (default, free, no key). One request to `/v1/forecast` with the hourly
  fields `cloud_cover`, `cloud_cover_low`, `cloud_cover_mid`, `cloud_cover_high`,
  `visibility`, `relative_humidity_2m`, `dew_point_2m`, `temperature_2m`,
  `wind_speed_10m`, `wind_gusts_10m`, `precipitation_probability` and `wind_speed_250hPa`,
  in m/s, °C and Unix time, eight days ahead. The free endpoint is for non-commercial use.
- **meteoblue** (your API key). One request to the packages API for
  `basic-1h,clouds-1h,seeing-1h` in UTC timestamps. It reads `totalcloudcover`,
  `lowclouds`, `midclouds`, `highclouds`, `visibility`, `relativehumidity`, `temperature`,
  `windspeed`, `precipitation_probability`, `seeing_arcsec` and `jetstream` from `data_1h`;
  the dew point comes from temperature and humidity. If the key does not include the seeing
  package (HTTP 403), the plugin asks once more without it and remembers that. Each call
  costs credits, so refreshes are at least three hours apart.
- **7Timer! ASTRO** (optional, on by default). A free supplementary request for seeing and
  transparency classes in 3-hour steps. It is used with Open-Meteo, and with meteoblue when
  the key has no seeing package. If it fails, scores fall back to the upper-level wind.

Only `api.open-meteo.com`, `my.meteoblue.com` and `www.7timer.info` are allowed.
Coordinates are rounded to four decimal places (two for 7Timer!). The meteoblue key is
never shown in states, errors or storage.

## Astronomy

Sun and Moon positions follow Meeus, *Astronomical Algorithms* (chapters 12, 22, 25, 47
and 48), with the full lunar series, topocentric Moon altitude and refraction. Events are
found by sampling every five minutes and interpolating. A night runs from solar-local
noon to noon. Darkness is astronomical (Sun below −18°), or nautical (below −12°) where
the summer sky never gets fully dark; with neither, the night shows `no_darkness`.
Moon illumination and phase are taken at the middle of the night.

## Score

Each hour of darkness scores the product of these factors, times 100:

- clear sky: (1 − low)(1 − 0.8·mid)(1 − 0.45·high), or 1 − total cover without layers;
- precipitation: 1 − 0.8·probability;
- Moon: 1 − illumination·(0.4 + 0.3·sin altitude) while it is up;
- transparency: the worst of humidity above 85%, visibility under 15 km and the 7Timer!
  transparency class;
- dew: down to 0.85 as the temperature reaches the dew point;
- wind: down to 0.6 as wind (or 0.6 × gusts) rises from 5 to 12 m/s;
- seeing: down to 0.7 as seeing worsens from 1″ to 3″, or down to 0.8 as the jet stream
  rises from 25 to 50 m/s when there is no seeing forecast;
- 0.85 on nights that only reach nautical darkness.

The best window is the longest run of dark hours scoring at least **Good hour score**
(default 60). The night's score is half the average over the darkness and half the best
window's average, scaled down if that window is shorter than three hours. Ratings: 75 and
up `great`, 55 `good`, 35 `fair`, below that `poor`; `unknown` when less than half of the
night has forecast data. Tonight's hours that have already passed are left out.

## Entities

Tonight's score (with the next nights, hour counts, provider and attribution in its
attributes), rating, best window start and end, darkness start and end, Moon illumination
and phase, cloud cover now, seeing (when a seeing source is on) and a connection sensor.
The **Good night for astrophotography tonight** sensor is on when tonight's best window lasts at
least **Minimum good window** hours (default 2). `night_sky.get_forecast` returns every night
with its hourly scores and factors to an automation's response variable.

Refreshes run hourly by default (30 minutes at least, three hours for meteoblue) with a
small offset; the forecast and schedule survive restarts. Failures keep the astronomy,
back off from 15 minutes to three hours and honor `Retry-After` and `Expires`. Forecasts
older than twelve hours are not scored.

## Attribution

Weather data by [Open-Meteo.com](https://open-meteo.com/), licensed under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/); by
[meteoblue](https://www.meteoblue.com/) under your own account's terms; seeing and
transparency by [7Timer!](https://www.7timer.info/). The attribution attribute names the
sources in use.

## Tests

Unit tests check the astronomy against Meeus' worked examples (12.a, 25.a, 47.a, 48.a),
US Naval Observatory Moon phase times and published sunrise, sunset, twilight and
moonrise times for New York, Greenwich and Oslo, plus each provider's decoder and the
score. Harness tests run the Wasm component against fake providers: darkness without
any request, no location, clear and overcast nights, meteoblue with and without the seeing
package, a refused key, no internet permission and backoff.

```sh
cd plugins && cargo test -p night-sky --lib --target x86_64-unknown-linux-gnu
cargo test -p runewatt-plugin-harness --test plugins night_sky::
```

References checked 2026-12-13: [Open-Meteo forecast API](https://open-meteo.com/en/docs),
[meteoblue packages API](https://docs.meteoblue.com/en/weather-apis/packages-api/introduction)
and its [OpenAPI description](https://my.meteoblue.com/packages/openapi.json),
[7Timer! documentation](https://www.7timer.info/doc.php?lang=en). Not yet tried with a
real meteoblue key.
