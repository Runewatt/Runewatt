import { describe, expect, it } from 'vitest'
import { applyEntitiesMessage, diffEntities, expandState } from './entities'
import type { HassEntities } from './types'

const T = 1_764_000_000 // unix seconds

describe('applyEntitiesMessage', () => {
  it('adds full states from "a" and defaults last_changed to last_updated', () => {
    const next = applyEntitiesMessage({}, { a: { 'light.a': { s: 'on', a: { brightness: 10 }, c: 'ctx1', lu: T } } })
    expect(next['light.a']).toEqual({
      entity_id: 'light.a',
      state: 'on',
      attributes: { brightness: 10 },
      context: { id: 'ctx1', parent_id: null, user_id: null },
      last_changed: new Date(T * 1000).toISOString(),
      last_updated: new Date(T * 1000).toISOString(),
    })
  })

  it('accepts Home Assistant\'s real shape: lc always, lu omitted when equal', () => {
    const next = applyEntitiesMessage({}, { a: { 'climate.x': { s: 'heat', a: {}, c: 'ctx', lc: T } } })
    expect(next['climate.x']!.last_changed).toBe(new Date(T * 1000).toISOString())
    expect(next['climate.x']!.last_updated).toBe(new Date(T * 1000).toISOString())
  })

  it('keeps a distinct lc and expands object contexts', () => {
    const next = applyEntitiesMessage({}, { a: { 's.x': { s: '1', lc: T - 60, lu: T, c: { id: 'c', user_id: 'u' } } } })
    expect(next['s.x']!.last_changed).toBe(new Date((T - 60) * 1000).toISOString())
    expect(next['s.x']!.context).toEqual({ id: 'c', parent_id: null, user_id: 'u' })
    expect(next['s.x']!.attributes).toEqual({})
  })

  it('applies "c" diffs: state, attribute add/remove, lc bumps both timestamps', () => {
    const start = applyEntitiesMessage({}, { a: { 'light.a': { s: 'on', a: { brightness: 10, color_mode: 'hs' }, c: 'x', lu: T } } })
    const next = applyEntitiesMessage(start, {
      c: { 'light.a': { '+': { s: 'off', lc: T + 5, c: 'y', a: { extra: true } }, '-': { a: ['brightness'] } } },
    })
    const e = next['light.a']!
    expect(e.state).toBe('off')
    expect(e.attributes).toEqual({ color_mode: 'hs', extra: true })
    expect(e.last_changed).toBe(new Date((T + 5) * 1000).toISOString())
    expect(e.last_updated).toBe(e.last_changed)
    expect(e.context.id).toBe('y')
  })

  it('lu-only diff updates last_updated but not last_changed', () => {
    const start = applyEntitiesMessage({}, { a: { 'sensor.t': { s: '20', lu: T } } })
    const next = applyEntitiesMessage(start, { c: { 'sensor.t': { '+': { lu: T + 9, a: { foo: 1 } } } } })
    expect(next['sensor.t']!.last_changed).toBe(new Date(T * 1000).toISOString())
    expect(next['sensor.t']!.last_updated).toBe(new Date((T + 9) * 1000).toISOString())
  })

  it('removes entities listed in "r" and ignores diffs for unknown ids', () => {
    const start = applyEntitiesMessage({}, { a: { 'a.one': { s: '1', lu: T }, 'a.two': { s: '2', lu: T } } })
    const next = applyEntitiesMessage(start, { r: ['a.one'], c: { 'a.ghost': { '+': { s: 'boo' } } } })
    expect(Object.keys(next)).toEqual(['a.two'])
  })

  it('is immutable: input map and untouched entities keep identity', () => {
    const start: HassEntities = applyEntitiesMessage({}, { a: { 'a.one': { s: '1', a: { k: 1 }, lu: T }, 'a.two': { s: '2', lu: T } } })
    const before = start['a.one']!
    const next = applyEntitiesMessage(start, { c: { 'a.one': { '+': { a: { k: 2 } } } } })
    expect(next).not.toBe(start)
    expect(start['a.one']).toBe(before)
    expect(before.attributes.k).toBe(1)
    expect(next['a.two']).toBe(start['a.two'])
    expect(next['a.one']!.attributes.k).toBe(2)
  })

  it('round-trips through diffEntities', () => {
    const prev = expandState('light.a', { s: 'on', a: { brightness: 10, gone: 1 }, c: 'c1', lu: T })
    const next = expandState('light.a', { s: 'off', a: { brightness: 10, added: 'x' }, c: 'c2', lu: T + 3 })
    const diff = diffEntities(prev, next)!
    const applied = applyEntitiesMessage({ 'light.a': prev }, { c: diff })
    expect(applied['light.a']).toEqual(next)
  })
})
