import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import type { Card } from '../types'
import type { HassEntity } from '@/ha/types'
import TodoCard from './TodoCard.vue'

type Item = { uid: string; summary: string; status: 'needs_action' | 'completed'; revision?: string }
const subs = vi.hoisted(() => ({ push: undefined as undefined | ((e: { items: Item[] | null }) => void) }))
const conn = vi.hoisted(() => ({
  subscribeMessage: vi.fn(async (cb: (e: unknown) => void) => {
    subs.push = cb as never
    return async () => {}
  }),
}))
const state = vi.hoisted(() => ({
  conn,
  stale: null as string | null,
  mode: 'live' as string,
  share: null as unknown,
  callService: vi.fn(),
  entities: {} as Record<string, HassEntity>,
}))
const toasts = vi.hoisted(() => ({ push: vi.fn() }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/ui', () => ({ useUi: () => ({ openEntity: vi.fn() }) }))
vi.mock('@/stores/toasts', () => ({ useToasts: () => toasts }))
vi.mock('@/components/Icon.vue', () => ({ default: { render: () => null } }))

let app: App | undefined
afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.innerHTML = ''
  vi.clearAllMocks()
})

const list = (open: number): HassEntity => ({
  entity_id: 'todo.groceries',
  state: String(open),
  attributes: { friendly_name: 'Groceries', supported_features: 119, supports_revision: true },
  last_changed: '',
  last_updated: '',
  context: { id: '', parent_id: null, user_id: null },
})
const flush = async () => {
  for (let i = 0; i < 4; i++) {
    await Promise.resolve()
    await nextTick()
  }
}
async function mount() {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const card: Card = { id: 'g', type: 'todo', w: 2, h: 3, entity: 'todo.groceries' }
  app = createApp({ render: () => h(TodoCard, reactive({ card })) })
  app.mount(el)
  await flush()
  return el
}
const texts = (el: HTMLElement) => [...el.querySelectorAll('.items:not(.done) .text')].map((n) => n.textContent)

describe('to-do list card', () => {
  it('shows the open items, adds one at once, and keeps it once the server shows it', async () => {
    state.entities = { 'todo.groceries': list(1) }
    const el = await mount()
    expect(conn.subscribeMessage).toHaveBeenCalledWith(expect.any(Function), { type: 'todo/item/subscribe', entity_id: 'todo.groceries' })
    subs.push!({ items: [{ uid: 'a', summary: 'Milk', status: 'needs_action', revision: '1' }, { uid: 'b', summary: 'Eggs', status: 'completed', revision: '2' }] })
    await flush()
    expect(texts(el)).toEqual(['Milk'])
    expect(el.querySelector('.count')?.textContent).toBe('1')

    let answer!: () => void
    state.callService.mockReturnValueOnce(new Promise<void>((r) => (answer = r)))
    const input = el.querySelector<HTMLInputElement>('.add input')!
    input.value = '  Bread '
    input.dispatchEvent(new Event('input'))
    el.querySelector<HTMLFormElement>('.add')!.dispatchEvent(new Event('submit'))
    await flush()
    expect(state.callService).toHaveBeenCalledWith('todo', 'add_item', { item: 'Bread' }, { entity_id: 'todo.groceries' }, { quiet: true })
    expect(texts(el)).toEqual(['Milk', 'Bread'])
    expect(input.value).toBe('')
    answer()
    await flush()
    subs.push!({ items: [{ uid: 'a', summary: 'Milk', status: 'needs_action' }, { uid: 'c', summary: 'Bread', status: 'needs_action' }] })
    await flush()
    expect(texts(el)).toEqual(['Milk', 'Bread'])
  })

  it('checks an item off with its revision, and takes a refused change back with the words', async () => {
    state.entities = { 'todo.groceries': list(1) }
    const el = await mount()
    subs.push!({ items: [{ uid: 'a', summary: 'Milk', status: 'needs_action', revision: '7' }] })
    await flush()
    state.callService.mockRejectedValueOnce(new Error('The item changed since it was read: reload the list and try again'))
    el.querySelector<HTMLButtonElement>('.items .check')!.click()
    await flush()
    expect(state.callService).toHaveBeenCalledWith('todo', 'update_item', { item: 'a', status: 'completed', expected_revision: '7' }, { entity_id: 'todo.groceries' }, { quiet: true })
    expect(texts(el)).toEqual(['Milk'])
    expect(toasts.push).toHaveBeenCalledWith('The item changed since it was read: reload the list and try again', 'error')

    state.callService.mockRejectedValueOnce(new Error('The list is full'))
    const input = el.querySelector<HTMLInputElement>('.add input')!
    input.value = 'Tea'
    input.dispatchEvent(new Event('input'))
    el.querySelector<HTMLFormElement>('.add')!.dispatchEvent(new Event('submit'))
    await flush()
    expect(texts(el)).toEqual(['Milk'])
    expect(input.value).toBe('Tea')
  })

  it('offers no changes on a share link without controls, and none while the list is unreadable', async () => {
    state.entities = { 'todo.groceries': list(1) }
    state.mode = 'share'
    state.share = { dashboards: [], control: false, pin: false, calls: [], name: '', expires_at: null }
    try {
      const el = await mount()
      subs.push!({ items: [{ uid: 'a', summary: 'Milk', status: 'needs_action' }] })
      await flush()
      expect(el.querySelector('.add')).toBeNull()
      expect(el.querySelector<HTMLButtonElement>('.items .check')!.disabled).toBe(true)
    } finally {
      state.mode = 'live'
      state.share = null
    }
    app?.unmount()
    const el = await mount()
    subs.push!({ items: null })
    await flush()
    expect(el.querySelector('.note')?.textContent).toBe("The list can't be read right now.")
    expect(el.querySelector<HTMLInputElement>('.add input')!.disabled).toBe(true)
  })
})
