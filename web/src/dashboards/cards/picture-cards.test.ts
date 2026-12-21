import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { Card, Dashboard } from '../types'
import type { HassEntity } from '@/ha/types'

// The device and power flow cards read entities from the store and call services through it.
const hass = vi.hoisted(() => ({
  entities: {} as Record<string, HassEntity>,
  stale: false,
  callService: vi.fn((..._args: unknown[]) => Promise.resolve()),
}))
vi.mock('@/stores/hass', () => ({ useHass: () => hass }))
vi.mock('@/components/Icon.vue', () => ({ default: { render: () => null } }))
import { useUi } from '@/stores/ui'
import { validateDashboard } from '../model'
import { layoutRooms } from '../floorplan'
import { ART_KINDS, artFor, drawArt } from '@/art/art'
import { batteryOf, deviceActions } from '@/art/device'
import { drawHouse } from '@/art/house'
import { findSensors, flowFigures, speedFor, watts } from '@/art/powerflow'
import DeviceCard from './DeviceCard.vue'
import PowerFlowCard from './PowerFlowCard.vue'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity => ({
  entity_id,
  state,
  attributes,
  last_changed: '',
  last_updated: '',
  context: { id: '', parent_id: null, user_id: null },
})
const power = (id: string, state: string, name: string, unit = 'W') => ent(id, state, { friendly_name: name, device_class: 'power', unit_of_measurement: unit })
const byId = (list: HassEntity[]) => Object.fromEntries(list.map((e) => [e.entity_id, e]))

const HOME = [
  power('sensor.solar_power', '3.1', 'Solar power', 'kW'),
  power('sensor.grid_power', '-1158', 'Grid power'),
  power('sensor.home_battery_power', '-1300', 'Home battery power'),
  power('sensor.home_power', '642', 'Home power draw'),
  ent('sensor.home_battery_level', '82', { friendly_name: 'Home battery', device_class: 'battery', unit_of_measurement: '%' }),
  ent('sensor.phone_battery_level', '40', { friendly_name: 'Phone battery level', device_class: 'battery', unit_of_measurement: '%' }),
  power('sensor.car_charger_power', '0', 'Car charger power'),
]

let app: App | undefined
beforeEach(() => {
  setActivePinia(createPinia())
  hass.stale = false
  hass.entities = {}
})
afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.innerHTML = ''
  vi.clearAllMocks()
})
async function mount(comp: unknown, card: Card) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const props = reactive({ card })
  app = createApp({ render: () => h(comp as never, props) })
  app.mount(el)
  await nextTick()
  return el
}

