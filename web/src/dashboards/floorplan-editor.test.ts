import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { HassEntity } from '@/ha/types'
import type { Card } from './types'

const hass = vi.hoisted(() => ({
  mode: 'live',
  entities: {} as Record<string, HassEntity>,
  entityList: [] as HassEntity[],
  areas: [] as { area_id: string; name: string; floor_id?: string | null }[],
  floors: [] as { floor_id: string; name: string; level: number | null }[],
  areaGroups: { groups: new Map<string, HassEntity[]>(), ungrouped: [] as HassEntity[] },
  services: { light: { toggle: {} }, lock: { lock: {} } } as Record<string, Record<string, unknown>>,
}))
const dash = vi.hoisted(() => ({ resolveAsset: vi.fn((_ref: string): string | null => 'blob:plan'), list: [], current: null }))
const picked = vi.hoisted(() => ({ props: null as Record<string, unknown> | null }))
vi.mock('@/stores/hass', () => ({ useHass: () => hass }))
vi.mock('./store', () => ({ useDashboards: () => dash }))
vi.mock('@/components/IconPicker.vue', () => ({ default: { render: () => null } }))
// The picture field has its own tests (picturePicker.test.ts); here only what the plan asks of it.
vi.mock('./PicturePicker.vue', () => ({
  default: {
    props: { modelValue: String, drawings: Boolean, noneLabel: String },
    emits: ['pick'],
    setup(p: Record<string, unknown>, { emit }: { emit: (e: string, v: string | null) => void }) {
      picked.props = p
      return () => h('button', { type: 'button', 'data-testid': 'pick', onClick: () => emit('pick', `asset:${'d'.repeat(64)}`) }, 'Pick')
    },
  },
}))
import axe from 'axe-core'
import FloorplanFields from './FloorplanFields.vue'
import { validateDashboard } from './model'
import type { Dashboard } from './types'

const ent = (entity_id: string, state: string, friendly_name: string): HassEntity => ({
  entity_id,
  state,
  attributes: { friendly_name },
  last_changed: '',
  last_updated: '',
  context: { id: '', parent_id: null, user_id: null },
})

let app: App | undefined
beforeEach(() => {
  const list = [ent('light.bedroom', 'off', 'Bedroom light'), ent('light.kitchen', 'on', 'Kitchen light'), ent('lock.front', 'locked', 'Front door'), ent('person.alex', 'home', 'Alex')]
  hass.entities = Object.fromEntries(list.map((e) => [e.entity_id, e]))
  hass.entityList = list
  hass.areas = [
    { area_id: 'kitchen', name: 'Kitchen', floor_id: 'ground' },
    { area_id: 'bedroom', name: 'Bedroom', floor_id: 'upstairs' },
  ]
  hass.floors = [
    { floor_id: 'upstairs', name: 'Upstairs', level: 1 },
    { floor_id: 'ground', name: 'Ground floor', level: 0 },
  ]
  hass.areaGroups.groups = new Map([
    ['kitchen', [list[1]!]],
    ['bedroom', [list[0]!]],
  ])
  picked.props = null
})
afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.innerHTML = ''
})

async function mount(card: Card) {
  const el = document.createElement('div')
  document.body.append(el)
  setActivePinia(createPinia())
  app = createApp({ render: () => h(FloorplanFields, { card }) }).use(createPinia())
  app.mount(el)
  await nextTick()
  return el
}
const key = (el: Element, k: string, shiftKey = false) => el.dispatchEvent(new KeyboardEvent('keydown', { key: k, shiftKey, bubbles: true, cancelable: true }))
const saves = (card: Card) => validateDashboard({ format: 1, id: 'd', title: 'D', sections: [{ id: 's', cards: [card] }] } as Dashboard)

