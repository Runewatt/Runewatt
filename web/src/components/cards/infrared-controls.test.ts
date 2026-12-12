import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import InfraredExtras from './InfraredExtras.vue'
import { stateLabel } from '@/utils/entity'
import type { HassEntity } from '@/ha/types'
const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown> }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
let app: App | undefined, store: { stale: boolean; mode: string; callService: ReturnType<typeof vi.fn>; conn: { sendMessagePromise: ReturnType<typeof vi.fn> } }
const entity = (role = 'emitter'): HassEntity => ({ entity_id: `infrared.${role}`, state: 'unknown', attributes: { device_class: role, has_signal: role === 'receiver', timing_count: 3 }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
beforeEach(() => { store = reactive({ stale: false, mode: 'live', callService: vi.fn().mockResolvedValue(null), conn: { sendMessagePromise: vi.fn().mockResolvedValue({ response: { timings: [9000, -4500, 562], modulation: 38000, received_at: 'now' } }) } }); mock.store = store })
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
async function mount(role = 'emitter') { const props = reactive({ entity: entity(role) }); const el = document.createElement('div'); document.body.appendChild(el); app = createApp({ render: () => h(InfraredExtras, props) }); app.mount(el); await flush(); return { el, props } }
async function input(el: HTMLElement, value: string) { const text = el.querySelector<HTMLTextAreaElement>('textarea')!; text.value = value; text.dispatchEvent(new Event('input')); await flush() }
it('sends only explicit codes to the exact emitter and preserves failed drafts without retrying', async () => {
  const { el, props } = await mount(); expect(store.callService).not.toHaveBeenCalled()
  await input(el, 'NEC:4:8'); store.callService.mockRejectedValue(new Error('uncertain delivery'))
  el.querySelector<HTMLButtonElement>('[data-action="send"]')!.click(); await flush()
  expect(store.callService).toHaveBeenLastCalledWith('infrared', 'send_command', { code: 'NEC:4:8', repeat_count: 0 }, { entity_id: 'infrared.emitter' })
  expect(el.querySelector('textarea')?.value).toBe('NEC:4:8'); expect(store.callService).toHaveBeenCalledTimes(1)
  store.stale = true; await flush(); el.querySelector<HTMLButtonElement>('button')!.click(); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  store.stale = false; props.entity.state = 'unavailable'; await flush(); expect(el.querySelector<HTMLButtonElement>('button')!.disabled).toBe(true)
  props.entity = { ...entity(), entity_id: 'infrared.other' }; await flush(); expect(el.querySelector('textarea')?.value).toBe('')
})
it('loads a receiver capture on request, preserving signs and making no send calls', async () => {
  const { el, props } = await mount('receiver'); expect(stateLabel({ ...props.entity, state: new Date().toISOString() })).toContain('Received'); expect(store.conn.sendMessagePromise).not.toHaveBeenCalled(); expect(el.querySelector('[data-action="send"]')).toBeNull()
  el.querySelector<HTMLButtonElement>('[data-action="read"]')!.click(); await flush()
  expect(store.conn.sendMessagePromise).toHaveBeenLastCalledWith({ type: 'call_service', domain: 'infrared', service: 'get_signal', service_data: { received_at: props.entity.state }, target: { entity_id: 'infrared.receiver' }, return_response: true })
  expect(JSON.parse(el.querySelector('textarea')!.value).timings).toEqual([9000, -4500, 562]); expect(store.callService).not.toHaveBeenCalled()
  props.entity.attributes.has_signal = false; await flush(); expect(el.querySelector('textarea')).toBeNull(); expect(el.querySelector<HTMLButtonElement>('button')!.disabled).toBe(true)
})
it('ignores late captures after navigation or a newer report, and blocks duplicate reads', async () => {
  const { el, props } = await mount('receiver'); let resolve!: (v: unknown) => void
  store.conn.sendMessagePromise.mockReturnValue(new Promise(r => { resolve = r }))
  const button = el.querySelector<HTMLButtonElement>('button')!; button.click(); await flush(); button.click(); await flush(); expect(store.conn.sendMessagePromise).toHaveBeenCalledTimes(1)
  props.entity.state = 'new report'; await flush(); resolve({ response: { timings: [1, -2], modulation: null } }); await flush(); expect(el.querySelector('textarea')).toBeNull()
  store.mode = 'share'; await flush(); expect(button.disabled).toBe(true)
})
