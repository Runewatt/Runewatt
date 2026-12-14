import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import FanExtras from './FanExtras.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: null }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('../Icon.vue', () => ({ default: { render: () => null } }))
vi.mock('../NewPip.vue', () => ({ default: { render: () => null } }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'fan.test', state: 'on', attributes: { supported_features: 63, speed_count: 3, percentage: 66, direction: 'reverse', oscillating: true, preset_modes: ['quiet', 'breeze'], preset_mode: 'quiet' }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(FanExtras, props) }); app.directive('roving', {}); app.mount(el); await flush()
  return { el, props }
}
function button(el: HTMLElement, text: string) { return Array.from(el.querySelectorAll('button')).find(b => b.textContent?.trim() === text)! }
describe('fan detail controls', () => {
  it('uses advertised speeds and sends direction, sweep and preset controls', async () => {
    const { el } = await mount()
    expect(button(el, '2').getAttribute('aria-checked')).toBe('true')
    button(el, '1').click(); await flush()
    expect(state.callService.mock.calls.at(-1)!.slice(0, 4)).toEqual(['fan', 'set_percentage', { percentage: 33 }, { entity_id: 'fan.test' }])
    button(el, '2').click(); await flush()
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ percentage: 66 })
    button(el, 'Forward').click(); await flush()
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ direction: 'forward' })
    el.querySelector<HTMLButtonElement>('[aria-pressed]')!.click(); await flush()
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ oscillating: false })
    button(el, 'Breeze').click(); await flush()
    expect(state.callService.mock.calls.at(-1)![2]).toEqual({ preset_mode: 'breeze' })
  })
  it('does not imply power-on when selecting a preset on an off fan', async () => {
    const e = entity(); e.state = 'off'
    const { el } = await mount(e)
    button(el, 'Quiet').click(); await flush()
    expect(state.callService.mock.calls[0]![4].optimistic.state).toBe('off')
  })
  it('shows no invented speed or direction before the device reports and hides unsupported controls', async () => {
    const e = entity(); e.attributes.percentage = null; e.attributes.direction = null
    const { el, props } = await mount(e)
    expect(el.querySelectorAll('.speeds [aria-checked="true"]')).toHaveLength(0)
    expect(button(el, 'Forward').getAttribute('aria-checked')).toBe('false')
    props.entity.attributes.supported_features = 48; await flush()
    expect(el.querySelector('fieldset')).toBeNull()
  })
  it('disables unavailable and pending controls and recovers after failure without retrying', async () => {
    const e = entity(); e.state = 'unavailable'
    const { el, props } = await mount(e)
    expect(el.querySelector('fieldset')!.disabled).toBe(true)
    button(el, 'Forward').click(); expect(state.callService).not.toHaveBeenCalled()
    props.entity.state = 'on'; await flush()
    let fail!: (e: Error) => void
    state.callService.mockReturnValue(new Promise((_, reject) => { fail = reject }))
    button(el, 'Forward').click(); await flush()
    expect(button(el, 'Forward').getAttribute('aria-busy')).toBe('true'); expect(button(el, 'Reverse').disabled).toBe(true)
    button(el, 'Forward').click(); button(el, 'Reverse').click(); expect(state.callService).toHaveBeenCalledTimes(1)
    fail(new Error('lost reply')); await flush()
    expect(button(el, 'Forward').getAttribute('aria-busy')).toBeNull(); expect(button(el, 'Reverse').disabled).toBe(false)
    expect(state.callService).toHaveBeenCalledTimes(1)
  })
  it('lays out all known presets at once', async () => {
    const e = entity(); e.attributes.preset_modes = Array.from({ length: 64 }, (_, i) => `Mode ${i}`)
    const { el } = await mount(e)
    expect(Array.from(el.querySelectorAll('button')).filter(b => b.textContent?.startsWith('Mode '))).toHaveLength(64)
  })
})
