// The energy dashboard's figures (docs/energy.md): Home Assistant's energy settings
// (`energy/get_prefs`) and the meters' long-term statistics (`recorder/statistics_during_period`),
// turned into what came from the grid, the sun and a battery, what went back, and what the home
// and each device used, for one day, week, month or year in this browser's time zone.

import { locale } from '@/i18n'

export type PeriodKind = 'day' | 'week' | 'month' | 'year'
export const PERIOD_KINDS: PeriodKind[] = ['day', 'week', 'month', 'year']

export interface GridFlow {
  stat_energy_from?: string
  stat_energy_to?: string
  stat_cost?: string | null
  stat_compensation?: string | null
  entity_energy_price?: string | null
  number_energy_price?: number | null
}

export interface EnergySource {
  type: 'grid' | 'solar' | 'battery' | 'gas' | 'water'
  flow_from?: GridFlow[]
  flow_to?: GridFlow[]
  cost_adjustment_day?: number
  stat_energy_from?: string
  stat_energy_to?: string
  stat_cost?: string | null
  entity_energy_price?: string | null
  number_energy_price?: number | null
  config_entry_solar_forecast?: string[] | null
}

export interface DeviceConsumption {
  stat_consumption: string
  name?: string | null
  included_in_stat?: string | null
}

export interface EnergyPrefs {
  energy_sources: EnergySource[]
  device_consumption: DeviceConsumption[]
}

/** `recorder/list_statistic_ids` and `recorder/get_statistics_metadata`. */
export interface StatMeta {
  statistic_id: string
  statistics_unit_of_measurement: string | null
  display_unit_of_measurement?: string | null
  unit_class: string | null
  has_mean: boolean
  has_sum: boolean
  name?: string | null
}

/** One row of `recorder/statistics_during_period` (asked for with `types: ['change']`). */
export interface StatRow {
  start: number
  end: number
  change?: number | null
}

/** One issue of `energy/validate`. */
export interface EnergyIssue {
  type: string
  affected_entities: [string, unknown][]
}

export const ENERGY_UNITS = ['Wh', 'kWh', 'MWh', 'GWh', 'J', 'kJ', 'MJ', 'GJ']
export const VOLUME_UNITS = ['m³', 'ft³', 'L', 'mL', 'gal', 'CCF']

/** An amount of energy in `unit`, in kWh (as is, for a unit that isn't energy). */
export function toKwh(v: number, unit: string | null | undefined): number {
  const k: Record<string, number> = { Wh: 1e-3, kWh: 1, MWh: 1e3, GWh: 1e6, J: 1 / 3.6e6, kJ: 1 / 3600, MJ: 1 / 3.6, GJ: 1e3 / 3.6 }
  return v * (k[unit ?? ''] ?? 1)
}

/** The start of the day, week (from Monday), month or year holding `d`. */
export function periodStart(kind: PeriodKind, d: Date): Date {
  const x = new Date(d.getFullYear(), d.getMonth(), d.getDate())
  if (kind === 'week') x.setDate(x.getDate() - ((x.getDay() + 6) % 7))
  if (kind === 'month') x.setDate(1)
  if (kind === 'year') x.setMonth(0, 1)
  return x
}

/** `start` moved by `n` periods. */
export function shift(kind: PeriodKind, start: Date, n: number): Date {
  const x = new Date(start)
  if (kind === 'day') x.setDate(x.getDate() + n)
  if (kind === 'week') x.setDate(x.getDate() + 7 * n)
  if (kind === 'month') x.setMonth(x.getMonth() + n)
  if (kind === 'year') x.setFullYear(x.getFullYear() + n)
  return x
}

/** The statistics period each bar covers. */
export function statPeriod(kind: PeriodKind): 'hour' | 'day' | 'month' {
  return kind === 'day' ? 'hour' : kind === 'year' ? 'month' : 'day'
}

export interface Slot {
  start: number
  end: number
  label: string
}

