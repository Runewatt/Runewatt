import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, ref, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { discoveredActions, chooseAction, actionKey } from './deviceTriggers'
import { kindOf, describeTrigger } from './model'
import type { Block } from './types'
import type { EntityRegistryEntry } from '@/ha/registry'
import type { HassEntities } from '@/ha/types'
import DeviceTriggerPicker from '@/components/automations/DeviceTriggerPicker.vue'
import { useHass } from '@/stores/hass'

const definition = { domain: 'mqtt', type: 'action', subtype: 'left_click' }
const entry = (id = 'event.remote', device = 'remote'): EntityRegistryEntry => ({ entity_id: id, device_id: device, platform: 'runewatt.mqtt', unique_id: id, name: null, icon: null, area_id: null, disabled_by: null, hidden_by: null })
const states = (definitions: unknown[] = [definition]): HassEntities => ({ 'event.remote': { entity_id: 'event.remote', state: 'unknown', attributes: { device_triggers: definitions }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } } })
let mounted: App | undefined
afterEach(() => { mounted?.unmount(); mounted = undefined; document.body.innerHTML = ''; vi.restoreAllMocks() })

it('uses only registered enabled event entities and bounded valid action definitions', () => {
  const registry = [entry(), entry(), entry('sensor.fake'), { ...entry(), disabled_by: 'user' }]
  expect(discoveredActions(registry, states([definition, definition, {}, { ...definition, subtype: '\u0000' }, { ...definition, type: 'é'.repeat(128) }]))).toHaveLength(1)
  expect(discoveredActions([entry('event.remote', '')], states())).toEqual([])
  expect(discoveredActions([entry()], states(Array(257).fill(definition)))).toEqual([])
  const selected = chooseAction({ trigger: 'device', id: 'button', entity_id: 'light.old', for: 4 }, discoveredActions([entry()], states())[0]!)
  expect(selected).toEqual({ trigger: 'device', id: 'button', device_id: 'remote', ...definition })
  expect(kindOf('triggers', selected)).toBe('device_event')
  expect(describeTrigger(selected, (x) => x)).toContain('left click')
})

it('selects a real device action and preserves unavailable saved choices', async () => {
  const pinia = createPinia(); setActivePinia(pinia)
  const hass = useHass(); hass.registry = [entry()]
  const live = ref(states()); vi.spyOn(hass, 'entities', 'get').mockImplementation(() => live.value)
  const block = ref<Block>({ trigger: 'device', domain: 'mqtt' })
  const el = document.createElement('div'); document.body.appendChild(el)
  mounted = createApp({ render: () => h(DeviceTriggerPicker, { block: block.value, name: () => 'Kitchen remote', onUpdate: (value: Block) => { block.value = value } }) }).use(pinia)
  mounted.mount(el)
  const selects = el.querySelectorAll('select')
  expect(selects[1]!.disabled).toBe(true)
  selects[0]!.value = 'remote'; selects[0]!.dispatchEvent(new Event('change')); await nextTick()
  selects[1]!.value = actionKey(definition); selects[1]!.dispatchEvent(new Event('change')); await nextTick()
  expect(block.value).toEqual({ trigger: 'device', device_id: 'remote', ...definition })
  live.value = {}; await nextTick()
  expect(selects[0]!.value).toBe('remote'); expect(selects[1]!.value).toBe(actionKey(definition))
  expect(el.textContent).toContain('not currently discovered')
  expect(block.value.subtype).toBe('left_click')
})

it('finds the device an automation names by the id it had before it was joined into another', async () => {
  const pinia = createPinia(); setActivePinia(pinia)
  const hass = useHass(); hass.registry = [entry('event.remote', 'tv')]
  hass.devices = [{ id: 'tv', name: 'TV', former_ids: ['remote'] }]
  vi.spyOn(hass, 'entities', 'get').mockImplementation(() => states())
  const block = ref<Block>({ trigger: 'device', device_id: 'remote', ...definition })
  const el = document.createElement('div'); document.body.appendChild(el)
  mounted = createApp({ render: () => h(DeviceTriggerPicker, { block: block.value, name: () => 'Living room TV', onUpdate: (value: Block) => { block.value = value } }) }).use(pinia)
  mounted.mount(el); await nextTick()
  const selects = el.querySelectorAll('select')
  expect(selects[0]!.value).toBe('tv'); expect(selects[1]!.value).toBe(actionKey(definition))
  expect(el.textContent).not.toContain('not currently discovered')
  expect(el.textContent).not.toContain('Unavailable device')
  // The saved automation keeps the id it has; it still works.
  expect(block.value.device_id).toBe('remote')
})
