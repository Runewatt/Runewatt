import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { Card } from '../types'
import type { HassEntity } from '@/ha/types'

// The card reads entities, areas and floors from the store and calls services through it, and
// gets its picture from the dashboards store: stand-ins for both.
const hass = vi.hoisted(() => ({
  mode: 'live',
  entities: {} as Record<string, HassEntity>,
  areas: [] as { area_id: string; name: string; floor_id?: string | null }[],
  floors: [] as { floor_id: string; name: string; level: number | null }[],
  areaGroups: { groups: new Map<string, HassEntity[]>(), ungrouped: [] as HassEntity[] },
  callService: vi.fn((..._args: unknown[]) => Promise.resolve()),
  pending: (_id: string) => false,
}))
const dash = vi.hoisted(() => ({ resolveAsset: vi.fn((_ref: string): string | null => 'blob:plan'), list: [], current: null }))
vi.mock('@/stores/hass', () => ({ useHass: () => hass }))
vi.mock('../store', () => ({ useDashboards: () => dash }))
// The house itself needs a graphics card; here it only says what it was given, and can give up.
const house = vi.hoisted(() => ({ props: null as Record<string, unknown> | null, fail: null as ((why: string) => void) | null, zoomed: [] as number[] }))
vi.mock('../plan3d/Plan3d.vue', () => ({
  __esModule: true,
  default: {
    props: { opt: Object, ratio: Number, items: Array, rooms: Array },
    emits: ['failed'],
    setup(p: Record<string, unknown>, { emit, expose }: { emit: (e: string, why: string) => void; expose: (o: object) => void }) {
      house.props = p
      house.fail = (why) => emit('failed', why)
      expose({ zoom: (by: number) => house.zoomed.push(by) })
      return () => h('div', { 'data-testid': 'plan-3d' })
    },
  },
}))
vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }) }))
import axe from 'axe-core'
import { useUi } from '@/stores/ui'
import FloorplanCard from './FloorplanCard.vue'

/** What axe finds (as a11y.test.ts checks pages, without the rules that need real layout). */
async function axeFinds(el: Element): Promise<string[]> {
  const off = { 'color-contrast': { enabled: false }, region: { enabled: false } }
  const r = await axe.run(el, { rules: off, resultTypes: ['violations'] })
  return r.violations.flatMap((v) => v.nodes.map((n) => `${v.id}: ${n.target.join(' ')}`))
}

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity => ({
  entity_id,
  state,
  attributes,
  last_changed: '',
  last_updated: '',
  context: { id: '', parent_id: null, user_id: null },
})

const ASSET = `asset:${'c'.repeat(64)}`
let app: App | undefined

beforeEach(() => {
  setActivePinia(createPinia())
  hass.mode = 'live'
  hass.entities = {
    'light.kitchen': ent('light.kitchen', 'on', { friendly_name: 'Kitchen pendants', color_mode: 'rgb', rgb_color: [255, 120, 0], brightness: 128 }),
    'light.hall': ent('light.hall', 'off', { friendly_name: 'Hall light' }),
    'sensor.living_temp': ent('sensor.living_temp', '26.5', { friendly_name: 'Living temperature', device_class: 'temperature', unit_of_measurement: '°C' }),
    'binary_sensor.hall_motion': ent('binary_sensor.hall_motion', 'on', { friendly_name: 'Hall motion', device_class: 'motion' }),
    'lock.front': ent('lock.front', 'locked', { friendly_name: 'Front door' }),
  }
  hass.areas = [
    { area_id: 'kitchen', name: 'Kitchen', floor_id: 'ground' },
    { area_id: 'living', name: 'Living room', floor_id: 'ground' },
    { area_id: 'hall', name: 'Hall', floor_id: 'ground' },
  ]
  hass.floors = [{ floor_id: 'ground', name: 'Ground floor', level: 0 }]
  hass.areaGroups.groups = new Map([
    ['kitchen', [hass.entities['light.kitchen']!]],
    ['living', [hass.entities['sensor.living_temp']!]],
    ['hall', [hass.entities['light.hall']!, hass.entities['binary_sensor.hall_motion']!]],
  ])
  dash.resolveAsset.mockReset().mockImplementation(() => 'blob:plan')
})
afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.innerHTML = ''
  vi.clearAllMocks()
})

const square = (x: number, y: number): [number, number][] => [
  [x, y],
  [x + 0.3, y],
  [x + 0.3, y + 0.3],
  [x, y + 0.3],
]

function plan(over: Partial<NonNullable<Card['options']>> = {}): Card {
  return reactive<Card>({
    id: 'plan',
    type: 'floorplan',
    w: 4,
    h: 4,
    options: {
      asset: ASSET,
      floor: 'ground',
      items: [
        { entity: 'light.kitchen', x: 0.7, y: 0.3 },
        { entity: 'sensor.living_temp', x: 0.2, y: 0.2 },
        { entity: 'lock.front', x: 0.4, y: 0.9, label: 'Door', show: 'name', hold_action: { action: 'more-info' } },
        { entity: 'light.gone', x: 0.5, y: 0.5 },
      ],
      rooms: [
        { area: 'kitchen', points: square(0.6, 0.1) },
        { area: 'living', points: square(0.1, 0.1), tint: 'temperature' },
        { area: 'hall', points: square(0.3, 0.6), tint: 'motion' },
      ],
      ...over,
    },
  })
}

