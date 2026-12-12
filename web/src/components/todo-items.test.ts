import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import TodoItems from './TodoItems.vue'
import type { HassEntity } from '@/ha/types'

const state = vi.hoisted(() => ({
  conn: { subscribeMessage: vi.fn(), sendMessagePromise: vi.fn() },
  callService: vi.fn(), stale: null, mode: 'live',
}))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
let app: App | undefined
let event: (data: { items: unknown[] | null }) => void
const stop = vi.fn().mockResolvedValue(undefined)
const item = (uid = 'one', summary = 'Buy milk', revision = '"1"') => ({ uid, summary, status: 'needs_action', revision })
const entity = (): HassEntity => ({ entity_id: 'todo.tasks', state: '1', attributes: { supported_features: 119, supports_revision: true }, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } })
async function flush() { await nextTick(); await Promise.resolve(); await nextTick(); await Promise.resolve(); await nextTick() }
beforeEach(() => {
  vi.clearAllMocks()
  state.mode = 'live'
  state.conn.subscribeMessage.mockImplementation(async cb => { event = cb; cb({ items: [item()] }); return stop })
  state.conn.sendMessagePromise.mockResolvedValue({ items: [item()] })
  state.callService.mockResolvedValue(null)
})
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })
async function mount(value = entity()) {
  const props = reactive({ entity: value })
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ render: () => h(TodoItems, props) })
  app.mount(el)
  await flush()
  return { el, props }
}
function button(el: HTMLElement, text: string) { return Array.from(el.querySelectorAll('button')).find(b => b.textContent?.trim() === text)! }
async function fill(el: HTMLElement, selector: string, value: string) {
  const input = el.querySelector<HTMLInputElement>(selector)!
  input.value = value; input.dispatchEvent(new Event('input', { bubbles: true })); await flush()
}

describe('task controls', () => {
  it('shows the entire list with stable rows and sends completion by UID and revision', async () => {
    const { el } = await mount()
    event({ items: Array.from({ length: 500 }, (_, i) => item(String(i), 'Same title')) })
    await flush()
    expect(el.querySelectorAll('li')).toHaveLength(500)
    const row = el.querySelector('[data-task="0"]')!
    row.querySelector<HTMLButtonElement>('[role="checkbox"]')!.click()
    await flush()
    expect(state.callService).toHaveBeenCalledWith('todo', 'update_item', { item: '0', status: 'completed', expected_revision: '"1"' }, { entity_id: 'todo.tasks' }, { quiet: true })
    expect(state.callService).toHaveBeenCalledTimes(1)
  })
  it('keeps drafts and their original revision after conflicts and never retries a write', async () => {
    const { el } = await mount()
    button(el, 'Edit task').click(); await flush()
    await fill(el, 'form input', 'My draft')
    state.callService.mockRejectedValue(new Error('conflict'))
    state.conn.sendMessagePromise.mockResolvedValue({ items: [item('one', 'Remote edit', '"2"')] })
    el.querySelector('form')!.dispatchEvent(new Event('submit', { cancelable: true })); await flush()
    expect(state.callService).toHaveBeenCalledTimes(1)
    expect(state.callService.mock.calls[0]![2]).toEqual({ item: 'one', rename: 'My draft', expected_revision: '"1"' })
    expect(el.querySelector<HTMLInputElement>('form input')!.value).toBe('My draft')
    expect(el.querySelector('[data-task="one"]')!.textContent).toContain('Remote edit')
    expect(el.querySelector('[role="alert"]')!.textContent).toContain('may already be applied')
    event({ items: [item('one', 'Newer edit', '"3"')] }); await flush()
    expect(state.callService).toHaveBeenCalledTimes(1)
    expect(el.querySelector<HTMLInputElement>('form input')!.value).toBe('My draft')
  })
  it('preserves the current list on outages and lets a newer event win over a slow read', async () => {
    const { el } = await mount()
    let resolve!: (value: unknown) => void
    state.conn.sendMessagePromise.mockReturnValue(new Promise(r => { resolve = r }))
    button(el, 'Refresh').click(); await flush()
    event({ items: [item('one', 'Newest')] }); await flush()
    resolve({ items: [item('one', 'Old reply')] }); await flush()
    expect(el.textContent).toContain('Newest')
    expect(el.textContent).not.toContain('Old reply')
    event({ items: null }); await flush()
    expect(el.textContent).toContain('Newest')
    expect(button(el, 'Add task').disabled).toBe(true)
    event({ items: [] }); await flush()
    expect(button(el, 'Add task').disabled).toBe(false)
  })
  it('ignores late events after switching lists and unsubscribes', async () => {
    const { el, props } = await mount()
    const old = event
    props.entity = { ...entity(), entity_id: 'todo.other' }; await flush()
    old({ items: [item('private', 'Wrong list')] }); await flush()
    expect(el.textContent).not.toContain('Wrong list')
    expect(stop).toHaveBeenCalledTimes(1)
    app!.unmount(); app = undefined; await flush()
    expect(stop).toHaveBeenCalledTimes(2)
  })
  it('only exposes supported actions and never sends an unsupported revision extension', async () => {
    const value = entity(); value.attributes = { supported_features: 4 }
    const { el } = await mount(value)
    expect(button(el, 'Add task')).toBeUndefined()
    el.querySelector<HTMLButtonElement>('[role="checkbox"]')!.click(); await flush()
    expect(state.callService.mock.calls[0]![2]).toEqual({ item: 'one', status: 'completed' })
    button(el, 'Edit task').click(); await flush()
    expect(el.querySelector('textarea')).toBeNull()
    expect(button(el, 'Delete task')).toBeUndefined()
  })
})
