// A saved era style that moved out of the app into a theme pack (themes/moved.ts): the official
// pack is installed for it, and until then a similar built-in theme shows with a notice.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, reactive, type App } from 'vue'
import { createPinia, disposePinia, setActivePinia, type Pinia } from 'pinia'
import bauhaus from '../../../plugins/themes/bauhaus/pkg/app-themes/bauhaus.json'
import { useThemeStore } from './theme'
import { useThemePacks } from '@/themes/packSync'
import AppearanceView from '@/views/settings/AppearanceView.vue'

const send = vi.fn()
const hass = reactive({ conn: { sendMessagePromise: send } as unknown, ready: true, mode: 'live', offline: false })
const accounts = reactive({ me: { is_admin: true } as { is_admin: boolean } | null })
const push = vi.fn()
vi.mock('./hass', () => ({ useHass: () => hass }))
vi.mock('./accounts', () => ({ useAccounts: () => accounts }))
vi.mock('./toasts', () => ({ useToasts: () => ({ push }) }))
vi.mock('./plugins', () => ({ usePlugins: () => ({ installed: [], refresh: vi.fn() }) }))
const dashboards = reactive({ list: [] as { theme?: string }[], themes: [] as unknown[], current: null as { theme?: string } | null })
vi.mock('@/dashboards/store', () => ({ useDashboards: () => dashboards }))
vi.mock('@/components/NewPip.vue', () => ({ default: defineComponent({ render: () => null }) }))

const PACK = 'runewatt.theme_bauhaus'
const listing = (over: Record<string, unknown> = {}) => ({
  ref: `${PACK}@0.1.0`, id: PACK, name: 'Bauhaus', kind: 'theme', capabilities: [], listing_only: true,
  provenance: { tier: 'signed', verified: false, signed: true, digest: 'ab'.repeat(32) }, ...over,
})

/** A server whose catalog offers `offer` (a listing, or nothing). */
function server(offer: Record<string, unknown> | null) {
  let installed = false
  send.mockImplementation(async (m: { type: string; ref?: string }) => {
    switch (m.type) {
      case 'runewatt/dashboards/app_themes/list':
        return installed ? [{ pack_id: PACK, pack_name: 'Bauhaus', theme: bauhaus }] : []
      case 'runewatt/plugins/list':
        return []
      case 'runewatt/plugins/search':
        return offer ? [offer] : []
      case 'runewatt/plugins/inspect':
        return { ...offer, listing_only: false }
      case 'runewatt/plugins/install':
        installed = true
        return { plugin_id: PACK }
    }
    throw new Error(`unexpected ${m.type}`)
  })
}

const settle = async () => {
  for (let i = 0; i < 12; i++) {
    await nextTick()
    await new Promise((r) => setTimeout(r, 0))
  }
}
const saveChoice = (light: string) => localStorage.setItem('runewatt.theme.v1', JSON.stringify({ mode: 'light', light, dark: 'dusk', accent: null, custom: [] }))
const installs = () => send.mock.calls.filter(([m]) => m.type === 'runewatt/plugins/install').map(([m]) => m)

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

let pinia: Pinia
beforeEach(() => {
  vi.stubGlobal('localStorage', fakeStorage())
  send.mockReset()
  push.mockReset()
  Object.assign(hass, { conn: { sendMessagePromise: send }, ready: true, mode: 'live', offline: false })
  accounts.me = { is_admin: true }
  Object.assign(dashboards, { list: [], themes: [], current: null })
  pinia = createPinia()
  setActivePinia(pinia)
})
afterEach(() => disposePinia(pinia))

