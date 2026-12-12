import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import UpdateExtras from './UpdateExtras.vue'
import type { HassEntity } from '@/ha/types'
const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown> }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
let app: App | undefined, store: { stale: boolean; callService: ReturnType<typeof vi.fn> }
const entity = (): HassEntity => ({ entity_id: 'update.board', state: 'on', attributes: { supported_features: 5, installed_version: '1.0.0', latest_version: '1.1.0', title: 'Board firmware', release_summary: '<script>bad()</script>', release_url: 'https://example.com/notes', in_progress: false }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
beforeEach(() => { store = reactive({ stale: false, callService: vi.fn().mockResolvedValue(null) }); mock.store = store })
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
async function mount() {
  const props = reactive({ entity: entity() })
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp({ render: () => h(UpdateExtras, props) }); app.mount(el); await flush(); return { el, props }
}
it('shows versions, safe release links and text, then sends an explicit install to the exact entity', async () => {
  const { el, props } = await mount()
  expect(el.textContent).toContain('1.0.0'); expect(el.textContent).toContain('1.1.0')
  expect(el.querySelector('script')).toBeNull(); expect(el.textContent).toContain('<script>bad()</script>')
  expect(el.querySelector('a')?.getAttribute('href')).toBe('https://example.com/notes')
  expect(store.callService).not.toHaveBeenCalled()
  const install = el.querySelector<HTMLButtonElement>('[data-action="install"]')!
  install.click(); await flush(); expect(store.callService).toHaveBeenLastCalledWith('update', 'install', {}, { entity_id: 'update.board' })
  expect(el.textContent).toContain('Waiting for the device'); expect(install.disabled).toBe(true)
  expect(el.querySelector('progress')).toBeNull()
  props.entity.attributes.in_progress = true; props.entity.attributes.update_percentage = 12.345; props.entity.attributes.display_precision = 2; await flush()
  expect(el.textContent).toContain('12.35%'); expect(el.querySelector('progress')?.value).toBe(12.345)
  props.entity.attributes.update_percentage = null; await flush(); expect(el.querySelector('progress')?.hasAttribute('value')).toBe(false)
  props.entity.attributes.in_progress = false; props.entity.attributes.installed_version = '1.1.0'; props.entity.state = 'off'; await flush()
  expect(el.querySelector('[data-action="install"]')).toBeNull()
})
it('supports skipping read-only updates and restoring visibility without installing', async () => {
  const { el, props } = await mount(); props.entity.attributes.supported_features = 4; await flush()
  expect(el.querySelector('[data-action="install"]')).toBeNull()
  el.querySelector<HTMLButtonElement>('[data-action="skip"]')!.click(); await flush()
  expect(store.callService).toHaveBeenLastCalledWith('update', 'skip', {}, { entity_id: 'update.board' })
  props.entity.state = 'off'; props.entity.attributes.skipped_version = '1.1.0'; await flush()
  expect(el.textContent).toContain('Version 1.1.0 is skipped.')
  el.querySelector<HTMLButtonElement>('[data-action="clear_skipped"]')!.click(); await flush()
  expect(store.callService).toHaveBeenLastCalledWith('update', 'clear_skipped', {}, { entity_id: 'update.board' })
  for (const url of ['javascript:bad()', 'data:text/html,bad', 'https://user:password@example.com', '/local/path']) { props.entity.attributes.release_url = url; await flush(); expect(el.querySelector('a')).toBeNull() }
})
it('blocks pending, stale, offline, unknown and installing actions without retrying failures', async () => {
  const { el, props } = await mount()
  let reject!: (e: Error) => void
  store.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
  const button = el.querySelector<HTMLButtonElement>('[data-action="install"]')!
  button.click(); await flush(); button.click(); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  reject(new Error('lost acknowledgment')); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  store.stale = true; await flush(); button.click(); await flush(); expect(store.callService).toHaveBeenCalledTimes(1)
  store.stale = false
  for (const state of ['unknown', 'unavailable']) { props.entity.state = state; props.entity.attributes.skipped_version = '1.1.0'; await flush(); el.querySelector<HTMLButtonElement>('[data-action="install"]')!.click(); await flush(); expect(store.callService).toHaveBeenCalledTimes(1) }
  props.entity = { ...entity(), entity_id: 'update.other' }; store.callService.mockResolvedValue(null); await flush()
  el.querySelector<HTMLButtonElement>('[data-action="install"]')!.click(); await flush(); expect(store.callService).toHaveBeenLastCalledWith('update', 'install', {}, { entity_id: 'update.other' })
})
