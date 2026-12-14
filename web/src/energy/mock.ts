// The demo house's energy: made-up but plausible meter readings, hour by hour (the sun by day,
// more on cloudless days; a heat pump that works harder at night; a car charged some nights; the
// dishwasher after dinner), served as long-term statistics and Home Assistant's energy settings.
import type { EnergyPrefs, StatMeta } from './model'
import { periodStart, shift, type PeriodKind } from './model'
import { demoMeans } from '@/history/mockStats'

export interface MeterEntity {
  entity_id: string
  state: string
  attributes: Record<string, unknown>
}

export const DEMO_ENERGY_PREFS: EnergyPrefs = {
  energy_sources: [
    {
      type: 'grid',
      flow_from: [{ stat_energy_from: 'sensor.grid_energy_in', stat_cost: null, entity_energy_price: null, number_energy_price: 0.18 }],
      flow_to: [{ stat_energy_to: 'sensor.grid_energy_out', stat_compensation: null, entity_energy_price: null, number_energy_price: 0.08 }],
      cost_adjustment_day: 0,
    },
    { type: 'solar', stat_energy_from: 'sensor.solar_energy', config_entry_solar_forecast: null },
    { type: 'gas', stat_energy_from: 'sensor.gas_meter', stat_cost: null, entity_energy_price: null, number_energy_price: 1.1 },
    { type: 'water', stat_energy_from: 'sensor.water_meter', stat_cost: null, entity_energy_price: null, number_energy_price: null },
  ],
  device_consumption: [
    { stat_consumption: 'sensor.heat_pump_energy', name: null },
    { stat_consumption: 'sensor.car_charger_energy', name: null },
    { stat_consumption: 'sensor.dishwasher_energy', name: null },
  ],
}

/** A steady pseudo-random number in [0, 1) for `n`. */
function noise(n: number): number {
  const x = Math.sin(n * 12.9898 + 78.233) * 43758.5453
  return x - Math.floor(x)
}

const cache = new Map<number, Record<string, number>>()

/** What each demo meter grew by in the hour starting at `t` (ms), in its own unit. */
export function hourOf(t: number): Record<string, number> {
  const hit = cache.get(t)
  if (hit) return hit
  const d = new Date(t)
  const h = d.getHours()
  const day = Math.floor((t - d.getTimezoneOffset() * 60_000) / 86_400_000)
  const doy = (day + 10) % 365
  // Longer, stronger sun in summer; some days cloudy.
  const season = 0.55 + 0.45 * Math.cos(((doy - 172) / 365) * 2 * Math.PI)
  const clear = 0.35 + 0.65 * noise(day)
  const len = 8 + 6 * season
  const rise = 12.5 - len / 2
  const sunUp = (h + 0.5 - rise) / len
  const solar = sunUp > 0 && sunUp < 1 ? Math.sin(sunUp * Math.PI) * 3.4 * season * clear * (0.85 + 0.3 * noise(t / 3.6e6)) : 0
  const cold = 1 - season
  const heat = 0.15 + cold * (h < 7 || h > 21 ? 1.1 : 0.6) * (0.8 + 0.4 * noise(t / 3.6e6 + 1))
  const car = noise(day + 7) > 0.62 && (h >= 22 || h < 2) ? 2.6 + 0.6 * noise(t / 3.6e6 + 2) : 0
  const dish = noise(day + 3) > 0.35 && h === 20 ? 1.05 : noise(day + 3) > 0.35 && h === 21 ? 0.25 : 0
  const base = 0.22 + (h >= 6 && h <= 8 ? 0.45 : 0) + (h >= 17 && h <= 22 ? 0.65 : 0) + 0.1 * noise(t / 3.6e6 + 3)
  const use = base + heat + car + dish
  const gas = 0.04 + (h === 7 ? 0.35 : 0) + (h === 18 || h === 19 ? 0.25 : 0) + cold * 0.15
  const water = (h >= 23 || h < 6 ? 2 : 8) + (h === 7 ? 110 : 0) + (h === 19 ? 70 : 0) + (h === 20 && dish ? 12 : 0) + 6 * noise(t / 3.6e6 + 4)
  const r = (v: number) => Math.round(v * 1000) / 1000
  const out = {
    'sensor.grid_energy_in': r(Math.max(0, use - solar)),
    'sensor.grid_energy_out': r(Math.max(0, solar - use)),
    'sensor.solar_energy': r(solar),
    'sensor.heat_pump_energy': r(heat),
    'sensor.car_charger_energy': r(car),
    'sensor.dishwasher_energy': r(dish),
    'sensor.gas_meter': r(gas),
    'sensor.water_meter': r(water),
  }
  cache.set(t, out)
  return out
}

function unitClass(u: unknown): string | null {
  if (typeof u !== 'string') return null
  if (['Wh', 'kWh', 'MWh'].includes(u)) return 'energy'
  if (['W', 'kW'].includes(u)) return 'power'
  if (['°C', '°F'].includes(u)) return 'temperature'
  if (['m³', 'L', 'gal', 'ft³'].includes(u)) return 'volume'
  return null
}

export class EnergyError extends Error {
  constructor(public code: string, message: string) {
    super(message)
  }
}

