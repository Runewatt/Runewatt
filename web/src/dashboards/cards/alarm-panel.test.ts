import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import type { HassEntity } from '@/ha/types'
import { HassCommandError } from '@/ha/client'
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
    expect(state.callService).toHaveBeenCalledWith('alarm_control_panel', 'alarm_arm_away', { code: '012345678901' }, { entity_id: ['alarm_control_panel.home'] }, { quiet: true })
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
    expect(state.callService).toHaveBeenCalledWith('alarm_control_panel', 'alarm_arm_custom_bypass', { code: 'open sesame' }, { entity_id: ['alarm_control_panel.home'] }, { quiet: true })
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
    expect(button(el, 'Disarm')!.getAttribute('aria-busy')).toBe('true')
    button(el, 'Disarm')!.click(); el.querySelector<HTMLButtonElement>('[data-confirm]')?.click(); await flush()
    expect(state.callService).toHaveBeenCalledTimes(1)
    fail(new Error('delivery uncertain')); await flush()
    expect(button(el, 'Disarm')!.hasAttribute('aria-busy')).toBe(false)
    expect(el.querySelector('[data-confirm]')).toBeNull()
    expect(state.callService).toHaveBeenCalledTimes(1)
    state.entities['alarm_control_panel.home']!.state = 'unknown'; await flush()
    expect(button(el, 'Disarm')).toBeDefined()
  })
  it('counts down to the next state and says what set it off', async () => {
    state.entities['alarm_control_panel.home']!.state = 'arming'
    state.entities['alarm_control_panel.home']!.attributes = { supported_features: 11, code_format: null, next_state: 'armed_away', ends_at: new Date(Date.now() + 41_500).toISOString() }
    const { el } = await mount()
    const timer = el.querySelector('[role="timer"]')!
    expect(timer.textContent).toBe('Armed away in 0:42')
    Object.assign(state.entities['alarm_control_panel.home']!, { state: 'pending' })
    state.entities['alarm_control_panel.home']!.attributes = { supported_features: 11, next_state: 'triggered', ends_at: new Date(Date.now() + 74_500).toISOString(), tripped_by: 'binary_sensor.front_door' }
    state.entities['binary_sensor.front_door'] = { ...entity(), entity_id: 'binary_sensor.front_door', state: 'on', attributes: { friendly_name: 'Front door' } }
    await flush()
    expect(el.querySelector('[role="timer"]')!.textContent).toBe('Goes off in 1:15 unless disarmed')
    expect(el.textContent).toContain('Set off by Front door')
    state.entities['alarm_control_panel.home']!.state = 'armed_away'; await flush()
    expect(el.querySelector('[role="timer"]')).toBeNull()
  })
  it('names what is open when arming is refused, and arms anyway only when asked', async () => {
    state.entities['alarm_control_panel.home']!.attributes = { supported_features: 3, code_format: null }
    const message = "alarm_control_panel.home: can't arm while Front door is open. Close it first, or arm anyway (force: true) to leave it out until it closes"
    state.callService.mockRejectedValueOnce(new HassCommandError({ code: 'invalid_format', message }))
    const { el } = await mount()
    button(el, 'Arm away')!.click(); await flush()
    el.querySelector<HTMLButtonElement>('[data-confirm]')!.click(); await flush()
    expect(state.callService).toHaveBeenLastCalledWith('alarm_control_panel', 'alarm_arm_away', undefined, { entity_id: ['alarm_control_panel.home'] }, { quiet: true })
    const alert = el.querySelector('[role="alert"]')!
    expect(alert.textContent).toContain("can't arm while Front door is open")
    expect(alert.textContent).not.toContain('force: true')
    expect(state.push).not.toHaveBeenCalled()
    button(el, 'Arm away anyway')!.click(); await flush()
    el.querySelector<HTMLButtonElement>('[data-confirm]')!.click(); await flush()
    expect(state.callService).toHaveBeenLastCalledWith('alarm_control_panel', 'alarm_arm_away', { force: true }, { entity_id: ['alarm_control_panel.home'] })
    expect(el.querySelector('[role="alert"]')).toBeNull()
  })
})
