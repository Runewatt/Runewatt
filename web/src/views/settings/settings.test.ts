import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import SettingsLayout from './SettingsLayout.vue'
import ServerSettingsView from './ServerSettingsView.vue'
import { useHass } from '@/stores/hass'
import type { SettingsView } from '@/settings/model'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

async function mount(path: string, before?: () => void) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', redirect: '/settings' },
      {
        path: '/settings',
        component: SettingsLayout,
        children: [
          { path: '', component: { template: '<div>appearance</div>' } },
          { path: 'tokens', component: { template: '<div>tokens</div>' } },
          { path: 'developer', component: { template: '<div>developer</div>' } },
          { path: 'connection', component: { template: '<div>connection</div>' } },
          { path: ':page', component: ServerSettingsView, props: true },
        ],
      },
    ],
  })
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ template: '<RouterView />' })
  app.use(createPinia())
  app.use(router)
  await useHass().connectDemo()
  before?.()
  await router.push(path)
  app.mount(el)
  await router.isReady()
  return { el, router }
}

const visible = (el: HTMLElement, sel: string) =>
  [...el.querySelectorAll<HTMLElement>(sel)].filter((x) => !x.classList.contains('unfound') && x.closest('[data-found="false"]') === null)

async function type(el: HTMLElement, q: string) {
  const box = el.querySelector<HTMLInputElement>('[data-testid="settings-find"]')!
  box.value = q
  box.dispatchEvent(new Event('input'))
  await nextTick()
  await wait(50)
}

