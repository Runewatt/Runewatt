import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App, type Component } from 'vue'
import NotifyExtras from './NotifyExtras.vue'
import SceneExtras from './SceneExtras.vue'
import type { HassEntity } from '@/ha/types'
const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown> }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
let store: { stale: boolean; callService: ReturnType<typeof vi.fn> }, app: App | undefined
const entity = (domain = 'notify'): HassEntity => ({ entity_id: `${domain}.device`, state: 'unknown', attributes: { friendly_name: 'Device' }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { store = reactive({ stale: false, callService: vi.fn().mockResolvedValue(null) }); mock.store = store })
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })
async function mount(component: Component = NotifyExtras, e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div'); document.body.appendChild(el)
  app = createApp({ render: () => h(component, props) }); app.mount(el); await flush(); return { el, props }
}
function type(el: HTMLElement, value: string) { const input = el.querySelector('textarea')!; input.value = value; input.dispatchEvent(new Event('input', { bubbles: true })) }
function send(el: HTMLElement) { el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })) }
it('sends a staged message to the exact target without trimming or adding unsupported titles', async () => {
  const { el } = await mount()
  expect(el.querySelector('button')!.disabled).toBe(true)
  type(el, '  Hello 🌍\n  '); await flush(); expect(store.callService).not.toHaveBeenCalled()
  send(el); await flush()
  expect(store.callService).toHaveBeenCalledWith('notify', 'send_message', { message: '  Hello 🌍\n  ' }, { entity_id: 'notify.device' })
  expect(el.querySelector('textarea')!.value).toBe(''); expect(el.querySelector('input')).toBeNull()
})
it('blocks empty, oversized, pending and unavailable notification sends', async () => {
  const { el, props } = await mount()
  for (const value of ['', '  ', '🌍'.repeat(4097)]) { type(el, value); send(el); await flush(); expect(store.callService).not.toHaveBeenCalled() }
  let reject!: (e: Error) => void
  store.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  type(el, 'hello'); send(el); await flush(); send(el); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  reject(new Error('uncertain delivery')); await flush(); expect(el.querySelector('textarea')!.value).toBe('hello')
  store.stale = true; send(el); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  store.stale = false; props.entity.state = 'unavailable'; send(el); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  props.entity = { ...entity(), entity_id: 'notify.other' }; await flush(); expect(el.querySelector('textarea')!.value).toBe('')
})
it('activates scenes explicitly and blocks duplicate or offline actions', async () => {
  const { el, props } = await mount(SceneExtras, entity('scene'))
  let done!: () => void
  store.callService.mockReturnValue(new Promise<void>(resolve => { done = resolve }))
  el.querySelector('button')!.click(); await flush(); el.querySelector('button')!.click(); await flush()
  expect(store.callService).toHaveBeenCalledTimes(1)
  expect(store.callService).toHaveBeenCalledWith('scene', 'turn_on', {}, { entity_id: 'scene.device' })
  done(); await flush(); store.stale = true; await flush(); expect(el.querySelector('button')!.disabled).toBe(true)
  store.stale = false; props.entity.state = 'unavailable'; await flush(); expect(el.querySelector('button')!.disabled).toBe(true)
})
