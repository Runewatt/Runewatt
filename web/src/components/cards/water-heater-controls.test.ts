import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import WaterHeaterExtras from './WaterHeaterExtras.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: false }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'water_heater.test', state: 'eco', attributes: {
  supported_features: 11, min_temp: 43, max_temp: 60, temperature: 50, current_temperature: 45,
  operation_list: ['eco', 'gas', 'off'], operation_mode: 'eco', temperature_unit: '°C',
}, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.stale = false; state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(WaterHeaterExtras, props) }); app.mount(el); await flush()
  return { el, props }
}
function input(el: HTMLElement, value: string) {
  const i = el.querySelector('input')!; i.value = value; i.dispatchEvent(new Event('input', { bubbles: true }))
}
function submit(el: HTMLElement) { el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })) }

it('validates temperatures and keeps mode and temperature reports authoritative', async () => {
  const { el } = await mount()
  expect(el.textContent).toContain('45°C')
  for (const value of ['70', '42', '', 'NaN']) { input(el, value); submit(el); await flush() }
  expect(state.callService).not.toHaveBeenCalled()
  input(el, '50.5'); submit(el); await flush()
  expect(state.callService.mock.calls[0]).toEqual(['water_heater', 'set_temperature', { temperature: 50.5 }, { entity_id: 'water_heater.test' }])
  expect(el.querySelector('input')!.value).toBe('50')
  const select = el.querySelector('select')!; select.value = 'gas'; select.dispatchEvent(new Event('change', { bubbles: true })); await flush()
  expect(state.callService.mock.calls[1]).toEqual(['water_heater', 'set_operation_mode', { operation_mode: 'gas' }, { entity_id: 'water_heater.test' }])
  expect(select.value).toBe('eco')
})

it('handles unknown readings, navigation, pending failure and unavailable state', async () => {
  const e = entity(); e.state = 'unknown'; e.attributes.temperature = null; e.attributes.current_temperature = null; e.attributes.operation_mode = null
  const { el, props } = await mount(e)
  expect(el.querySelector('input')!.value).toBe(''); expect(el.textContent).not.toContain('0°C')
  input(el, '55'); props.entity = { ...entity(), entity_id: 'water_heater.other' }; await flush()
  expect(el.querySelector('input')!.value).toBe('50')
  let reject!: (error: Error) => void
  state.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  el.querySelectorAll<HTMLButtonElement>('.power button')[1]!.click(); await flush()
  expect(state.callService.mock.calls[0]).toEqual(['water_heater', 'turn_off', undefined, { entity_id: 'water_heater.other' }])
  expect(el.querySelectorAll('.power button')[1]!.getAttribute('aria-busy')).toBe('true')
  submit(el); await flush(); expect(state.callService).toHaveBeenCalledTimes(1)
  props.entity = { ...entity(), entity_id: 'water_heater.third', attributes: { ...entity().attributes, temperature: 54 } }; await flush()
  reject(new Error('lost reply')); await flush()
  expect(el.querySelector('input')!.value).toBe('54'); expect(el.querySelectorAll('.power button')[1]!.getAttribute('aria-busy')).toBeNull()
  props.entity.state = 'unavailable'; await flush(); submit(el); await flush()
  expect(state.callService).toHaveBeenCalledTimes(1)
})

it('shows read-only readings, all modes and Fahrenheit bounds without converting commands', async () => {
  const e = entity(); e.attributes.operation_list = Array.from({ length: 64 }, (_, i) => `Mode ${i}`)
  const { el, props } = await mount(e)
  expect(el.querySelectorAll('option')).toHaveLength(65)
  props.entity.attributes = { ...e.attributes, temperature_unit: '°F', min_temp: 110, max_temp: 140, temperature: 120, current_temperature: 100 }
  await flush(); expect(el.querySelector('input')!.min).toBe('110'); expect(el.textContent).toContain('100°F')
  input(el, '125.5'); submit(el); await flush()
  expect(state.callService.mock.calls[0]![2]).toEqual({ temperature: 125.5 })
  props.entity.attributes.supported_features = 0; await flush()
  expect(el.querySelector('input')).toBeNull(); expect(el.querySelector('select')).toBeNull(); expect(el.querySelector('button')).toBeNull()
  expect(el.textContent).toContain('120°F')
})

it('blocks commands when the connection is stale', async () => {
  state.stale = true
  const { el } = await mount()
  input(el, '55'); submit(el); await flush()
  expect(el.querySelector('fieldset')!.disabled).toBe(true); expect(state.callService).not.toHaveBeenCalled()
})