/** `recorder/*` statistics and `energy/*` settings for the demo house. */
export class EnergyMock {
  prefs: EnergyPrefs | null = structuredClone(DEMO_ENERGY_PREFS)

  constructor(private entities: () => MeterEntity[]) {}

  private meta(): StatMeta[] {
    return this.entities()
      .filter((e) => ['measurement', 'total', 'total_increasing'].includes(String(e.attributes.state_class)))
      .map((e) => {
        const unit = (e.attributes.unit_of_measurement as string | undefined) ?? null
        const sum = e.attributes.state_class !== 'measurement'
        return { statistic_id: e.entity_id, statistics_unit_of_measurement: unit, display_unit_of_measurement: unit, unit_class: unitClass(unit), has_mean: !sum, has_sum: sum, name: null }
      })
      .sort((a, b) => a.statistic_id.localeCompare(b.statistic_id))
  }

  handle(msg: Record<string, unknown>): unknown {
    switch (msg.type) {
      case 'recorder/list_statistic_ids': {
        const t = msg.statistic_type
        return this.meta().filter((m) => (t === 'sum' ? m.has_sum : t === 'mean' ? m.has_mean : true))
      }
      case 'recorder/get_statistics_metadata': {
        const ids = msg.statistic_ids as string[] | undefined
        return this.meta().filter((m) => !ids || ids.includes(m.statistic_id))
      }
      case 'recorder/statistics_during_period':
        return this.during(msg)
      case 'energy/get_prefs':
        if (!this.prefs) throw new EnergyError('not_found', 'No prefs')
        return this.prefs
      case 'energy/save_prefs': {
        const next = structuredClone(this.prefs ?? { energy_sources: [], device_consumption: [] })
        if (Array.isArray(msg.energy_sources)) next.energy_sources = structuredClone(msg.energy_sources) as EnergyPrefs['energy_sources']
        if (Array.isArray(msg.device_consumption)) next.device_consumption = structuredClone(msg.device_consumption) as EnergyPrefs['device_consumption']
        this.prefs = next
        return next
      }
      case 'energy/info':
        return { cost_sensors: {}, solar_forecast_domains: [] }
      case 'energy/validate': {
        const known = new Set(this.entities().map((e) => e.entity_id))
        const check = (ids: (string | undefined)[]) => {
          const missing = ids.filter((id): id is string => !!id && !known.has(id))
          return missing.length ? [{ type: 'entity_not_defined', affected_entities: missing.map((id) => [id, null]), translation_placeholders: null }] : []
        }
        const p = this.prefs ?? { energy_sources: [], device_consumption: [] }
        return {
          energy_sources: p.energy_sources.map((s) =>
            check([s.stat_energy_from, s.stat_energy_to, ...(s.flow_from ?? []).map((f) => f.stat_energy_from), ...(s.flow_to ?? []).map((f) => f.stat_energy_to)]),
          ),
          device_consumption: p.device_consumption.map((d) => check([d.stat_consumption])),
        }
      }
    }
    throw new EnergyError('unknown_command', `Unknown command ${String(msg.type)}`)
  }

  /** Rows of the made-up meters, and hourly means of the measuring sensors (others have none), ending now. */
  private during(msg: Record<string, unknown>): Record<string, unknown[]> {
    const start = Date.parse(String(msg.start_time))
    if (!Number.isFinite(start)) throw new EnergyError('invalid_format', 'start_time isn\'t a time')
    const now = Date.now()
    const end = Math.min(msg.end_time ? Date.parse(String(msg.end_time)) : now, now, start + 400 * 86_400_000)
    const period = String(msg.period ?? 'hour')
    const ids = (msg.statistic_ids as string[] | undefined) ?? []
    const out: Record<string, unknown[]> = {}
    const first = Math.ceil(start / 3.6e6) * 3.6e6
    for (const id of ids) {
      if (!(id in hourOf(first))) {
        const e = this.entities().find((x) => x.entity_id === id)
        const rows = e ? demoMeans(e, start, end) : []
        if (rows.length) out[id] = rows
        continue
      }
      const rows: { start: number; end: number; change: number }[] = []
      for (let t = first; t < end; t += 3.6e6) {
        const v = hourOf(t)[id] ?? 0
        if (period === '5minute') {
          for (let i = 0; i < 12 && t + i * 300_000 < end; i++) rows.push({ start: t + i * 300_000, end: t + (i + 1) * 300_000, change: v / 12 })
        } else if (period === 'hour') {
          rows.push({ start: t, end: t + 3.6e6, change: v })
        } else {
          const kind = (period === 'month' ? 'month' : period === 'week' ? 'week' : 'day') as PeriodKind
          const s = periodStart(kind, new Date(t)).getTime()
          const last = rows[rows.length - 1]
          if (last && last.start === s) last.change += v
          else rows.push({ start: s, end: shift(kind, new Date(s), 1).getTime(), change: v })
        }
      }
      let sum = 0
      if (rows.length) {
        out[id] = rows.map((r) => {
          sum += r.change
          return { start: r.start, end: r.end, change: Math.round(r.change * 1000) / 1000, sum: Math.round(sum * 1000) / 1000, state: null }
        })
      }
    }
    return out
  }
}
