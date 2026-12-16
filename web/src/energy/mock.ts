// The demo house's energy: made-up but plausible meter readings, hour by hour (the sun by day,
// more on cloudless days; a heat pump that works harder at night; a car charged some nights; the
// dishwasher after dinner), served as long-term statistics and Home Assistant's energy settings.
import type { CostResult, EnergyPrefs, RateNow, RatePeriod, Rates, StatMeta } from './model'
import { DAY_KEYS, periodStart, shift, type PeriodKind } from './model'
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
  // Cheaper at night, dearer on weekday evenings; 0.18 the rest of the time.
  rate_plans: {
    import: [
      { name: 'Night', days: [...DAY_KEYS], start: '23:00', end: '07:00', price: 0.12, months: [], from_kwh: null },
      { name: 'Peak', days: ['mon', 'tue', 'wed', 'thu', 'fri'], start: '16:00', end: '20:00', price: 0.32, months: [], from_kwh: null },
    ],
    export: [],
  },
  solar_forecast_entities: ['sensor.solar_forecast_energy_today'],
}

/** The demo's solar forecast sensor, as the Forecast.Solar plugin makes it: today and tomorrow, hour by hour. */
export function demoForecast(now = Date.now()): MeterEntity {
  const day = periodStart('day', new Date(now)).getTime()
  const forecast: { datetime: string; energy: number }[] = []
  for (let t = day; t < shift('day', new Date(day), 2).getTime(); t += 3.6e6) {
    const kwh = (hourOf(t)['sensor.solar_energy'] ?? 0) * (0.85 + 0.3 * noise(t / 3.6e6 + 9))
    if (kwh > 0) forecast.push({ datetime: new Date(t).toISOString(), energy: Math.round(kwh * 1000) / 1000 })
  }
  const today = forecast.filter((f) => Date.parse(f.datetime) < shift('day', new Date(day), 1).getTime()).reduce((n, f) => n + f.energy, 0)
  return {
    entity_id: 'sensor.solar_forecast_energy_today',
    state: today.toFixed(2),
    attributes: { friendly_name: 'Solar forecast today', device_class: 'energy', unit_of_measurement: 'kWh', icon: 'mdi:solar-power', forecast, attribution: 'Forecast.Solar' },
  }
}

// ---- rate plans, as the server reads them (src/energy/rates.rs), less tiers ----

const minutes = (s: string) => Number(s.slice(0, 2)) * 60 + Number(s.slice(3, 5))
const dayKey = (d: Date) => DAY_KEYS[(d.getDay() + 6) % 7]!

function covers(p: RatePeriod, t: Date): boolean {
  const start = minutes(p.start)
  const len = (minutes(p.end) - start + 1440) % 1440 || 1440
  const m = t.getHours() * 60 + t.getMinutes()
  const on = (d: Date) => p.days.includes(dayKey(d)) && (!p.months.length || p.months.includes(d.getMonth() + 1))
  if (m >= start && m - start < len && on(t)) return true
  return start + len > 1440 && m + 1440 - start < len && on(new Date(t.getFullYear(), t.getMonth(), t.getDate() - 1))
}