describe('the floor plan editor', () => {
  it('takes SVG drawings for its picture, and picks one', async () => {
    const card = reactive<Card>({ id: 'p', type: 'floorplan', w: 4, h: 4, options: { floor: 'ground' } })
    const el = await mount(card)
    expect(picked.props).toMatchObject({ drawings: true, noneLabel: 'No picture' })
    el.querySelector<HTMLButtonElement>('[data-testid="pick"]')!.click()
    expect(card.options!.asset).toBe(`asset:${'d'.repeat(64)}`)
    // Floors from the lowest up.
    const floors = [...el.querySelectorAll<HTMLOptionElement>('[data-testid="plan-floor"] option')].map((o) => o.textContent)
    expect(floors).toEqual(['Any floor', 'Ground floor', 'Upstairs'])
  })

  it('offers the floor’s devices first and places one, moved by the keys and taken off with Delete', async () => {
    const card = reactive<Card>({ id: 'p', type: 'floorplan', w: 4, h: 4, options: { floor: 'ground' } })
    const el = await mount(card)
    const offered = [...el.querySelectorAll('[data-testid="plan-palette"] li .pn')].map((s) => s.textContent)
    expect(offered).toEqual(['Kitchen light', 'Bedroom light', 'Front door'])
    el.querySelector<HTMLButtonElement>('[data-testid="plan-palette"] li button')!.click()
    await nextTick()
    await nextTick()
    expect(card.options!.items).toEqual([{ entity: 'light.kitchen', x: 0.5, y: 0.5 }])
    const pin = el.querySelector<HTMLButtonElement>('[data-testid="plan-pin"]')!
    expect(document.activeElement).toBe(pin)
    expect(pin.getAttribute('aria-label')).toBe('Kitchen light, 50% across, 50% down')
    expect(pin.getAttribute('aria-pressed')).toBe('true')
    // Placed devices leave the list.
    expect([...el.querySelectorAll('[data-testid="plan-palette"] li .pn')].map((s) => s.textContent)).not.toContain('Kitchen light')
    key(pin, 'ArrowRight')
    key(pin, 'ArrowUp', true)
    await nextTick()
    expect(card.options!.items![0]).toMatchObject({ x: 0.51, y: 0.45 })
    expect(pin.getAttribute('aria-label')).toBe('Kitchen light, 51% across, 45% down')
    expect(el.querySelector('[role="status"]')!.textContent).toBe('51% across, 45% down')
    // Nothing goes off the picture.
    for (let i = 0; i < 30; i++) key(pin, 'ArrowLeft', true)
    expect(card.options!.items![0]!.x).toBe(0)
    // Two added in the middle don't hide each other.
    el.querySelector<HTMLButtonElement>('[data-testid="plan-palette"] li button')!.click()
    await nextTick()
    el.querySelector<HTMLButtonElement>('[data-testid="plan-palette"] li button')!.click()
    await nextTick()
    const spots = card.options!.items!.slice(1).map((i) => [i.x, i.y])
    expect(spots).toEqual([
      [0.5, 0.5],
      [0.54, 0.54],
    ])
    expect(saves(card).ok).toBe(true)
    key(el.querySelector('[data-testid="plan-pin"]')!, 'Delete')
    await nextTick()
    expect(card.options!.items!.map((i) => i.entity)).toEqual(['light.bedroom', 'lock.front'])
    expect(el.querySelector('[role="status"]')!.textContent).toBe('Kitchen light removed')
  })

  it('sets a device’s label, what it shows and what a tap and hold do', async () => {
    const card = reactive<Card>({ id: 'p', type: 'floorplan', w: 4, h: 4, options: { items: [{ entity: 'lock.front', x: 0.2, y: 0.8 }] } })
    const el = await mount(card)
    expect(el.querySelector('[data-testid="plan-item"]')).toBeNull()
    el.querySelector<HTMLButtonElement>('[data-testid="plan-pin"]')!.click()
    await nextTick()
    const box = el.querySelector('[data-testid="plan-item"]')!
    const label = box.querySelector<HTMLInputElement>('input.input')!
    label.value = 'Front   door'
    label.dispatchEvent(new Event('input'))
    const show = box.querySelector<HTMLSelectElement>('select')!
    show.value = 'state'
    show.dispatchEvent(new Event('change'))
    // The same tap and hold fields as any card's.
    const hold = box.querySelectorAll<HTMLSelectElement>('.tap select')[1]!
    hold.value = 'more-info'
    hold.dispatchEvent(new Event('change'))
    await nextTick()
    expect(card.options!.items![0]).toEqual({ entity: 'lock.front', x: 0.2, y: 0.8, label: 'Front door', show: 'state', hold_action: { action: 'more-info' } })
    expect(saves(card).ok).toBe(true)
  })

  it('draws rooms over the plan for their areas, with corners moved by the keys', async () => {
    const card = reactive<Card>({ id: 'p', type: 'floorplan', w: 4, h: 4, options: { floor: 'ground' } })
    const el = await mount(card)
    el.querySelector<HTMLButtonElement>('[data-testid="plan-add-room"]')!.click()
    await nextTick()
    const room = card.options!.rooms![0]!
    expect(room.area).toBe('kitchen')
    expect(room.points).toHaveLength(4)
    expect(el.querySelectorAll('polygon.room')).toHaveLength(1)
    // Its corners are buttons while its shape is being edited.
    const corners = [...el.querySelectorAll<HTMLButtonElement>('.corner')]
    expect(corners).toHaveLength(4)
    expect(corners[0]!.getAttribute('aria-label')).toBe('Corner 1 of 4, Kitchen')
    const [x, y] = room.points[0]!
    key(corners[0]!, 'ArrowDown')
    expect(room.points[0]).toEqual([x, Math.round((y + 0.01) * 10000) / 10000])
    // A corner more, after the one chosen, and one less with Delete (never fewer than three).
    const addCorner = [...el.querySelectorAll<HTMLButtonElement>('.room-acts button')].find((b) => b.textContent === 'Add corner')!
    addCorner.click()
    await nextTick()
    expect(room.points).toHaveLength(5)
    const five = [...el.querySelectorAll<HTMLButtonElement>('.corner')]
    expect(document.activeElement).toBe(five[1])
    key(five[1]!, 'Delete')
    await nextTick()
    expect(room.points).toHaveLength(4)
    // A tint other than lights is kept; lights is the default and isn't written.
    const tint = el.querySelectorAll<HTMLSelectElement>('.room-row select')[1]!
    tint.value = 'temperature'
    tint.dispatchEvent(new Event('change'))
    expect(room.tint).toBe('temperature')
    tint.value = 'lights'
    tint.dispatchEvent(new Event('change'))
    expect(room.tint).toBeUndefined()
    // The second room takes the next area.
    el.querySelector<HTMLButtonElement>('[data-testid="plan-add-room"]')!.click()
    expect(card.options!.rooms!.map((r) => r.area)).toEqual(['kitchen', 'bedroom'])
    expect(saves(card).ok).toBe(true)
    el.querySelector<HTMLButtonElement>('[aria-label="Remove Kitchen"]')!.click()
    expect(card.options!.rooms!.map((r) => r.area)).toEqual(['bedroom'])
  })

  it('has nothing axe can find, with a device and a room being edited', async () => {
    const card = reactive<Card>({ id: 'p', type: 'floorplan', w: 4, h: 4, options: { asset: `asset:${'d'.repeat(64)}`, items: [{ entity: 'light.kitchen', x: 0.5, y: 0.5 }] } })
    const el = await mount(card)
    el.querySelector<HTMLButtonElement>('[data-testid="plan-pin"]')!.click()
    el.querySelector<HTMLButtonElement>('[data-testid="plan-add-room"]')!.click()
    await nextTick()
    expect(el.querySelectorAll('.corner')).toHaveLength(4)
    const r = await axe.run(el, { rules: { 'color-contrast': { enabled: false }, region: { enabled: false } }, resultTypes: ['violations'] })
    expect(r.violations.flatMap((v) => v.nodes.map((n) => `${v.id}: ${n.target.join(' ')}`))).toEqual([])
  })
})
