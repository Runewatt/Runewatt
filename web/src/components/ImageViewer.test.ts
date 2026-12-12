import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import ImageViewer from './ImageViewer.vue'
import type { HassEntity } from '@/ha/types'
const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown> }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
let app: App | undefined, store: { stale: boolean; conn: { sendMessagePromise: ReturnType<typeof vi.fn> } }
const entity = (): HassEntity => ({ entity_id: 'image.photo', state: 'one', attributes: { has_image: true, image_revision: 'r1', friendly_name: 'Map' }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
beforeEach(() => { vi.useFakeTimers(); store = reactive({ stale: false, conn: { sendMessagePromise: vi.fn().mockResolvedValue({ url: 'data:image/png;base64,iVBORw==' }) } }); mock.store = store })
afterEach(() => { app?.unmount(); document.body.innerHTML = ''; vi.useRealTimers() })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
async function mount() { const props = reactive({ entity: entity() }); const el = document.createElement('div'); document.body.appendChild(el); app = createApp({ render: () => h(ImageViewer, props) }); app.mount(el); await flush(); await vi.advanceTimersByTimeAsync(1000); return { el, props } }
it('reads the exact image, refreshes reports and hides it while offline', async () => {
  const { el, props } = await mount()
  expect(store.conn.sendMessagePromise).toHaveBeenLastCalledWith({ type: 'runewatt/image/read', entity_id: 'image.photo' })
  expect(el.querySelector('img')?.alt).toBe('Map')
  props.entity.state = 'two'; await flush(); await vi.advanceTimersByTimeAsync(1000); expect(store.conn.sendMessagePromise).toHaveBeenCalledTimes(2)
  store.stale = true; await flush(); expect(el.querySelector('img')).toBeNull(); expect(el.querySelector('button')!.disabled).toBe(true)
})
it('rejects remote or active image URLs and never loops on errors', async () => {
  store.conn.sendMessagePromise.mockResolvedValue({ url: 'https://untrusted.local/picture' })
  const { el } = await mount(); expect(el.querySelector('img')).toBeNull(); expect(el.querySelector('[role="alert"]')).not.toBeNull()
  await vi.advanceTimersByTimeAsync(60_000); expect(store.conn.sendMessagePromise).toHaveBeenCalledTimes(1)
  store.conn.sendMessagePromise.mockRejectedValue({ code: 'unauthorized' }); el.querySelector('button')!.click(); await flush()
  expect(el.textContent).toContain('network permissions')
})
it('coalesces reports during an in-flight read and ignores late content after navigation', async () => {
  let resolve!: (v: unknown) => void
  store.conn.sendMessagePromise.mockReturnValueOnce(new Promise(r => { resolve = r }))
  const { el, props } = await mount(); el.querySelector('button')!.click(); await flush(); expect(store.conn.sendMessagePromise).toHaveBeenCalledTimes(1)
  props.entity.state = 'two'; await flush(); props.entity.state = 'three'; await flush()
  props.entity.entity_id = 'image.other'; await flush(); resolve({ url: 'data:image/png;base64,b2xk' }); await flush(); expect(el.querySelector('img')).toBeNull()
  await vi.advanceTimersByTimeAsync(1000); expect(store.conn.sendMessagePromise).toHaveBeenCalledTimes(2)
  expect(store.conn.sendMessagePromise).toHaveBeenLastCalledWith({ type: 'runewatt/image/read', entity_id: 'image.other' })
})