async function mount(card: Card) {
  const el = document.createElement('div')
  document.body.append(el)
  app = createApp({ render: () => h(FloorplanCard, { card }) }).use(createPinia())
  app.mount(el)
  await nextTick()
  return el
}

describe('the floor plan card', () => {
  it('shows its picture from the picture library only, under the floor’s name', async () => {
    const el = await mount(plan())
    expect(dash.resolveAsset).toHaveBeenCalledWith(ASSET)
    expect(el.querySelector('img.picture')!.getAttribute('src')).toBe('blob:plan')
    expect(el.querySelector('.dcard-title')!.textContent).toBe('Ground floor')
    // Anything but the blob: URL the app made from the server's bytes is never loaded.
    dash.resolveAsset.mockImplementation(() => 'https://elsewhere.example/plan.png')
    app!.unmount()
    const again = await mount(plan())
    expect(again.querySelector('img')).toBeNull()
    // Its rooms are drawn as the plan instead.
    expect(again.querySelectorAll('svg.plan .floor')).toHaveLength(3)
  })

  it('makes every device a named button saying what it reads', async () => {
    const el = await mount(plan())
    const pins = [...el.querySelectorAll('.pins [role="button"]')]
    expect(pins).toHaveLength(4)
    const names = pins.map((p) => p.querySelector('.visually-hidden')!.textContent)
    expect(names[0]).toBe('Kitchen pendants: 50%')
    expect(names[1]).toMatch(/^Living temperature: 26\.5/)
    expect(names[2]).toBe('Door: Locked')
    // A light toggles, so it says whether it's on.
    expect(pins[0]!.getAttribute('aria-pressed')).toBe('true')
    // A device that's gone is still there, and says so.
    expect(names[3]).toBe('light.gone: Not found')
    // Placed where the plan says, as fractions of the picture.
    const at = (el.querySelectorAll('.pin-at')[0] as HTMLElement).style
    expect([at.left, at.top]).toEqual(['70%', '30%'])
  })

  it('lets a light glow in its color as bright as it is, and a sensor show its value', async () => {
    const el = await mount(plan())
    const [light, sensor, door] = [...el.querySelectorAll<HTMLElement>('.pin')]
    expect(light!.classList.contains('lit')).toBe(true)
    expect(light!.style.getPropertyValue('--lamp')).toBe('rgb(255 120 0)')
    expect(Number(light!.style.getPropertyValue('--level'))).toBeCloseTo(0.5, 1)
    expect(sensor!.querySelector('.txt')!.textContent).toMatch(/26\.5/)
    expect(door!.querySelector('.txt')!.textContent).toBe('Door')
    // The visible words are for the eye; the button's name already says them.
    expect(sensor!.querySelector('.txt')!.getAttribute('aria-hidden')).toBe('true')
    // A light shows no words unless asked.
    expect(light!.querySelector('.txt')).toBeNull()
  })

  it('tints rooms by their lights, motion and warmth', async () => {
    const el = await mount(plan())
    const rooms = [...el.querySelectorAll<SVGPolygonElement>('polygon.room')]
    expect(rooms.map((r) => [...r.classList].filter((c) => c !== 'room'))).toEqual([['lights'], ['heat'], ['motion']])
    expect(rooms[0]!.getAttribute('points')).toBe('60,10 90,10 90,40 60,40')
    expect(el.querySelector('svg.rooms')!.getAttribute('aria-hidden')).toBe('true')
    expect(el.querySelector('.temp')!.textContent!.trim()).toBe('26.5°C')
    // The lights go off: the kitchen goes clear.
    hass.entities['light.kitchen'] = ent('light.kitchen', 'off', { friendly_name: 'Kitchen pendants' })
    hass.areaGroups.groups.set('kitchen', [hass.entities['light.kitchen']])
    app!.unmount()
    const again = await mount(plan())
    expect(again.querySelector('polygon.room')!.classList.contains('none')).toBe(true)
  })

  it('does what a tap and a hold say', async () => {
    const el = await mount(plan())
    const pins = [...el.querySelectorAll<HTMLElement>('.pins [role="button"]')]
    pins[0]!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    expect(hass.callService).toHaveBeenCalledWith('light', 'toggle', undefined, { entity_id: 'light.kitchen' }, expect.anything())
    pins[1]!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    expect(useUi().drawerEntity).toBe('sensor.living_temp')
  })

  it('is a list on request, and the only view with no picture and no rooms', async () => {
    const el = await mount(plan())
    const toggle = el.querySelector<HTMLButtonElement>('.head [aria-pressed]')!
    expect(toggle.getAttribute('aria-label')).toBe('Show as a list')
    toggle.click()
    await nextTick()
    expect(toggle.getAttribute('aria-pressed')).toBe('true')
    expect(el.querySelector('.viewport')).toBeNull()
    const rows = [...el.querySelectorAll('.rows [role="button"]')]
    expect(rows.map((r) => r.querySelector('.rn')!.textContent)).toEqual(['Kitchen pendants', 'Living temperature', 'Door', 'light.gone'])
    // The rooms' tints, in words.
    expect([...el.querySelectorAll('.notes li')].map((l) => l.textContent!.replace(/\s+/g, ' ').trim())).toEqual(['Kitchen Lights on', 'Living room 26.5°C', 'Hall Motion'])

    app!.unmount()
    // With no picture, its rooms are the plan: floors with walls and the rooms' names.
    const drawn = await mount(plan({ asset: undefined }))
    expect(drawn.querySelector('img')).toBeNull()
    expect(drawn.querySelectorAll('svg.plan .floor')).toHaveLength(3)
    expect([...drawn.querySelectorAll('.rname')].map((r) => r.textContent!.trim())).toEqual(['Kitchen', 'Living room26.5°C', 'Hall'])
    expect(drawn.querySelector('.rtemp')!.textContent).toBe('26.5°C')
    expect(drawn.querySelectorAll('.pins [role="button"]')).toHaveLength(4)
    app!.unmount()
    const bare = await mount(plan({ asset: undefined, rooms: [] }))
    expect(bare.querySelector('.viewport')).toBeNull()
    expect(bare.querySelector('.head [aria-pressed]')).toBeNull()
    expect(bare.querySelectorAll('.rows [role="button"]')).toHaveLength(4)
  })

  it('says what to do when there is nothing on it yet', async () => {
    const el = await mount(plan({ asset: undefined, items: [], rooms: [] }))
    expect(el.querySelector('.empty')!.textContent).toContain('Add a picture of your home')
  })

  it('has nothing axe can find, as a plan and as a list', async () => {
    const el = await mount(plan())
    expect(await axeFinds(el)).toEqual([])
    el.querySelector<HTMLButtonElement>('.head [aria-pressed]')!.click()
    await nextTick()
    expect(await axeFinds(el)).toEqual([])
  })

  it('zooms in steps, and back', async () => {
    const el = await mount(plan())
    const [out, inn] = [...el.querySelectorAll<HTMLButtonElement>('.head .tool')]
    expect(out!.disabled).toBe(true)
    inn!.click()
    await nextTick()
    expect((el.querySelector('.stage') as HTMLElement).style.getPropertyValue('--zoom')).toBe('1.5')
    expect(el.querySelector('.viewport')!.classList.contains('zoomed')).toBe(true)
    out!.click()
    await nextTick()
    expect((el.querySelector('.stage') as HTMLElement).style.getPropertyValue('--zoom')).toBe('1')
  })

  const threeD = (el: Element) => el.querySelector<HTMLButtonElement>('[data-testid="plan-in-3d"]')
  const inHouse = (el: Element) => vi.waitFor(() => expect(el.querySelector('[data-testid="plan-3d"]')).toBeTruthy())

  it('opens in 3D when it says so, and switches either way', async () => {
    const el = await mount(plan({ in_3d: true }))
    await inHouse(el)
    expect(el.querySelector('.viewport')).toBeNull()
    expect((house.props!.rooms as { name: string }[]).map((r) => r.name)).toEqual(['Kitchen', 'Living room', 'Hall'])
    el.querySelector<HTMLButtonElement>('[aria-label="Zoom in"]')!.click()
    expect(house.zoomed.at(-1)).toBeGreaterThan(1)
    threeD(el)!.click()
    await nextTick()
    expect(el.querySelector('.viewport')).toBeTruthy()
    app!.unmount()
    const flat = await mount(plan())
    expect(threeD(flat)!.getAttribute('aria-pressed')).toBe('false')
    threeD(flat)!.click()
    await inHouse(flat)
    app!.unmount()
    // With no rooms there's nothing to raise.
    expect(threeD(await mount(plan({ rooms: [], in_3d: true })))).toBeNull()
  })

  it('goes back to the flat plan where 3D is slow, and remembers it on this screen', async () => {
    localStorage.clear()
    const el = await mount(plan({ in_3d: true }))
    await inHouse(el)
    house.fail!('slow')
    await nextTick()
    expect(el.querySelector('.viewport')).toBeTruthy()
    expect(el.querySelector('.why')!.textContent).toContain('3D ran slowly')
    app!.unmount()
    const again = await mount(plan({ in_3d: true }))
    expect(again.querySelector('.viewport')).toBeTruthy()
    // Asked to try again, it does, and forgets it was slow.
    again.querySelector<HTMLButtonElement>('.why button')!.click()
    await inHouse(again)
    expect(again.querySelector('.why')).toBeNull()
    house.fail!('none')
    await nextTick()
    expect(again.querySelector('.why')!.textContent).toContain("can't show the plan in 3D")
    app!.unmount()
    const third = await mount(plan({ in_3d: true }))
    await inHouse(third)
  })
})
