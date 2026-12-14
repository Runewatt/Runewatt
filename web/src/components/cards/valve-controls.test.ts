import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import ValveExtras from './ValveExtras.vue'
import type { HassEntity } from '@/ha/types'
const state = vi.hoisted(() => ({ callService: vi.fn(), stale: false }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'valve.test', state: 'open', attributes: { supported_features: 15, reports_position: true, current_position: 50 }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.stale = false; state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div'); document.body.appendChild(el)
  app = createApp({ render: () => h(ValveExtras, props) }); app.mount(el); await flush(); return { el, props }
}
function input(el: HTMLElement, value: string) { const i = el.querySelector('input')!; i.value = value; i.dispatchEvent(new Event('input', { bubbles: true })) }
function submit(el: HTMLElement) { el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })) }

it('offers supported movement controls and validates whole positions without inventing reports', async () => {
  const { el } = await mount()
  for (const [i, service] of ['open_valve', 'stop_valve', 'close_valve'].entries()) {
    el.querySelectorAll<HTMLButtonElement>('.actions button')[i]!.click(); await flush()
    expect(state.callService.mock.calls[i]).toEqual(['valve', service, undefined, { entity_id: 'valve.test' }])
  }
  for (const value of ['-1', '101', '50.5', '']) { input(el, value); submit(el); await flush() }
  expect(state.callService).toHaveBeenCalledTimes(3)
  input(el, '75'); submit(el); await flush()
  expect(state.callService.mock.calls[3]).toEqual(['valve', 'set_valve_position', { position: 75 }, { entity_id: 'valve.test' }])
  expect(el.querySelector('input')!.value).toBe('50')
})

it('keeps unknown positions unknown, respects read-only valves and resets edits on navigation', async () => {
  const e = entity(); e.attributes.current_position = null; e.state = 'unknown'
  const { el, props } = await mount(e)
  expect(el.querySelector('input')!.value).toBe(''); expect(el.textContent).not.toContain('0%')
  input(el, '75'); props.entity = { ...entity(), entity_id: 'valve.other' }; await flush()
  expect(el.querySelector('input')!.value).toBe('50')
  props.entity.attributes.supported_features = 0; await flush()
  expect(el.querySelector('input')).toBeNull(); expect(el.querySelector('button')).toBeNull()
  expect(el.textContent).toContain('50%')
})

it('blocks overlapping and unavailable actions and does not retry a failed request', async () => {
  const { el, props } = await mount()
  let reject!: (error: Error) => void
  state.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  const first = el.querySelector<HTMLButtonElement>('.actions button')!
  first.click(); await flush()
  expect(first.getAttribute('aria-busy')).toBe('true')
  first.click(); submit(el); await flush(); expect(state.callService).toHaveBeenCalledTimes(1)
  reject(new Error('lost reply')); await flush(); expect(first.getAttribute('aria-busy')).toBeNull()
  props.entity.state = 'unavailable'; await flush(); submit(el); await flush()
  expect(state.callService).toHaveBeenCalledTimes(1)
})
