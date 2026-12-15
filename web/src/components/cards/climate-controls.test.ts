import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App, type Component } from 'vue'
import ClimateCard from './ClimateCard.vue'
import ClimateExtras from './ClimateExtras.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: null, config: { unit_system: { temperature: '°C' } } }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/ui', () => ({ useUi: () => ({ openEntity: vi.fn() }) }))
vi.mock('../Icon.vue', () => ({ default: { render: () => null } }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'climate.test', state: 'heat', attributes: {
  supported_features: 959, temperature_unit: '°C', min_temp: 10, max_temp: 30, target_temp_step: 0.5,
  temperature: 21, current_temperature: 20, target_temp_low: 18, target_temp_high: 25,
  hvac_modes: ['off', 'heat', 'cool', 'heat_cool'], fan_modes: ['auto', 'quiet'], fan_mode: 'auto', preset_modes: ['none', 'eco'], preset_mode: 'none',
  swing_modes: ['off', 'vertical'], swing_mode: 'off', swing_horizontal_modes: ['off', 'wide'], swing_horizontal_mode: 'off',
  min_humidity: 35, max_humidity: 65, humidity: 45,
}, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.useFakeTimers(); vi.clearAllMocks(); state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = ''; vi.useRealTimers() })
async function mount(component: Component, e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(component, props) }); app.directive('roving', {}); app.mount(el); await flush()
  return { el, props }
}
function button(el: HTMLElement, text: string) { return Array.from(el.querySelectorAll('button')).find(b => b.textContent?.trim() === text)! }
function input(el: HTMLElement, index: number, value: string) {
  const i = el.querySelectorAll('input')[index]!
  i.value = value; i.dispatchEvent(new Event('input', { bubbles: true }))
}
describe('climate details', () => {
  it('exposes advertised modes and submits the exact choice without inventing a report', async () => {
    const { el } = await mount(ClimateExtras)
    expect(el.querySelectorAll('select')).toHaveLength(4)
    for (const [i, key, value] of [[0, 'fan_mode', 'quiet'], [1, 'preset_mode', 'eco'], [2, 'swing_mode', 'vertical'], [3, 'swing_horizontal_mode', 'wide']] as const) {
      const select = el.querySelectorAll('select')[i]!, before = select.value
      select.value = value; select.dispatchEvent(new Event('change', { bubbles: true })); await flush()
      expect(state.callService.mock.calls.at(-1)).toEqual(['climate', `set_${key}`, { [key]: value }, { entity_id: 'climate.test' }])
      expect(select.value).toBe(before)
    }
  })
  it('validates temperature ranges and humidity before sending', async () => {
    const { el } = await mount(ClimateExtras)
    input(el, 0, '26'); input(el, 1, '20')
    el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })); await flush()
    expect(state.callService).not.toHaveBeenCalled()
    input(el, 0, '19'); input(el, 1, '24')
    el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })); await flush()
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ target_temp_low: 19, target_temp_high: 24 })
    input(el, 2, '70'); el.querySelectorAll('form')[1]!.dispatchEvent(new Event('submit', { cancelable: true })); await flush()
    expect(state.callService).toHaveBeenCalledTimes(1)
    input(el, 2, '50'); el.querySelectorAll('form')[1]!.dispatchEvent(new Event('submit', { cancelable: true })); await flush()
    expect(state.callService.mock.calls.at(-1)!.slice(1, 3)).toEqual(['set_humidity', { humidity: 50 }])
  })
  it('supports a single writable range endpoint and hides unsupported controls', async () => {
    const e = entity(); e.attributes.supported_features = 2; e.attributes.target_temp_high_supported = false
    const { el, props } = await mount(ClimateExtras, e)
    expect(el.querySelectorAll('input')).toHaveLength(1); expect(el.querySelectorAll('select')).toHaveLength(0)
    input(el, 0, '19'); el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })); await flush()
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ target_temp_low: 19 })
    props.entity.attributes.supported_features = 0; await flush(); expect(el.querySelector('fieldset')).toBeNull()
  })
  it('handles power-only devices and pending, unavailable and failed calls', async () => {
    const e = entity(); e.attributes.supported_features = 384; e.attributes.hvac_modes = []
    const { el, props } = await mount(ClimateExtras, e)
    let reject!: (e: Error) => void
    state.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
    button(el, 'Off').click(); await flush()
    expect(button(el, 'Off').getAttribute('aria-busy')).toBe('true'); expect(button(el, 'On').disabled).toBe(true)
    expect(state.callService.mock.calls[0]![1]).toBe('turn_off')
    button(el, 'Off').click(); button(el, 'On').click(); expect(state.callService).toHaveBeenCalledTimes(1)
    reject(new Error('lost reply')); await flush()
    expect(button(el, 'Off').getAttribute('aria-busy')).toBeNull(); expect(button(el, 'On').disabled).toBe(false)
    props.entity.state = 'unavailable'; await flush(); button(el, 'On').click(); expect(state.callService).toHaveBeenCalledTimes(1)
  })
})
describe('thermostat card', () => {
  it('shows unknown readings without zero or invalid SVG and hides unsupported controls', async () => {
    const e = entity(); e.attributes.temperature = null; e.attributes.current_temperature = null; e.attributes.target_temp_low = null; e.attributes.target_temp_high = null
    const { el, props } = await mount(ClimateCard, e)
    expect(el.querySelector('.now')!.textContent).toContain('–'); expect(el.querySelector('.target')!.textContent).toBe('–°')
    expect(el.querySelector('svg')!.outerHTML).not.toMatch(/NaN|Infinity/)
    props.entity.attributes.supported_features = 0; props.entity.attributes.hvac_modes = []; await flush()
    expect(el.querySelector('.stepper')).toBeNull(); expect(el.querySelector('.modes')).toBeNull()
  })
  it('shows what a heater with no reading is set to, not a dash inside', async () => {
    const e = entity(); e.state = 'off'; e.attributes.current_temperature = null; e.attributes.temperature = 29.5; e.attributes.supported_features = 1
    const { el } = await mount(ClimateCard, e)
    expect(el.querySelector('.now')!.textContent).toBe('29.5°C'); expect(el.querySelector('.now')!.classList).toContain('dim')
    expect(el.querySelector('.inside')!.textContent).toBe('set to')
  })
  it('debounces adjustments and cancels pending sends when switching, closing or losing the device', async () => {
    const { el, props } = await mount(ClimateCard)
    const plus = () => el.querySelectorAll<HTMLButtonElement>('.stepper button')[1]!
    plus().click(); plus().click(); await vi.advanceTimersByTimeAsync(700); await flush()
    expect(state.callService).toHaveBeenCalledTimes(1); expect(state.callService.mock.calls[0]![2]).toEqual({ temperature: 22 })
    state.callService.mockClear(); plus().click(); props.entity.entity_id = 'climate.other'; await flush()
    await vi.advanceTimersByTimeAsync(700); expect(state.callService).not.toHaveBeenCalled()
    plus().click(); props.entity.state = 'unavailable'; await flush(); await vi.advanceTimersByTimeAsync(700)
    expect(state.callService).not.toHaveBeenCalled(); expect(plus().disabled).toBe(true)
    expect(el.querySelector('.status')!.textContent).toContain('Unavailable')
    props.entity.state = 'heat'; await flush(); plus().click(); app!.unmount(); app = undefined
    await vi.advanceTimersByTimeAsync(700); expect(state.callService).not.toHaveBeenCalled()
  })
  it('cancels an old temperature adjustment when changing modes and never retries failures', async () => {
    const { el } = await mount(ClimateCard)
    el.querySelectorAll<HTMLButtonElement>('.stepper button')[1]!.click()
    state.callService.mockRejectedValue(new Error('offline'))
    button(el, 'Cool').click(); await flush(); await vi.advanceTimersByTimeAsync(6000)
    expect(state.callService).toHaveBeenCalledTimes(1); expect(state.callService.mock.calls[0]!.slice(0, 3)).toEqual(['climate', 'set_hvac_mode', { hvac_mode: 'cool' }])
  })
  it('shows a temperature range without a misleading single-target dial', async () => {
    const e = entity(); e.state = 'heat_cool'; e.attributes.temperature = null
    const { el } = await mount(ClimateCard, e)
    expect(el.querySelector('.status')!.textContent).toContain('18.0 – 25.0°C')
    expect(el.querySelector('.stepper')).toBeNull(); expect(el.querySelector('[role="slider"]')).toBeNull()
    expect(el.querySelector('svg')!.outerHTML).not.toMatch(/NaN|Infinity/)
  })
})
