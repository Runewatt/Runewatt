import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import type { HassEntity } from '@/ha/types'
import type { Card } from '../types'
import AlarmPanelCard from './AlarmPanelCard.vue'

const state = vi.hoisted(() => ({ entities: {} as Record<string, HassEntity>, callService: vi.fn(), stale: null as string | null, push: vi.fn() }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/toasts', () => ({ useToasts: () => state }))
vi.mock('@/components/Icon.vue', () => ({ default: { render: () => null } }))
vi.mock('../ConfirmActionSheet.vue', async () => {
  const { defineComponent, h } = await import('vue')
  return { default: defineComponent({ props: { action: Object }, emits: ['close', 'confirm'], setup(props, { emit }) {
    return () => { const action = props.action; return action ? h('div', [h('button', { 'data-confirm': '', onClick: () => emit('confirm', action) }, 'Confirm'), h('button', { 'data-cancel': '', onClick: () => emit('close') }, 'Cancel')]) : null }
  } }) }
})
let app: App | undefined
const entity = (): HassEntity => ({ entity_id: 'alarm_control_panel.home', state: 'disarmed', attributes: { supported_features: 63, code_format: 'number' }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => { vi.clearAllMocks(); state.callService.mockResolvedValue(null); state.stale = null; state.entities = reactive({ 'alarm_control_panel.home': entity() }) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(options: Card['options'] = undefined) {
  const props = reactive({ card: { id: 'alarm', type: 'alarm-panel', entity: 'alarm_control_panel.home', options } as Card })
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp({ render: () => h(AlarmPanelCard, props) }); app.mount(el); await flush()
  return { el, props }
}
function button(el: HTMLElement, text: string) { return Array.from(el.querySelectorAll('button')).find(b => b.textContent?.trim() === text) }
async function setCode(el: HTMLElement, value: string) { const input = el.querySelector('input')!; input.value = value; input.dispatchEvent(new Event('input')); await flush() }

describe('alarm panel controls', () => {
  it('sends long numeric codes only to the confirmed target and clears them immediately', async () => {
    const { el } = await mount()
    expect(el.querySelector('input')!.type).toBe('password')
    expect(el.querySelector('input')!.inputMode).toBe('numeric')
    await setCode(el, '012345678901'); button(el, 'Arm away')!.click(); await flush()
    expect(state.callService).not.toHaveBeenCalled()
    el.querySelector<HTMLButtonElement>('[data-confirm]')!.click(); await flush()
    expect(state.callService).toHaveBeenCalledWith('alarm_control_panel', 'alarm_arm_away', { code: '012345678901' }, { entity_id: ['alarm_control_panel.home'] })
    expect(el.querySelector('input')!.value).toBe('')
    expect(state.entities['alarm_control_panel.home']!.state).toBe('disarmed')
  })
  it('supports text codes and only shows configured modes supported by the panel', async () => {
    state.entities['alarm_control_panel.home']!.attributes = { supported_features: 20, code_format: 'text' }
    const { el } = await mount({ modes: ['home', 'night', 'custom_bypass'] })
    expect(button(el, 'Arm home')).toBeUndefined()
    expect(button(el, 'Arm night')).toBeDefined()
    expect(el.querySelector('.keys')).toBeNull()
    await setCode(el, 'open sesame'); button(el, 'Arm custom bypass')!.click(); await flush()
    el.querySelector<HTMLButtonElement>('[data-confirm]')!.click(); await flush()
    expect(state.callService).toHaveBeenCalledWith('alarm_control_panel', 'alarm_arm_custom_bypass', { code: 'open sesame' }, { entity_id: ['alarm_control_panel.home'] })
  })
  it('cancels pending actions and clears codes on target, state or capability changes', async () => {
    const { el, props } = await mount()
    await setCode(el, '1234'); button(el, 'Arm home')!.click(); await flush()
    state.entities['alarm_control_panel.other'] = { ...entity(), entity_id: 'alarm_control_panel.other' }
    props.card.entity = 'alarm_control_panel.other'; await flush()
    expect(el.querySelector('[data-confirm]')).toBeNull(); expect(el.querySelector('input')!.value).toBe('')
    await setCode(el, '9999'); button(el, 'Arm home')!.click(); await flush()
    state.entities['alarm_control_panel.other']!.state = 'unavailable'; await flush()
    expect(el.querySelector('[data-confirm]')).toBeNull(); expect(el.querySelector('input')!.value).toBe('')
    expect(button(el, 'Arm home')!.disabled).toBe(true)
    expect(state.callService).not.toHaveBeenCalled()
    state.entities['alarm_control_panel.other']!.state = 'disarmed'; await flush()
    button(el, 'Arm home')!.click(); await flush()
    props.card.options = { modes: ['night'] }; await flush()
    expect(el.querySelector('[data-confirm]')).toBeNull()
    expect(button(el, 'Arm home')).toBeUndefined()
    delete state.entities['alarm_control_panel.other']!.attributes.supported_features; await flush()
    expect(button(el, 'Arm night')).toBeUndefined()
  })
  it('allows disarming during arming and does not retry a failed pending command', async () => {
    state.entities['alarm_control_panel.home']!.state = 'arming'
    const { el } = await mount()
    let fail!: (error: Error) => void
    state.callService.mockReturnValue(new Promise((_, reject) => { fail = reject }))
    await setCode(el, '0123'); button(el, 'Disarm')!.click(); await flush()
    el.querySelector<HTMLButtonElement>('[data-confirm]')!.click(); await flush()
    expect(el.querySelector('input')!.value).toBe('')
    expect(button(el, 'Disarm')!.disabled).toBe(true)
    button(el, 'Disarm')!.click(); expect(state.callService).toHaveBeenCalledTimes(1)
    fail(new Error('delivery uncertain')); await flush()
    expect(button(el, 'Disarm')!.disabled).toBe(false)
    expect(state.callService).toHaveBeenCalledTimes(1)
    state.entities['alarm_control_panel.home']!.state = 'unknown'; await flush()
    expect(button(el, 'Disarm')).toBeDefined()
  })
})
