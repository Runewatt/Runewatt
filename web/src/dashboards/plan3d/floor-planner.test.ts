import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import axe from 'axe-core'
import type { HassEntity } from '@/ha/types'
import type { Card } from '../types'

const hass = vi.hoisted(() => ({
  entities: {} as Record<string, HassEntity>,
  entityList: [] as HassEntity[],
  config: { unit_system: { length: 'km' } },
  areas: [
    { area_id: 'kitchen', name: 'Kitchen', floor_id: 'ground' },
    { area_id: 'living', name: 'Living room', floor_id: 'ground' },
  ],
  areaGroups: { groups: new Map(), ungrouped: [] },
}))
vi.mock('@/stores/hass', () => ({ useHass: () => hass }))
vi.mock('./Plan3d.vue', () => ({ default: { props: ['opt', 'ratio', 'items', 'rooms', 'pretend'], render: () => h('div', { 'data-testid': 'house' }) } }))
import FloorPlanner from './FloorPlanner.vue'
import { validateDashboard } from '../model'
import type { Dashboard } from '../types'

const ent = (entity_id: string, state: string, name: string, more = {}): HassEntity => ({ entity_id, state, attributes: { friendly_name: name, ...more }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity
let app: App | undefined
let closed = 0
// A stage of 1000 by 750 px, for a plan 10 m wide: 100 px to the meter.
beforeEach(() => {
  // No canvas here: pieces are drawn as plain boxes.
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null)
  setActivePinia(createPinia())
  closed = 0
  hass.entityList = [ent('light.lamp', 'on', 'Lamp'), ent('switch.plug', 'on', 'Plug')]
  hass.entities = Object.fromEntries(hass.entityList.map((e) => [e.entity_id, e]))
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 1000, height: 750, right: 1000, bottom: 750, x: 0, y: 0, toJSON: () => ({}) })
})
afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.innerHTML = ''
  vi.restoreAllMocks()
  vi.useRealTimers()
})
const card = (options: Card['options'] = {}) => reactive<Card>({ id: 'p', type: 'floorplan', w: 4, h: 4, options: { width_m: 10, ...options } })
async function mount(c: Card) {
  app = createApp({ render: () => h(FloorPlanner, { card: c, src: null, ratio: 4 / 3, onClose: () => closed++ }) })
  app.mount(document.body.appendChild(document.createElement('div')))
  await nextTick()
  return document.body.querySelector<HTMLElement>('[data-testid="planner"]')!
}
const get = <T extends HTMLElement = HTMLButtonElement>(id: string) => document.body.querySelector<T>(`[data-testid="${id}"]`)!
/** Pressed with a mouse, as opposed to a key (detail 0). */
const press = async (el: Element) => (el.dispatchEvent(new MouseEvent('click', { bubbles: true, detail: 1 })), await nextTick())
const point = (type: string, x: number, y: number, more = {}) => new PointerEvent(type, { bubbles: true, cancelable: true, button: 0, pointerId: 1, clientX: x, clientY: y, ...more })
async function drag(el: Element, from: [number, number], to: [number, number], more = {}) {
  el.dispatchEvent(point('pointerdown', ...from, more))
  const stage = get('planner-stage')
  stage.dispatchEvent(point('pointermove', ...to, more))
  stage.dispatchEvent(point('pointerup', ...to, more))
  await nextTick()
  await nextTick()
}
const room = () => ({ area: 'kitchen', points: [[0.1, 0.2], [0.5, 0.2], [0.5, 0.8], [0.1, 0.8]] as [number, number][] })
const saves = (c: Card) => {
  const r = validateDashboard({ format: 1, id: 'd', title: 'D', sections: [{ id: 's', cards: [c] }] } as Dashboard)
  return r.ok ? [] : r.errors
}

