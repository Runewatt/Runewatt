import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import FanTile from './FanTile.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: null }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/ui', () => ({ useUi: () => ({ openEntity: vi.fn() }) }))
vi.mock('../Icon.vue', () => ({ default: { render: () => null } }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'fan.test', state: 'on', attributes: { supported_features: 49, percentage: 33, percentage_step: 100 / 3 }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
beforeEach(() => { vi.useFakeTimers(); vi.clearAllMocks(); state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = ''; vi.useRealTimers() })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(FanTile, props) }); app.mount(el); await nextTick()
  return { el, props }
}
function input(el: HTMLElement, value: number, event = 'input') {
  const slider = el.querySelector<HTMLInputElement>('input')!
  slider.value = String(value); slider.dispatchEvent(new Event(event, { bubbles: true }))
}
describe('fan speed slider', () => {
  it('keeps a three-speed fan in its second speed and only sends the final change once', async () => {
    const { el } = await mount()
    input(el, 200 / 3); input(el, 200 / 3, 'change'); await nextTick()
    await vi.advanceTimersByTimeAsync(400)
    expect(state.callService).toHaveBeenCalledTimes(1)
    expect(state.callService.mock.calls[0]!.slice(0, 4)).toEqual(['fan', 'set_percentage', { percentage: 66 }, { entity_id: 'fan.test' }])
  })
  it('cancels delayed sends on unmount, device switch and unavailability', async () => {
    const { el, props } = await mount()
    input(el, 100); props.entity = { ...entity(), entity_id: 'fan.other' }; await nextTick()
    await vi.advanceTimersByTimeAsync(400); expect(state.callService).not.toHaveBeenCalled()
    input(el, 100); props.entity.state = 'unavailable'; await nextTick()
    await vi.advanceTimersByTimeAsync(400); expect(state.callService).not.toHaveBeenCalled()
    expect(el.querySelector<HTMLInputElement>('input')!.disabled).toBe(true)
    props.entity.state = 'on'; await nextTick(); input(el, 100)
    app!.unmount(); app = undefined; await vi.advanceTimersByTimeAsync(400)
    expect(state.callService).not.toHaveBeenCalled()
  })
  it('does not cancel a user change for an ordinary report or invent an unknown speed', async () => {
    const e = entity(); e.attributes.percentage = null
    const { el, props } = await mount(e)
    expect(el.querySelector('.tile-state')!.textContent).toBe('On')
    expect(el.querySelector('input')!.getAttribute('aria-valuetext')).toBe('Unknown')
    input(el, 200 / 3)
    props.entity = { ...entity(), attributes: { ...entity().attributes, percentage: 34 } }; await nextTick()
    await vi.advanceTimersByTimeAsync(400)
    expect(state.callService.mock.calls[0]![2]).toEqual({ percentage: 66 })
  })
})
