import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import HumidifierExtras from './HumidifierExtras.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: false }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'humidifier.test', state: 'on', attributes: {
  supported_features: 1, min_humidity: 35, max_humidity: 65, humidity: 45, current_humidity: 50,
  available_modes: ['auto', 'sleep'], mode: 'auto', action: 'drying',
}, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.stale = false; state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(HumidifierExtras, props) }); app.mount(el); await flush()
  return { el, props }
}
function input(el: HTMLElement, value: string) {
  const i = el.querySelector('input')!; i.value = value; i.dispatchEvent(new Event('input', { bubbles: true }))
}
function submit(el: HTMLElement) { el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })) }

it('validates target humidity and keeps reports authoritative while changing mode', async () => {
  const { el } = await mount()
  expect(el.textContent).toContain('50%')
  input(el, '70'); submit(el); await flush(); expect(state.callService).not.toHaveBeenCalled()
  input(el, '50.5'); submit(el); await flush()
  expect(state.callService.mock.calls[0]).toEqual(['humidifier', 'set_humidity', { humidity: 50.5 }, { entity_id: 'humidifier.test' }])
  expect(el.querySelector('input')!.value).toBe('45')
  const select = el.querySelector('select')!; select.value = 'sleep'; select.dispatchEvent(new Event('change', { bubbles: true })); await flush()
  expect(state.callService.mock.calls[1]).toEqual(['humidifier', 'set_mode', { mode: 'sleep' }, { entity_id: 'humidifier.test' }])
  expect(select.value).toBe('auto')
})

it('handles unknown readings, unavailable devices, pending failures and navigation', async () => {
  const e = entity(); e.state = 'unknown'; e.attributes.humidity = null; e.attributes.current_humidity = null
  const { el, props } = await mount(e)
  expect(el.querySelector('input')!.value).toBe(''); expect(el.textContent).not.toContain('0%')
  input(el, '60'); props.entity = { ...entity(), entity_id: 'humidifier.other' }; await flush()
  expect(el.querySelector('input')!.value).toBe('45')
  let reject!: (error: Error) => void
  state.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  el.querySelectorAll<HTMLButtonElement>('.power button')[1]!.click(); await flush()
  expect(state.callService.mock.calls[0]).toEqual(['humidifier', 'turn_off', undefined, { entity_id: 'humidifier.other' }])
  expect(el.querySelectorAll('.power button')[1]!.getAttribute('aria-busy')).toBe('true')
  submit(el); await flush(); expect(state.callService).toHaveBeenCalledTimes(1)
  reject(new Error('lost reply')); await flush(); expect(el.querySelectorAll('.power button')[1]!.getAttribute('aria-busy')).toBeNull()
  props.entity.state = 'unavailable'; await flush(); submit(el); await flush()
  expect(state.callService).toHaveBeenCalledTimes(1)
})

it('shows every advertised mode and removes choices when support changes', async () => {
  const e = entity(); e.attributes.available_modes = Array.from({ length: 64 }, (_, i) => `Mode ${i}`)
  const { el, props } = await mount(e)
  expect(el.querySelectorAll('option')).toHaveLength(65)
  props.entity.attributes.supported_features = 0; await flush(); expect(el.querySelector('select')).toBeNull()
  input(el, '60'); props.entity.attributes.max_humidity = 55; await flush()
  expect(el.querySelector('input')!.value).toBe('45')
})
