import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { automationIdeas, type IdeaInput } from './ideas'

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
const keys = (i: IdeaInput) => automationIdeas(i).map((x) => x.key)

describe('automation ideas', () => {
  it('offers nothing to a house with nothing to automate', () => {
    expect(keys(input({}, [ent('sun.sun', 'above_horizon'), ent('sensor.outside', '12')]))).toEqual([])
  })

  it('makes each idea from the entities the house has', () => {
    const house = input(
      {
        Kitchen: [ent('cover.kitchen_1', 'open', { device_class: 'shade' }), ent('cover.garage', 'closed', { device_class: 'garage' })],
        Hall: [ent('binary_sensor.hall_motion', 'off', { device_class: 'motion' }), ent('light.hall', 'off')],
      },
      [
        ent('binary_sensor.sink_leak', 'off', { device_class: 'moisture' }),
        ent('binary_sensor.front_door', 'off', { device_class: 'door' }),
        ent('binary_sensor.doorbell_person', 'off', { device_class: 'occupancy' }),
        ent('light.gone', 'unavailable'),
      ],
    )
    const ideas = automationIdeas(house)
    expect(ideas.map((i) => i.key)).toEqual(['leak', 'doorbell', 'door', 'motion', 'shades-sunset', 'lights-dusk', 'shades-morning'])
    const by = Object.fromEntries(ideas.map((i) => [i.key, i]))
    // The garage door isn't a shade, and an unavailable light isn't offered.
    expect(by['shades-sunset']!.doc.actions).toEqual([{ action: 'cover.close_cover', target: { entity_id: ['cover.kitchen_1'] } }])
    expect(by['lights-dusk']!.doc.actions).toEqual([{ action: 'light.turn_on', target: { entity_id: ['light.hall'] } }])
    expect(by['door']!.doc.triggers).toEqual([{ trigger: 'state', entity_id: ['binary_sensor.front_door'], to: 'on', for: '00:10:00' }])
    expect(by['motion']!.title).toContain('Hall')
    expect(by['motion']!.doc.mode).toBe('restart')
    expect(by['leak']!.detail).toBe('Sink leak')
    for (const i of ideas) expect(i.doc.alias).toBe(i.title)
  })

  it('pairs motion with lights only within one room', () => {
    const house = input({ Hall: [ent('binary_sensor.hall_motion', 'off', { device_class: 'motion' })], Den: [ent('light.den', 'off')] })
    expect(keys(house)).not.toContain('motion')
  })

  it('names the first three things and counts the rest', () => {
    const shades = [1, 2, 3, 4, 5].map((n) => ent(`cover.shade_${n}`, 'open', { device_class: 'shade', friendly_name: `Shade ${n}` }))
    expect(automationIdeas(input({}, shades))[0]!.detail).toBe('Shade 1, Shade 2, Shade 3 and 2 more')
  })
})
