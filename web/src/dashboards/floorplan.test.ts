import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { arrowStep, centroid, frac, itemCard, itemLook, placeable, pointAt, roomTint, splitEdge, squareAround, svgPoints, MAX_ROOM_POINTS } from './floorplan'
import { cardCalls, cardEntities, dashboardActions, validateDashboard } from './model'
import { DashboardsMock } from './mock'
import { svgDrawSize } from './pictures'
import type { Card, Dashboard, UserPicture } from './types'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity => ({
  entity_id,
  state,
  attributes,
  last_changed: '',
  last_updated: '',
  context: { id: '', parent_id: null, user_id: null },
})

describe('placing things on a plan', () => {
  it('keeps positions as fractions of the picture', () => {
    expect(frac(0.123456)).toBe(0.1235)
    expect([frac(-1), frac(2), frac(Number.NaN)]).toEqual([0, 1, 0])
    expect(pointAt({ left: 100, top: 50, width: 400, height: 200 }, 300, 100)).toEqual([0.5, 0.25])
    expect(pointAt({ left: 0, top: 0, width: 400, height: 200 }, -20, 900)).toEqual([0, 1])
    expect(pointAt({ left: 0, top: 0, width: 0, height: 0 }, 5, 5)).toEqual([0.5, 0.5])
  })

  it('moves by the arrow keys, further with Shift', () => {
    expect(arrowStep('ArrowRight', false)).toEqual([0.01, 0])
    expect(arrowStep('ArrowUp', true)).toEqual([0, -0.05])
    expect(arrowStep('Enter', false)).toBeNull()
  })

  it('draws rooms in a 0–100 box, starts them square and adds corners', () => {
    const sq = squareAround(0.95, 0.5)
    expect(sq).toEqual([
      [0.8, 0.4],
      [1, 0.4],
      [1, 0.6],
      [0.8, 0.6],
    ])
    expect(svgPoints(sq)).toBe('80,40 100,40 100,60 80,60')
    expect(centroid(sq)).toEqual([0.9, 0.5])
    const five = splitEdge(sq, 3)
    expect(five).toHaveLength(5)
    expect(five[4]).toEqual([0.8, 0.5])
    let many = sq
    for (let i = 0; i < 40; i++) many = splitEdge(many, 0)
    expect(many).toHaveLength(MAX_ROOM_POINTS)
  })

  it('makes a device a button card: a light toggles, anything else opens its details', () => {
    const c = itemCard('plan', 2, { entity: 'light.hall', x: 0.1, y: 0.2, hold_action: { action: 'more-info' } }, 'Hall')
    expect(c).toEqual({ id: 'plan-2', type: 'button', entity: 'light.hall', title: 'Hall', hold_action: { action: 'more-info' } })
  })

  it('lights a lamp in its color and brightness, and reads a sensor', () => {
    const lamp = itemLook(ent('light.lamp', 'on', { color_mode: 'rgb', rgb_color: [10, 20, 30], brightness: 51 }))
    expect(lamp).toMatchObject({ on: true, glow: 'rgb(10 20 30)', reading: false })
    expect(lamp.level).toBeCloseTo(0.2)
    // A dim light still glows enough to see.
    expect(itemLook(ent('light.dim', 'on', { brightness: 3 })).level).toBe(0.15)
    expect(itemLook(ent('light.off', 'off')).glow).toBeNull()
    expect(itemLook(ent('sensor.t', '21', { device_class: 'temperature' })).reading).toBe(true)
    expect(itemLook(ent('switch.fan', 'on'), 'fan').icon).toBe('fan')
    expect(itemLook(undefined)).toMatchObject({ icon: 'alert', on: false })
  })

  it('tints a room by its lights, motion or warmth', () => {
    const on = ent('light.a', 'on', { brightness: 255 })
    const off = ent('light.b', 'off')
    expect(roomTint({ area: 'k', points: [] }, [on, off])).toEqual({ kind: 'lights', strength: 1 })
    expect(roomTint({ area: 'k', points: [] }, [off]).kind).toBe('none')
    const motion = ent('binary_sensor.m', 'on', { device_class: 'occupancy' })
    expect(roomTint({ area: 'k', points: [], tint: 'motion' }, [motion]).kind).toBe('motion')
    expect(roomTint({ area: 'k', points: [], tint: 'motion' }, [{ ...motion, state: 'off' }]).kind).toBe('none')
    const t = (v: string, unit = '°C') => ent('sensor.t', v, { device_class: 'temperature', unit_of_measurement: unit })
    expect(roomTint({ area: 'k', points: [], tint: 'temperature' }, [t('21')])).toEqual({ kind: 'none', strength: 0, temperature: 21, unit: '°C' })
    expect(roomTint({ area: 'k', points: [], tint: 'temperature' }, [t('26')])).toMatchObject({ kind: 'heat', strength: 0.5 })
    expect(roomTint({ area: 'k', points: [], tint: 'temperature' }, [t('10')])).toMatchObject({ kind: 'cool', strength: 1 })
    // Fahrenheit is the same warmth: 86 °F is 30 °C, past full.
    expect(roomTint({ area: 'k', points: [], tint: 'temperature' }, [t('86', '°F')])).toMatchObject({ kind: 'heat', strength: 1, temperature: 86 })
    expect(roomTint({ area: 'k', points: [], tint: 'none' }, [on]).kind).toBe('none')
  })

  it('offers the floor’s devices first, and nothing that can’t be placed', () => {
    const list = [ent('light.up', 'on'), ent('person.alex', 'home'), ent('light.down', 'off'), ent('update.core', 'off')]
    const areaOf = (id: string) => ({ 'light.up': 'bedroom', 'light.down': 'kitchen' })[id]
    expect(placeable(list, areaOf, new Set(['kitchen'])).map((e) => e.entity_id)).toEqual(['light.down', 'light.up'])
    expect(placeable(list, areaOf, null).map((e) => e.entity_id)).toEqual(['light.up', 'light.down'])
  })
})

