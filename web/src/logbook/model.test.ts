import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { batches, cause, isContinuous, logbookRange, MAX_SPAN, merge, phrase, rows, type LogbookEntry } from './model'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity

describe('logbook entries', () => {
  it('says what happened in words that fit the device', () => {
    expect(phrase('binary_sensor.front_door', 'on', ent('binary_sensor.front_door', 'on', { device_class: 'door' }))).toBe('opened')
    expect(phrase('binary_sensor.hall', 'off', ent('binary_sensor.hall', 'off', { device_class: 'motion' }))).toBe('cleared')
    expect(phrase('binary_sensor.leak', 'on', ent('binary_sensor.leak', 'on', { device_class: 'moisture' }))).toBe('detected water')
    expect(phrase('lock.front_door', 'unlocked')).toBe('unlocked')
    expect(phrase('cover.garage', 'closing')).toBe('started closing')
    expect(phrase('person.sam', 'not_home')).toBe('left home')
    expect(phrase('light.kitchen', 'off')).toBe('turned off')
    expect(phrase('light.kitchen', 'unavailable')).toBe('became unavailable')
    expect(phrase('climate.hall', 'heat_cool')).toBe('changed to heat cool')
  })

  it('says who or what caused it', () => {
    const base: LogbookEntry = { when: 1, entity_id: 'light.kitchen', state: 'off' }
    expect(cause(base)).toBe('')
    expect(cause({ ...base, context_actor: { user_name: 'Sam', token_kind: 'user', via: 'websocket' } })).toBe('by Sam, from the app')
    expect(cause({ ...base, context_event_type: 'automation_triggered', context_name: 'Kitchen motion' })).toBe('by the Kitchen motion automation')
    expect(cause({ ...base, context_event_type: 'script_started' })).toBe('by a script')
  })

  it('leaves out what changes all the time', () => {
    expect(isContinuous(ent('sensor.t', '20', { unit_of_measurement: '°C' }))).toBe(true)
    expect(isContinuous(ent('sensor.energy', '20', { state_class: 'total_increasing' }))).toBe(true)
    expect(isContinuous(ent('sensor.mode', 'eco'))).toBe(false)
    expect(isContinuous(undefined, 'counter.visits')).toBe(true)
    expect(isContinuous(ent('binary_sensor.door', 'on'))).toBe(false)
  })

  it('merges new entries newest first, without repeats, up to a limit', () => {
    const a = (when: number, entity_id = 'light.a'): LogbookEntry => ({ when, entity_id, state: 'on' })
    const list = merge([], [a(1), a(3), a(2)])
    expect(list.map((x) => x.when)).toEqual([3, 2, 1])
    expect(merge(list, [a(3), a(4)]).map((x) => x.when)).toEqual([4, 3, 2, 1])
    expect(merge(list, [a(5)], 2).map((x) => x.when)).toEqual([5, 3])
    expect(merge(list, [])).toBe(list)
  })

  it('puts a heading before each day', () => {
    const day = (d: number, h: number) => new Date(2026, 11, d, h).getTime() / 1000
    const r = rows([
      { when: day(14, 9), entity_id: 'a.a', state: 'on' },
      { when: day(14, 8), entity_id: 'a.a', state: 'off' },
      { when: day(13, 22), entity_id: 'a.a', state: 'on' },
    ])
    expect(r.map((x) => x.kind)).toEqual(['day', 'entry', 'entry', 'day', 'entry'])
  })

  it('holds the window to what the server reads at once, and batches entities', () => {
    const now = Date.UTC(2026, 11, 14)
    const r = logbookRange({ preset: 'custom', start: now - 90 * 86_400_000, end: now }, now)
    expect(r.end - r.start).toBe(MAX_SPAN)
    expect(logbookRange({ preset: '7d' }, now).end).toBe(now)
    expect(batches(Array.from({ length: 250 }, (_, i) => `light.l${i}`)).map((b) => b.length)).toEqual([100, 100, 50])
  })
})
