import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import VacuumRooms from './VacuumRooms.vue'
import type { HassEntity } from '@/ha/types'
import type { EntityRegistryEntry } from '@/ha/registry'

const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown> }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
let app: App | undefined
let store: { stale: boolean; edit: ReturnType<typeof vi.fn>; callService: ReturnType<typeof vi.fn>; registry: EntityRegistryEntry[]; areas: { area_id: string; name: string }[] }
const entity = (): HassEntity => ({ entity_id: 'vacuum.test', state: 'docked', attributes: {
  supported_features: 16384, segments: { '1': 'Kitchen', '2': 'Hall' },
}, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
const options = () => ({ area_mapping: { kitchen: ['1'], hall: ['2'] }, last_seen_segments: [{ id: '1', name: 'Kitchen' }, { id: '2', name: 'Hall' }] })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => {
  store = reactive({ stale: false, edit: vi.fn().mockResolvedValue(null), callService: vi.fn().mockResolvedValue(null), registry: [{ entity_id: 'vacuum.test', options: { vacuum: options() } } as unknown as EntityRegistryEntry], areas: [{ area_id: 'kitchen', name: 'Kitchen' }, { area_id: 'hall', name: 'Hall' }] })
  mock.store = store
})
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(VacuumRooms, props) }); app.mount(el); await flush()
  return { el, props }
}
function choose(el: HTMLElement, id: string, room: string) {
  const select = el.querySelector<HTMLSelectElement>(`[data-segment="${id}"]`)!
  select.value = room; select.dispatchEvent(new Event('change', { bubbles: true }))
}
function submit(el: HTMLElement) { el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })) }

it('cleans only explicitly selected saved rooms, without sending on selection', async () => {
  const { el, props } = await mount()
  expect(el.querySelector('details')!.open).toBe(false)
  expect(el.querySelectorAll('input[type=checkbox]')).toHaveLength(2)
  el.querySelector<HTMLInputElement>('input[value=hall]')!.click(); await flush()
  expect(store.callService).not.toHaveBeenCalled()
  props.entity = { ...entity(), attributes: { ...entity().attributes, battery_level: 87 } }; await flush()
  expect(el.querySelector<HTMLInputElement>('input[value=hall]')!.checked).toBe(true)
  el.querySelector<HTMLButtonElement>('[data-clean-rooms]')!.click(); await flush()
  expect(store.callService).toHaveBeenCalledWith('vacuum', 'clean_area', { cleaning_area_id: ['hall'] }, { entity_id: 'vacuum.test' })
  expect(el.querySelector<HTMLInputElement>('input[value=hall]')!.checked).toBe(false)
})

it('requires a fresh review of changed maps and saves the exact displayed snapshot', async () => {
  const { el, props } = await mount()
  props.entity.attributes.segments = { '1': 'Bedroom', '2': 'Hall' }; await flush()
  expect(el.querySelector('[data-clean-rooms]')).toBeNull()
  expect(el.querySelector('details')!.open).toBe(true)
  expect(el.querySelector<HTMLSelectElement>('[data-segment="1"]')!.value).toBe('')
  expect(el.querySelector<HTMLSelectElement>('[data-segment="2"]')!.value).toBe('hall')
  choose(el, '1', 'kitchen'); submit(el); await flush()
  expect(store.edit).toHaveBeenCalledWith({ type: 'config/entity_registry/update', entity_id: 'vacuum.test', options_domain: 'vacuum', options: {
    area_mapping: { kitchen: ['1'], hall: ['2'] }, last_seen_segments: [{ id: '1', name: 'Bedroom' }, { id: '2', name: 'Hall' }],
  } })
  // A successful request alone does not claim the registry refreshed successfully.
  expect(el.querySelector('[data-clean-rooms]')).toBeNull()
})

it('renders every segment immediately, resets navigation and guards pending or offline saves', async () => {
  const e = entity(); e.attributes.segments = Object.fromEntries(Array.from({ length: 64 }, (_, i) => [String(i), `Segment ${i}`]))
  const { el, props } = await mount(e)
  expect(el.querySelectorAll('select')).toHaveLength(64)
  let reject!: (e: Error) => void
  store.edit.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  submit(el); await flush(); expect(el.querySelector('form button')!.getAttribute('aria-busy')).toBe('true')
  submit(el); await flush(); expect(store.edit).toHaveBeenCalledTimes(1)
  reject(new Error('map changed')); await flush()
  store.stale = true; await flush(); submit(el); await flush(); expect(store.edit).toHaveBeenCalledTimes(1)
  store.stale = false; props.entity = { ...entity(), entity_id: 'vacuum.other' }; await flush()
  expect(el.querySelector<HTMLSelectElement>('[data-segment="1"]')!.value).toBe('')
  props.entity.state = 'unavailable'; await flush(); submit(el); await flush(); expect(store.edit).toHaveBeenCalledTimes(1)
})

it('requires review when a room disappears and waits when the map resets', async () => {
  const { el, props } = await mount()
  store.areas = store.areas.filter(a => a.area_id !== 'hall'); await flush()
  expect(el.querySelector('[data-clean-rooms]')).toBeNull()
  props.entity.attributes.segments = {}; await flush()
  expect(el.textContent).toContain('Waiting for the vacuum')
  expect(el.querySelector('select')).toBeNull()
})
