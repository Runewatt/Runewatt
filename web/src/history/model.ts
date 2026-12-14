// The History page's pieces that don't need a page (docs/ui.md, "History"): what the address says, which
// entities a pick covers, which draw as lines, and how raw history and long-term statistics become what's drawn.
import type { HassEntity } from '@/ha/types'
import { isActive, UNAVAILABLE } from '@/utils/entity'

export type Point = { t: number; v: number }
export type StatePoint = { t: number; v: string }
/** A low and high (from long-term statistics) at a moment. */
export type Band = { t: number; lo: number; hi: number }
export interface Range {
  start: number
  end: number
}

const HOUR = 3_600_000
const DAY = 24 * HOUR
/** The longest window shown: a year and a day. */
export const MAX_SPAN = 366 * DAY
/** The shortest a zoom goes. */
export const MIN_SPAN = 60_000
/** Entities shown at once, at most. */
export const MAX_ENTITIES = 300

export const PRESETS = ['1h', 'today', 'yesterday', '24h', '7d', '30d'] as const
export type Preset = (typeof PRESETS)[number] | 'custom'

export interface Selection {
  entities: string[]
  areas: string[]
  devices: string[]
}
export interface HistoryState extends Selection {
  preset: Preset
  /** For `custom`: the window, in ms. */
  start?: number
  end?: number
}

/** The window a preset covers, ending now (yesterday ends at midnight). */
export function presetRange(p: Exclude<Preset, 'custom'>, now = Date.now()): Range {
  const midnight = new Date(now)
  midnight.setHours(0, 0, 0, 0)
  switch (p) {
    case '1h':
      return { start: now - HOUR, end: now }
    case 'today':
      return { start: midnight.getTime(), end: now }
    case 'yesterday': {
      const y = new Date(midnight)
      y.setDate(y.getDate() - 1)
      return { start: y.getTime(), end: midnight.getTime() }
    }
    case '24h':
      return { start: now - DAY, end: now }
    case '7d':
      return { start: now - 7 * DAY, end: now }
    case '30d':
      return { start: now - 30 * DAY, end: now }
  }
}

/** The window shown: the preset's, or the custom one, put in order and kept within [MIN_SPAN, MAX_SPAN]. */
export function rangeOf(s: Pick<HistoryState, 'preset' | 'start' | 'end'>, now = Date.now()): Range {
  if (s.preset !== 'custom' || s.start === undefined) return presetRange(s.preset === 'custom' ? '24h' : s.preset, now)
  let start = s.start
  let end = s.end ?? now
  if (end < start) [start, end] = [end, start]
  if (end - start < MIN_SPAN) end = start + MIN_SPAN
  if (end - start > MAX_SPAN) start = end - MAX_SPAN
  return { start, end }
}

/** Whether a window reaches the present, so live changes belong in it. */
export const isLive = (r: Range, now = Date.now()) => r.end >= now - 60_000

const list = (v: unknown): string[] => {
  const raw = Array.isArray(v) ? v.join(',') : typeof v === 'string' ? v : ''
  return [...new Set(raw.split(',').map((x) => x.trim()).filter(Boolean))]
}
const time = (v: unknown): number | undefined => {
  if (typeof v !== 'string' || !v) return undefined
  const t = Date.parse(v)
  return Number.isFinite(t) ? t : undefined
}

/** The page's state from its address: `?entity=a,b&area=x&device=y&range=7d`, or `&start=…&end=…` (ISO) for a custom window. */
export function parseQuery(q: Record<string, unknown>): HistoryState {
  const start = time(q.start)
  const end = time(q.end)
  const named = typeof q.range === 'string' && (PRESETS as readonly string[]).includes(q.range) ? (q.range as Preset) : null
  const preset: Preset = start !== undefined ? 'custom' : (named ?? '24h')
  return { entities: list(q.entity), areas: list(q.area), devices: list(q.device), preset, ...(preset === 'custom' ? { start, end } : {}) }
}

/** The address for a state, the other way round. Empty parts are left out. */
export function toQuery(s: HistoryState): Record<string, string> {
  const q: Record<string, string> = {}
  if (s.entities.length) q.entity = s.entities.join(',')
  if (s.areas.length) q.area = s.areas.join(',')
  if (s.devices.length) q.device = s.devices.join(',')
  if (s.preset === 'custom' && s.start !== undefined) {
    q.start = new Date(s.start).toISOString()
    if (s.end !== undefined) q.end = new Date(s.end).toISOString()
  } else if (s.preset !== '24h') q.range = s.preset
  return q
}

/** What the page knows about where entities are. */
export interface Lookup {
  /** The entities in an area, in their order. */
  inArea: (areaId: string) => string[]
  /** The entities of a device, in their order. */
  ofDevice: (deviceId: string) => string[]
}

/** The entities a selection covers: those picked, then each area's and device's, once each, at most MAX_ENTITIES. */
export function resolve(sel: Selection, lookup: Lookup): string[] {
  const out = new Set<string>(sel.entities)
  for (const a of sel.areas) for (const id of lookup.inArea(a)) out.add(id)
  for (const d of sel.devices) for (const id of lookup.ofDevice(d)) out.add(id)
  return [...out].slice(0, MAX_ENTITIES)
}

