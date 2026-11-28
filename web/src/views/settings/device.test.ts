import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import DeviceView from './DeviceView.vue'
import { app as pwa } from '@/pwa'

let mounted: App | null = null
afterEach(() => {
  mounted?.unmount()
  mounted = null
  document.body.innerHTML = ''
  Object.assign(pwa, { installable: false, installed: false, updateReady: false })
  vi.unstubAllGlobals()
})

async function mount(secure = true) {
  vi.stubGlobal('isSecureContext', secure)
  const el = document.createElement('div')
  document.body.appendChild(el)
  mounted = createApp(DeviceView).use(createPinia())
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

  it('says so once installed, and offers a release that’s ready', async () => {
    pwa.installed = true
    pwa.updateReady = true
    const el = await mount()
    expect(shown(el, 'installed')).toBe(true)
    expect(shown(el, 'install')).toBe(false)
    expect(shown(el, 'reload')).toBe(true)
  })
})