describe('an SVG drawing, made into a picture', () => {
  it('keeps its shape at 1920 px on the long edge', () => {
    expect(svgDrawSize('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 400"><path d="M0 0"/></svg>')).toEqual({ width: 1920, height: 960 })
    expect(svgDrawSize("<?xml version='1.0'?><svg width='300px' height='600'></svg>")).toEqual({ width: 960, height: 1920 })
    // Units it can't measure, or nothing at all: 4:3.
    expect(svgDrawSize('<svg width="10cm" height="5cm"></svg>')).toEqual({ width: 1920, height: 1440 })
    expect(svgDrawSize('not an svg')).toEqual({ width: 1920, height: 1440 })
    // A sliver is kept from being drawn a pixel thin.
    expect(svgDrawSize('<svg viewBox="0 0 10000 1"></svg>')).toEqual({ width: 1920, height: 240 })
  })
})

const ASSET = `asset:${'c'.repeat(64)}`
const plan = (options: NonNullable<Card['options']>): Card => ({ id: 'plan', type: 'floorplan', w: 4, h: 4, options })
const dash = (c: Card): Dashboard => ({ format: 1, id: 'house', title: 'House', sections: [{ id: 'main', cards: [c] }] }) as Dashboard
const errors = (c: Card) => {
  const r = validateDashboard(dash(c))
  return r.ok ? [] : r.errors
}

