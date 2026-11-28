import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { notificationsProblem, useNotifications, type PushDevice } from './notifications'
import { useHass } from './hass'
import { app } from '@/pwa'
import { base64url } from '@/ha/passkeys'

const KEY = base64url.encode(new Uint8Array(65).fill(4))
const OTHER_KEY = base64url.encode(new Uint8Array(65).fill(7))

/** A pretend server: the push commands, keeping devices like Runewatt does. */
function server() {
  const devices: PushDevice[] = []
  const sent: Record<string, unknown>[] = []
  const conn = {
    async sendMessagePromise(msg: Record<string, unknown>) {
      sent.push(msg)
      switch (msg.type) {
        case 'runewatt/push/key':
          return { public_key: KEY }
        case 'runewatt/push/subscribe': {
          const sub = msg.subscription as { endpoint: string }
          const d = { id: `push_${devices.length + 1}`, name: msg.name as string, service: 'Google', endpoint: sub.endpoint, created_at: '2026-11-28T00:00:00Z', last_sent_at: null }
          devices.push(d)
          return d
        }
        case 'runewatt/push/list':
          return devices.map((d) => ({ ...d }))
        case 'runewatt/push/delete':
          devices.splice(devices.findIndex((d) => d.id === msg.device_id), 1)
          return null
        case 'runewatt/push/test':
          throw new Error('The push service didn’t take the notification. Try again in a moment.')
      }
      throw new Error(`unexpected ${String(msg.type)}`)
    },
  }
  return { devices, sent, conn }
}

/** A pretend browser that can subscribe, holding `existing` already (made with `key`). */
function browser(existing: string | null = null, key = KEY) {
  const make = (endpoint: string, k: string) => ({
    endpoint,
    options: { applicationServerKey: base64url.decode(k) },
    unsubscribe: vi.fn(async () => {
      current = null
      return true
    }),
    toJSON: () => ({ endpoint, keys: { p256dh: 'p', auth: 'a' } }),
  })
  let current: ReturnType<typeof make> | null = existing ? make(existing, key) : null
  const pushManager = {
    getSubscription: vi.fn(async () => current),
    subscribe: vi.fn(async (o: { applicationServerKey: ArrayBuffer }) => {
      current = make('https://fcm.googleapis.com/fcm/send/new', base64url.encode(o.applicationServerKey))
      return current
    }),
  }
  const permission = { value: 'granted' as NotificationPermission }
  vi.stubGlobal('isSecureContext', true)
  vi.stubGlobal('PushManager', function PushManager() {})
  vi.stubGlobal('Notification', { get permission() { return 'default' }, requestPermission: vi.fn(async () => permission.value) })
  vi.stubGlobal('navigator', { ...navigator, serviceWorker: { ready: Promise.resolve({ pushManager }) } })
  app.worker = true
  return { pushManager, permission, current: () => current }
}

beforeEach(() => setActivePinia(createPinia()))
afterEach(() => {
  vi.unstubAllGlobals()
  app.worker = false
})

describe('notifications on this device', () => {
  it('says why a device can’t get them', () => {
    vi.stubGlobal('isSecureContext', false)
    expect(notificationsProblem()).toMatch(/https/)
    vi.stubGlobal('isSecureContext', true)
    vi.stubGlobal('navigator', { ...navigator, userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)' })
    expect(notificationsProblem()).toMatch(/install Runewatt first/)
    vi.stubGlobal('navigator', { ...navigator, userAgent: 'Mozilla/5.0 (X11; Linux x86_64)' })
    expect(notificationsProblem()).toMatch(/can’t get notifications/)
    browser()
    expect(notificationsProblem()).toBeNull()
    vi.stubGlobal('Notification', { permission: 'denied' })
    expect(notificationsProblem()).toMatch(/blocked/)
  })

  it('subscribes with the server’s key and gives the server the subscription', async () => {
    const s = server()
    const b = browser()
    useHass().conn = s.conn as never
    const notes = useNotifications()
    await notes.refresh()
    expect(notes.supported).toBe(true)
    expect(notes.thisDevice).toBeNull()

    expect(await notes.turnOn('Pixel 9')).toBeNull()
    expect(base64url.encode(b.pushManager.subscribe.mock.calls[0]![0].applicationServerKey)).toBe(KEY)
    expect(s.sent.find((m) => m.type === 'runewatt/push/subscribe')).toMatchObject({ name: 'Pixel 9', subscription: { endpoint: 'https://fcm.googleapis.com/fcm/send/new' } })
    expect(notes.thisDevice?.name).toBe('Pixel 9')

    // A test that fails says so in a sentence.
    expect(await notes.test(notes.thisDevice!)).toMatch(/didn’t take/)

    // Turning it off here ends the browser's subscription too.
    expect(await notes.remove(notes.thisDevice!)).toBeNull()
    expect(b.current()).toBeNull()
    expect(notes.devices).toEqual([])
  })

  it('starts again when the browser’s subscription was made for another server', async () => {
    const s = server()
    const b = browser('https://fcm.googleapis.com/fcm/send/old', OTHER_KEY)
    useHass().conn = s.conn as never
    expect(await useNotifications().turnOn('Laptop')).toBeNull()
    expect(b.pushManager.subscribe).toHaveBeenCalledOnce()
    expect(s.devices[0]!.endpoint).toBe('https://fcm.googleapis.com/fcm/send/new')
  })

  it('reuses the browser’s subscription for this server', async () => {
    const s = server()
    const b = browser('https://fcm.googleapis.com/fcm/send/old')
    useHass().conn = s.conn as never
    expect(await useNotifications().turnOn('Laptop')).toBeNull()
    expect(b.pushManager.subscribe).not.toHaveBeenCalled()
    expect(s.devices[0]!.endpoint).toBe('https://fcm.googleapis.com/fcm/send/old')
  })

  it('says nothing when the person dismisses the prompt, and why when they block it', async () => {
    const s = server()
    const b = browser()
    useHass().conn = s.conn as never
    const notes = useNotifications()
    b.permission.value = 'default'
    expect(await notes.turnOn('Phone')).toBe('')
    b.permission.value = 'denied'
    expect(await notes.turnOn('Phone')).toMatch(/blocked/)
    expect(b.pushManager.subscribe).not.toHaveBeenCalled()
  })

  it('knows a server that doesn’t send them', async () => {
    useHass().conn = { sendMessagePromise: async () => Promise.reject(new Error('Unknown command')) } as never
    const notes = useNotifications()
    await notes.refresh()
    expect(notes.supported).toBe(false)
  })
})