describe('a saved style that moved into a theme pack', () => {
  it('installs the official pack, asking for nothing, then shows the style', async () => {
    saveChoice('bauhaus')
    server(listing())
    const theme = useThemeStore()
    // Until the pack arrives, the slot keeps the choice and a similar built-in theme shows.
    expect([theme.lightId, theme.active.id, theme.missing]).toEqual(['bauhaus', 'signal', ['bauhaus']])
    useThemePacks()
    await settle()
    expect(installs()).toEqual([{ type: 'runewatt/plugins/install', ref: `${PACK}@0.1.0`, grants: [], expected_sha256: 'ab'.repeat(32) }])
    expect([theme.active.id, theme.missing]).toEqual(['bauhaus', []])
    expect(push).toHaveBeenCalledWith(expect.stringContaining('Bauhaus'), 'success')
    // Kept for the next start, offline included.
    disposePinia(pinia)
    pinia = createPinia()
    setActivePinia(pinia)
    hass.conn = null
    expect(useThemeStore().active.id).toBe('bauhaus')
  })

  it('shows the stand-in and waits while the server is out of reach', async () => {
    saveChoice('bauhaus')
    server(listing())
    hass.offline = true
    const theme = useThemeStore()
    const packs = useThemePacks()
    await settle()
    expect(send).not.toHaveBeenCalled()
    expect([theme.active.id, theme.missing]).toEqual(['signal', ['bauhaus']])
    hass.offline = false
    await settle()
    expect(installs()).toHaveLength(1)
    expect([theme.active.id, packs.status.bauhaus]).toEqual(['bauhaus', undefined])
  })

  it('leaves the install to an admin, and refuses anything but the plain official pack', async () => {
    saveChoice('bauhaus')
    accounts.me = { is_admin: false }
    server(listing())
    const packs = useThemePacks()
    await settle()
    expect(installs()).toEqual([])
    expect(packs.status.bauhaus).toBe('admin')

    // Signing in as an admin tries again by itself; this catalog has nothing for it.
    server(null)
    accounts.me = { is_admin: true }
    await settle()
    expect(packs.status.bauhaus).toBe('unavailable')
    for (const offer of [listing({ capabilities: [{ id: 'net:http' }] }), listing({ provenance: { tier: 'community', verified: false, signed: false } }), listing({ id: 'someone.bauhaus' }), listing({ kind: 'plugin' })]) {
      server(offer)
      expect(await packs.install('bauhaus')).toBe(false)
      expect(packs.status.bauhaus).toBe('unavailable')
    }
    expect(installs()).toEqual([])
    expect(useThemeStore().active.id).toBe('signal')
  })

  it('gives the slot back to the default when the pack is removed later', () => {
    saveChoice('bauhaus')
    const theme = useThemeStore()
    theme.setPackThemes([{ pack_id: PACK, pack_name: 'Bauhaus', theme: bauhaus }])
    expect(theme.active.id).toBe('bauhaus')
    theme.setPackThemes([])
    expect([theme.lightId, theme.active.id, theme.missing]).toEqual(['porcelain', 'porcelain', []])
  })

  it('drops pack themes that fail validation, and keeps imports off pack ids', () => {
    const theme = useThemeStore()
    theme.setPackThemes([{ pack_id: PACK, pack_name: 'Bauhaus', theme: { ...bauhaus, tokens: { ...bauhaus.tokens, ink: '#F1EADB' } } }, { pack_id: 1, theme: bauhaus }])
    expect(theme.packThemes).toEqual([])
    expect(theme.importTheme(JSON.stringify(bauhaus)).ok).toBe(false)
  })
})

describe('the Appearance notice for a moved style', () => {
  let app: App | null = null
  afterEach(() => {
    app?.unmount()
    app = null
    document.body.innerHTML = ''
  })
  async function mount() {
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(AppearanceView).use(pinia)
    app.component('RouterLink', defineComponent({ props: { to: String }, setup: (p, { slots }) => () => h('a', { href: p.to }, slots.default?.()) }))
    app.mount(el)
    await settle()
    return el
  }

  it('says what is showing meanwhile and installs in one tap', async () => {
    saveChoice('bauhaus')
    server(null)
    useThemePacks()
    const el = await mount()
    const notice = el.querySelector('[data-testid="moved-bauhaus"]')!
    expect(notice.textContent).toContain('Bauhaus is now a downloadable theme pack')
    expect(notice.textContent).toContain('Signal is showing')
    expect(notice.textContent).toContain('No catalog this server can reach offers it')
    server(listing())
    notice.querySelector('button')!.click()
    await settle()
    expect(installs()).toHaveLength(1)
    expect(el.querySelector('[data-testid="moved-bauhaus"]')).toBeNull()
  })

  it('points someone who is not an admin to an admin', async () => {
    saveChoice('bauhaus')
    accounts.me = { is_admin: false }
    server(listing())
    useThemePacks()
    const el = await mount()
    const notice = el.querySelector('[data-testid="moved-bauhaus"]')!
    expect(notice.querySelector('button')).toBeNull()
    expect(notice.textContent).toContain('Ask an admin')
    expect(notice.querySelector('a')!.getAttribute('href')).toBe('/plugins?browse=theme')
  })
})