/** A sensor with a unit or a state class draws as a line; anything else as a timeline of its states. */
export function isNumeric(e: HassEntity | undefined, points: StatePoint[] = []): boolean {
  if (e) {
    const a = e.attributes
    return (typeof a.unit_of_measurement === 'string' && a.unit_of_measurement !== '') || typeof a.state_class === 'string'
  }
  // Gone from the home: numeric when every reading it left was a number.
  const real = points.filter((p) => p.v !== 'unavailable' && p.v !== 'unknown')
  return real.length > 0 && real.every((p) => p.v.trim() !== '' && Number.isFinite(Number(p.v)))
}

/** Entities grouped by unit, in the order they come. */
export function byUnit(ids: string[], unitOf: (id: string) => string): { unit: string; ids: string[] }[] {
  const groups = new Map<string, string[]>()
  for (const id of ids) {
    const u = unitOf(id)
    if (!groups.has(u)) groups.set(u, [])
    groups.get(u)!.push(id)
  }
  return [...groups].map(([unit, ids]) => ({ unit, ids }))
}

/** A state held from `from` to `to`. */
export interface Segment {
  v: string
  from: number
  to: number
}

/** States over a window, each held until the next; the same state twice in a row is one segment. The last runs to `until`. */
export function segments(points: StatePoint[], r: Range, until = r.end): Segment[] {
  const out: Segment[] = []
  const stop = Math.min(r.end, until)
  for (let i = 0; i < points.length; i++) {
    const p = points[i]!
    const next = points[i + 1]?.t ?? stop
    const from = Math.max(r.start, p.t)
    const to = Math.min(stop, next)
    if (to <= from && !(i === points.length - 1 && from === stop)) continue
    const last = out[out.length - 1]
    if (last && last.v === p.v && last.to >= from) last.to = Math.max(last.to, to)
    else if (to > from) out.push({ v: p.v, from, to })
  }
  return out
}

/** Numbers from states; states that aren't (unavailable) break the line. */
export function numbers(points: StatePoint[]): Point[] {
  return points.map((p) => ({ t: p.t, v: p.v.trim() === '' ? NaN : Number(p.v) }))
}

/**
 * Fewer points for a line `buckets` wide: in each slice of the window, its first, lowest, highest
 * and last reading, in time order, so peaks survive. Gaps (NaN) are kept.
 */
export function downsample(points: Point[], r: Range, buckets: number): Point[] {
  if (points.length <= buckets * 4) return points
  const span = Math.max(1, r.end - r.start)
  const out: Point[] = []
  let b = -1
  let group: Point[] = []
  const flush = () => {
    if (!group.length) return
    const real = group.filter((p) => Number.isFinite(p.v))
    if (real.length !== group.length) {
      // A gap inside: keep the slice's ends and the gap itself.
      const gap = group.find((p) => !Number.isFinite(p.v))!
      for (const p of [group[0]!, gap, group[group.length - 1]!]) if (out[out.length - 1] !== p) out.push(p)
    } else {
      let lo = real[0]!
      let hi = real[0]!
      for (const p of real) {
        if (p.v < lo.v) lo = p
        if (p.v > hi.v) hi = p
      }
      const keep = [...new Set([real[0]!, lo, hi, real[real.length - 1]!])].sort((a, c) => a.t - c.t)
      out.push(...keep)
    }
    group = []
  }
  for (const p of points) {
    const at = Math.min(buckets - 1, Math.max(0, Math.floor(((p.t - r.start) / span) * buckets)))
    if (at !== b) {
      flush()
      b = at
    }
    group.push(p)
  }
  flush()
  return out
}

/** One row of `recorder/statistics_during_period` asked for mean, min and max. */
export interface StatRow {
  start: number
  end: number
  mean?: number | null
  min?: number | null
  max?: number | null
}

/** A line to draw: readings, and where they came from statistics, the low and high around them. */
export interface NumericSeries {
  points: Point[]
  band: Band[]
  /** Up to when the line comes from long-term statistics (null: all raw). */
  statsUntil: number | null
}

/** Whether raw history reaches back to the window's start (it begins with the state held then). */
export function reachesStart(points: StatePoint[], r: Range): boolean {
  return points.length > 0 && points[0]!.t <= r.start + 1000
}

/** Where raw history starts in the window: its first reading, or the end when there's none. */
export const rawStart = (points: StatePoint[], r: Range) => (points.length ? Math.max(r.start, points[0]!.t) : r.end)

