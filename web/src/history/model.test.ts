import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import {
  byUnit,
  downsample,
  fromLocalInput,
  isNumeric,
  localInput,
  MAX_ENTITIES,
  MAX_SPAN,
  niceTicks,
  parseQuery,
  presetRange,
  rangeOf,
  resolve,
  segments,
  stateTone,
  step,
  timeTicks,
  toQuery,
  valueAt,
  withStats,
  zoomOut,
} from './model'
import { matches, type Target } from './targets'

const H = 3_600_000
const entity = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity

describe('time windows', () => {
  const now = new Date(2026, 11, 14, 15, 30).getTime()
  it('gives each preset its window, today and yesterday from local midnight', () => {
    expect(presetRange('1h', now)).toEqual({ start: now - H, end: now })
    expect(presetRange('7d', now)).toEqual({ start: now - 7 * 24 * H, end: now })
    const midnight = new Date(2026, 11, 14).getTime()
    expect(presetRange('today', now)).toEqual({ start: midnight, end: now })
    expect(presetRange('yesterday', now)).toEqual({ start: new Date(2026, 11, 13).getTime(), end: midnight })
  })
  it('puts a custom window in order and keeps it within a year', () => {
    expect(rangeOf({ preset: 'custom', start: now, end: now - H }, now)).toEqual({ start: now - H, end: now })
    const long = rangeOf({ preset: 'custom', start: now - 2 * MAX_SPAN, end: now }, now)
    expect(long.end - long.start).toBe(MAX_SPAN)
    expect(rangeOf({ preset: 'custom', start: now, end: now }, now).end - now).toBe(60_000)
  })
  it('steps a window by its length, never past now, and zooms out around its middle', () => {
    expect(step({ start: now - 2 * H, end: now - H }, -1, now)).toEqual({ start: now - 3 * H, end: now - 2 * H })
    expect(step({ start: now - 2 * H, end: now - H }, 1, now)).toEqual({ start: now - H, end: now })
    expect(step({ start: now - H, end: now }, 1, now)).toEqual({ start: now - H, end: now })
    const out = zoomOut({ start: now - 10 * H, end: now - 9 * H }, now)
    expect(out).toEqual({ start: now - 11 * H, end: now - 8 * H })
    expect(zoomOut({ start: now - H, end: now }, now).end).toBe(now)
  })
  it('reads and writes datetime-local fields in local time', () => {
    const t = new Date(2026, 0, 2, 3, 4).getTime()
    expect(localInput(t)).toBe('2026-01-02T03:04')
    expect(fromLocalInput('2026-01-02T03:04')).toBe(t)
    expect(fromLocalInput('')).toBeUndefined()
  })
})

describe('the address', () => {
  it('round-trips what is shown', () => {
    const s = parseQuery({ entity: 'sensor.a,light.b', area: 'kitchen', range: '7d' })
    expect(s).toEqual({ entities: ['sensor.a', 'light.b'], areas: ['kitchen'], devices: [], preset: '7d' })
    expect(toQuery(s)).toEqual({ entity: 'sensor.a,light.b', area: 'kitchen', range: '7d' })
  })
  it('takes a custom window from start and end, and leaves the default out', () => {
    const s = parseQuery({ device: 'd1', start: '2026-12-01T00:00:00.000Z', end: '2026-12-02T00:00:00.000Z' })
    expect(s.preset).toBe('custom')
    expect(s.start).toBe(Date.UTC(2026, 11, 1))
    expect(toQuery(s)).toEqual({ device: 'd1', start: '2026-12-01T00:00:00.000Z', end: '2026-12-02T00:00:00.000Z' })
    expect(toQuery(parseQuery({ entity: 'x.y' }))).toEqual({ entity: 'x.y' })
  })
  it('ignores what it does not know, and repeats', () => {
    expect(parseQuery({ range: 'forever', entity: 'a.b,,a.b', start: 'soon' })).toEqual({ entities: ['a.b'], areas: [], devices: [], preset: '24h' })
  })
})

describe('what a selection covers', () => {
  const lookup = { inArea: (a: string) => (a === 'k' ? ['light.k', 'sensor.t'] : []), ofDevice: (d: string) => (d === 'd' ? ['sensor.t', 'switch.d'] : []) }
  it('joins entities, areas and devices once each', () => {
    expect(resolve({ entities: ['light.x', 'light.k'], areas: ['k'], devices: ['d'] }, lookup)).toEqual(['light.x', 'light.k', 'sensor.t', 'switch.d'])
  })
  it('stops at the limit', () => {
    const many = Array.from({ length: MAX_ENTITIES + 5 }, (_, i) => `sensor.s${i}`)
    expect(resolve({ entities: many, areas: [], devices: [] }, lookup)).toHaveLength(MAX_ENTITIES)
  })
  it('draws sensors with a unit or a state class as lines', () => {
    expect(isNumeric(entity('sensor.t', '20', { unit_of_measurement: '°C' }))).toBe(true)
    expect(isNumeric(entity('sensor.c', '3', { state_class: 'total' }))).toBe(true)
    expect(isNumeric(entity('sensor.mode', 'eco'))).toBe(false)
    expect(isNumeric(entity('light.x', 'on'))).toBe(false)
    // Gone from the home: by its readings.
    expect(isNumeric(undefined, [{ t: 0, v: '1.5' }, { t: 1, v: 'unavailable' }])).toBe(true)
    expect(isNumeric(undefined, [{ t: 0, v: 'on' }])).toBe(false)
  })
  it('groups by unit in order', () => {
    const units: Record<string, string> = { a: '°C', b: '%', c: '°C' }
    expect(byUnit(['a', 'b', 'c'], (id) => units[id]!)).toEqual([{ unit: '°C', ids: ['a', 'c'] }, { unit: '%', ids: ['b'] }])
  })
})

