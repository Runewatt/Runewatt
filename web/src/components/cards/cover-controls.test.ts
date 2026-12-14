import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App, type Component } from 'vue'
import CoverExtras from './CoverExtras.vue'
import CoverTile from './CoverTile.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({ callService: vi.fn(), stale: null }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/ui', () => ({ useUi: () => ({ openEntity: vi.fn() }) }))
vi.mock('../Icon.vue', () => ({ default: { render: () => null } }))
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'cover.test', state: 'open', attributes: { supported_features: 255, current_position: 25, current_tilt_position: 50 }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(component: Component, e = entity()) {
  const props = reactive({ entity: e }), el = document.createElement('div')
  document.body.appendChild(el); app = createApp({ render: () => h(component, props) }); app.mount(el); await flush()
  return { el, props }
}
function button(el: HTMLElement, text: string) { return Array.from(el.querySelectorAll('button')).find(b => b.textContent?.trim() === text)! }
describe('cover detail controls', () => {
  it('keeps an unsent position while unrelated attributes update and resets for another device', async () => {
    const { el, props } = await mount(CoverExtras)
    const input = el.querySelector('input')!
    input.value = '75'; input.dispatchEvent(new Event('input', { bubbles: true }))
    props.entity = { ...entity(), attributes: { ...entity().attributes, battery_level: 80 } }; await flush()
    expect(input.value).toBe('75'); expect(state.callService).not.toHaveBeenCalled()
    props.entity.entity_id = 'cover.other'; await flush(); expect(input.value).toBe('25')
  })
  it('sends position and tilt separately, with explicit movement buttons', async () => {
    const { el } = await mount(CoverExtras)
    const forms = el.querySelectorAll('form'), inputs = el.querySelectorAll('input')
    expect(inputs[0]!.value).toBe('25'); expect(inputs[1]!.value).toBe('50')
    for (const [index, field, service] of [[0, 'position', 'set_cover_position'], [1, 'tilt_position', 'set_cover_tilt_position']] as const) {
      inputs[index]!.value = '75'; inputs[index]!.dispatchEvent(new Event('input', { bubbles: true }))
      forms[index]!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })); await flush()
      expect(state.callService.mock.calls.at(-1)).toEqual(['cover', service, { [field]: 75 }, { entity_id: 'cover.test' }])
    }
    for (const [label, service] of [['Open slats', 'open_cover_tilt'], ['Close slats', 'close_cover_tilt'], ['Stop tilt', 'stop_cover_tilt']]) {
      button(el, label!).click(); await flush(); expect(state.callService.mock.calls.at(-1)![1]).toBe(service)
    }
  })
  it('does not invent readings or expose unsupported commands', async () => {
    const e = entity(); e.attributes.current_position = null; e.attributes.current_tilt_position = null
    const { el, props } = await mount(CoverExtras, e)
    expect(Array.from(el.querySelectorAll('input')).every(i => i.value === '')).toBe(true)
    expect(button(el, 'Set position').disabled).toBe(true); expect(button(el, 'Set tilt').disabled).toBe(true)
    props.entity.attributes.supported_features = 128; await flush()
    expect(el.querySelectorAll('form')).toHaveLength(1); expect(el.querySelector('.tilt-actions')).toBeNull()
    props.entity.attributes.supported_features = 3; await flush(); expect(el.querySelector('fieldset')).toBeNull()
  })
  it('rejects invalid input and disables unavailable and pending controls without retrying', async () => {
    const { el, props } = await mount(CoverExtras)
    const input = el.querySelector('input')!
    input.value = '101'; input.dispatchEvent(new Event('input', { bubbles: true }))
    el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })); await flush()
    expect(state.callService).not.toHaveBeenCalled()
    props.entity.state = 'unavailable'; await flush(); expect(el.querySelector('fieldset')!.disabled).toBe(true)
    button(el, 'Open slats').click(); expect(state.callService).not.toHaveBeenCalled()
    props.entity.state = 'open'; await flush()
    let reject!: (error: Error) => void
    state.callService.mockReturnValue(new Promise((_, fail) => { reject = fail }))
    button(el, 'Open slats').click(); await flush()
    expect(button(el, 'Open slats').getAttribute('aria-busy')).toBe('true'); expect(button(el, 'Close slats').disabled).toBe(true)
    button(el, 'Open slats').click(); button(el, 'Close slats').click(); expect(state.callService).toHaveBeenCalledTimes(1)
    reject(new Error('lost acknowledgment')); await flush()
    expect(button(el, 'Open slats').getAttribute('aria-busy')).toBeNull(); expect(button(el, 'Close slats').disabled).toBe(false)
    expect(state.callService).toHaveBeenCalledTimes(1)
  })
})
describe('cover tile controls', () => {
  it('keeps both directions usable for unknown positions and an open partial cover', async () => {
    const e = entity(); e.attributes.current_position = null; e.state = 'unknown'
    const { el, props } = await mount(CoverTile, e)
    expect(el.querySelector<HTMLButtonElement>('[aria-label="Open"]')!.disabled).toBe(false)
    expect(el.querySelector<HTMLButtonElement>('[aria-label="Close"]')!.disabled).toBe(false)
    props.entity.state = 'open'; await flush()
    expect(el.querySelector<HTMLButtonElement>('[aria-label="Open"]')!.disabled).toBe(false)
    props.entity.attributes.current_position = 100; await flush()
    expect(el.querySelector<HTMLButtonElement>('[aria-label="Open"]')!.disabled).toBe(true)
    props.entity.state = 'closing'; await flush()
    expect(el.querySelector<HTMLButtonElement>('[aria-label="Open"]')!.disabled).toBe(false)
  })
  it('hides unsupported movement controls and disables unavailable devices', async () => {
    const { el, props } = await mount(CoverTile)
    props.entity.attributes.supported_features = 1; await flush()
    expect(el.querySelectorAll('.tile-controls button')).toHaveLength(1)
    props.entity.state = 'unavailable'; await flush()
    const open = el.querySelector<HTMLButtonElement>('[aria-label="Open"]')!
    expect(open.disabled).toBe(true); open.click(); expect(state.callService).not.toHaveBeenCalled()
    props.entity.attributes.supported_features = 128; await flush(); expect(el.querySelector('.tile-controls')).toBeNull()
  })
})
