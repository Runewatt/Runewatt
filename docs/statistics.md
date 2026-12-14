# Long-term statistics

Runewatt keeps long-term statistics the way Home Assistant does. Every sensor with a
`state_class` gets five-minute and hourly rows in `statistics.db` in the config folder:

| `state_class` | What's kept | Used for |
|---|---|---|
| `measurement` (temperature, power, humidity) | Mean, min and max | Graphs over months, daily highs and lows |
| `total`, `total_increasing` (energy, gas, water meters) | The state and a running `sum` | How much was used each hour, day, week or month |

Hourly rows are kept for good, five-minute ones for ten days. They stay small: one row an hour
for each sensor, under ten megabytes a year for twenty sensors. State history
(`history.db`) can be short or off, and statistics outlive it. They are included in every
backup, including ones made without history.

## How they're worked out

Rows come from states as they change. They aren't read back out of history.

- **Means** weigh each value by how long it was held. Five minutes at 20 °C and fifty-five at
  21 °C give a mean of 20.92 for the hour. Time a sensor spent `unavailable`, `unknown` or not
  a number doesn't count. A period with no number in it gets no row.
- **Sums** count what a meter grew by. The first reading is where counting starts, so `sum`
  is how much was used since then, and the difference between two rows (`change`) is how much
  was used between them. Growth while Runewatt was off is counted when the meter next reports.
- **Resets:** a `total_increasing` sensor that drops by more than 10% was reset (a new meter,
  a counter that wrapped). Its next reading is counted from zero. A `total` sensor is reset
  when its `last_reset` attribute changes. Smaller dips are taken as jitter. All of this follows
  Home Assistant.
- The period that a restart cuts short isn't written.

## Reading them

The [Energy page](energy.md) reads them, and the [History page](ui.md#history-history) uses
hourly means, lows and highs for the part of a window that state history no longer covers. So
do Home Assistant's WebSocket commands, which its
energy dashboard and statistics cards use. Each
needs a token that can read history (`history:read`). Sensors the token can't read are left out.

- `recorder/list_statistic_ids` (`statistic_type`: `mean` or `sum`) lists the sensors with
  statistics, with their unit, `unit_class` (`energy`, `power`, `temperature`, ...), `has_mean`
  and `has_sum`.
- `recorder/get_statistics_metadata` (`statistic_ids`) gives the same for some sensors.
- `recorder/statistics_during_period` gives the rows between `start_time` and `end_time`
  (ISO 8601, `end_time` is optional) for `statistic_ids`.
  - `period` is `5minute`, `hour` (the default), `day`, `week` or `month`. Days, weeks (from
    Monday) and months are in the home's time zone and are built from hourly rows.
  - `types` picks figures from `mean`, `min`, `max`, `state`, `sum`, `change` and
    `last_reset`. Leave it out to get them all.
  - The answer is keyed by sensor. Each row has `start` and `end` in milliseconds.
  - Up to 500 sensors a request. A sensor gets at most 50,000 rows and a request at most
    1,000,000; past that the newest rows are kept, so ask for a shorter window or a longer
    `period` (a year of hourly rows is under 9,000).

```json
{"id": 7, "type": "recorder/statistics_during_period", "start_time": "2026-11-01T00:00:00Z",
 "statistic_ids": ["sensor.house_energy"], "period": "day", "types": ["change"]}
```

## Not yet

- Statistics from integrations (`recorder/import_statistics`, external statistics such as
  electricity prices), and changing or fixing rows (`recorder/adjust_sum_statistics`,
  `recorder/clear_statistics`).
- Converting units in the answer (`units`): rows come in the sensor's own unit.
- Bringing statistics over from Home Assistant.