describe('timelines', () => {
  const r = { start: 0, end: 100 }
  it('holds each state until the next and joins repeats', () => {
    const pts = [{ t: 0, v: 'off' }, { t: 20, v: 'on' }, { t: 30, v: 'on' }, { t: 50, v: 'off' }]
    expect(segments(pts, r)).toEqual([
      { v: 'off', from: 0, to: 20 },
      { v: 'on', from: 20, to: 50 },
      { v: 'off', from: 50, to: 100 },
    ])
  })
  it('ends at now and clips to the window', () => {
    expect(segments([{ t: -50, v: 'on' }, { t: 40, v: 'off' }], r, 60)).toEqual([
      { v: 'on', from: 0, to: 40 },
      { v: 'off', from: 40, to: 60 },
    ])
  })
  it('colors on, resting and missing states, and others steadily', () => {
    expect(stateTone(entity('light.a', 'off'), 'on').tone).toBe('on')
    expect(stateTone(entity('light.a', 'on'), 'off').tone).toBe('rest')
    expect(stateTone(entity('lock.a', 'locked'), 'unlocked').tone).toBe('on')
    expect(stateTone(undefined, 'unavailable').tone).toBe('gap')
    const a = stateTone(entity('select.mode', 'x'), 'eco')
    expect(a.tone).toBe('other')
    expect(stateTone(entity('select.mode', 'x'), 'eco').color).toBe(a.color)
  })
})

describe('lines', () => {
  it('keeps peaks when thinning', () => {
    const pts = Array.from({ length: 1000 }, (_, i) => ({ t: i, v: i === 503 ? 99 : 1 }))
    const thin = downsample(pts, { start: 0, end: 1000 }, 10)
    expect(thin.length).toBeLessThanOrEqual(40)
    expect(thin.some((p) => p.v === 99)).toBe(true)
    expect(thin[0]).toEqual(pts[0])
    expect(thin[thin.length - 1]).toEqual(pts[999])
    expect(downsample(pts.slice(0, 10), { start: 0, end: 10 }, 10)).toHaveLength(10)
  })
  it('uses statistics only where raw history does not reach', () => {
    const r = { start: 0, end: 10 * H }
    const raw = [{ t: 6 * H, v: '20' }, { t: 8 * H, v: '21' }]
    const rows = Array.from({ length: 10 }, (_, i) => ({ start: i * H, end: (i + 1) * H, mean: 10 + i, min: 9 + i, max: 11 + i }))
    const s = withStats(raw, rows, r)
    expect(s.statsUntil).toBe(6 * H)
    expect(s.points.slice(0, 6).map((p) => p.v)).toEqual([10, 11, 12, 13, 14, 15])
    expect(s.points[0]!.t).toBe(H / 2)
    expect(s.points.slice(6)).toEqual([{ t: 6 * H, v: 20 }, { t: 8 * H, v: 21 }])
    expect(s.band[2]).toEqual({ t: 2.5 * H, lo: 11, hi: 13 })
    // Raw history that starts with the window needs none.
    expect(withStats([{ t: 0, v: '1' }], rows, r)).toEqual({ points: [{ t: 0, v: 1 }], band: [], statsUntil: null })
  })
  it('breaks the line where a state is not a number', () => {
    const s = withStats([{ t: 0, v: '1' }, { t: 1, v: 'unavailable' }], [], { start: 0, end: 2 })
    expect(Number.isNaN(s.points[1]!.v)).toBe(true)
  })
  it('reads the value at a time', () => {
    const pts = [{ t: 0, v: 1 }, { t: 10, v: 2 }, { t: 20, v: NaN }]
    expect(valueAt(pts, 5)).toBe(1)
    expect(valueAt(pts, 10)).toBe(2)
    expect(valueAt(pts, 25)).toBeUndefined()
    expect(valueAt(pts, -1)).toBeUndefined()
  })
  it('picks round ticks', () => {
    expect(niceTicks(0, 100, 4)).toEqual([0, 25, 50, 75, 100])
    expect(niceTicks(19.3, 22.1, 4)).toEqual([20, 21, 22])
    expect(niceTicks(19.3, 20.1, 4)).toEqual([19.5, 19.75, 20])
    const hours = timeTicks({ start: new Date(2026, 0, 1, 0, 10).getTime(), end: new Date(2026, 0, 1, 12, 0).getTime() }, 600)
    expect(hours.every((t) => new Date(t).getMinutes() === 0)).toBe(true)
    expect(hours.length).toBeGreaterThan(2)
    const days = timeTicks({ start: new Date(2026, 0, 1).getTime(), end: new Date(2026, 0, 31).getTime() }, 600)
    expect(days.every((t) => new Date(t).getHours() === 0)).toBe(true)
  })
})

describe('the picker', () => {
  const all: Target[] = [
    { kind: 'entity', id: 'light.kitchen', label: 'Kitchen light' },
    { kind: 'area', id: 'kitchen', label: 'Kitchen' },
    { kind: 'device', id: 'd1', label: 'Kitchen dimmer' },
    { kind: 'area', id: 'bedroom', label: 'Bedroom' },
  ]
  it('offers areas and devices before anything is typed', () => {
    expect(matches('', all, () => false).map((t) => t.id)).toEqual(['kitchen', 'd1', 'bedroom'])
  })
  it('puts the best match first, leaving out what is chosen', () => {
    expect(matches('kitch', all, () => false)[0]!.id).toBe('kitchen')
    expect(matches('kitch', all, (t) => t.id === 'kitchen').map((t) => t.id)).toEqual(['d1', 'light.kitchen'])
    expect(matches('zzz', all, () => false)).toEqual([])
  })
})
