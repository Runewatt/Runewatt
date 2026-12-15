import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { generateHome, type AreaInput } from './homeLayout'
import { validateDashboard } from './model'
import type { Dashboard } from './types'

const ent = (id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity => ({
  entity_id: id,
  state,
  attributes,
  last_changed: '2026-01-01T00:00:00Z',
  last_updated: '2026-01-01T00:00:00Z',
  context: { id: 'x', parent_id: null, user_id: null },
})

function home(areas: Record<string, HassEntity[]>, ungrouped: HassEntity[] = []): Dashboard {
  const input: AreaInput = {
    areas: Object.keys(areas).map((name) => ({ area_id: name.toLowerCase().replace(/ /g, '_'), name })),
    groups: new Map(Object.entries(areas).map(([name, list]) => [name.toLowerCase().replace(/ /g, '_'), list])),
    ungrouped,
  }
  const d = generateHome(input)
  const { generated, ...rest } = d
  expect(generated).toBe(true)
  expect(validateDashboard(rest).ok).toBe(true)
  return d
}
const titles = (d: Dashboard) => d.sections.map((s) => s.title)
const section = (d: Dashboard, title: string) => d.sections.find((s) => s.title === title)!

describe('the generated Home', () => {
  it('gives rooms with things to control a section and puts lone ones with their kind', () => {
    const d = home({
      Kitchen: [ent('media_player.kitchen', 'idle', { friendly_name: 'Speakers' }), ent('cover.k1', 'open', { friendly_name: '1' }), ent('cover.k2', 'open', { friendly_name: '2' })],
      Patio: [ent('media_player.patio', 'idle', { friendly_name: 'Speakers' })],
      Porch: [ent('media_player.porch', 'idle', { friendly_name: 'Speakers' }), ent('sensor.porch_temp', '20', { device_class: 'temperature' })],
      Den: [ent('media_player.den', 'idle', { friendly_name: 'Den Roku' })],
      Attic: [ent('media_player.ps5', 'playing', { friendly_name: 'PS5' })],
    })
    expect(titles(d)).toEqual(['Kitchen', 'Speakers & TVs'])
    expect(section(d, 'Kitchen').cards.map((c) => c.entity)).toEqual(['media_player.kitchen', 'cover.k1', 'cover.k2'])
    // Speakers, then TVs, then the rest, whatever each is doing. Names shared across rooms get
    // their room; a name that says it already doesn't.
    expect(section(d, 'Speakers & TVs').cards.map((c) => c.title ?? c.entity)).toEqual(['Patio Speakers', 'Porch Speakers', 'media_player.den', 'Attic PS5'])
  })

  it('leads with what is happening and the weather, leaving scenes to the greeting', () => {
    const d = home({}, [
      ent('binary_sensor.drive_person', 'off', { device_class: 'occupancy', friendly_name: 'Driveway person' }),
      ent('binary_sensor.hall_motion', 'off', { device_class: 'motion' }),
      ent('binary_sensor.front_door', 'off', { device_class: 'door' }),
      ent('binary_sensor.basement_leak', 'off', { device_class: 'moisture' }),
      ent('binary_sensor.update', 'off', { device_class: 'update' }),
      ent('weather.home', 'sunny'),
      ent('scene.movie', '2026-01-01T00:00:00Z'),
      ent('scene.dinner', '2026-01-01T00:00:00Z'),
      ent('light.lamp', 'on'),
    ])
    expect(titles(d)).toEqual(['Right now', 'Lights'])
    const [list, weather, ...more] = section(d, 'Right now').cards
    expect(list).toMatchObject({ type: 'list', options: { filter: 'active', empty: 'All quiet' }, w: 4 })
    // Most urgent first; a camera's detections after plain motion; other sensors stay off.
    expect(list!.entities).toEqual(['binary_sensor.basement_leak', 'binary_sensor.front_door', 'binary_sensor.drive_person', 'binary_sensor.hall_motion'])
    expect(weather).toMatchObject({ type: 'weather', entity: 'weather.home' })
    expect(more).toEqual([])
  })

  it('shows six cameras, a doorbell first and ones that are off last', () => {
    const cams = ['a', 'b', 'c', 'd', 'e', 'f'].map((n) => ent(`camera.${n}`, 'idle'))
    const d = home({}, [ent('camera.dead', 'unavailable'), ...cams, ent('camera.package_doorbell', 'idle', { friendly_name: 'Doorbell package camera' }), ent('camera.front_doorbell', 'idle')])
    const shown = section(d, 'Cameras').cards
    expect(shown).toHaveLength(6)
    expect(section(d, 'Cameras').columns).toBe(3)
    expect(shown[0]).toMatchObject({ type: 'image', entity: 'camera.front_doorbell', w: 1, h: 2 })
    expect(shown.map((c) => c.entity)).not.toContain('camera.dead')
  })

  it('keeps thermostats together and leaves sensors, settings and placeholders off', () => {
    const d = home(
      { Hall: [ent('climate.hall', 'heat'), ent('select.hall_mode', 'a'), ent('number.hall_offset', '1')] },
      [ent('climate.up', 'cool'), ent('switch.gone', 'unavailable', { restored: true }), ent('switch.fan', 'off'), ent('light.a', 'off'), ent('light.b', 'off'), ent('sensor.power', '100', { device_class: 'power' })],
    )
    expect(titles(d)).toEqual(['Climate', 'Lights', 'Switches & plugs'])
    expect(section(d, 'Climate').cards.map((c) => c.entity)).toEqual(['climate.hall', 'climate.up'])
    expect(section(d, 'Switches & plugs').cards.map((c) => c.entity)).toEqual(['switch.fan'])
  })

  it('shows the readings of a house with little to control', () => {
    const d = home({}, [ent('sensor.co2', '600', { device_class: 'carbon_dioxide' }), ent('sensor.temp', '21', { device_class: 'temperature' }), ent('sensor.power', '5', { device_class: 'power' })])
    expect(titles(d)).toEqual(['Sensors'])
    expect(section(d, 'Sensors').cards.map((c) => c.entity)).toEqual(['sensor.co2', 'sensor.temp'])
  })
  it('puts things named for an area with no area set in that area, and leaves dead switches off', () => {
    const d = home(
      { Pool: [ent('media_player.pool', 'idle', { friendly_name: 'Pool Speakers' })], 'Pool House': [] },
      [
        ent('switch.pump', 'off', { friendly_name: 'Pool Pump' }),
        ent('switch.blower', 'off', { friendly_name: 'Pool Air Blower' }),
        ent('switch.bar', 'off', { friendly_name: 'Pool House Bar' }),
        ent('switch.stick', 'unknown', { friendly_name: 'USB Stick switch' }),
        ent('light.gone', 'unavailable', { friendly_name: 'Shed Light' }),
        ent('cover.shade', 'unknown', { friendly_name: 'Hall Shade' }),
      ],
    )
    expect(titles(d)).toEqual(['Pool', 'Shades', 'Switches & plugs'])
    expect(section(d, 'Pool').cards.map((c) => c.entity)).toEqual(['media_player.pool', 'switch.blower', 'switch.pump'])
    expect(section(d, 'Switches & plugs').cards.map((c) => c.entity)).toEqual(['switch.bar'])
  })
})
