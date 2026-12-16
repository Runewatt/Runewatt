# Energy

The **Energy** page shows what came from the grid and the sun, what went back, and what the
home and each device used. It also shows gas, water and cost. You can view a day by the hour,
a week or month by the day, or a year by the month. It works like Home Assistant's energy
dashboard and uses the same settings.

## Choosing meters

Press **Choose meters** and pick:

| Meter | What it counts | Units |
|---|---|---|
| Energy from the grid | What the house bought | kWh, Wh, MWh, J, ... |
| Energy sent back to the grid | What solar panels sold back | kWh, ... |
| Solar production | What the panels made | kWh, ... |
| Into / out of a battery | What a home battery stored and gave back (both, or neither) | kWh, ... |
| Gas | Gas used | kWh, ... or m³, ft³, CCF |
| Water | Water used | L, m³, gal, ft³, CCF |
| Devices | What a heat pump, car charger or dishwasher used | kWh, ... |

A meter is a sensor with a `state_class` of `total` or `total_increasing`, such as a smart
meter's import total or a smart plug's energy. A sensor appears in the list once its first
statistics are kept, which happens within five minutes of Runewatt seeing it. A **price per kWh**
from the grid works out what the period cost. Only admins can change the meters.

Energy figures come from [long-term statistics](statistics.md), which Runewatt starts keeping as
soon as it sees each sensor, whether or not the sensor has been chosen here. Choosing a meter
later still shows everything kept since then.

## What's shown

- **Home used** is what came from the grid, the panels and the battery, less what went back to
  the grid or into the battery.
- **Solar made** is what the panels produced, and how much of it the home used rather than sent
  back.
- **Self-sufficient** is the share of what the home used that didn't come from the grid.
- **Cost** is what came from the grid times its price, less what went back times its price,
  plus gas and water at theirs, each hour at the price in force then (see
  [Rate plans and solar forecasts](#rate-plans-and-solar-forecasts)).
- **Electricity** is a chart of each hour, day or month: solar used, battery and grid
  stacked above the line, and what went back to the grid below it. Hover or tab to a bar for
  its figures. **Show as a table** gives every figure in rows.
- **Devices** is each device chosen, most used first, then **Everything else**: what the home
  used that no chosen device accounts for.

If a meter has a problem (it's missing, unavailable, in the wrong unit or without a
`state_class`), the page says so above the figures.

## Rate plans and solar forecasts

**Pricing** in **Choose meters** has three ways to price energy from the grid, and the same
three for energy sent back:

- **Fixed price**: one price per kWh.
- **Rate plan**: a list of periods, each with a name, the days of the week, a start and end
  time, a price per kWh and, optionally, the months it applies (seasons) and a monthly
  threshold in kWh (tiers). A period ending at or before its start runs overnight and belongs
  to the day and month it starts in; an end of `24:00` runs to midnight. Where periods
  overlap, the narrowest wins (fewest days, months and hours), then the higher threshold,
  then the one listed first. Tiers count the meter's energy from the start of the local month.
  Outside every period the fixed price applies, if one is set.
- **Price sensor**: a sensor giving the current price, for a utility or plugin that publishes
  prices. Each hour uses the sensor's time-weighted mean for that hour (prices per Wh or MWh
  are converted); hours it has no value for fall back to the fixed price.

Cost is worked out hour by hour, at the rate in force at each quarter hour, in the home's
time zone, so days when the clocks change have 23 or 25 hours. Hours with energy but no price
are counted and the page says how many. The **Rates now** card shows the current price for
buying and selling, where it comes from, and when and to what it changes next.

**Solar forecast** picks a sensor whose `forecast` attribute lists hours as
`{"datetime": "<hour start>", "energy": <kWh>}`, such as the
[Forecast.Solar plugin](../plugins/forecast-solar/README.md)'s **Solar forecast today**. The
page then draws the forecast as a dashed line over the solar bars, adds it to each bar's
figures and the table, and shows today's and tomorrow's forecast.

These settings are kept beside the meters in `.storage/energy` as `rate_plans`
(`{"import": [periods], "export": [periods]}`, each period
`{"name", "days": ["mon", ...], "start": "HH:MM", "end": "HH:MM", "price", "months": [1..12], "from_kwh"}`,
up to 48 per plan) and `solar_forecast_entities` (up to 10). `energy/save_prefs` keeps them
when a save leaves them out, so a client that knows only the standard settings doesn't erase
them, and settings saved before they existed load unchanged. Two more commands answer from
them (scope `history:read`):

- `runewatt/energy/cost` with `bounds`, ascending Unix milliseconds marking 1 to 800 slots
  (800 days at most), answers each slot's cost, the total, the parts (import, export earned,
  gas, water), `unpriced_hours` and the currency.
- `runewatt/energy/rates` answers, for import and export, the source (`plan`, `entity`,
  `fixed` or none), the price now, the period's name, the next change and the month's kWh so far.

## Home Assistant

The settings are Home Assistant's, kept in `.storage/energy`, and the commands are its:
`energy/get_prefs`, `energy/save_prefs` (admins only), `energy/validate` and `energy/info`.
The figures come from `recorder/statistics_during_period`. A Home Assistant frontend or app
pointed at Runewatt finds them where it expects them.

[The importer](migrating-from-home-assistant.md) brings Home Assistant's energy settings over,
from its config folder or a running Home Assistant, as long as Runewatt has none of its own yet.
Figures start from the import: Home Assistant's statistics stay behind.

## Not yet

- Cost sensors (`stat_cost`) and the daily fixed cost.
- More than one meter of a kind on the page's form. Settings saved through the API can have
  several (two solar arrays, day and night tariffs), the figures add them up, and the form
  keeps the extra ones.
- Carbon intensity (fossil fuel share), and individual device flows
  (`included_in_stat`).
