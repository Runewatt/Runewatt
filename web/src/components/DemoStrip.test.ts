import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import DemoStrip from './DemoStrip.vue'
import { useHass } from '@/stores/hass'

function fakeStorage(): Storage {
  const m = new Map<string, string>()
  return {
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
    clear: () => m.clear(),
    key: (i: number) => [...m.keys()][i] ?? null,
    get length() {
      return m.size
    },
  }
}

let app: App | null = null
beforeEach(() => {
  vi.stubGlobal('localStorage', fakeStorage())
  setActivePinia(createPinia())
})
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe('the demo house', () => {
  it('always shows a way out', async () => {
    const hass = useHass()
    await hass.connectDemo()
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(DemoStrip)
    app.mount(el)
    await nextTick()
    expect(el.querySelector('[data-testid="demo-strip"]')?.textContent).toContain('Demo house')
    // A development build: back to the sign-in page.
    ;(el.querySelector('[data-testid="leave-demo"]') as HTMLButtonElement).click()
    const end = Date.now() + 3000
    while (hass.mode !== null && Date.now() < end) await new Promise((r) => setTimeout(r, 20))
    await nextTick()
    expect(hass.mode).toBeNull()
    expect(el.querySelector('[data-testid="demo-strip"]')).toBeNull()
  })

  it('is forgotten by the app people install', async () => {
    const hass = useHass()
    await hass.connectDemo()
    await hass.disconnect()
    expect(await hass.resume({ demo: false })).toBe(false)
    expect(hass.mode).toBeNull()
    // And stays forgotten.
    expect(await hass.resume()).toBe(false)
  })
})
