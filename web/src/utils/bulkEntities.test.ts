import { describe, expect, it } from 'vitest'
import type { EntityRegistryEntry } from '@/ha/registry'
import { bulkCommands, MAX_BULK, range, runBulk, type BulkMsg } from './bulkEntities'

const entry = (entity_id: string, more: Partial<EntityRegistryEntry> = {}): EntityRegistryEntry => ({
  entity_id, platform: 'demo', unique_id: entity_id, name: null, icon: null, area_id: null, device_id: null, disabled_by: null, hidden_by: null, ...more,
})
const reg = new Map(
  [
    entry('light.a'),
    entry('light.b', { hidden_by: 'user', area_id: 'kitchen' }),
    entry('light.c', { hidden_by: 'source' }),
    entry('light.d', { disabled_by: 'user' }),
    entry('sensor.gone'),
  ].map((e) => [e.entity_id, e]),
)
const ids = [...reg.keys(), 'light.not_in_registry']
const none = () => false

describe('bulk entity commands', () => {
  it('only changes the entities a change applies to', () => {
    const of = (msgs: BulkMsg[]) => msgs.map((m) => m.entity_id)
    expect(of(bulkCommands({ kind: 'hide' }, ids, reg, none))).toEqual(['light.a', 'sensor.gone'])
    // Hidden for another plugin's sake stays hidden: that's the device's choice.
    expect(bulkCommands({ kind: 'show' }, ids, reg, none)).toEqual([{ type: 'config/entity_registry/update', entity_id: 'light.b', hidden_by: null }])
    expect(of(bulkCommands({ kind: 'disable' }, ids, reg, none))).toEqual(['light.a', 'light.b', 'light.c', 'sensor.gone'])
    expect(bulkCommands({ kind: 'enable' }, ids, reg, none)).toEqual([{ type: 'config/entity_registry/update', entity_id: 'light.d', disabled_by: null }])
    expect(of(bulkCommands({ kind: 'area', area_id: 'kitchen' }, ids, reg, none))).toEqual(['light.a', 'light.c', 'light.d', 'sensor.gone'])
    expect(bulkCommands({ kind: 'area', area_id: null }, ids, reg, none)).toEqual([{ type: 'config/entity_registry/update', entity_id: 'light.b', area_id: null }])
    expect(bulkCommands({ kind: 'remove' }, ids, reg, (id) => id === 'sensor.gone')).toEqual([{ type: 'config/entity_registry/remove', entity_id: 'sensor.gone' }])
  })

  it('caps how many it sends', () => {
    const many = new Map(Array.from({ length: MAX_BULK + 5 }, (_, i) => [`light.l${i}`, entry(`light.l${i}`)]))
    expect(bulkCommands({ kind: 'hide' }, many.keys(), many, none)).toHaveLength(MAX_BULK)
  })

  it('sends them all, a few at a time, and reports what failed', async () => {
    let inFlight = 0
    let most = 0
    const msgs = Array.from({ length: 30 }, (_, i): BulkMsg => ({ type: 'x', entity_id: `light.l${i}` }))
    const r = await runBulk(msgs, async (m) => {
      most = Math.max(most, ++inFlight)
      await new Promise((ok) => setTimeout(ok, 2))
      inFlight--
      if (m.entity_id === 'light.l7') throw new Error('nope')
    })
    expect(r.done).toHaveLength(29)
    expect(r.failed).toEqual([{ entity_id: 'light.l7', message: 'nope' }])
    expect(most).toBeGreaterThan(1)
    expect(most).toBeLessThanOrEqual(8)
  })

  it('picks a shift-click range either way round', () => {
    const order = ['a', 'b', 'c', 'd']
    expect(range(order, 'b', 'd')).toEqual(['b', 'c', 'd'])
    expect(range(order, 'd', 'b')).toEqual(['b', 'c', 'd'])
    expect(range(order, null, 'c')).toEqual(['c'])
    expect(range(order, 'gone', 'c')).toEqual(['c'])
    expect(range(order, 'a', 'gone')).toEqual([])
  })
})
