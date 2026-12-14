import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import DeviceView from './DeviceView.vue'
import { app as pwa } from '@/pwa'
import { useHass } from '@/stores/hass'

async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await new Promise((r) => setTimeout(r, 10))
  }
}

let mounted: App | null = null
afterEach(() => {
  mounted?.unmount()
  mounted = null
  document.body.innerHTML = ''
  Object.assign(pwa, { installable: false, installed: false, updateReady: false, worker: false })
  vi.unstubAllGlobals()
})

async function mount(secure = true, conn?: unknown) {
  vi.stubGlobal('isSecureContext', secure)
  const el = document.createElement('div')
  document.body.appendChild(el)
  const pinia = createPinia()
  mounted = createApp(DeviceView).use(pinia)
  if (conn) {
    setActivePinia(pinia)
    useHass().conn = conn as never
  }
  mounted.mount(el)
  await nextTick()
  return el
}
const shown = (el: HTMLElement, id: string) => el.querySelector(`[data-testid="${id}"]`) !== null

describe('Settings › This device', () => {
  it('says why it can’t install on a page that isn’t secure', async () => {
    const el = await mount(false)
    expect(shown(el, 'install-why-not')).toBe(true)
    expect(el.textContent).toMatch(/https/)
    expect(shown(el, 'install')).toBe(false)
  })

  it('installs with the browser’s offer, when there is one', async () => {
    pwa.installable = true
    const el = await mount()
    expect(shown(el, 'install')).toBe(true)
    expect(shown(el, 'install-why-not')).toBe(false)
  })

  it('walks through Add to Home Screen on an iPhone', async () => {
    vi.stubGlobal('navigator', { ...navigator, userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15' })
    const el = await mount()
    expect(shown(el, 'install-ios')).toBe(true)
    expect(el.textContent).toMatch(/Add to Home Screen/)
  })

  it('points at the browser’s menu otherwise', async () => {
    vi.stubGlobal('navigator', { ...navigator, userAgent: 'Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0' })
    const el = await mount()
    expect(shown(el, 'install-menu')).toBe(true)
  })

  it('says when the server doesn’t send notifications', async () => {
    const el = await mount()
    await until(() => shown(el, 'notifications-unsupported'))
  })

  it('turns notifications on, and lists the account’s devices', async () => {
    const devices = [{ id: 'push_1', name: 'Work laptop', service: 'Mozilla', endpoint: 'https://updates.push.services.mozilla.com/x', created_at: '', last_sent_at: null }]
    const conn = {
      sendMessagePromise: vi.fn(async (m: { type: string }) => {
        if (m.type === 'runewatt/push/list') return devices.map((d) => ({ ...d }))
        if (m.type === 'runewatt/push/key') return { public_key: 'BBBB' }
        if (m.type === 'runewatt/push/subscribe') {
          devices.push({ ...devices[0]!, id: 'push_2', name: 'Here', endpoint: 'https://fcm.googleapis.com/new', service: 'Google' })
          return devices[1]
        }
        throw new Error(m.type)
      }),
    }
    let current: { endpoint: string } | null = null
    const pushManager = {
      getSubscription: async () => current,
      subscribe: async () => (current = { endpoint: 'https://fcm.googleapis.com/new', options: {}, toJSON: () => ({ endpoint: 'https://fcm.googleapis.com/new' }) } as never),
    }
    vi.stubGlobal('PushManager', function PushManager() {})
    vi.stubGlobal('Notification', { permission: 'default', requestPermission: async () => 'granted' })
    vi.stubGlobal('navigator', { ...navigator, serviceWorker: { ready: Promise.resolve({ pushManager }) } })
    pwa.worker = true
    const el = await mount(true, conn)
    await until(() => shown(el, 'push-devices'))
    expect(el.querySelector('[data-testid="push-devices"]')!.textContent).toContain('Work laptop')
    ;(el.querySelector('[data-testid="turn-on"]') as HTMLButtonElement).click()
    await until(() => shown(el, 'notifications-on'))
    expect(el.textContent).toContain('This device')
    expect(el.querySelector('[data-testid="notifications-said"]')!.textContent).toMatch(/on for this device/)
  })

  it('lists the phones with Home Assistant’s app, and removes one', async () => {
    let phones = [
      { webhook_id: 'w1', user_id: 'u1', user_name: 'Sam', mine: true, device_name: 'Pixel 8', app_name: 'Home Assistant', app_version: '2026.11.1', manufacturer: 'Google', model: 'Pixel 8', os_name: 'Android', os_version: '16', created: '', sensors: 14, device_tracker: 'device_tracker.pixel_8', signed_in: true, notify: 'notify.mobile_app_pixel_8' },
      { webhook_id: 'w2', user_id: 'u2', user_name: 'Jordan', mine: false, device_name: 'iPhone', app_name: 'Home Assistant', app_version: '2026.11', manufacturer: 'Apple', model: 'iPhone 16', os_name: 'iOS', os_version: null, created: '', sensors: 9, device_tracker: null, signed_in: false, notify: 'notify.mobile_app_iphone' },
    ]
    const conn = {
      sendMessagePromise: vi.fn(async (m: { type: string; webhook_id?: string }) => {
        if (m.type === 'runewatt/mobile_app/list') return phones
        if (m.type === 'call_service') return { context: {}, response: { sent: 'local' } }
        if (m.type === 'runewatt/mobile_app/remove') return (phones = phones.filter((p) => p.webhook_id !== m.webhook_id)), {}
        throw new Error(m.type)
      }),
    }
    const el = await mount(true, conn)
    await until(() => shown(el, 'phone-list'))
    const list = el.querySelector('[data-testid="phone-list"]')!.textContent!
    expect(list).toContain('14 sensors')
    expect(list).toContain('Jordan')
    expect(list).toContain('signed out')
    expect(el.querySelector('[data-testid="test-phone-w2"]'), 'a signed-out phone gets nothing').toBeNull()
    ;(el.querySelector('[data-testid="test-phone-w1"]') as HTMLButtonElement).click()
    await until(() => shown(el, 'phones-said'))
    expect(el.querySelector('[data-testid="phones-said"]')!.textContent).toMatch(/Sent to Pixel 8 over the app/)
    expect(conn.sendMessagePromise).toHaveBeenCalledWith(expect.objectContaining({ type: 'call_service', domain: 'notify', service: 'mobile_app_pixel_8', return_response: true }))
    ;(el.querySelector('[data-testid="remove-phone-w2"]') as HTMLButtonElement).click()
    await until(() => !el.textContent!.includes('iPhone 16'))
    expect(conn.sendMessagePromise).toHaveBeenCalledWith({ type: 'runewatt/mobile_app/remove', webhook_id: 'w2' })
  })

  it('says so once installed, and offers a release that’s ready', async () => {
    pwa.installed = true
    pwa.updateReady = true
    const el = await mount()
    expect(shown(el, 'installed')).toBe(true)
    expect(shown(el, 'install')).toBe(false)
    expect(shown(el, 'reload')).toBe(true)
  })
})
