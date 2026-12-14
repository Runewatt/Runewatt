import { describe, expect, it } from 'vitest'
import { floorAreaIds, floorGroups, labelEntityIds, labelUses, sortFloors } from './floorsLabels'
import type { DeviceRegistryEntry, EntityRegistryEntry } from './registry'
import type { AreaRegistryEntry, FloorRegistryEntry } from './types'

const floor = (floor_id: string, level: number | null, name = floor_id): FloorRegistryEntry => ({ floor_id, name, level })
const area = (area_id: string, floor_id: string | null = null, labels: string[] = []): AreaRegistryEntry => ({ area_id, name: area_id, floor_id, labels })
const entity = (entity_id: string, more: Partial<EntityRegistryEntry> = {}): EntityRegistryEntry => ({
  entity_id, platform: 'demo', unique_id: entity_id, name: null, icon: null, area_id: null, device_id: null, disabled_by: null, hidden_by: null, ...more,
})

describe('floors', () => {
  it('sorts from the lowest up, then by name, with no level last', () => {
    const fs = [floor('attic', null), floor('up', 1), floor('cellar', -1), floor('b', 0, 'B'), floor('a', 0, 'A')]
    expect(sortFloors(fs).map((f) => f.floor_id)).toEqual(['cellar', 'a', 'b', 'up', 'attic'])
  })

  it('groups areas by floor, keeping empty floors and putting the rest last', () => {
    const areas = [area('kitchen', 'ground'), area('den', 'ground'), area('garden'), area('lost', 'gone')]
    const groups = floorGroups(areas, [floor('up', 1), floor('ground', 0)])
    expect(groups.map((g) => [g.floor?.floor_id ?? null, g.areas.map((a) => a.area_id)])).toEqual([
      ['ground', ['den', 'kitchen']],
      ['up', []],
      [null, ['garden', 'lost']],
    ])
    expect(floorGroups([area('kitchen', 'ground')], [floor('ground', 0)]).length).toBe(1)
    expect(floorAreaIds('ground', areas)).toEqual(['kitchen', 'den'])
  })
})

describe('labels', () => {
  const devices: DeviceRegistryEntry[] = [{ id: 'tv', area_id: 'den', labels: ['media'] }]
  const areas = [area('den', null, ['cozy']), area('kitchen')]
  const registry = [
    entity('light.lamp', { labels: ['cozy'] }),
    entity('light.hidden', { labels: ['cozy'], hidden_by: 'user' }),
    entity('light.off', { labels: ['cozy'], disabled_by: 'user' }),
    entity('sensor.config', { labels: ['cozy'], entity_category: 'config' }),
    entity('media_player.tv', { device_id: 'tv' }),
    entity('light.den', { area_id: 'den' }),
    entity('light.kitchen', { area_id: 'kitchen' }),
  ]

  it('reach what has them, on its device or in its area, as an action target does', () => {
    expect(labelEntityIds('cozy', registry, devices, areas)).toEqual(['light.lamp', 'media_player.tv', 'light.den'])
    expect(labelEntityIds('media', registry, devices, areas)).toEqual(['media_player.tv'])
    expect(labelEntityIds('none', registry, devices, areas)).toEqual([])
  })

  it('count the things that have them', () => {
    expect(labelUses('cozy', registry, devices, areas)).toBe(5)
    expect(labelUses('media', registry, devices, areas)).toBe(1)
  })
})
