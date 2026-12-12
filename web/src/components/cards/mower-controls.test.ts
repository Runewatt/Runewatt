import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import MowerExtras from './MowerExtras.vue'
import type { HassEntity } from '@/ha/types'
const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown> }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
let app: App | undefined, store: { stale: boolean; callService: ReturnType<typeof vi.fn> }
const entity = (): HassEntity => ({ entity_id: 'lawn_mower.garden', state: 'docked', attributes: { supported_features: 15 }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
beforeEach(() => { store = reactive({ stale: false, callService: vi.fn().mockResolvedValue(null) }); mock.store = store })
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
async function mount(features = 15) {
  const props = reactive({ entity: entity() }); props.entity.attributes.supported_features = features
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp({ render: () => h(MowerExtras, props) }); app.mount(el); await flush(); return { el, props }
}
it('shows supported actions and sends explicit commands to the exact mower', async () => {
  const { el, props } = await mount()
  expect(store.callService).not.toHaveBeenCalled()
  props.entity.attributes.assumed_state = true; await flush(); expect(el.textContent).toContain('Estimated activity')
  props.entity.attributes.assumed_state = false; await flush(); expect(el.textContent).not.toContain('Estimated activity')
  for (const service of ['start_mowing', 'pause', 'dock', 'stop']) {
    el.querySelector<HTMLButtonElement>(`[data-action="${service}"]`)!.click(); await flush()
    expect(store.callService).toHaveBeenLastCalledWith('lawn_mower', service, {}, { entity_id: 'lawn_mower.garden' })
  }
  props.entity.attributes.supported_features = 4; await flush(); expect(el.querySelectorAll('button')).toHaveLength(1)
  expect(el.textContent).toContain('Return to dock')
  props.entity.attributes.supported_features = 0; await flush(); expect(el.querySelector('fieldset')).toBeNull()
})
it('blocks duplicate, unavailable and disconnected actions without retrying failed movement', async () => {
  const { el, props } = await mount()
  let reject!: (e: Error) => void
  store.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  const button = el.querySelector<HTMLButtonElement>('[data-action="start_mowing"]')!
  button.click(); await flush(); button.click(); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  reject(new Error('lost acknowledgment')); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  store.stale = true; await flush(); button.click(); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  store.stale = false; props.entity.state = 'unavailable'; await flush(); button.click(); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  props.entity = { ...entity(), entity_id: 'lawn_mower.front' }; store.callService.mockResolvedValue(null); await flush()
  button.click(); await flush(); expect(store.callService).toHaveBeenLastCalledWith('lawn_mower', 'start_mowing', {}, { entity_id: 'lawn_mower.front' })
})
