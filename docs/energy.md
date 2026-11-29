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
  plus gas and water at theirs. It only counts fixed prices (see below).
- **Electricity** is a chart of each hour, day or month: solar used, battery and grid
  stacked above the line, and what went back to the grid below it. Hover or tab to a bar for
  its figures. **Show as a table** gives every figure in rows.
- **Devices** is each device chosen, most used first, then **Everything else**: what the home
  used that no chosen device accounts for.

If a meter has a problem (it's missing, unavailable, in the wrong unit or without a
`state_class`), the page says so above the figures.

## Home Assistant

The settings are Home Assistant's, kept in `.storage/energy`, and the commands are its:
`energy/get_prefs`, `energy/save_prefs` (admins only), `energy/validate` and `energy/info`.
The figures come from `recorder/statistics_during_period`. A Home Assistant frontend or app
pointed at Runewatt finds them where it expects them.

[The importer](migrating-from-home-assistant.md) brings Home Assistant's energy settings over,
from its config folder or a running Home Assistant, as long as Runewatt has none of its own yet.
Figures start from the import: Home Assistant's statistics stay behind.

## Not yet

- Prices from a sensor (`entity_energy_price`), cost sensors (`stat_cost`), and the daily
  fixed cost. Only a fixed price per unit counts.
- More than one meter of a kind on the page's form. Settings saved through the API can have
  several (two solar arrays, day and night tariffs), the figures add them up, and the form
  keeps the extra ones.
- Solar forecasts, carbon intensity (fossil fuel share), and individual device flows
  (`included_in_stat`).
