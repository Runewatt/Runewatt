import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import LightExtras from './LightExtras.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: null }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
let app: App | undefined
const entity = (modes = ['rgbww', 'color_temp']): HassEntity => ({ entity_id: 'light.lamp', state: 'on', attributes: { supported_color_modes: modes, color_mode: modes[0], rgbww_color: [255, 0, 0, 30, 60], color_temp_kelvin: 2700, min_color_temp_kelvin: 2200, max_color_temp_kelvin: 6000, supported_features: 4, effect_list: ['Steady', 'Rainbow'], effect: 'Steady' }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(LightExtras, props) }); app.mount(el); await flush()
  return { el, props }
}
async function change(el: HTMLElement, selector: string, value: string) {
  const input = el.querySelector<HTMLInputElement>(selector)!
  input.value = value; input.dispatchEvent(new Event('input', { bubbles: true })); input.dispatchEvent(new Event('change', { bubbles: true })); await flush()
}
describe('light detail controls', () => {
  it('uses the native color mode and retains white channels', async () => {
    const { el, props } = await mount()
    await change(el, 'input[type=color]', '#00ff00')
    expect(state.callService).toHaveBeenLastCalledWith('light', 'turn_on', { rgbww_color: [0, 255, 0, 30, 60] }, { entity_id: 'light.lamp' })
    expect(el.textContent).toContain('Cool white'); expect(el.textContent).toContain('Warm white')
    const warm = el.querySelectorAll<HTMLInputElement>('input[type=range]')[2]!
    warm.value = '100'; warm.dispatchEvent(new Event('change', { bubbles: true })); await flush()
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ rgbww_color: [255, 0, 0, 30, 100] })
    expect(props.entity.attributes.rgbww_color).toEqual([255, 0, 0, 30, 60])
    expect(warm.value).toBe('60')
  })
  it('uses reported temperature limits and advertised effects', async () => {
    const { el } = await mount()
    const range = el.querySelector<HTMLInputElement>('input[type=range]')!
    expect(range.min).toBe('2200'); expect(range.max).toBe('6000')
    await change(el, 'input[type=range]', '3500')
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ color_temp_kelvin: 3500 })
    await change(el, 'select', 'Rainbow')
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ effect: 'Rainbow' })
  })
  it('hides unsupported controls and disables unavailable lights', async () => {
    const e = entity(['onoff']); e.attributes.supported_features = 0
    const { el, props } = await mount(e)
    expect(el.querySelector('fieldset')).toBeNull()
    props.entity = { ...entity(['hs']), state: 'unavailable' }; await flush()
    expect(el.querySelector('fieldset')!.disabled).toBe(true)
    await change(el, 'input[type=color]', '#00ff00'); expect(state.callService).not.toHaveBeenCalled()
  })
  it('keeps the latest device report after a failed command without retrying', async () => {
    const { el, props } = await mount()
    let fail!: (e: Error) => void
    state.callService.mockReturnValue(new Promise((_, reject) => { fail = reject }))
    await change(el, 'input[type=color]', '#0000ff')
    expect(el.querySelector('input[type=color]')!.getAttribute('aria-busy')).toBe('true')
    expect(el.querySelector('.busy-spinner.on')).not.toBeNull(); expect(el.querySelector('select')!.disabled).toBe(true)
    props.entity.attributes.rgbww_color = [0, 255, 0, 20, 40]; await flush()
    fail(new Error('connection lost')); await flush()
    expect(el.querySelector<HTMLInputElement>('input[type=color]')!.value).toBe('#00ff00')
    expect(el.querySelector('.busy-spinner.on')).toBeNull(); expect(el.querySelector('select')!.disabled).toBe(false)
    expect(state.callService).toHaveBeenCalledTimes(1)
  })
})
