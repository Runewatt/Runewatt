import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { Card, Dashboard } from '../types'
import type { HassEntity } from '@/ha/types'

// The device and power flow cards read entities from the store and call services through it.
const hass = vi.hoisted(() => ({
  entities: {} as Record<string, HassEntity>,
  get entityList(): HassEntity[] {
    return Object.values(this.entities)
  },
  stale: false,
  callService: vi.fn((..._args: unknown[]) => Promise.resolve()),
}))
vi.mock('@/stores/hass', () => ({ useHass: () => hass }))
vi.mock('@/components/Icon.vue', () => ({ default: { render: () => null } }))
// Library pictures come from the dashboards store as blob: URLs; the picker is the editor's own.
const dash = vi.hoisted(() => ({ resolveAsset: vi.fn((_ref: string): string | null => 'blob:own') }))
vi.mock('../store', () => ({ useDashboards: () => dash }))
vi.mock('../PicturePicker.vue', () => ({ default: { render: () => null } }))
import { useUi } from '@/stores/ui'
import { validateDashboard } from '../model'
import { layoutRooms } from '../floorplan'
import { ART_KINDS, artFor, drawArt } from '@/art/art'
import { batteryOf, deviceActions } from '@/art/device'
import { drawHouse } from '@/art/house'
import { findSensors, flowFigures, speedFor, watts } from '@/art/powerflow'
import DeviceCard from './DeviceCard.vue'
import PowerFlowCard from './PowerFlowCard.vue'
import PictureCardFields from '../PictureCardFields.vue'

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
  dash.resolveAsset.mockReset().mockImplementation(() => 'blob:own')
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

const OWN = `asset:${'b'.repeat(64)}`

describe('your own pictures', () => {
  it('shows the device card\'s own picture in place of the drawing, never a URL from elsewhere', async () => {
    hass.entities = byId([ent('vacuum.downstairs', 'docked', { friendly_name: 'Robot vacuum' })])
    const el = await mount(DeviceCard, { id: 'v', type: 'device', entity: 'vacuum.downstairs', w: 2, h: 1, options: { asset: OWN, fit: 'cover' } })
    expect(dash.resolveAsset).toHaveBeenCalledWith(OWN)
    expect(el.querySelector('img.own')!.getAttribute('src')).toBe('blob:own')
    expect(el.querySelector('svg.rw-art')).toBeNull()
    expect(el.querySelector('.stage.cover')).not.toBeNull()
    app!.unmount()
    dash.resolveAsset.mockImplementation(() => 'https://elsewhere.example/v.png')
    const again = await mount(DeviceCard, { id: 'v', type: 'device', entity: 'vacuum.downstairs', w: 2, h: 1, options: { asset: OWN } })
    expect(again.querySelector('img')).toBeNull()
    expect(again.querySelector('svg.rw-art')).not.toBeNull()
  })

  it('draws the power flow over the home\'s own picture, each reading where it was put', async () => {
    hass.entities = byId(HOME)
    const el = await mount(PowerFlowCard, { id: 'f', type: 'power-flow', w: 2, h: 2, options: { asset: OWN, spots: { solar: [0.1, 0.2], hub: [0.5, 0.5] } } })
    expect(el.querySelector('img.own')!.getAttribute('src')).toBe('blob:own')
    expect(el.querySelector('svg.house')).toBeNull()
    // A track and a moving dash for each of solar, grid, battery and home, and the hub they meet at.
    expect(el.querySelectorAll('svg.lines polyline')).toHaveLength(8)
    expect(el.querySelector('svg.lines circle.hub')).not.toBeNull()
    const solar = el.querySelector<HTMLElement>('.chip.solar')!
    expect([solar.style.left, solar.style.top]).toEqual(['10%', '20%'])
    // The solar line runs from its place to the hub; the home's from the hub out.
    const lines = [...el.querySelectorAll('svg.lines polyline.dash')].map((l) => l.getAttribute('points'))
    expect(lines[0]).toBe('133,200 667,500')
    expect(lines[3]!.startsWith('667,500 ')).toBe(true)
  })

  it('checks the picture, its fit and the places', () => {
    const dashOf = (cards: Card[]): Dashboard => ({ format: 1, id: 'd', title: 'D', sections: [{ id: 's', cards }] }) as Dashboard
    const ok = (c: Card) => validateDashboard(dashOf([c])).ok
    expect(ok({ id: 'v', type: 'device', entity: 'vacuum.x', w: 2, h: 1, options: { asset: OWN, fit: 'cover' } })).toBe(true)
    expect(ok({ id: 'v', type: 'device', entity: 'vacuum.x', w: 2, h: 1, options: { asset: 'https://x.example/a.png' } })).toBe(false)
    expect(ok({ id: 'f', type: 'power-flow', w: 2, h: 2, options: { asset: OWN, spots: { solar: [0.3, 0.2], hub: [0.5, 0.5] } } })).toBe(true)
    expect(ok({ id: 'f', type: 'power-flow', w: 2, h: 2, options: { spots: { roof: [0.3, 0.2] } as never } })).toBe(false)
    expect(ok({ id: 'f', type: 'power-flow', w: 2, h: 2, options: { spots: { solar: [1.3, 0.2] } } })).toBe(false)
  })

  it('moves a reading on the picture with the arrow keys, and puts them all back', async () => {
    const card = reactive<Card>({ id: 'f', type: 'power-flow', w: 2, h: 2, options: { asset: OWN } })
    const el = await mount(PictureCardFields, card)
    const solar = el.querySelector<HTMLButtonElement>('[data-testid="spot-solar"]')!
    expect(solar.getAttribute('aria-label')).toBe('Move Solar')
    solar.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    solar.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', shiftKey: true, bubbles: true }))
    await nextTick()
    expect(card.options!.spots).toEqual({ solar: [0.31, 0.23] })
    expect(el.querySelector('[role="status"]')!.textContent).toBe('Solar: 31% across, 23% down')
    el.querySelector<HTMLButtonElement>('[data-testid="spots-reset"]')!.click()
    await nextTick()
    expect(card.options!.spots).toBeUndefined()
  })
})