describe('device art', () => {
  it('picks a drawing for each kind of device', () => {
    expect(artFor(ent('vacuum.downstairs', 'docked'))).toBe('vacuum')
    expect(artFor(ent('lawn_mower.garden', 'docked'))).toBe('mower')
    expect(artFor(ent('media_player.living_room_tv', 'playing', { device_class: 'tv' }))).toBe('tv')
    expect(artFor(ent('media_player.kitchen_speaker', 'idle', { device_class: 'speaker' }))).toBe('speaker')
    expect(artFor(ent('lock.front_door', 'locked'))).toBe('lock')
    expect(artFor(ent('cover.garage_door', 'closed', { device_class: 'garage' }))).toBe('garage')
    expect(artFor(ent('climate.hall', 'heat'))).toBe('thermostat')
    expect(artFor(ent('light.lamp', 'on'))).toBe('lamp')
  })
  it('draws every kind, on and off, from shapes the theme colors', () => {
    for (const k of ART_KINDS) {
      for (const on of [false, true]) {
        const shapes = drawArt(k, { on, level: 0.5 })
        expect(JSON.stringify(shapes).match(/"el"/g)?.length ?? 0, k).toBeGreaterThan(4)
        const json = JSON.stringify(shapes)
        // No colors are baked in: each fill is a class the theme fills.
        expect(json, k).not.toMatch(/#[0-9a-f]{3,6}\b|rgb\(/i)
        expect(json, k).not.toContain('NaN')
      }
    }
    expect(JSON.stringify(drawHouse({ solar: true, battery: true, level: 0.8 }))).not.toContain('NaN')
  })
  it('finds a battery, and offers the everyday controls', () => {
    const vac = ent('vacuum.downstairs', 'docked', { battery_level: 100, supported_features: 14204 })
    expect(batteryOf(vac, {})).toBe(100)
    const mower = ent('lawn_mower.garden', 'docked', { supported_features: 7 })
    expect(batteryOf(mower, byId([ent('sensor.garden_battery', '64', { device_class: 'battery' })]))).toBe(64)
    expect(deviceActions(vac).map((a) => a.service)).toEqual(['start', 'pause', 'return_to_base'])
    expect(deviceActions(mower).map((a) => a.service)).toEqual(['start_mowing', 'pause', 'dock'])
    expect(deviceActions(ent('lock.front', 'locked'))).toEqual([])
    expect(deviceActions(ent('light.lamp', 'on')).map((a) => a.service)).toEqual(['turn_off'])
  })
})

describe('power flow figures', () => {
  it('finds the sun, the grid, a home battery and its charge by themselves', () => {
    expect(findSensors({}, HOME)).toEqual({
      solar: 'sensor.solar_power',
      grid: 'sensor.grid_power',
      battery: 'sensor.home_battery_power',
      battery_level: 'sensor.home_battery_level',
      home: 'sensor.home_power',
    })
    // The card's own sensors win.
    expect(findSensors({ grid: 'sensor.x' }, HOME)).toEqual({ grid: 'sensor.x' })
  })
  it('reads watts in any unit and runs each line the right way', () => {
    expect(watts(HOME[0])).toBe(3100)
    expect(watts(ent('sensor.x', 'unavailable'))).toBeNull()
    const f = flowFigures(findSensors({}, HOME), byId(HOME))
    expect(f.flows.solar).toMatchObject({ w: 3100, dir: 'in' })
    expect(f.flows.grid).toMatchObject({ w: -1158, dir: 'out' })
    expect(f.flows.battery).toMatchObject({ w: -1300, dir: 'out' })
    expect(f.flows.home.w).toBe(642)
    expect(f.level).toBe(82)
    expect(f.self).toBe(100)
    // A meter counting the other way, turned around.
    expect(flowFigures({ grid: 'sensor.grid_power' }, byId(HOME), { grid: true }).flows.grid).toMatchObject({ w: 1158, dir: 'in' })
    // With no home sensor, the home is what the others add up to.
    const noHome = flowFigures({ solar: 'sensor.solar_power', grid: 'sensor.grid_power', battery: 'sensor.home_battery_power' }, byId(HOME))
    expect(noHome.flows.home.w).toBe(642)
    expect(speedFor(1000)).toBe(2)
    expect(speedFor(1)).toBe(6)
    expect(speedFor(1e6)).toBe(0.5)
  })
})

describe('rooms without a picture', () => {
  it('lays out rooms that share their walls', () => {
    const rooms = layoutRooms(['a', 'b', 'c', 'd', 'e'])
    expect(rooms.map((r) => r.area)).toEqual(['a', 'b', 'c', 'd', 'e'])
    for (const r of rooms) for (const [x, y] of r.points) expect(x >= 0 && x <= 1 && y >= 0 && y <= 1).toBe(true)
    // Neighbors in a row share a wall.
    expect(rooms[0]!.points[1]).toEqual(rooms[1]!.points[0])
    expect(layoutRooms([])).toEqual([])
  })
})

describe('device card', () => {
  it('shows the drawing, the state, the battery, and runs a control', async () => {
    hass.entities = byId([ent('vacuum.downstairs', 'docked', { friendly_name: 'Robot vacuum', battery_level: 100, supported_features: 14204 })])
    const el = await mount(DeviceCard, { id: 'v', type: 'device', entity: 'vacuum.downstairs', w: 2, h: 1 })
    expect(el.querySelector('svg.rw-art')).not.toBeNull()
    expect(el.querySelector('.dcard-title')?.textContent).toContain('Robot vacuum')
    expect(el.querySelector('.dcard-meta')?.textContent).toContain('100')
    const acts = [...el.querySelectorAll<HTMLButtonElement>('.dcard-act')]
    expect(acts).toHaveLength(3)
    acts[0]!.click()
    await nextTick()
    expect(hass.callService).toHaveBeenCalledWith('vacuum', 'start', {}, { entity_id: 'vacuum.downstairs' })
  })
  it('opens the details from the picture, and greys out a missing device', async () => {
    hass.entities = byId([ent('light.lamp', 'on', { friendly_name: 'Reading lamp' })])
    const el = await mount(DeviceCard, { id: 'l', type: 'device', entity: 'light.lamp', w: 2, h: 1 })
    const ui = useUi()
    const spy = vi.spyOn(ui, 'openEntity')
    el.querySelector<HTMLButtonElement>('.stage-btn')!.click()
    expect(spy).toHaveBeenCalledWith('light.lamp')
    app!.unmount()
    const gone = await mount(DeviceCard, { id: 'g', type: 'device', entity: 'light.gone', w: 2, h: 1 })
    for (const b of gone.querySelectorAll<HTMLButtonElement>('.dcard-act')) expect(b.disabled).toBe(true)
  })
})

describe('power flow card', () => {
  it('draws the house with each reading beside its part', async () => {
    hass.entities = byId(HOME)
    const el = await mount(PowerFlowCard, { id: 'f', type: 'power-flow', w: 2, h: 2 })
    expect(el.querySelector('svg')).not.toBeNull()
    const text = el.textContent ?? ''
    expect(text).toContain('3.1')
    expect(text).toContain('642')
    expect(text).toContain('82%')
    const ui = useUi()
    const spy = vi.spyOn(ui, 'openEntity')
    const chips = [...el.querySelectorAll<HTMLButtonElement>('button')]
    expect(chips.length).toBeGreaterThanOrEqual(4)
    chips[0]!.click()
    expect(spy).toHaveBeenCalled()
  })
  it('says how to set it up in a home with no power sensors', async () => {
    const el = await mount(PowerFlowCard, { id: 'f', type: 'power-flow', w: 2, h: 2 })
    expect(el.querySelector('button')).toBeNull()
    expect(el.textContent?.length).toBeGreaterThan(10)
  })
})

describe('picture card options', () => {
  const dash = (cards: Card[]): Dashboard => ({ format: 1, id: 'd', title: 'D', sections: [{ id: 's', cards }] }) as Dashboard
  it('checks the drawing and sensor options', () => {
    expect(validateDashboard(dash([{ id: 'a', type: 'device', entity: 'vacuum.x', w: 2, h: 1, options: { art: 'vacuum' } }])).ok).toBe(true)
    expect(validateDashboard(dash([{ id: 'a', type: 'device', entity: 'vacuum.x', w: 2, h: 1, options: { art: 'rocket' as never } }])).ok).toBe(false)
    expect(validateDashboard(dash([{ id: 'a', type: 'device', w: 2, h: 1 }])).ok).toBe(false)
    expect(validateDashboard(dash([{ id: 'f', type: 'power-flow', w: 2, h: 2, options: { solar: 'sensor.sun', invert_grid: true } }])).ok).toBe(true)
    expect(validateDashboard(dash([{ id: 'f', type: 'power-flow', w: 2, h: 2, options: { solar: 'light.sun' } }])).ok).toBe(false)
  })
})
