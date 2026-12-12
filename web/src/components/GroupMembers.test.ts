import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import type { HassEntity } from '@/ha/types'
import GroupMembers from './GroupMembers.vue'
const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown>, open: vi.fn(), call: vi.fn() }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
vi.mock('@/stores/ui', () => ({ useUi: () => ({ openEntity: mock.open }) }))
vi.mock('./Icon.vue', () => ({ default: { template: '<span />' } }))
let app: App | undefined
function entity(id: string, name: string, attrs: Record<string, unknown> = {}): HassEntity {
  return { entity_id: id, state: 'on', attributes: { friendly_name: name, ...attrs }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }
}
function mount(group: HassEntity, entities: Record<string, HassEntity>) {
  const state = reactive({ group, entities })
  mock.open.mockReset(); mock.call.mockReset()
  mock.store = reactive({ entities: state.entities, areaName: () => undefined, callService: mock.call })
  const el = document.createElement('div'); document.body.append(el)
  app = createApp({ render: () => h(GroupMembers, { entity: state.group }) }); app.mount(el)
  return { el, state }
}
afterEach(() => { app?.unmount(); app = undefined; document.body.replaceChildren() })
it('opens the exact member and follows live state/removal without issuing commands', async () => {
  const { el, state } = mount(entity('switch.group', 'Group', { mqtt_group: true, entity_id: ['switch.one', 'switch.two'] }), {
    'switch.one': entity('switch.one', 'Kitchen'), 'switch.two': entity('switch.two', 'Hall'),
  })
  const buttons = el.querySelectorAll('button')
  expect(buttons).toHaveLength(2); buttons[1]!.click()
  expect(mock.open).toHaveBeenCalledWith('switch.two'); expect(mock.call).not.toHaveBeenCalled()
  state.entities['switch.one']!.state = 'unavailable'; await nextTick()
  expect(el.querySelector('button')!.textContent).toContain('Unavailable')
  delete state.entities['switch.two']; await nextTick()
  expect(el.querySelectorAll('button')).toHaveLength(1)
  expect(el.textContent).toContain('not available to view here')
})
it('deduplicates members, excludes itself and foreign domains, and does not expose hidden member IDs', () => {
  const { el } = mount(entity('light.group', 'Group', { mqtt_group: true, mqtt_group_unresolved: 1, entity_id: ['light.one', 'light.one', 'light.group', 'lock.foreign', 'light.secret', null] }), {
    'light.one': entity('light.one', 'Desk'), 'lock.foreign': entity('lock.foreign', 'Front lock'),
  })
  expect(el.querySelectorAll('button')).toHaveLength(1)
  expect(el.textContent).toContain('Desk'); expect(el.textContent).not.toContain('secret')
  expect(el.textContent).not.toContain('Front lock')
  expect(el.textContent).toContain('not been discovered')
})
it('renders every known member immediately and clears the section when the declaration is removed', async () => {
  const entities = Object.fromEntries(Array.from({ length: 200 }, (_, i) => [`sensor.m${i}`, entity(`sensor.m${i}`, `Meter ${i}`)]))
  const { el, state } = mount(entity('sensor.group', 'Group', { mqtt_group: true, entity_id: Object.keys(entities) }), entities)
  expect(el.querySelectorAll('button')).toHaveLength(200)
  state.group = entity('sensor.group', 'Group'); await nextTick()
  expect(el.querySelector('section')).toBeNull()
})
it('distinguishes empty declarations from a bounded-list error', async () => {
  const { el, state } = mount(entity('switch.group', 'Group', { mqtt_group: true, entity_id: [] }), {})
  expect(el.textContent).toContain('No members are assigned')
  state.group.attributes.mqtt_group_error = 'This group is too large to display.'; await nextTick()
  expect(el.querySelector('[role="status"]')?.textContent).toContain('too large')
  expect(el.textContent).not.toContain('No members are assigned')
})
