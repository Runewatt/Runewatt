import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import VacuumExtras from './VacuumExtras.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: false }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'vacuum.test', state: 'docked', attributes: {
  supported_features: 14140, fan_speed_list: ['quiet', 'turbo'], fan_speed: 'quiet',
}, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.stale = false; state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(VacuumExtras, props) }); app.mount(el); await flush()
  return { el, props }
}
function input(el: HTMLElement, selector: string, value: string) {
  const i = el.querySelector<HTMLInputElement>(selector)!; i.value = value; i.dispatchEvent(new Event('input', { bubbles: true }))
}
function submit(el: HTMLElement) { el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })) }

it('exposes supported actions and keeps reported fan speed authoritative', async () => {
  const { el } = await mount()
  for (const service of ['start', 'pause', 'stop', 'return_to_base', 'clean_spot', 'locate']) {
    el.querySelector<HTMLButtonElement>(`[data-service="${service}"]`)!.click(); await flush()
    expect(state.callService.mock.lastCall).toEqual(['vacuum', service, {}, { entity_id: 'vacuum.test' }])
  }
  const select = el.querySelector('select')!; select.value = 'turbo'; select.dispatchEvent(new Event('change', { bubbles: true })); await flush()
  expect(state.callService.mock.lastCall).toEqual(['vacuum', 'set_fan_speed', { fan_speed: 'turbo' }, { entity_id: 'vacuum.test' }])
  expect(select.value).toBe('quiet')
})

it('stages custom commands and rejects malformed, array or command-replacing parameters', async () => {
  const { el } = await mount()
  expect(el.querySelector('details')!.open).toBe(false)
  input(el, 'input', 'custom_clean')
  for (const params of ['{', '[]', 'null', '{"command":"reset"}']) {
    input(el, 'textarea', params); submit(el); await flush(); expect(state.callService).not.toHaveBeenCalled()
    expect(el.querySelector('[role="alert"]')).not.toBeNull()
  }
  input(el, 'textarea', '{"zone":[1,2],"repeat":2}'); await flush(); expect(state.callService).not.toHaveBeenCalled()
  submit(el); await flush()
  expect(state.callService.mock.lastCall).toEqual(['vacuum', 'send_command', { command: 'custom_clean', params: { zone: [1, 2], repeat: 2 } }, { entity_id: 'vacuum.test' }])
  expect(el.querySelector('input')!.value).toBe('')
  input(el, 'input', 'reset_filter'); submit(el); await flush()
  expect(state.callService.mock.lastCall![2]).toEqual({ command: 'reset_filter' })
})

it('resets navigation drafts and blocks pending, unavailable and stale commands', async () => {
  const { el, props } = await mount()
  input(el, 'input', 'reset_filter'); props.entity = { ...entity(), entity_id: 'vacuum.other' }; await flush()
  expect(el.querySelector('input')!.value).toBe('')
  let reject!: (error: Error) => void
  state.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  el.querySelector<HTMLButtonElement>('[data-service="start"]')!.click(); await flush()
  expect(state.callService.mock.lastCall![3]).toEqual({ entity_id: 'vacuum.other' })
  expect(el.querySelector('fieldset')!.disabled).toBe(true)
  input(el, 'input', 'reset_filter'); submit(el); await flush(); expect(state.callService).toHaveBeenCalledTimes(1)
  reject(new Error('lost reply')); await flush(); expect(el.querySelector('fieldset')!.disabled).toBe(false)
  props.entity.state = 'unavailable'; await flush(); input(el, 'input', 'reset_filter'); submit(el); await flush()
  expect(state.callService).toHaveBeenCalledTimes(1)
  props.entity.state = 'docked'; state.stale = true; await flush(); submit(el); await flush()
  expect(state.callService).toHaveBeenCalledTimes(1)
})

it('shows all speeds, removes unsupported controls and explains missing room cleaning', async () => {
  const e = entity(); e.attributes.fan_speed_list = Array.from({ length: 64 }, (_, i) => `Speed ${i}`)
  e.attributes.mqtt_unsupported_features = ['clean_area']
  const { el, props } = await mount(e)
  expect(el.querySelectorAll('option')).toHaveLength(65); expect(el.textContent).toContain('Room cleaning is not available yet')
  props.entity.attributes.supported_features = 4096; await flush()
  expect(el.querySelector('button')).toBeNull(); expect(el.querySelector('select')).toBeNull(); expect(el.querySelector('details')).toBeNull()
})