describe('a floor plan, saved', () => {
  const good = plan({
    asset: ASSET,
    floor: 'ground_floor',
    image: 'drawing',
    items: [
      { entity: 'light.kitchen', x: 0.5, y: 0.25, label: 'Pendants', show: 'name', icon: 'bulb' },
      { entity: 'lock.front_door', x: 0, y: 1, hold_action: { action: 'call', call: { label: 'Lock', service: 'lock.lock', target: { entity_id: ['lock.front_door'] }, confirm: true } } },
      { entity: 'light.porch', x: 0.9, y: 0.9, hold_action: { action: 'more-info', entity: 'camera.porch' } },
    ],
    rooms: [{ area: 'kitchen', points: [[0, 0], [0.5, 0], [0.5, 0.5]], tint: 'temperature' }],
  })

  it('keeps its picture, devices and rooms, and knows what it calls and shows', () => {
    expect(errors(good)).toEqual([])
    expect(cardCalls(good).map((a) => a.service)).toEqual(['lock.lock'])
    expect(dashboardActions(dash(good))).toEqual([{ service: 'lock.lock', sensitive: false }])
    expect(cardEntities(good)).toEqual(['lock.front_door', 'light.kitchen', 'light.porch', 'camera.porch'])
    // An empty plan is a plan too: a list with nothing on it yet.
    expect(errors(plan({}))).toEqual([])
  })

  it('refuses what it can’t draw', () => {
    const bad: [string, NonNullable<Card['options']>][] = [
      ['a picture from elsewhere', { asset: 'https://example.com/plan.png' }],
      ['a floor that isn’t an id', { floor: 'Ground floor' }],
      ['an unknown kind of picture', { image: 'blueprint' as 'photo' }],
      ['a device off the picture', { items: [{ entity: 'light.a', x: 1.2, y: 0 }] }],
      ['a device with no place', { items: [{ entity: 'light.a', x: 0.5 } as never] }],
      ['a device with no entity', { items: [{ x: 0.5, y: 0.5 } as never] }],
      ['a device with an unknown key', { items: [{ entity: 'light.a', x: 0, y: 0, color: 'red' } as never] }],
      ['a label on two lines', { items: [{ entity: 'light.a', x: 0, y: 0, label: 'a\nb' }] }],
      ['a room with two corners', { rooms: [{ area: 'kitchen', points: [[0, 0], [1, 1]] }] }],
      ['a corner off the picture', { rooms: [{ area: 'kitchen', points: [[0, 0], [1, 0], [1, 2]] }] }],
      ['a room with no area', { rooms: [{ points: [[0, 0], [1, 0], [1, 1]] } as never] }],
      ['an unknown tint', { rooms: [{ area: 'kitchen', points: [[0, 0], [1, 0], [1, 1]], tint: 'sound' as 'none' }] }],
      ['too many devices', { items: Array.from({ length: 49 }, (_, i) => ({ entity: `light.l${i}`, x: 0, y: 0 })) }],
    ]
    for (const [why, options] of bad) expect(errors(plan(options)).length, why).toBeGreaterThan(0)
    // A whole card can't say what a tap does: each device does.
    expect(errors({ ...plan({}), tap_action: { action: 'none' } }).length).toBeGreaterThan(0)
  })

  it('goes to the server and back as it was', async () => {
    const m = new DashboardsMock(() => [])
    const png = btoa(String.fromCharCode(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 1, 2, 3))
    const pic = (await m.handle({ type: 'runewatt/dashboards/pictures/upload', data: png, name: 'Ground floor' })) as UserPicture
    const card = structuredClone(good)
    card.options!.asset = `asset:${pic.asset_id}`
    await m.handle({ type: 'runewatt/dashboards/save', dashboard: dash(card) })
    const back = (await m.handle({ type: 'runewatt/dashboards/get', dashboard_id: 'house' })) as Dashboard
    expect(back.sections[0]!.cards[0]).toEqual(card)
    // The picture says where it's shown, so it isn't removed by accident.
    const listed = ((await m.handle({ type: 'runewatt/dashboards/assets/list' })) as UserPicture[]).find((a) => a.asset_id === pic.asset_id)!
    expect(listed.used_by).toEqual([{ kind: 'dashboard', id: 'house', title: 'House' }])
    // A picture that isn't in the library is refused.
    await expect(m.handle({ type: 'runewatt/dashboards/save', dashboard: { ...dash(plan({ asset: ASSET })), id: 'other' } })).rejects.toThrow(/a card shows/)
  })
})
