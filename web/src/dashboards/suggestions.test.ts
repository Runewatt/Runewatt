import { describe, expect, it } from 'vitest'
import { suggestDashboard, suggestedDeviceCount } from './suggestions'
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
  it('builds camera views, live lists, logbooks and badges from a recipe', () => {
    const protect = {
      plugin_id: 'protect',
      dashboard_suggestion: {
        title: 'Security', icon: 'mdi:cctv', columns: 2,
        badges: { domains: ['sensor'], device_classes: ['enum'] },
        sections: [
          { title: 'Cameras', icon: 'mdi:cctv', domains: ['camera'], span: 2, card: { type: 'image', w: 2, h: 2, feature: { w: 4, h: 3, options: { camera_view: 'live' }, prefer_device_class: 'doorbell' } } },
          { title: 'Happening now', icon: 'mdi:motion-sensor', domains: ['binary_sensor'], device_classes: ['motion', 'occupancy'], keywords: ['ring'], card: { type: 'list', w: 6, h: 2, options: { filter: 'active', empty: 'All quiet' } } },
          { title: 'Recent activity', icon: 'mdi:history', domains: ['event'], card: { type: 'logbook', w: 6, h: 3, options: { hours: 24 } } },
          { title: 'Doors', icon: 'mdi:door', domains: ['binary_sensor'], device_classes: ['door'] },
        ],
      },
    } as InstalledPlugin
    const at = (id: string, device: string, cls?: string) => ({ entity_id: id, platform: 'protect', device_id: device, original_device_class: cls ?? null } as EntityRegistryEntry)
    const registry = [
      at('camera.back_yard', 'back'), at('camera.front_door', 'front'), at('camera.garage', 'garage'),
      at('event.front_door_doorbell', 'front', 'doorbell'), at('event.back_yard_detection', 'back', 'motion'),
      at('binary_sensor.back_yard_motion', 'back', 'motion'), at('binary_sensor.front_door_person', 'front', 'occupancy'),
      at('binary_sensor.front_door_ring', 'front'), at('binary_sensor.kitchen_door', 'kitchen', 'door'),
      at('sensor.console_alarm', 'nvr', 'enum'), at('sensor.kitchen_door_temperature', 'kitchen', 'temperature'),
    ]
    const d = suggestDashboard(protect, registry, states(...registry.map(e => e.entity_id)))!
    expect(validateDashboard(d).ok ? [] : validateDashboard(d)).toEqual([])
    expect(d.columns).toBe(2)
    expect(d.badges).toEqual(['sensor.console_alarm'])
    const [cams, now, log, doors, other] = d.sections
    expect(cams!.span).toBe(2)
    // The doorbell's camera is featured, live and big; the rest are snapshots.
    expect(cams!.cards.map(c => [c.entity, c.w, c.h, c.options?.camera_view])).toEqual([
      ['camera.front_door', 4, 3, 'live'], ['camera.back_yard', 2, 2, undefined], ['camera.garage', 2, 2, undefined],
    ])
    expect(now!.cards).toHaveLength(1)
    expect(now!.cards[0]!.entities).toEqual(['binary_sensor.back_yard_motion', 'binary_sensor.front_door_person', 'binary_sensor.front_door_ring'])
    expect(log!.cards[0]).toMatchObject({ type: 'logbook', entities: ['event.back_yard_detection', 'event.front_door_doorbell'], options: { hours: 24 } })
    expect(doors!.cards.map(c => c.entity)).toEqual(['binary_sensor.kitchen_door'])
    expect(other!.cards.map(c => c.entity)).toEqual(['sensor.kitchen_door_temperature'])
  })
  it('gives each room its own section when a recipe asks, in the order of the home\'s rooms', () => {
    const sonos = { plugin_id: 'sonos', dashboard_suggestion: { title: 'Speakers', icon: 'mdi:speaker-multiple', sections: [{ title: 'Speakers', icon: 'mdi:speaker', domains: ['media_player'], by_area: true }] } } as InstalledPlugin
    const ids = ['media_player.den', 'media_player.kitchen', 'media_player.kitchen_sub', 'media_player.loose', 'media_player.patio']
    const registry = ids.map(id => ({ entity_id: id, platform: 'sonos' }) as EntityRegistryEntry)
    const rooms: Record<string, string> = { 'media_player.den': 'Den', 'media_player.kitchen': 'Kitchen', 'media_player.kitchen_sub': 'Kitchen', 'media_player.patio': 'Patio' }
    const areas = { names: ['Patio', 'Kitchen', 'Den', 'Attic'], of: (id: string) => rooms[id] }
    const d = suggestDashboard(sonos, registry, states(...ids), areas)!
    expect(validateDashboard(d).ok).toBe(true)
    expect(d.sections.map(s => [s.title, s.cards.map(c => c.entity)])).toEqual([
      ['Patio', ['media_player.patio']],
      ['Kitchen', ['media_player.kitchen', 'media_player.kitchen_sub']],
      ['Den', ['media_player.den']],
      ['Speakers', ['media_player.loose']],
    ])
    // Without the home's rooms, one section as before.
    expect(suggestDashboard(sonos, registry, states(...ids))!.sections.map(s => s.title)).toEqual(['Speakers'])
  })
  it('keeps to the section limit when a home has many rooms', () => {
    const sonos = { plugin_id: 'sonos', dashboard_suggestion: { title: 'Speakers', icon: 'mdi:speaker-multiple', sections: [{ title: 'Speakers', icon: 'mdi:speaker', domains: ['media_player'], by_area: true }] } } as InstalledPlugin
    const ids = Array.from({ length: 30 }, (_, i) => `media_player.s${String(i).padStart(2, '0')}`)
    const areas = { names: ids.map(id => `Room ${id}`), of: (id: string) => `Room ${id}` }
    const d = suggestDashboard(sonos, ids.map(id => ({ entity_id: id, platform: 'sonos' }) as EntityRegistryEntry), states(...ids), areas)!
    expect(validateDashboard(d).ok).toBe(true)
    expect(d.sections.map(s => s.title)).toEqual(['Speakers'])
  })
  it('splits a grouped card past its entity limit', () => {
    const many = { plugin_id: 'pool', dashboard_suggestion: { title: 'Pool', icon: 'mdi:pool', sections: [{ title: 'All', icon: 'grid', card: { type: 'glance' } }] } } as InstalledPlugin
    const ids = Array.from({ length: 30 }, (_, i) => `sensor.s_${String(i).padStart(2, '0')}`)
    const d = suggestDashboard(many, ids.map(id => entry(id)), states(...ids))!
    expect(d.sections[0]!.cards.map(c => c.entities!.length)).toEqual([24, 6])
    expect(validateDashboard(d).ok).toBe(true)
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

describe('suggestion counts', () => {
  it('counts a device once, however many of its entities show', () => {
    const d = {
      id: 'x', title: 'Security', badges: ['binary_sensor.door_person'],
      sections: [{ id: 's', title: 'Cameras', cards: [
        { id: 'a', type: 'image', entity: 'camera.door' },
        { id: 'b', type: 'list', entities: ['binary_sensor.door_person', 'binary_sensor.door_motion', 'sensor.loose'] },
      ] }],
    } as unknown as Parameters<typeof suggestedDeviceCount>[0]
    const deviceOf = { 'camera.door': 'dev1', 'binary_sensor.door_person': 'dev1', 'binary_sensor.door_motion': 'dev1' }
    expect(suggestedDeviceCount(d, deviceOf)).toBe(2)
    expect(suggestedDeviceCount(d, {})).toBe(4)
  })
})
