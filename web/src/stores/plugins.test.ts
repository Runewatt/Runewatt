import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createPinia, disposePinia, setActivePinia, type Pinia } from 'pinia'
import { nextTick, shallowReactive } from 'vue'
import { usePlugins } from './plugins'

const send = vi.fn()
const hass = shallowReactive({ conn: { sendMessagePromise: send } })
vi.mock('./hass', () => ({ useHass: () => hass }))
vi.mock('./toasts', () => ({ useToasts: () => ({ push: vi.fn() }) }))
let pinia: Pinia
beforeEach(() => {
  pinia = createPinia(); setActivePinia(pinia)
  send.mockReset(); hass.conn = { sendMessagePromise: send }
})
afterEach(() => disposePinia(pinia))

it('keeps newer catalog results when an older search succeeds or fails late', async () => {
  const store = usePlugins()
  let finish!: (value: unknown) => void
  send.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
  const old = store.search('old')
  send.mockResolvedValueOnce([{ id: 'new' }])
  await store.search('new')
  finish([{ id: 'old' }]); await old
  expect(store.results).toEqual([{ id: 'new' }])
  let reject!: (error: Error) => void
  send.mockImplementationOnce(() => new Promise((_, fail) => { reject = fail }))
  const failed = store.search('slow')
  send.mockResolvedValueOnce([{ id: 'current' }])
  await store.search('current')
  reject(new Error('late failure')); await failed
  expect(store.results).toEqual([{ id: 'current' }])
})

it('does not restore catalog results from a disconnected server', async () => {
  const store = usePlugins()
  let finish!: (value: unknown) => void
  send.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
  const old = store.search('')
  hass.conn = { sendMessagePromise: vi.fn().mockResolvedValue([{ id: 'other-server' }]) }
  await nextTick()
  await store.search('')
  finish([{ id: 'old-server' }]); await old
  expect(store.results).toEqual([{ id: 'other-server' }])
})
