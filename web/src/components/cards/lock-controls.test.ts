import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App, type Component } from 'vue'
import LockExtras from './LockExtras.vue'
import LockTile from './LockTile.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), openEntity: vi.fn(), stale: null as string | null, mode: 'local' }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/ui', () => ({ useUi: () => state }))
vi.mock('@/themes/appVars', () => ({ useAppThemeVars: () => ({}) }))
vi.mock('../Icon.vue', () => ({ default: { render: () => null } }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'lock.door', state: 'locked', attributes: { supported_features: 1, code_format: '^\\d{4}$' }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.useFakeTimers(); vi.clearAllMocks(); state.callService.mockResolvedValue(null); state.stale = null; state.mode = 'local' })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = ''; vi.useRealTimers() })
async function mount(component: Component = LockExtras, e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(component, props) }); app.mount(el); await flush()
  return { el, props }
}
function button(el: HTMLElement, label: string) { return Array.from(el.querySelectorAll('button')).find(b => b.textContent?.trim() === label)! }
async function setCode(el: HTMLElement, value: string) { const input = el.querySelector('input')!; input.value = value; input.dispatchEvent(new Event('input')); await flush() }

describe('lock controls', () => {
  it('sends codes as text to the exact lock, then clears them without inventing state', async () => {
    const { el, props } = await mount()
    expect(el.querySelector('input')!.type).toBe('password')
    for (const [label, service] of [['Lock', 'lock'], ['Unlock', 'unlock'], ['Open latch', 'open']]) {
      await setCode(el, '0123'); button(el, label!).click(); await flush()
      expect(state.callService.mock.calls.at(-1)).toEqual(['lock', service, { code: '0123' }, { entity_id: 'lock.door' }])
      expect(el.querySelector('input')!.value).toBe('')
      expect(props.entity.state).toBe('locked')
    }
  })
  it('hides unsupported latch actions and makes optional codes secondary', async () => {
    const e = entity(); e.attributes.supported_features = 0; e.attributes.code_format = null
    const { el } = await mount(LockExtras, e)
    expect(button(el, 'Open latch')).toBeUndefined()
    expect(el.querySelector('details')!.open).toBe(false)
    button(el, 'Unlock').click(); await flush()
    expect(state.callService.mock.calls[0]).toEqual(['lock', 'unlock', undefined, { entity_id: 'lock.door' }])
  })
  it('disables moving, unavailable and pending locks and never retries a failed request', async () => {
    const { el, props } = await mount()
    for (const value of ['unavailable', 'locking', 'unlocking', 'opening']) {
      props.entity.state = value; await flush()
      expect(el.querySelector('fieldset')!.disabled).toBe(true)
      button(el, 'Unlock').click(); expect(state.callService).not.toHaveBeenCalled()
    }
    props.entity.state = 'locked'; await flush()
    let reject!: (error: Error) => void
    state.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
    await setCode(el, '0123'); button(el, 'Unlock').click(); await flush()
    expect(button(el, 'Unlock').getAttribute('aria-busy')).toBe('true'); expect(button(el, 'Lock').disabled).toBe(true)
    button(el, 'Unlock').click(); button(el, 'Lock').click(); expect(state.callService).toHaveBeenCalledTimes(1)
    expect(el.querySelector('input')!.value).toBe('')
    reject(new Error('timeout')); await flush()
    expect(button(el, 'Unlock').getAttribute('aria-busy')).toBeNull(); expect(button(el, 'Lock').disabled).toBe(false)
    vi.advanceTimersByTime(10000); expect(state.callService).toHaveBeenCalledTimes(1)
  })
  it('clears draft codes when switching locks or their code requirements', async () => {
    const { el, props } = await mount()
    await setCode(el, '0123'); props.entity.entity_id = 'lock.other'; await flush()
    expect(el.querySelector('input')!.value).toBe('')
    await setCode(el, '4567'); props.entity.attributes.code_format = null; await flush()
    expect(el.querySelector('input')!.value).toBe('')
  })
  it('opens the code-entry panel from a coded lock tile without sending a command', async () => {
    const { el } = await mount(LockTile)
    el.querySelector<HTMLButtonElement>('.tile-main')!.click(); await flush()
    expect(state.openEntity).toHaveBeenCalledWith('lock.door')
    expect(state.callService).not.toHaveBeenCalled()
  })
  it('cancels an armed unlock when the tile changes target and prevents duplicate sends', async () => {
    const e = entity(); e.attributes.code_format = null
    const { el, props } = await mount(LockTile, e)
    const main = el.querySelector<HTMLButtonElement>('.tile-main')!
    main.click(); await flush(); expect(state.callService).not.toHaveBeenCalled()
    props.entity.entity_id = 'lock.other'; await flush()
    main.click(); await flush(); expect(state.callService).not.toHaveBeenCalled()
    let done!: () => void
    state.callService.mockReturnValue(new Promise<void>(resolve => { done = resolve }))
    main.click(); await flush()
    expect(state.callService.mock.calls[0]).toEqual(['lock', 'unlock', undefined, { entity_id: 'lock.other' }])
    main.click(); expect(state.callService).toHaveBeenCalledTimes(1)
    done(); await flush()
    props.entity.state = 'opening'; await flush(); expect(main.disabled).toBe(true)
  })
})