describe('the floor planner', () => {
  it('draws a room by dragging, in line with the one beside it', async () => {
    const c = card({ rooms: [room()] })
    await mount(c)
    await press(get('shelf-rooms'))
    await press(get('planner-room'))
    await drag(get('planner-stage'), [505, 154], [900, 596])
    expect(c.options!.rooms![1]).toEqual({ area: 'living', points: [[0.5, 0.2], [0.9, 0.2], [0.9, 0.8], [0.5, 0.8]] })
    expect(saves(c)).toEqual([])
  })

  it('puts sliding glass in a wall, with as many panels as wanted', async () => {
    const c = card({ rooms: [room()] })
    await mount(c)
    await press(get('make-door-sliding-glass'))
    await drag(get('planner-stage'), [300, 170], [300, 170])
    const door = c.options!.openings![0]!
    expect(door).toEqual({ kind: 'door', style: 'sliding-glass', x: 0.3, y: 0.2 })
    const more = document.body.querySelector<HTMLButtonElement>('[aria-label="More: Panels"]')!
    for (let i = 0; i < 3; i++) await press(more)
    expect(door.panels).toBe(5)
    expect(get('set-panels').textContent).toBe('5')
    // Dragged round to another wall, it stays in one.
    await drag(document.body.querySelector('[data-at="opening-0"]')!, [300, 150], [130, 400])
    expect(door.x).toBe(0.1)
    expect(saves(c)).toEqual([])
  })

  it('bends a wall by its middle, and the neighbor’s with it', async () => {
    const c = card({ rooms: [room(), { area: 'living', points: [[0.5, 0.2], [0.9, 0.2], [0.9, 0.8], [0.5, 0.8]] }] })
    await mount(c)
    await press(document.body.querySelector('[data-at="room-0"]')!)
    const bends = document.body.querySelectorAll('[data-testid="plan-bend"]')
    expect(bends).toHaveLength(4)
    expect(bends[0]!.textContent).toBe('4.00 m')
    await drag(bends[1]!, [500, 375], [560, 375])
    const [a, b] = c.options!.rooms!
    expect(a!.curves![1]).toBeGreaterThan(0.2)
    expect(b!.curves![3]).toBe(-a!.curves![1]!)
    expect(saves(c)).toEqual([])
  })

  it('moves a corner two rooms share in both', async () => {
    const c = card({ rooms: [room(), { area: 'living', points: [[0.5, 0.2], [0.9, 0.2], [0.9, 0.8], [0.5, 0.8]] }] })
    const el = await mount(c)
    await press(document.body.querySelector('[data-at="room-0"]')!)
    await drag(el.querySelectorAll('.corner')[1]!, [500, 150], [600, 60], { altKey: true })
    expect(c.options!.rooms![0]!.points[1]).toEqual([0.6, 0.08])
    expect(c.options!.rooms![1]!.points[0]).toEqual([0.6, 0.08])
  })

  it('scales the plan from one measured wall', async () => {
    const c = card({ rooms: [room()] })
    await mount(c)
    await press(document.body.querySelector('[data-at="room-0"]')!)
    const real = get<HTMLInputElement>('plan-real')
    expect(real.value).toBe('4')
    real.value = '6'
    real.dispatchEvent(new Event('change'))
    expect(c.options!.width_m).toBe(15)
  })

  it('stands furniture against the wall, sizes it and turns it back with undo', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const c = card({ rooms: [room()] })
    await mount(c)
    await press(get('shelf-furniture'))
    await press(get('make-bookcase'))
    await drag(get('planner-stage'), [140, 400], [140, 400])
    const f = c.options!.furniture![0]!
    expect(f.turn).toBe(270)
    const width = get<HTMLInputElement>('set-width')
    expect(width.value).toBe('1')
    width.value = '2.4'
    width.dispatchEvent(new Event('change'))
    expect(f.width).toBe(2.4)
    await nextTick()
    vi.advanceTimersByTime(400)
    await nextTick()
    document.body.querySelector<HTMLButtonElement>('[aria-label="Undo"]')!.click()
    await nextTick()
    // Its size first, then the shelf itself.
    expect(c.options!.furniture).toEqual([{ kind: 'bookcase', turn: 270, x: 0.124, y: 0.5333 }])
    document.body.querySelector<HTMLButtonElement>('[aria-label="Undo"]')!.click()
    expect(c.options!.furniture).toEqual([])
    expect(saves(c)).toEqual([])
  })

  it('finds a piece by its style, and changes the style where it stands', async () => {
    const c = card({ rooms: [room()] })
    await mount(c)
    await press(get('shelf-furniture'))
    const find = document.body.querySelector<HTMLInputElement>('[data-testid="planner"] input[type="search"]')!
    find.value = 'corner'
    find.dispatchEvent(new Event('input'))
    await nextTick()
    expect(document.body.querySelectorAll('[data-testid^="make-"]')).toHaveLength(1)
    await press(get('make-sofa-corner'))
    await drag(get('planner-stage'), [300, 400], [300, 400])
    const f = c.options!.furniture![0]!
    expect(f).toMatchObject({ kind: 'sofa', style: 'corner' })
    expect(get<HTMLInputElement>('set-width').value).toBe('2.8')
    await press(get('style-modern'))
    expect(f).toMatchObject({ kind: 'sofa', style: 'modern' })
    expect(get<HTMLInputElement>('set-width').value).toBe('2.2')
    expect(saves(c)).toEqual([])
  })

  it('gives a device the body picked for it, and only what differs is kept', async () => {
    const c = card({ rooms: [room()], items: [{ entity: 'light.lamp', x: 0.2, y: 0.3 }, { entity: 'switch.plug', x: 0.3, y: 0.3 }] })
    await mount(c)
    await press(document.body.querySelector('[data-at="item-0"]')!)
    const chip = (name: string) => [...document.body.querySelectorAll<HTMLButtonElement>('[data-testid="plan-styles"] button')].find((b) => b.textContent === name)!
    await press(chip('Row of pendants'))
    expect(c.options!.items![0]!.body).toEqual({ kind: 'lamp', style: 'pendant-row' })
    await press(document.body.querySelector('[data-at="item-1"]')!)
    const body = get<HTMLSelectElement>('plan-body')
    expect(body.value).toBe('')
    body.value = 'lamp'
    body.dispatchEvent(new Event('change'))
    await nextTick()
    expect(c.options!.items![1]!.body).toEqual({ kind: 'lamp' })
    expect(saves(c)).toEqual([])
  })

  it('works from the keyboard: placed at once, moved by the arrows, taken off with Delete', async () => {
    const c = card({ rooms: [room()] })
    await mount(c)
    await press(get('shelf-furniture'))
    get('make-chair').click()
    await nextTick()
    await nextTick()
    const chair = document.body.querySelector<HTMLElement>('[data-at="furniture-0"]')!
    expect(document.activeElement).toBe(chair)
    const x = c.options!.furniture![0]!.x
    chair.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    expect(c.options!.furniture![0]!.x).toBeCloseTo(x + 0.01)
    chair.dispatchEvent(new KeyboardEvent('keydown', { key: 'Delete', bubbles: true, cancelable: true }))
    expect(c.options!.furniture).toEqual([])
    get('planner-done').click()
    expect(closed).toBe(1)
  })

  it('has nothing axe can find', async () => {
    const c = card({ rooms: [room()], openings: [{ kind: 'door', x: 0.3, y: 0.2 }], furniture: [{ kind: 'sofa', x: 0.3, y: 0.5 }], items: [{ entity: 'light.lamp', x: 0.2, y: 0.3 }] })
    const el = await mount(c)
    const check = async () => {
      const r = await axe.run(el, { rules: { 'color-contrast': { enabled: false }, region: { enabled: false } }, resultTypes: ['violations'] })
      expect(r.violations.flatMap((v) => v.nodes.map((n) => `${v.id}: ${n.target.join(' ')}`))).toEqual([])
    }
    await check()
    for (const at of ['room-0', 'opening-0', 'furniture-0', 'item-0']) {
      await press(el.querySelector(`[data-at="${at}"]`)!)
      await check()
    }
  })
})