/** Raw readings, with hourly statistics standing in for the part of the window raw history doesn't reach. */
export function withStats(raw: StatePoint[], rows: StatRow[], r: Range): NumericSeries {
  const nums = numbers(raw)
  if (reachesStart(raw, r) || !rows.length) return { points: nums, band: [], statsUntil: null }
  const until = rawStart(raw, r)
  const points: Point[] = []
  const band: Band[] = []
  for (const row of rows) {
    if (row.start >= until) break
    const t = Math.max(r.start, (row.start + Math.min(row.end, until)) / 2)
    const mean = row.mean ?? null
    if (mean === null) {
      points.push({ t, v: NaN })
      continue
    }
    points.push({ t, v: mean })
    band.push({ t, lo: row.min ?? mean, hi: row.max ?? mean })
  }
  if (!points.length) return { points: nums, band: [], statsUntil: null }
  return { points: [...points, ...nums], band, statsUntil: until }
}

/** Evenly spaced round numbers covering [lo, hi], about `count` of them. */
export function niceTicks(lo: number, hi: number, count = 4): number[] {
  if (!Number.isFinite(lo) || !Number.isFinite(hi)) return []
  if (hi === lo) return [lo]
  const raw = (hi - lo) / Math.max(1, count)
  const mag = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? 10 * mag
  const out: number[] = []
  for (let v = Math.ceil(lo / step) * step; v <= hi + step * 1e-9; v += step) out.push(Number(v.toFixed(10)))
  return out
}

const STEPS = [60_000, 5 * 60_000, 15 * 60_000, 30 * 60_000, HOUR, 2 * HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR, DAY, 2 * DAY, 7 * DAY, 14 * DAY, 30 * DAY, 91 * DAY]

/** Times for the axis, on round local hours or days, about one per `every` px of `width`. */
export function timeTicks(r: Range, width: number, every = 90): number[] {
  const span = r.end - r.start
  const want = Math.max(2, Math.floor(width / every))
  const step = STEPS.find((s) => span / s <= want) ?? STEPS[STEPS.length - 1]!
  const out: number[] = []
  const first = new Date(r.start)
  if (step >= DAY) first.setHours(0, 0, 0, 0)
  else first.setMinutes(0, 0, 0)
  let t = first.getTime()
  if (step < HOUR) t = Math.ceil(r.start / step) * step
  const days = Math.round(step / DAY)
  while (t <= r.end && out.length < 200) {
    if (t >= r.start) out.push(t)
    if (step >= DAY) {
      const d = new Date(t)
      d.setDate(d.getDate() + days)
      t = d.getTime()
    } else t += step
  }
  return out
}

/** The reading in effect at `t`: the last one at or before it. */
export function valueAt(points: Point[], t: number): number | undefined {
  let lo = 0
  let hi = points.length - 1
  let found = -1
  while (lo <= hi) {
    const mid = (lo + hi) >> 1
    if (points[mid]!.t <= t) {
      found = mid
      lo = mid + 1
    } else hi = mid - 1
  }
  const v = found >= 0 ? points[found]!.v : undefined
  return v !== undefined && Number.isFinite(v) ? v : undefined
}

/** A window zoomed out three times around its middle, not past now. */
export function zoomOut(r: Range, now = Date.now()): Range {
  const span = Math.min(MAX_SPAN, (r.end - r.start) * 3)
  let end = Math.min(now, (r.start + r.end) / 2 + span / 2)
  const start = end - span
  if (end < r.end) end = Math.min(now, r.end)
  return { start, end }
}

/** A time for a `datetime-local` field, in local time. */
export function localInput(t: number): string {
  const d = new Date(t)
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`
}

/** A `datetime-local` field's value as a time (undefined when empty or not a time). */
export function fromLocalInput(s: string): number | undefined {
  if (!s) return undefined
  const t = new Date(s).getTime()
  return Number.isFinite(t) ? t : undefined
}

/** The window moved by its own length (`dir` -1 earlier, 1 later), not past now. */
export function step(r: Range, dir: -1 | 1, now = Date.now()): Range {
  const span = r.end - r.start
  const end = Math.min(now, r.end + dir * span)
  return { start: end - span, end }
}

/** Colors for lines, in order. */
export const COLORS = ['var(--accent)', 'var(--state-heat)', 'var(--state-cool)', 'var(--on)', 'var(--state-motion)', 'var(--warn)']
const OTHER = ['var(--accent)', 'var(--state-cool)', 'var(--state-motion)', 'var(--state-heat)', 'var(--warn)']
const RESTING = new Set(['off', 'closed', 'locked', 'idle', 'standby', 'paused', 'docked', 'not_home', 'disarmed', 'false'])

/** How a state shows in a timeline: on, resting (off, closed), missing (unavailable), or one of several colors. */
export function stateTone(e: HassEntity | undefined, v: string): { tone: 'on' | 'rest' | 'gap' | 'other'; color?: string } {
  if (UNAVAILABLE.has(v)) return { tone: 'gap' }
  if (e && isActive({ ...e, state: v })) return { tone: 'on' }
  if (RESTING.has(v)) return { tone: 'rest' }
  if (v === 'on' || v === 'open' || v === 'unlocked' || v === 'playing' || v === 'home') return { tone: 'on' }
  let h = 0
  for (const c of v) h = (h * 31 + c.charCodeAt(0)) >>> 0
  return { tone: 'other', color: OTHER[h % OTHER.length] }
}
