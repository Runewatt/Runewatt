import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createPinia, disposePinia, setActivePinia, type Pinia } from 'pinia'
import { nextTick, shallowReactive } from 'vue'
import { useNetworkIcons } from './networkIcons'
import type { NetworkHost } from '@/plugins/types'

const send = vi.fn()
const toast = vi.fn()
const hass = shallowReactive({ conn: { sendMessagePromise: send }, ready: true, mode: 'live' })
vi.mock('./hass', () => ({ useHass: () => hass }))
vi.mock('./toasts', () => ({ useToasts: () => ({ push: toast }) }))
const host: NetworkHost = { address: '192.168.1.10', mac: 'aa:bb:cc:11:22:33', kind: 'printer', services: [] }
let pinia: Pinia
let saved: Record<string, string>

beforeEach(() => {
  pinia = createPinia(); setActivePinia(pinia)
  saved = {}; toast.mockReset(); send.mockReset()
  hass.conn = { sendMessagePromise: send }; hass.ready = true; hass.mode = 'live'
  send.mockImplementation(async message => {
    if (message.type === 'frontend/get_user_data') return { value: { ...saved } }
    saved = message.value
    return null
  })
})
afterEach(() => disposePinia(pinia))

it('saves an account choice, follows its MAC through rescans, and restores automatic matching', async () => {
  const icons = useNetworkIcons()
  await vi.waitFor(() => expect(icons.ready).toBe(true))
  await icons.assign(host, 'si:hp')
  expect(saved).toEqual({ 'mac:aabbcc112233': 'si:hp' })
  expect(icons.icon({ ...host, address: '192.168.1.99' })).toBe('si:hp')
  expect(icons.icon({ ...host, mac: '00:11:22:33:44:55' })).toBe('mdi:printer')
  await icons.assign(host, '')
  expect(icons.icon(host)).toBe('mdi:printer')
  expect(saved).toEqual({})
})

it('merges previous changes from another browser before saving and ignores unsafe data', async () => {
  saved = { 'mac:001122334455': 'si:apple', 'host:old.local': '<svg>', 'ip:192.168.1.10': 'si:hp' }
  const icons = useNetworkIcons()
  await vi.waitFor(() => expect(icons.ready).toBe(true))
  saved['host:new.local'] = 'lucide:router'
  await icons.assign(host, 'si:hp')
  expect(saved).toEqual({ 'mac:001122334455': 'si:apple', 'host:new.local': 'lucide:router', 'mac:aabbcc112233': 'si:hp' })
})

it('does not show a failed save as successful or write choices for address-only hosts', async () => {
  const icons = useNetworkIcons()
  await vi.waitFor(() => expect(icons.ready).toBe(true))
  send.mockImplementation(async message => {
    if (message.type === 'frontend/get_user_data') return { value: {} }
    throw Error('Could not save')
  })
  await icons.assign(host, 'si:hp')
  expect(icons.selected(host)).toBe('')
  expect(toast).toHaveBeenCalledWith('Could not save', 'error')
  send.mockClear()
  await icons.assign({ ...host, mac: undefined }, 'si:hp')
  expect(send).not.toHaveBeenCalled()
})

it('discards an old account response after switching connections', async () => {
  let finish!: (value: unknown) => void
  send.mockReturnValueOnce(new Promise(resolve => { finish = resolve }))
  const icons = useNetworkIcons()
  const next = vi.fn().mockResolvedValue({ value: { 'mac:aabbcc112233': 'lucide:printer' } })
  hass.conn = { sendMessagePromise: next }
  await vi.waitFor(() => expect(icons.ready).toBe(true))
  finish({ value: { 'mac:aabbcc112233': 'si:apple' } })
  await nextTick()
  expect(icons.icon(host)).toBe('lucide:printer')
})

it('prevents overlapping writes and an old save from changing a new account', async () => {
  const icons = useNetworkIcons()
  await vi.waitFor(() => expect(icons.ready).toBe(true))
  let finish!: (value: unknown) => void
  send.mockImplementation(async message => {
    if (message.type === 'frontend/get_user_data') return { value: {} }
    return new Promise(resolve => { finish = resolve })
  })
  const pending = icons.assign(host, 'si:hp')
  await vi.waitFor(() => expect(finish).toBeTypeOf('function'))
  await icons.assign(host, 'si:apple')
  expect(send.mock.calls.filter(([m]) => m.type === 'frontend/set_user_data')).toHaveLength(1)
  hass.conn = { sendMessagePromise: vi.fn().mockResolvedValue({ value: {} }) }
  await nextTick()
  finish(null)
  await pending
  expect(icons.selected(host)).toBe('')
})
