import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter, RouterView, type Router } from 'vue-router'
import NavRail from '@/components/NavRail.vue'
import NewsTray from '@/components/NewsTray.vue'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { useAccounts } from '@/stores/accounts'
import { useToasts } from '@/stores/toasts'
import { router as appRouter } from '@/router'
import { INTRO, NEWS, isNew, markAllSeenWithUndo, markSeen, news, newsTray, newOn, newUnder, setPointingOut, unseen, watchNews } from './news'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 3000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await wait(20)
  }
}

/** A localStorage that keeps what it's given, to see what's remembered. */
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
  // The demo keeps its settings there.
  vi.stubGlobal('localStorage', fakeStorage())
  localStorage.setItem('runewatt.news', JSON.stringify({ seen: {}, off: false }))
  news.seen = {}
  news.off = false
  news.baseline = undefined
  newsTray.value = false
})
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

async function mount(before?: () => void): Promise<{ el: HTMLElement; router: Router }> {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { render: () => null } }] })
  const Shell = defineComponent({
    setup() {
      before?.()
      watchNews()
      return () => h('div', [h(NavRail), h(NewsTray)])
    },
  })
  app = createApp(Shell).use(createPinia()).use(router)
  // Somewhere the home is run from, not a dashboard.
  await router.push('/automations')
  app.mount(el)
  await router.isReady()
  return { el, router }
}

