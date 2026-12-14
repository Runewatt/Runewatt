import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import SirenExtras from './SirenExtras.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: false }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'siren.test', state: 'off', attributes: {
  supported_features: 31, available_tones: [0, 1, 'doorbell'], tone: null, duration: null, volume_level: null,
}, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.stale = false; state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(SirenExtras, props) }); app.mount(el); await flush()
  return { el, props }
}
function input(el: HTMLElement, name: string, value: string) {
  const i = el.querySelector<HTMLInputElement>(`input[name="${name}"]`)!; i.value = value; i.dispatchEvent(new Event('input', { bubbles: true }))
}
function select(el: HTMLElement, value: string) {
  const s = el.querySelector('select')!; s.value = value; s.dispatchEvent(new Event('change', { bubbles: true }))
}
function submit(el: HTMLElement) { el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })) }

it('stages options, preserves zero/numeric tones and sends only on explicit action', async () => {
  const { el } = await mount()
  select(el, '0'); input(el, 'duration', '0'); input(el, 'volume', '0'); await flush()
  expect(state.callService).not.toHaveBeenCalled()
  submit(el); await flush()
  expect(state.callService.mock.calls[0]).toEqual(['siren', 'turn_on', { tone: 0, duration: 0, volume_level: 0 }, { entity_id: 'siren.test' }])
  expect(el.querySelector('select')!.value).toBe(''); expect(el.querySelector('input')!.value).toBe('')
  select(el, '2'); input(el, 'duration', '5'); input(el, 'volume', '25.5'); submit(el); await flush()
  expect(state.callService.mock.calls[1]![2]).toEqual({ tone: 'doorbell', duration: 5, volume_level: 0.255 })
})

it('rejects invalid start parameters without blocking the off action', async () => {
  const { el } = await mount()
  for (const [name, value] of [['duration', '-1'], ['duration', '0.5'], ['duration', '9007199254740992'], ['volume', '101']]) {
    input(el, 'duration', ''); input(el, 'volume', ''); input(el, name!, value!); submit(el); await flush()
  }
  expect(state.callService).not.toHaveBeenCalled()
  el.querySelector<HTMLButtonElement>('.off')!.click(); await flush()
  expect(state.callService.mock.calls[0]).toEqual(['siren', 'turn_off', {}, { entity_id: 'siren.test' }])
  submit(el); await flush()
  expect(state.callService.mock.calls[1]![2]).toEqual({})
})

it('resets drafts on navigation and keeps reports authoritative after failed pending commands', async () => {
  const { el, props } = await mount()
  input(el, 'duration', '10'); props.entity = { ...entity(), entity_id: 'siren.other' }; await flush()
  expect(el.querySelector('input')!.value).toBe('')
  let reject!: (error: Error) => void
  state.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  submit(el); await flush(); expect(el.querySelector('.on')!.getAttribute('aria-busy')).toBe('true')
  expect(el.querySelector<HTMLButtonElement>('.off')!.disabled).toBe(true)
  submit(el); await flush(); expect(state.callService).toHaveBeenCalledTimes(1)
  props.entity.attributes.duration = 3; props.entity.attributes.tone = 1; props.entity.state = 'on'; await flush()
  reject(new Error('lost reply')); await flush()
  expect(el.querySelector('input')!.value).toBe('3'); expect(el.querySelector('select')!.value).toBe('1')
  expect(state.callService.mock.calls[0]![3]).toEqual({ entity_id: 'siren.other' })
  props.entity.state = 'unavailable'; await flush(); submit(el); await flush()
  expect(state.callService).toHaveBeenCalledTimes(1)
})

it('shows all tones immediately and removes unsupported options', async () => {
  const e = entity(); e.attributes.available_tones = Array.from({ length: 64 }, (_, i) => `Tone ${i}`)
  const { el, props } = await mount(e)
  expect(el.querySelectorAll('option')).toHaveLength(65)
  select(el, '5'); input(el, 'volume', '20'); props.entity.attributes.supported_features = 3; await flush()
  expect(el.querySelector('select')).toBeNull(); expect(el.querySelector('input')).toBeNull()
  submit(el); await flush(); expect(state.callService.mock.calls[0]![2]).toEqual({})
  props.entity.attributes.supported_features = 2; await flush(); expect(el.querySelector('form')).toBeNull(); expect(el.querySelector('.off')).not.toBeNull()
})

it('blocks commands while the connection is stale', async () => {
  state.stale = true
  const { el } = await mount(); submit(el); await flush()
  expect(el.querySelector('fieldset')!.disabled).toBe(true); expect(state.callService).not.toHaveBeenCalled()
})