/** The narrowest period in force at `t` (tiers left out). */
export function periodAt(plan: RatePeriod[], t: Date): RatePeriod | null {
  const breadth = (p: RatePeriod) => ((minutes(p.end) - minutes(p.start) + 1440) % 1440 || 1440) * p.days.length * (p.months.length || 12)
  let best: RatePeriod | null = null
  for (const p of plan) if (!p.from_kwh && covers(p, t) && (!best || breadth(p) < breadth(best))) best = p
  return best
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
        if (msg.rate_plans && typeof msg.rate_plans === 'object') {
          const r = msg.rate_plans as Partial<NonNullable<EnergyPrefs['rate_plans']>>
          next.rate_plans = { import: structuredClone(r.import ?? []), export: structuredClone(r.export ?? []) }
        }
        if (Array.isArray(msg.solar_forecast_entities)) next.solar_forecast_entities = [...(msg.solar_forecast_entities as string[])]
        next.rate_plans ??= { import: [], export: [] }
        next.solar_forecast_entities ??= []
        this.prefs = next
        return next
      }
      case 'runewatt/energy/rates':
        return this.rates(Date.now())
      case 'runewatt/energy/cost':
        return this.cost(msg.bounds)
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

  private flows() {
    const p = this.prefs
    const grid = p?.energy_sources.find((s) => s.type === 'grid')
    return { p, from: grid?.flow_from?.[0], to: grid?.flow_to?.[0] }
  }

  /** The price of energy bought (import) or sold (export) at `t`, and its period. */
  private priceAt(dir: 'import' | 'export', t: Date): { price: number | null; period: RatePeriod | null } {
    const { p, from, to } = this.flows()
    const flow = dir === 'import' ? from : to
    const plan = p?.rate_plans?.[dir] ?? []
    const fixed = flow?.number_energy_price ?? null
    if (flow?.entity_energy_price) {
      const v = Number(this.entities().find((e) => e.entity_id === flow.entity_energy_price)?.state)
      return { price: Number.isFinite(v) ? v : fixed, period: null }
    }
    const period = plan.length ? periodAt(plan, t) : null
    return { price: period?.price ?? fixed, period }
  }

  rates(now: number): Rates {
    const { p, from, to } = this.flows()
    const one = (dir: 'import' | 'export'): RateNow => {
      const flow = dir === 'import' ? from : to
      const plan = p?.rate_plans?.[dir] ?? []
      const here = this.priceAt(dir, new Date(now))
      const source = flow?.entity_energy_price ? 'entity' : plan.length ? 'plan' : flow?.number_energy_price != null ? 'fixed' : null
      let next: RateNow['next'] = null
      if (source === 'plan') {
        // Quarter hours ahead, for a week and a day.
        for (let t = Math.floor(now / 900_000 + 1) * 900_000; t < now + 8 * 86_400_000; t += 900_000) {
          const there = this.priceAt(dir, new Date(t))
          if (there.price !== here.price || there.period?.name !== here.period?.name) {
            next = { at: new Date(t).toISOString(), price: there.price, period: there.period?.name || null }
            break
          }
        }
      }
      return { source, entity_id: flow?.entity_energy_price ?? null, price: here.price, period: here.period?.name || null, next }
    }
    return { import: one('import'), export: one('export'), currency: 'EUR' }
  }

  cost(bounds: unknown): CostResult {
    const b = Array.isArray(bounds) ? (bounds as number[]) : []
    if (b.length < 2) throw new EnergyError('invalid_format', 'bounds must hold 2 or more times')
    const { p } = this.flows()
    const slots: (number | null)[] = b.slice(1).map(() => null)
    const parts = { import: null as number | null, export: null as number | null, gas: null as number | null, water: null as number | null }
    const now = Date.now()
    const add = (i: number, part: keyof typeof parts, c: number, sign: number) => {
      parts[part] = (parts[part] ?? 0) + c
      slots[i] = (slots[i] ?? 0) + sign * c
    }
    for (let t = Math.ceil(b[0]! / 3.6e6) * 3.6e6; t < Math.min(b[b.length - 1]!, now); t += 3.6e6) {
      const i = b.findIndex((x, k) => k + 1 < b.length && t >= x && t < b[k + 1]!)
      if (i < 0) continue
      const used = hourOf(t)
      const mean = (dir: 'import' | 'export') => {
        const q = [0, 1, 2, 3].map((k) => this.priceAt(dir, new Date(t + k * 900_000)).price).filter((x): x is number => x != null)
        return q.length ? q.reduce((n, x) => n + x, 0) / q.length : null
      }
      for (const s of p?.energy_sources ?? []) {
        if (s.type === 'grid') {
          const pin = mean('import')
          const pout = mean('export')
          for (const f of s.flow_from ?? []) if (pin != null) add(i, 'import', (used[f.stat_energy_from ?? ''] ?? 0) * pin, 1)
          for (const f of s.flow_to ?? []) if (pout != null) add(i, 'export', (used[f.stat_energy_to ?? ''] ?? 0) * pout, -1)
        } else if ((s.type === 'gas' || s.type === 'water') && s.number_energy_price != null) {
          add(i, s.type, (used[s.stat_energy_from ?? ''] ?? 0) * s.number_energy_price, 1)
        }
      }
    }
    const priced = slots.filter((x): x is number => x != null)
    return { slots, total: priced.length ? priced.reduce((n, x) => n + x, 0) : null, parts, unpriced_hours: 0, currency: 'EUR' }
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