describe("what's new", () => {
  it('starts a new visitor with first steps and no historical release flags, including on the dashboard', async () => {
    localStorage.removeItem('runewatt.news')
    const { el, router } = await mount()
    await useHass().connectDemo()
    await until(() => unseen.value.length > 0)
    expect(unseen.value.map((n) => n.id)).toEqual(INTRO.map((n) => n.id))
    expect(NEWS.every((n) => !isNew(n.id))).toBe(true)
    expect(el.querySelector('[data-testid="news-open"]')?.getAttribute('aria-label')).toContain('first steps')
    await router.push('/')
    expect(unseen.value.map((n) => n.id)).toEqual(INTRO.map((n) => n.id))
    markSeen('intro-home')
    expect(JSON.parse(localStorage.getItem('runewatt.news')!).seen).toHaveProperty('intro-home')
    await router.push('/settings/home')
    expect(newOn('/settings/home')).toEqual([])
  })

  it('preserves the baseline and introductions across browsers, but flags subsequent releases', async () => {
    const { router } = await mount()
    const hass = useHass()
    await hass.connectDemo()
    const baseline = NEWS.slice(1).map((n) => n.id)
    let kept: unknown = { seen: { 'intro-home': new Date().toISOString() }, off: false, baseline }
    hass.conn = { sendMessagePromise: async (m: { type: string; value?: unknown }) => {
      if (m.type === 'frontend/get_user_data') return { value: kept }
      if (m.type === 'frontend/set_user_data') kept = m.value
    } } as never
    hass.mode = 'live'
    await until(() => !!news.baseline)
    expect(isNew('intro-home')).toBe(false)
    expect(isNew(NEWS[0]!.id)).toBe(true)
    expect(isNew(NEWS[1]!.id)).toBe(false)
    await router.push('/settings/accounts')
    markSeen('intro-account')
    await until(() => !!(kept as { seen: Record<string, string> }).seen['intro-account'])
    expect((kept as { baseline: string[] }).baseline).toEqual(baseline)
  })

  it('replaces the release backlog with first steps when resuming old unfinished setup', async () => {
    await mount()
    const hass = useHass()
    await hass.connectDemo()
    await until(() => useServerSettings().supported === true)
    let kept: unknown = { seen: {}, off: false }
    hass.conn = { sendMessagePromise: async (m: { type: string; value?: unknown }) => {
      if (m.type === 'frontend/get_user_data') return { value: kept }
      if (m.type === 'frontend/set_user_data') kept = m.value
    } } as never
    hass.mode = 'live'
    await until(() => unseen.value.length === NEWS.length)
    useAccounts().me = { id: 'owner', name: 'Owner', is_owner: true, is_admin: true, hasPassword: false, setupRequired: true }
    await until(() => !!news.baseline)
    expect(unseen.value.map((n) => n.id)).toEqual(INTRO.map((n) => n.id))
    expect((kept as { baseline: string[] }).baseline).toEqual(NEWS.map((n) => n.id))
    expect(newsTray.value).toBe(true)
    useAccounts().me = { ...useAccounts().me!, setupRequired: false, hasPassword: true }
    await nextTick()
    await until(() => unseen.value.length === INTRO.length)
    expect(newsTray.value).toBe(true) // Ready to show when the account form yields to the home.
  })

  it('waits for the account before showing flags and discards a previous account’s delayed response', async () => {
    await mount()
    const hass = useHass()
    await hass.connectDemo()
    await until(() => useServerSettings().supported === true)
    let reply!: (v: unknown) => void
    hass.conn = { sendMessagePromise: () => new Promise((resolve) => { reply = resolve }) } as never
    hass.mode = 'live'
    await until(() => typeof reply === 'function')
    expect(unseen.value).toEqual([])
    let kept: unknown = null
    hass.conn = { sendMessagePromise: async (m: { type: string; value?: unknown }) => {
      if (m.type === 'frontend/get_user_data') return { value: null }
      if (m.type === 'frontend/set_user_data') kept = m.value
    } } as never
    await until(() => kept !== null)
    reply({ value: { seen: {}, off: true } })
    await nextTick()
    expect(news.off).toBe(false)
    expect(news.baseline).toEqual(NEWS.map((n) => n.id))
    expect(unseen.value.map((n) => n.id)).toEqual(INTRO.map((n) => n.id))
  })

  it('points it out, and the tray takes you there', async () => {
    const { el, router } = await mount()
    await useHass().connectDemo()
    // The demo can change settings, so the home's location is among what's new.
    await until(() => useServerSettings().supported === true)
    await nextTick()
    const count = NEWS.length
    expect(el.querySelector('[data-testid="news-open"]')?.getAttribute('aria-label')).toBe(`${count} new`)
    expect(newUnder('/scenes')).toEqual(['scenes'])
    expect(newUnder('/settings')).toEqual(['batteries', 'area-entities', 'eink-oepl', 'eink-dashboards', 'eink-frames', 'names-your-language', 'settings-your-language', 'accessibility', 'sftp-backups', 'google-drive-backups', 'onedrive-backups', 'performance', 'home-map-picker', 'lan-agent', 'web-language', 'plugin-backups', 'agent-presets', 'voice-exposure', 'voice-timers', 'voice-satellites', 'voice-speak', 'voice-pipelines', 'voice-services', 'code-cards', 'first-run-token', 'plugin-process', 'map-card', 'nfc-tags', 'share-target', 'last-state', 'app-badge', 'notification-buttons', 'wall-tablet', 'zigbee-ui', 'zwave-qr', 'zwave-ui', 'zwave', 'zigbee', 'radios', 'mqtt-broker', 'offsite-backups', 'groups', 'template-sensors', 'schedules', 'ha-import-running', 'phone-app-screens', 'people', 'phone-notifications', 'phone-apps', 'temperature-units', 'themes-art', 'restore', 'passkey-autofill', 'notifications', 'app', 'trusted-proxies', 'passkeys', 'accounts', 'paste-coordinates', 'other-addresses', 'ha-import', 'home-location', 'timers'])
    // Appearance is /settings itself.
    expect(newOn('/settings')).toEqual(['names-your-language', 'web-language', 'themes-art'])
    expect(el.querySelector('a[href="/scenes"] .newpip')).not.toBeNull()

    ;(el.querySelector('[data-testid="news-open"]') as HTMLButtonElement).click()
    await nextTick()
    const tray = document.querySelector('[data-testid="news-tray"]')!
    expect(tray.textContent).toContain('Where your home is, and the sun')
    const row = tray.querySelector('[data-news="home-location"]')!
    ;(row.querySelector('button') as HTMLButtonElement).click()
    await until(() => router.currentRoute.value.path === '/settings/home')
    expect(newsTray.value).toBe(false)
    expect(isNew('home-location')).toBe(false)
    expect(unseen.value).toHaveLength(count - 1)
    expect(JSON.parse(localStorage.getItem('runewatt.news')!).seen).toHaveProperty('home-location')
    await nextTick()
    expect(el.querySelector('[data-testid="news-open"]')?.getAttribute('aria-label')).toBe(`${count - 1} new`)
  })

  it('is only for the people who run the home', async () => {
    const { el } = await mount(() => {
      // As for a token without admin: the server refused its settings.
      useServerSettings().supported = false
    })
    await useHass().connectDemo()
    await nextTick()
    expect(unseen.value).toEqual([])
    expect(el.querySelector('[data-testid="news-open"]')).toBeNull()
  })

  it('never shows on a dashboard', async () => {
    const { el, router } = await mount()
    await useHass().connectDemo()
    await until(() => unseen.value.length === NEWS.length)
    for (const p of ['/', '/d/kitchen', '/share', '/share/guest']) {
      await router.push(p)
      await nextTick()
      expect(unseen.value, p).toEqual([])
      expect(el.querySelector('[data-testid="news-open"]'), p).toBeNull()
      expect(el.querySelector('.newpip:not(.newpip-leave-active)'), p).toBeNull()
    }
    await router.push('/scenes')
    await until(() => unseen.value.length === NEWS.length)
  })

  it('what the account has seen is seen in every browser', async () => {
    vi.stubGlobal('localStorage', fakeStorage())
    // This browser's previous account had seen scripts; this account has seen scenes.
    localStorage.setItem('runewatt.news', JSON.stringify({ seen: { scripts: '2026-11-28T10:00:00Z' }, off: false }))
    news.seen = { scripts: '2026-11-28T10:00:00Z' }
    let kept: unknown = { seen: { scenes: '2026-11-28T09:00:00Z' }, off: false }
    const sent: unknown[] = []
    const conn = {
      sendMessagePromise: async (m: { type: string; value?: unknown }) => {
        sent.push(m)
        if (m.type === 'frontend/get_user_data') return { value: kept }
        if (m.type === 'frontend/set_user_data') kept = m.value
        return null
      },
    }
    await mount()
    const hass = useHass()
    await hass.connectDemo()
    // As a live server would be.
    hass.conn = conn as never
    hass.mode = 'live'
    await until(() => !isNew('scenes') && isNew('scripts') && sent.length >= 1)
    expect((kept as { seen: Record<string, string> }).seen).not.toHaveProperty('scripts')
    markSeen('timers')
    await until(() => !!(kept as { seen: Record<string, string> }).seen.timers)
  })

  it('marks everything seen, with Undo, and can stop pointing things out', async () => {
    await mount()
    await useHass().connectDemo()
    await until(() => unseen.value.length === NEWS.length)
    markSeen('scenes')
    expect(isNew('scenes')).toBe(false)
    markAllSeenWithUndo()
    expect(unseen.value).toEqual([])
    const toast = useToasts().items.at(-1)!
    expect(toast.message).toBe(`Marked ${NEWS.length - 1} new things seen`)
    toast.action!.run()
    // Undo brings back what Mark all seen took, not what was seen before.
    expect(unseen.value.map((n) => n.id)).not.toContain('scenes')
    expect(unseen.value).toHaveLength(NEWS.length - 1)
    setPointingOut(false)
    expect(isNew('scripts')).toBe(false)
    setPointingOut(true)
    expect(isNew('scripts')).toBe(true)
  })

  it('nothing is new on a share link', async () => {
    await mount()
    const hass = useHass()
    await hass.connectDemo()
    await until(() => unseen.value.length > 0)
    hass.mode = 'share'
    expect(unseen.value).toEqual([])
  })

  // A new setting has no page of its own: its field carries the pip, and saving it counts as using it.
  it('points out a new setting by its field until it is saved', async () => {
    const { default: ServerSettingsView } = await import('@/views/settings/ServerSettingsView.vue')
    const el = document.createElement('div')
    document.body.appendChild(el)
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/settings/:page', component: ServerSettingsView, props: true }] })
    const Shell = defineComponent({
      setup() {
        watchNews()
        return () => h(RouterView)
      },
    })
    app = createApp(Shell).use(createPinia()).use(router)
    await router.push('/settings/home')
    app.mount(el)
    await useHass().connectDemo()
    await until(() => el.querySelector('[data-key="other_urls"] .newpip') !== null)
    expect(isNew('other-addresses')).toBe(true)
    const box = el.querySelector<HTMLTextAreaElement>('#set-other_urls')!
    box.value = 'http://runewatt.lan:9288'
    box.dispatchEvent(new Event('input'))
    box.dispatchEvent(new Event('change'))
    await until(() => !isNew('other-addresses'))
    // It fades out.
    await until(() => el.querySelector('[data-key="other_urls"] .newpip') === null)
    // It mounts the whole settings page, which is slow when the full suite runs in parallel.
  }, 20_000)

  it('every new thing is somewhere real', () => {
    const ids = new Set<string>()
    for (const n of [...NEWS, ...INTRO]) {
      expect(n.id).toMatch(/^[a-z0-9-]+$/)
      expect(ids.has(n.id), n.id).toBe(false)
      ids.add(n.id)
      expect(n.date).toMatch(/^\d{4}-\d{2}-\d{2}$/)
      expect(Number.isNaN(Date.parse(n.date))).toBe(false)
      expect(n.title && n.body && n.crumb.length).toBeTruthy()
      // A page of the app, not the catch-all that sends unknown paths home.
      const route = appRouter.resolve(n.where)
      expect(route.matched.at(-1)?.path, n.where).not.toContain('pathMatch')
    }
    // Newest first.
    expect([...NEWS].sort((a, b) => b.date.localeCompare(a.date)).map((n) => n.id)).toEqual(NEWS.map((n) => n.id))
  })
})
