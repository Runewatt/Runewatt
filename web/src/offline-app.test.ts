import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, type App as VueApp } from 'vue'
import { createPinia } from 'pinia'
import type { HassEntity } from '@/ha/types'
import type { LastState } from '@/utils/lastState'

// IndexedDB, as a map: jsdom has none.
const db = vi.hoisted(() => new Map<string, unknown>())
vi.mock('@/utils/idb', () => ({
  idbGet: async (k: string) => db.get(k),
  idbSet: async (k: string, v: unknown) => void db.set(k, v),
  idbDelete: async (k: string) => void db.delete(k),
}))

const { default: App } = await import('./App.vue')
const { router } = await import('./router')
const { useHass } = await import('./stores/hass')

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

/** A server that can't be reached: every socket closes at once. */
function unreachableSocket() {
  const s = { readyState: 0, onopen: null, onmessage: null, onclose: null as null | ((e: object) => void), onerror: null, send() {}, close() {} }
  setTimeout(() => s.onclose?.({ code: 1006, reason: '' }), 5)
  return s
}

async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await new Promise((r) => setTimeout(r, 20))
  }
}

const porch: HassEntity = {
  entity_id: 'light.porch', state: 'on', attributes: { friendly_name: 'Porch light' },
  last_changed: '2026-11-28T21:00:00Z', last_updated: '2026-11-28T21:00:00Z', context: { id: 'x', parent_id: null, user_id: null },
}

let app: VueApp | null = null
let hass: ReturnType<typeof useHass> | null = null
beforeEach(() => {
  vi.stubGlobal('localStorage', fakeStorage())
  vi.stubGlobal('WebSocket', unreachableSocket)
  db.clear()
})
afterEach(async () => {
  await hass?.disconnect()
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe('the installed app away from home', () => {
  it('opens on what the home last showed, not the sign-in page', async () => {
    localStorage.setItem('runewatt.session.v1', JSON.stringify({ mode: 'live', url: 'http://h', token: 't' }))
    db.set(
      'last-state.v1',
      JSON.stringify({
        v: 1, url: 'http://h', at: Date.now() - 60_000,
        config: { location_name: 'Elm Street', unit_system: { temperature: '°C' } } as LastState['config'],
        states: { 'light.porch': porch }, areas: [], entityArea: {}, hidden: [],
        // An older server's home: laid out from the rooms, which works offline as it is.
        extras: { dashboards: { supported: false, list: [], byId: {}, themes: [] } },
      } satisfies LastState),
    )
    await router.push('/')
    const el = document.createElement('div')
    document.body.appendChild(el)
    const pinia = createPinia()
    app = createApp(App).use(pinia).use(router)
    app.mount(el)
    hass = useHass(pinia)

    await until(() => !!el.querySelector('[data-testid="offline-banner"]'))
    expect(el.querySelector('[data-testid="sign-in"]')).toBeNull()
    expect(el.querySelector('[data-testid="offline-banner"]')!.textContent).toMatch(/^\s*Can't reach Elm Street\. Showing what it last showed, at .+\. Trying again…\s*$/)
    await until(() => el.textContent!.includes('Porch light'))

    // A page that needs the server says so.
    await router.push('/automations')
    await until(() => !!el.querySelector('[data-testid="offline-page"]'))
    expect(el.querySelector('[data-testid="offline-page"] h1')!.textContent).toBe('Automations needs the connection')
    // It mounts the whole app with its routes' first imports, slow while the full suite runs.
  }, 20_000)
})