describe('fonts a theme pack carries', () => {
  it('loads the showing theme’s pack faces over the WebSocket, and nothing for other themes', async () => {
    const added: { family: string }[] = []
    vi.stubGlobal(
      'FontFace',
      class {
        constructor(public family: string) {}
        load = () => Promise.resolve(this)
      },
    )
    Object.defineProperty(document, 'fonts', { configurable: true, value: { add: (f: { family: string }) => added.push(f) } })
    const withFace = { ...bauhaus, font: { ...bauhaus.font, faces: { display: 'Panel Sans' } } }
    const fonts = [{ family: 'Panel Sans', weight: '400', style: 'normal', font_id: 'c'.repeat(64) }]
    send.mockImplementation(async (m: { type: string; font_id?: string }) => {
      if (m.type === 'runewatt/dashboards/app_themes/list') return [{ pack_id: PACK, pack_name: 'Bauhaus', theme: withFace, fonts }]
      if (m.type === 'runewatt/dashboards/font') return { font_id: m.font_id, content_type: 'font/woff2', data: btoa('wOF2') }
      return []
    })
    saveChoice('signal')
    const theme = useThemeStore()
    useThemePacks()
    await settle()
    const fontCalls = () => send.mock.calls.filter(([m]) => m.type === 'runewatt/dashboards/font')
    expect(theme.packOf('bauhaus')?.fonts).toEqual(fonts)
    expect(fontCalls()).toEqual([])
    theme.choose('bauhaus')
    await settle()
    expect(fontCalls()).toEqual([[{ type: 'runewatt/dashboards/font', font_id: 'c'.repeat(64) }]])
    expect(added.map((f) => f.family)).toEqual(['Runewatt bauhaus Panel Sans'])
    vi.unstubAllGlobals()
  })

  it("loads a pack dashboard theme's faces when a dashboard uses it, under its own family", async () => {
    const added: { family: string }[] = []
    vi.stubGlobal(
      'FontFace',
      class {
        constructor(public family: string) {}
        load = () => Promise.resolve(this)
      },
    )
    Object.defineProperty(document, 'fonts', { configurable: true, value: { add: (f: { family: string }) => added.push(f) } })
    send.mockImplementation(async (m: { type: string; font_id?: string }) => {
      if (m.type === 'runewatt/dashboards/font') return { font_id: m.font_id, content_type: 'font/woff2', data: btoa('wOF2') }
      return []
    })
    const ref = `pack:${PACK}/poster`
    const fonts = [{ family: 'Panel Sans', weight: '400', style: 'normal', font_id: 'd'.repeat(64) }]
    dashboards.themes = [{ ref, source: 'pack', pack_id: PACK, pack_name: 'Bauhaus', theme: { id: 'poster', type: { faces: { display: 'Panel Sans' } } }, fonts }]
    saveChoice('signal')
    useThemePacks()
    await settle()
    const fontCalls = () => send.mock.calls.filter(([m]) => m.type === 'runewatt/dashboards/font')
    // No dashboard uses it yet.
    expect(fontCalls()).toEqual([])
    dashboards.current = { theme: ref }
    await settle()
    expect(fontCalls()).toEqual([[{ type: 'runewatt/dashboards/font', font_id: 'd'.repeat(64) }]])
    expect(added.map((f) => f.family)).toEqual(['Runewatt dashboard poster Panel Sans'])
    vi.unstubAllGlobals()
  })
})