/** The bars of a period: hours of a day, days of a week or month, months of a year. */
export function slots(kind: PeriodKind, start: Date): Slot[] {
  const out: Slot[] = []
  const end = shift(kind, start, 1).getTime()
  let t = new Date(start)
  while (t.getTime() < end) {
    const next = new Date(t)
    if (kind === 'day') next.setHours(next.getHours() + 1)
    else if (kind === 'year') next.setMonth(next.getMonth() + 1)
    else next.setDate(next.getDate() + 1)
    const label =
      kind === 'day'
        ? t.toLocaleTimeString(locale.value, { hour: 'numeric' })
        : kind === 'week'
          ? t.toLocaleDateString(locale.value, { weekday: 'short' })
          : kind === 'month'
            ? String(t.getDate())
            : t.toLocaleDateString(locale.value, { month: 'short' })
    out.push({ start: t.getTime(), end: Math.min(next.getTime(), end), label })
    t = next
  }
  return out
}

/** The period's name: "Saturday, November 28", "Nov 23 – Nov 29", "November 2026", "2026". */
export function periodTitle(kind: PeriodKind, start: Date): string {
  if (kind === 'day') return start.toLocaleDateString(locale.value, { weekday: 'long', month: 'long', day: 'numeric' })
  if (kind === 'week') {
    const last = shift('day', shift('week', start, 1), -1)
    const f = (d: Date) => d.toLocaleDateString(locale.value, { month: 'short', day: 'numeric' })
    return `${f(start)} – ${f(last)}`
  }
  if (kind === 'month') return start.toLocaleDateString(locale.value, { month: 'long', year: 'numeric' })
  return String(start.getFullYear())
}

/** Every statistic the settings read. */
export function statIds(p: EnergyPrefs): string[] {
  const ids = new Set<string>()
  for (const s of p.energy_sources) {
    for (const f of s.flow_from ?? []) if (f.stat_energy_from) ids.add(f.stat_energy_from)
    for (const f of s.flow_to ?? []) if (f.stat_energy_to) ids.add(f.stat_energy_to)
    if (s.stat_energy_from) ids.add(s.stat_energy_from)
    if (s.stat_energy_to) ids.add(s.stat_energy_to)
  }
  for (const d of p.device_consumption) ids.add(d.stat_consumption)
  return [...ids]
}

export interface Figures {
  gridIn: number
  gridOut: number
  solar: number
  /** Into the battery, and out of it. */
  batteryIn: number
  batteryOut: number
  gas: number
  water: number
  /** What the home used: from the grid, the sun and the battery, less what went back or into it. */
  home: number
  /** Solar used here rather than sent back or stored. */
  solarUsed: number
  devices: Record<string, number>
}

export interface Bar extends Slot, Figures {}

export interface Summary {
  bars: Bar[]
  total: Figures
  has: { grid: boolean; gridOut: boolean; solar: boolean; battery: boolean; gas: boolean; water: boolean }
  gasUnit: string | null
  waterUnit: string | null
  /** Share of what the home used that didn't come from the grid; null with nothing used. */
  selfSufficiency: number | null
  /** What the grid and gas cost, from fixed prices; null when none is set. */
  cost: number | null
  /** Devices, most used first, and what the home used that no device accounts for. */
  devices: { id: string; name: string | null; kwh: number }[]
  untracked: number
}

const zero = (): Figures => ({ gridIn: 0, gridOut: 0, solar: 0, batteryIn: 0, batteryOut: 0, gas: 0, water: 0, home: 0, solarUsed: 0, devices: {} })