describe('settings pages', () => {
  it('builds a server page from the declared settings and saves a change', async () => {
    const { el } = await mount('/settings/network')
    await until(() => el.querySelector('[data-key="lan_advertise_ip"]') !== null)
    expect(el.querySelector('.page-head h2')?.textContent).toBe('Local network')
    const input = el.querySelector<HTMLInputElement>('#set-lan_advertise_ip')!
    input.value = '192.168.1.20'
    input.dispatchEvent(new Event('input'))
    input.dispatchEvent(new Event('change'))
    await until(() => el.querySelector('[data-key="lan_advertise_ip"] .reset') !== null)
    expect(el.querySelector('[data-key="lan_advertise_ip"]')?.textContent).toContain('Saved')

    // A bad value is refused and explained, and nothing is saved.
    const port = el.querySelector<HTMLInputElement>('#set-lan_listen_port_base')!
    port.value = '80'
    port.dispatchEvent(new Event('input'))
    port.dispatchEvent(new Event('change'))
    await nextTick()
    expect(el.querySelector('[data-key="lan_listen_port_base"] .err')?.textContent).toContain('From 1024')

    // Reset goes back to the default.
    el.querySelector<HTMLButtonElement>('[data-key="lan_advertise_ip"] .reset')!.click()
    await until(() => el.querySelector('[data-key="lan_advertise_ip"] .reset') === null)
  })

  // Where the home is goes in one field, pasted from a map.
  it('takes coordinates pasted from a map, and saves them as soon as they read as a place', async () => {
    const { el } = await mount('/settings/home')
    await until(() => el.querySelector('#set-coordinates') !== null)
    const box = el.querySelector<HTMLInputElement>('#set-coordinates')!
    const paste = (text: string) => {
      const e = new Event('paste', { cancelable: true }) as ClipboardEvent
      Object.defineProperty(e, 'clipboardData', { value: { getData: () => text } })
      box.dispatchEvent(e)
      return e
    }
    const shown = () => el.querySelector<HTMLInputElement>('#set-coordinates')!.value
    expect(paste('https://www.google.com/maps/place/Willis+Tower/@41.87,-87.63,17z/data=!3m1!4b1!8m2!3d41.8788764!4d-87.6359149').defaultPrevented).toBe(true)
    await until(() => shown() === '41.8788764, -87.6359149')
    await until(() => useHass().config?.latitude === 41.8788764)
    expect(el.querySelector('a[data-testid="see-on-map"]')).toBeNull()
    expect(el.querySelector('button[data-testid="pick-on-map"]')).not.toBeNull()

    // Typed in degrees, minutes and seconds, it's saved when you leave the field.
    box.value = '33°52′07.7″S 151°12′33.5″E'
    box.dispatchEvent(new Event('input'))
    box.dispatchEvent(new Event('change'))
    await until(() => shown() === '-33.8688056, 151.2093056')

    // Something that isn't a place is pasted as usual, and explained when you leave the field.
    expect(paste('my house').defaultPrevented).toBe(false)
    box.value = 'my house'
    box.dispatchEvent(new Event('input'))
    box.dispatchEvent(new Event('change'))
    await nextTick()
    expect(el.querySelector('[data-key="coordinates"] .err')?.textContent).toContain('link from a map')
  })

  it('says when Runewatt seems to be behind a proxy that isn’t listed', async () => {
    const { el } = await mount('/settings/home', () => {
      const conn = useHass().conn!
      const real = conn.sendMessagePromise.bind(conn)
      vi.spyOn(conn, 'sendMessagePromise').mockImplementation((async (msg: { type: string }) => {
        const r = await real(msg)
        if (msg.type !== 'runewatt/settings/get') return r
        const view = r as SettingsView
        return { ...view, settings: view.settings.map((s) => (s.key === 'trusted_proxies' ? { ...s, notice: 'Runewatt seems to be behind a proxy at 127.0.0.1' } : s)) }
      }) as typeof conn.sendMessagePromise)
    })
    await until(() => !!el.querySelector('[data-key="trusted_proxies"] [data-testid="setting-notice"]'))
    expect(el.querySelector('[data-key="trusted_proxies"] [data-testid="setting-notice"]')!.textContent).toContain('proxy at 127.0.0.1')
    expect(el.querySelectorAll('[data-testid="setting-notice"]')).toHaveLength(1)
  })

  it('the Home Assistant page takes a token without ever showing it, and shows the bridge status', async () => {
    const { el } = await mount('/settings/homeassistant')
    await until(() => el.querySelector('[data-key="ha_token"]') !== null)
    await until(() => el.querySelector('[data-testid="ha-bridge-status"]') !== null)
    expect(el.querySelector('[data-testid="ha-bridge-status"]')?.textContent).toContain('Bridge is off')
    const tok = el.querySelector<HTMLInputElement>('#set-ha_token')!
    expect(tok.type).toBe('password')
    expect(tok.hasAttribute('data-1p-ignore')).toBe(true)
    expect(tok.autocomplete).toBe('off')
    expect(tok.placeholder).toBe('Paste it here')

    // Leaving it empty saves nothing.
    tok.dispatchEvent(new Event('change'))
    await nextTick()
    expect(el.querySelector('[data-key="ha_token"] .reset')).toBeNull()

    tok.value = 'abc.def.ghi'
    tok.dispatchEvent(new Event('input'))
    tok.dispatchEvent(new Event('change'))
    await until(() => el.querySelector('[data-key="ha_token"] .reset') !== null)
    // Saved, and the field is empty again: it's never read back.
    expect(tok.value).toBe('')
    expect(tok.placeholder).toContain('Saved')
    expect(el.querySelector('[data-key="ha_token"] .reset')?.textContent).toContain('Remove')

    el.querySelector<HTMLButtonElement>('[data-key="ha_token"] .reset')!.click()
    await until(() => el.querySelector('[data-key="ha_token"] .reset') === null)
  })

  it('the Radios page lists the USB sticks and what each is', async () => {
    const { el } = await mount('/settings/radios')
    await until(() => el.querySelector('[data-testid="radios"]') !== null)
    const rows = [...el.querySelectorAll<HTMLElement>('[data-testid="radios"] li')]
    expect(rows.map((r) => r.dataset.kind)).toEqual(['zigbee', 'zwave'])
    expect(rows[0]?.textContent).toContain('Sonoff Zigbee 3.0 USB Dongle Plus')
    expect(rows[1]?.textContent).toContain('Z-Wave')
    // Both usable: nothing to fix.
    expect(el.querySelector('[data-testid="radios-blocked"]')).toBeNull()
    expect(el.querySelector('[data-testid="radios-docker"]')).toBeNull()
  })

  it('the Radios page sets up Zigbee and pairs devices', async () => {
    const { el } = await mount('/settings/radios')
    await until(() => el.querySelector('[data-testid="zigbee-start"]') !== null)
    expect(el.querySelector('[data-testid="zigbee"]')?.textContent).toContain('Sonoff Zigbee 3.0 USB Dongle Plus')
    el.querySelector<HTMLButtonElement>('[data-testid="zigbee-start"]')!.click()
    await until(() => el.querySelector('[data-testid="zigbee-join"]') !== null)
    expect(el.querySelector('[data-testid="zigbee-state"]')?.textContent).toContain('Running, with 0 devices paired')
    // The demo has no MQTT plugin: the page says to install it.
    expect(el.querySelector('[data-testid="zigbee-mqtt"]')).not.toBeNull()
    el.querySelector<HTMLButtonElement>('[data-testid="zigbee-join"]')!.click()
    await until(() => /Pairing for \d+s/.test(el.querySelector('[data-testid="zigbee-join"]')?.textContent ?? ''))
    el.querySelector<HTMLButtonElement>('[data-testid="zigbee-log-toggle"]')!.click()
    await until(() => (el.querySelector('[data-testid="zigbee-log"]')?.textContent ?? '').includes('Zigbee2MQTT started'))
    // Its own page: the demo has none, so it says so.
    const open = vi.spyOn(window, 'open').mockReturnValue(null)
    el.querySelector<HTMLButtonElement>('[data-testid="zigbee-ui"]')!.click()
    await until(() => (el.querySelector('[role="alert"]')?.textContent ?? '').includes('not in the demo'))
    open.mockRestore()
    el.querySelector<HTMLButtonElement>('[data-testid="zigbee-stop"]')!.click()
    await until(() => el.querySelector('[data-testid="zigbee-start"]') !== null)
  })

  it('the Radios page sets up Z-Wave and adds a secure device with its PIN', async () => {
    const { el } = await mount('/settings/radios')
    await until(() => el.querySelector('[data-testid="zwave-start"]') !== null)
    expect(el.querySelector('[data-testid="zwave"]')?.textContent).toContain('Zooz 800 Z-Wave Stick')
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-start"]')!.click()
    await until(() => el.querySelector('[data-testid="zwave-add"]') !== null)
    expect(el.querySelector('[data-testid="zwave-state"]')?.textContent).toContain('Running')
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-add"]')!.click()
    // It asks for S2: every class it asked for is ticked.
    await until(() => el.querySelector('[data-testid="zwave-grant"]') !== null)
    const boxes = [...el.querySelectorAll<HTMLInputElement>('[data-testid="zwave-grant"] input[type="checkbox"]')]
    expect(boxes.length).toBe(3)
    expect(boxes.every((b) => b.checked)).toBe(true)
    expect(el.querySelector('[data-testid="zwave-grant"]')?.textContent).toContain('S2 Access Control')
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-grant-ok"]')!.click()
    // Then its PIN, with the rest of its key to check it against.
    await until(() => el.querySelector('[data-testid="zwave-pin"]') !== null)
    expect(el.querySelector('[data-testid="zwave-pin"]')?.textContent).toContain('_____-23456')
    const pin = el.querySelector<HTMLInputElement>('[data-testid="zwave-pin"] input')!
    expect(el.querySelector<HTMLButtonElement>('[data-testid="zwave-pin-ok"]')!.disabled).toBe(true)
    pin.value = '12345'
    pin.dispatchEvent(new Event('input'))
    await until(() => !el.querySelector<HTMLButtonElement>('[data-testid="zwave-pin-ok"]')!.disabled)
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-pin-ok"]')!.click()
    await until(() => (el.querySelector('[data-testid="zwave-last"]')?.textContent ?? '').includes('Added device 2'))
    // Removing: waits for the device, and can be stopped.
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-remove"]')!.click()
    await until(() => el.querySelector('[data-testid="zwave-stop-pairing"]') !== null)
    expect(el.querySelector('[data-testid="zwave-pairing"]')?.textContent).toContain('removing')
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-stop-pairing"]')!.click()
    await until(() => el.querySelector('[data-testid="zwave-add"]') !== null)
    // By QR code: something else is refused; a SmartStart code goes on the list.
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-qr-toggle"]')!.click()
    await until(() => el.querySelector('[data-testid="zwave-qr"]') !== null)
    const code = el.querySelector<HTMLInputElement>('[data-testid="zwave-qr"] input')!
    code.value = 'https://example.com'
    code.dispatchEvent(new Event('input'))
    await wait(0)
    expect(el.querySelector<HTMLButtonElement>('[data-testid="zwave-qr-ok"]')!.disabled).toBe(true)
    code.value = `9001 ${'0'.repeat(60)}`
    code.dispatchEvent(new Event('input'))
    await until(() => !el.querySelector<HTMLButtonElement>('[data-testid="zwave-qr-ok"]')!.disabled)
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-qr-ok"]')!.click()
    await until(() => (el.querySelector('[data-testid="zwave-last"]')?.textContent ?? '').includes('SmartStart list'))
    expect(el.querySelector('[data-testid="zwave-qr"]')).toBeNull()

    // Its own page opens in a new tab; the demo has none to show, so the tab closes again.
    const tab = { close: vi.fn(), opener: {}, location: { href: '' } }
    const open = vi.spyOn(window, 'open').mockReturnValue(tab as unknown as Window)
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-ui"]')!.click()
    expect(open).toHaveBeenCalledWith('about:blank', '_blank')
    await until(() => tab.close.mock.calls.length > 0)
    await nextTick()
    expect(el.querySelector('[role="alert"]')?.textContent).toContain('not in the demo')
    open.mockRestore()
    el.querySelector<HTMLButtonElement>('[data-testid="zwave-stop"]')!.click()
    await until(() => el.querySelector('[data-testid="zwave-start"]') !== null)
  })

  it('search shows only sections with every word, across pages', async () => {
    const { el, router } = await mount('/settings/home')
    await until(() => el.querySelector('[data-key="location_name"]') !== null)

    await type(el, 'annóunce')
    await until(() => visible(el, '[data-key="lan_advertise_ip"]').length === 1)
    const pages = visible(el, '[data-page]').map((p) => p.dataset.page)
    expect(pages).toContain('network')
    expect(pages).not.toContain('limits')
    expect(visible(el, '[data-key="max_entities"]')).toHaveLength(0)

    await type(el, 'storage per plugin')
    await until(() => visible(el, '[data-key="max_storage_mb"]').length === 1)
    expect(visible(el, '[data-key="lan_advertise_ip"]')).toHaveLength(0)

    // A page whose name matches keeps all its sections; name-only pages are listed too.
    await type(el, 'tokens')
    await until(() => visible(el, '[data-page="tokens"]').length === 1)

    await type(el, 'zzz nothing like this')
    await until(() => el.querySelector('.nothing') !== null)
    expect(el.querySelector('.nothing')?.textContent).toContain('zzz nothing like this')

    // Clicking a page name opens it and clears the search.
    await type(el, 'announce')
    el.querySelector<HTMLButtonElement>('[data-page="network"] .found-head')!.click()
    await until(() => router.currentRoute.value.path === '/settings/network')
    expect(el.querySelector<HTMLInputElement>('[data-testid="settings-find"]')!.value).toBe('')
  })
})
