// The power flow card's figures: which sensors read the sun, the grid, a battery and the home,
// their readings in watts, and which way power runs along each line. The card's options name the
// sensors; with none named it finds them by their power device class and names, so a home with
// solar shows its flow without setting anything up. Signs follow Home Assistant's energy
// settings: the grid is positive while importing, a battery while discharging (a card can turn
// either around for a meter that counts the other way).
import type { HassEntity } from '@/ha/types'
import { domainOf } from '@/utils/entity'
import type { FlowPart } from './house'

export const FLOW_OPTIONS = ['solar', 'grid', 'battery', 'battery_level', 'home', 'invert_grid', 'invert_battery', 'asset', 'spots'] as const
/** Places on the card's own picture: where each reading sits, and the hub every line runs to. */
export const SPOT_KEYS = ['solar', 'grid', 'battery', 'home', 'hub'] as const
export type SpotKey = (typeof SPOT_KEYS)[number]
export type Spots = Partial<Record<SpotKey, [number, number]>>
/** Where the readings start on a picture before they're moved: around the edges, the hub in the middle. */
export const DEFAULT_SPOTS: Record<SpotKey, [number, number]> = {
  solar: [0.3, 0.18],
  grid: [0.84, 0.22],
  battery: [0.78, 0.8],
  home: [0.2, 0.74],
  hub: [0.52, 0.56],
}
/** A place on the picture, the card's own or the default. */
export const spotOf = (spots: Spots | undefined, k: SpotKey): [number, number] => spots?.[k] ?? DEFAULT_SPOTS[k]
/** Below this many watts a line is idle. */
export const IDLE_W = 10

export interface FlowSensors {
  solar?: string
  grid?: string
  battery?: string
  battery_level?: string
  home?: string
}

const text = (e: HassEntity) => `${e.entity_id} ${e.attributes.friendly_name ?? ''}`.toLowerCase()
const isPower = (e: HassEntity) => domainOf(e.entity_id) === 'sensor' && (e.attributes.device_class === 'power' || /^(m|k)?w$/i.test(String(e.attributes.unit_of_measurement ?? '')))

/** Sensors for each part: the card's own, else the best guess from the home's sensors. */
export function findSensors(opts: FlowSensors, all: HassEntity[]): FlowSensors {
  if (opts.solar || opts.grid || opts.battery || opts.home) return opts
  const power = all.filter(isPower)
  const pick = (re: RegExp, not?: RegExp) => power.find((e) => re.test(text(e)) && !(not && not.test(text(e))))?.entity_id
  const out: FlowSensors = {
    solar: pick(/solar|\bpv\b|photovoltaic|panels/, /forecast|today|energy/),
    grid: pick(/grid|net_power|net power|import|mains/, /voltage|frequency|export_only/),
    battery: pick(/battery|powerwall|storage/, /level|charge_percent|soc|state_of_charge/),
    home: pick(/\bhome\b|house|load|consumption/, /forecast|today|battery|solar|grid|charger/),
  }
  const level = all.find((e) => domainOf(e.entity_id) === 'sensor' && e.attributes.device_class === 'battery' && /powerwall|home battery|storage|soc|state of charge|battery_level|battery level/.test(text(e)) && !/phone|watch|tablet|remote|leak|blinds|lock|vacuum|mower|car\b/.test(text(e)))
  if (out.battery && level) out.battery_level = level.entity_id
  return out
}

/** A power sensor's reading in watts, or null when it has none. */
export function watts(e: HassEntity | undefined): number | null {
  if (!e) return null
  const v = Number(e.state)
  if (e.state === '' || !Number.isFinite(v)) return null
  const unit = String(e.attributes.unit_of_measurement ?? 'W')
  const k = /^mw$/i.test(unit) ? 1e6 : /^kw$/i.test(unit) ? 1000 : 1
  return v * k
}

export interface Flow {
  part: FlowPart
  /** Watts along the line; for the grid and battery, signed as they flow into the home. */
  w: number | null
  /** Power runs from the source to the hub (forward) or back out (reverse); idle: barely any. */
  dir: 'in' | 'out' | 'idle'
  /** Seconds for one dash to run its length: faster with more power. */
  speed: number
}

/** Seconds per dash cycle for a power: a kilowatt runs in 2 s, the range kept readable. */
export function speedFor(w: number): number {
  const s = 2 * Math.sqrt(1000 / Math.max(1, Math.abs(w)))
  return Math.round(Math.min(6, Math.max(0.5, s)) * 100) / 100
}

export interface FlowFigures {
  flows: Record<FlowPart, Flow>
  /** The battery's charge, 0 to 100, when known. */
  level: number | null
  /** How much of what the home uses comes from the sun and the battery, 0 to 100. */
  self: number | null
  has: { solar: boolean; grid: boolean; battery: boolean }
}

/** Everything the card draws, from the sensors' states. */
export function flowFigures(s: FlowSensors, entities: Record<string, HassEntity | undefined>, invert: { grid?: boolean; battery?: boolean } = {}): FlowFigures {
  const read = (id?: string) => (id ? watts(entities[id]) : null)
  const solar = read(s.solar)
  const gridRaw = read(s.grid)
  const battRaw = read(s.battery)
  const grid = gridRaw === null ? null : invert.grid ? -gridRaw : gridRaw
  const batt = battRaw === null ? null : invert.battery ? -battRaw : battRaw
  let home = read(s.home)
  if (home === null && (solar !== null || grid !== null || batt !== null)) home = Math.max(0, (solar ?? 0) + (grid ?? 0) + (batt ?? 0))
  const flow = (part: FlowPart, w: number | null): Flow => {
    if (w === null || Math.abs(w) < IDLE_W) return { part, w, dir: 'idle', speed: 0 }
    // The solar line only ever runs in; the home line runs out of the hub into the house.
    return { part, w, dir: part === 'home' ? 'in' : w > 0 ? 'in' : 'out', speed: speedFor(w) }
  }
  const lvl = s.battery_level ? Number(entities[s.battery_level]?.state) : NaN
  const self = home && home > IDLE_W && grid !== null ? Math.round(Math.min(100, Math.max(0, ((home - Math.max(0, grid)) / home) * 100))) : null
  return {
    flows: { solar: flow('solar', solar === null ? null : Math.max(0, solar)), grid: flow('grid', grid), battery: flow('battery', batt), home: flow('home', home) },
    level: Number.isFinite(lvl) ? Math.round(lvl) : null,
    self,
    has: { solar: !!s.solar, grid: !!s.grid, battery: !!s.battery },
  }
}

/** A power for a label: "640 W", "3.1 kW", "12 kW". */
export function formatPower(w: number, lang?: string): string {
  const a = Math.abs(w)
  if (a < 1000) return `${new Intl.NumberFormat(lang, { maximumFractionDigits: 0 }).format(a)} W`
  return `${new Intl.NumberFormat(lang, { maximumFractionDigits: a < 10000 ? 1 : 0 }).format(a / 1000)} kW`
}
