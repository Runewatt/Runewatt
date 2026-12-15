import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import type { IdeaInput } from '@/automations/ideas'
import { sceneIdeas } from './ideas'

const ent = (id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity => ({
  entity_id: id,
  state,
  attributes,
  last_changed: '2026-01-01T00:00:00Z',
  last_updated: '2026-01-01T00:00:00Z',
  context: { id: 'x', parent_id: null, user_id: null },
})

function input(areas: Record<string, HassEntity[]>, ungrouped: HassEntity[] = []): IdeaInput {
  const id = (name: string) => name.toLowerCase().replace(/ /g, '_')
  return {
    areas: Object.keys(areas).map((name) => ({ area_id: id(name), name })),
    groups: new Map(Object.entries(areas).map(([name, list]) => [id(name), list])),
    ungrouped,
  }
}

describe('scene ideas', () => {
  it('offers nothing without lights or shades', () => {
    expect(sceneIdeas(input({}, [ent('sensor.outside', '12'), ent('switch.pump', 'on')]))).toEqual([])
  })

  it('sets what each room has to the state the scene is for', () => {
    const house = input(
      {
        Den: [
          ent('media_player.den_tv', 'off', { device_class: 'tv' }),
          ent('light.den', 'on', { supported_color_modes: ['brightness'] }),
          ent('light.den_strip', 'on', { supported_color_modes: ['onoff'] }),
          ent('cover.den_shade', 'open', { device_class: 'shade' }),
        ],
        Hall: [ent('light.hall', 'off')],
      },
      [ent('lock.front', 'unlocked'), ent('cover.garage', 'closed', { device_class: 'garage' })],
    )
    const ideas = sceneIdeas(house)
    expect(ideas.map((i) => i.key)).toEqual(['good-night', 'movie', 'morning'])
    const by = Object.fromEntries(ideas.map((i) => [i.key, i]))
    expect(by['good-night']!.doc.entities).toEqual({
      'light.den': 'off', 'light.den_strip': 'off', 'light.hall': 'off', 'cover.den_shade': 'closed', 'lock.front': 'locked',
    })
    expect(by['movie']!.title).toBe('Movie time in Den')
    expect(by['movie']!.doc.entities).toEqual({ 'light.den': { state: 'on', brightness: 40 }, 'light.den_strip': 'off', 'cover.den_shade': 'closed' })
    expect(by['morning']!.doc.entities).toEqual({ 'cover.den_shade': 'open' })
    for (const i of ideas) expect(i.doc.name).toBe(i.title)
  })
})