/** The period's figures, bar by bar and in all. */
export function summarize(
  prefs: EnergyPrefs,
  meta: Record<string, StatMeta | undefined>,
  stats: Record<string, StatRow[] | undefined>,
  kind: PeriodKind,
  start: Date,
): Summary {
  const bars: Bar[] = slots(kind, start).map((s) => ({ ...s, ...zero() }))
  const unit = (id: string) => meta[id]?.statistics_unit_of_measurement ?? null
  /** Add each row of `id` to the bar it falls in. */
  const each = (id: string | undefined, add: (b: Bar, v: number) => void) => {
    if (!id) return
    for (const r of stats[id] ?? []) {
      if (r.change == null || !Number.isFinite(r.change)) continue
      const b = bars.find((x) => r.start >= x.start && r.start < x.end)
      if (b) add(b, r.change)
    }
  }
  const kwh = (id: string | undefined, add: (b: Bar, v: number) => void) => each(id, (b, v) => add(b, toKwh(v, unit(id!))))
  let cost = 0
  let priced = false
  const price = (id: string | undefined, p: number | null | undefined, sign: number) => {
    if (!id || p == null) return
    priced = true
    for (const r of stats[id] ?? []) {
      if (r.change != null && Number.isFinite(r.change)) cost += sign * p * (unit(id) && ENERGY_UNITS.includes(unit(id)!) ? toKwh(r.change, unit(id)) : r.change)
    }
  }
  const has = { grid: false, gridOut: false, solar: false, battery: false, gas: false, water: false }
  let gasUnit: string | null = null
  let waterUnit: string | null = null
  for (const s of prefs.energy_sources) {
    if (s.type === 'grid') {
      for (const f of s.flow_from ?? []) {
        has.grid = true
        kwh(f.stat_energy_from, (b, v) => (b.gridIn += v))
        price(f.stat_energy_from, f.number_energy_price, 1)
      }
      for (const f of s.flow_to ?? []) {
        has.gridOut = true
        kwh(f.stat_energy_to, (b, v) => (b.gridOut += v))
        price(f.stat_energy_to, f.number_energy_price, -1)
      }
    } else if (s.type === 'solar') {
      has.solar = true
      kwh(s.stat_energy_from, (b, v) => (b.solar += v))
    } else if (s.type === 'battery') {
      has.battery = true
      kwh(s.stat_energy_from, (b, v) => (b.batteryOut += v))
      kwh(s.stat_energy_to, (b, v) => (b.batteryIn += v))
    } else if (s.type === 'gas') {
      has.gas = true
      const u = unit(s.stat_energy_from ?? '')
      // Gas measured as energy is shown in kWh.
      gasUnit = u && ENERGY_UNITS.includes(u) ? 'kWh' : u
      kwh(s.stat_energy_from, (b, v) => (b.gas += v))
      price(s.stat_energy_from, s.number_energy_price, 1)
    } else if (s.type === 'water') {
      has.water = true
      waterUnit = unit(s.stat_energy_from ?? '')
      each(s.stat_energy_from, (b, v) => (b.water += v))
      price(s.stat_energy_from, s.number_energy_price, 1)
    }
  }
  for (const d of prefs.device_consumption) kwh(d.stat_consumption, (b, v) => (b.devices[d.stat_consumption] = (b.devices[d.stat_consumption] ?? 0) + v))
  const total = zero()
  for (const b of bars) {
    b.home = Math.max(0, b.gridIn + b.solar + b.batteryOut - b.gridOut - b.batteryIn)
    b.solarUsed = Math.max(0, Math.min(b.solar, b.home - b.gridIn - b.batteryOut))
    for (const k of ['gridIn', 'gridOut', 'solar', 'batteryIn', 'batteryOut', 'gas', 'water', 'home', 'solarUsed'] as const) total[k] += b[k]
    for (const [id, v] of Object.entries(b.devices)) total.devices[id] = (total.devices[id] ?? 0) + v
  }
  const devices = prefs.device_consumption
    .map((d) => ({ id: d.stat_consumption, name: d.name ?? null, kwh: total.devices[d.stat_consumption] ?? 0 }))
    .sort((a, b) => b.kwh - a.kwh)
  const counted = devices.reduce((n, d) => n + d.kwh, 0)
  return {
    bars,
    total,
    has,
    gasUnit,
    waterUnit,
    selfSufficiency: total.home > 0 && has.grid ? Math.max(0, Math.min(1, 1 - total.gridIn / total.home)) : null,
    cost: priced ? cost : null,
    devices,
    untracked: has.grid || has.solar || has.battery ? Math.max(0, total.home - counted) : 0,
  }
}

