import { describe, expect, it } from 'vitest'
import { suggestDashboard } from './suggestions'
import { validateDashboard, validThemeRef } from './model'
import { BUILTIN_THEMES } from '@/themes/builtin'
import { fromAppTheme } from './theme'
import { validateDashboardTheme } from './theme'
import packs from './demo/packs.json'
import type { InstalledPlugin } from '@/plugins/types'
import type { EntityRegistryEntry } from '@/ha/registry'
import type { HassEntities } from '@/ha/types'

const plugin = { plugin_id: 'pool', dashboard_suggestion: { title: 'Pool', icon: 'mdi:pool', sections: [{ title: 'Water', icon: 'mdi:water', domains: ['sensor'] }] } } as InstalledPlugin
const entry = (id: string, fields = {}) => ({ entity_id: id, platform: 'pool', ...fields } as EntityRegistryEntry)
const states = (...ids: string[]) => Object.fromEntries(ids.map(id => [id, { entity_id: id, state: 'on', attributes: {} }])) as HassEntities

describe('plugin dashboard proposals', () => {
  it('never selects another plugin, a hidden device, or an entity that has not arrived', () => {
    const registry = [entry('sensor.pool'), entry('switch.pump'), entry('sensor.missing'), entry('sensor.hidden', { hidden_by: 'user' }), entry('sensor.other', { platform: 'other' })]
    const d = suggestDashboard(plugin, registry, states('sensor.pool', 'switch.pump', 'sensor.hidden', 'sensor.other'))!
    expect(d.sections.flatMap(s => s.cards.map(c => c.entity))).toEqual(['sensor.pool', 'switch.pump'])
    expect(validateDashboard(d).ok).toBe(true)
  })
  it('does not offer an empty phantom dashboard', () => {
    expect(suggestDashboard(plugin, [entry('sensor.missing')], {})).toBeNull()
  })
  it('bounds large installations to a valid dashboard and never duplicates controls', () => {
    const ids = Array.from({ length: 500 }, (_, i) => `sensor.pool_${i}`)
    const d = suggestDashboard(plugin, ids.map(id => entry(id)), states(...ids))!
    expect(validateDashboard(d).ok).toBe(true)
    const rendered = d.sections.flatMap(s => s.cards.map(c => c.entity))
    expect(new Set(rendered).size).toBe(rendered.length)
  })
})

it('every shipped app palette is a usable fixed dashboard choice', () => {
  for (const theme of BUILTIN_THEMES) {
    expect(validThemeRef(`app:${theme.id}`)).toBe(true)
    expect(fromAppTheme(theme)).not.toBeNull()
  }
  expect(validThemeRef('app:../../secret')).toBe(false)
})

it('downloadable samples and their palette families validate before adoption', () => {
  for (const pack of packs) {
    for (const template of pack.templates) {
      const result = validateDashboard(template)
      expect(result.ok ? [] : result.errors).toEqual([])
    }
    for (const theme of pack.themes) {
      const result = validateDashboardTheme(theme, pack.images)
      expect(result.ok ? [] : result.errors).toEqual([])
      expect(result.ok && result.value.family).toBeTruthy()
    }
  }
})