/** An amount for people: 0.42, 4.2, 42, 420. */
export function amount(v: number): string {
  const a = Math.abs(v)
  return v.toLocaleString(locale.value, { maximumFractionDigits: a >= 100 ? 0 : a >= 10 ? 1 : 2 })
}

/** The settings a simple form edits: one meter each, a price, and devices. */
export interface Choice {
  gridIn: string
  gridOut: string
  price: string
  solar: string
  batteryIn: string
  batteryOut: string
  gas: string
  water: string
  devices: string[]
}

export function choiceOf(p: EnergyPrefs | null): Choice {
  const c: Choice = { gridIn: '', gridOut: '', price: '', solar: '', batteryIn: '', batteryOut: '', gas: '', water: '', devices: [] }
  for (const s of p?.energy_sources ?? []) {
    if (s.type === 'grid') {
      c.gridIn ||= s.flow_from?.[0]?.stat_energy_from ?? ''
      const pr = s.flow_from?.[0]?.number_energy_price
      if (pr != null && !c.price) c.price = String(pr)
      c.gridOut ||= s.flow_to?.[0]?.stat_energy_to ?? ''
    }
    if (s.type === 'solar') c.solar ||= s.stat_energy_from ?? ''
    if (s.type === 'battery') {
      c.batteryOut ||= s.stat_energy_from ?? ''
      c.batteryIn ||= s.stat_energy_to ?? ''
    }
    if (s.type === 'gas') c.gas ||= s.stat_energy_from ?? ''
    if (s.type === 'water') c.water ||= s.stat_energy_from ?? ''
  }
  c.devices = (p?.device_consumption ?? []).map((d) => d.stat_consumption)
  return c
}

/**
 * The settings with the form's choices in place of what it edits. Meters the form doesn't show
 * (a second grid meter, a second solar array) and device names are kept.
 */
export function applyChoice(p: EnergyPrefs | null, c: Choice): EnergyPrefs {
  const old = p?.energy_sources ?? []
  const firstOf = (t: EnergySource['type']) => old.find((s) => s.type === t)
  const rest = (t: EnergySource['type']) => old.filter((s) => s.type === t).slice(1)
  const sources: EnergySource[] = []
  const price = c.price.trim() === '' ? null : Number(c.price)
  if (c.gridIn || c.gridOut) {
    const g = firstOf('grid')
    const from = c.gridIn ? [{ ...(g?.flow_from?.[0] ?? {}), stat_energy_from: c.gridIn, number_energy_price: Number.isFinite(price) ? price : null }] : []
    const to = c.gridOut ? [{ ...(g?.flow_to?.[0] ?? {}), stat_energy_to: c.gridOut }] : []
    sources.push({ ...(g ?? {}), type: 'grid', flow_from: [...from, ...(g?.flow_from?.slice(1) ?? [])], flow_to: [...to, ...(g?.flow_to?.slice(1) ?? [])], cost_adjustment_day: g?.cost_adjustment_day ?? 0 })
  }
  sources.push(...rest('grid'))
  if (c.solar) sources.push({ ...(firstOf('solar') ?? {}), type: 'solar', stat_energy_from: c.solar })
  sources.push(...rest('solar'))
  if (c.batteryIn && c.batteryOut) sources.push({ type: 'battery', stat_energy_from: c.batteryOut, stat_energy_to: c.batteryIn })
  sources.push(...rest('battery'))
  if (c.gas) sources.push({ ...(firstOf('gas') ?? {}), type: 'gas', stat_energy_from: c.gas })
  sources.push(...rest('gas'))
  if (c.water) sources.push({ ...(firstOf('water') ?? {}), type: 'water', stat_energy_from: c.water })
  sources.push(...rest('water'))
  const named = new Map((p?.device_consumption ?? []).map((d) => [d.stat_consumption, d]))
  return { energy_sources: sources, device_consumption: c.devices.map((id) => named.get(id) ?? { stat_consumption: id }) }
}
