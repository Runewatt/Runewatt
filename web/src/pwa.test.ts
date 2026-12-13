import { afterEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import TEMPLATE from '../sw.template.js?raw'
import { firstUseFiles, serviceWorkerSource, type Emitted } from './sw-build'

/** Run the build step on a pretend build's files, answering the service worker's source. */
function build(files: string[], template = TEMPLATE, later: string[] = []): string {
  return serviceWorkerSource(template, files, later)
}

interface FakeRequest {
  url: string
  method?: string
  mode?: string
}

/** The built service worker, run against pretend caches and network at `scope`. */
function worker(files: string[], scope = 'https://home.example/', later: string[] = []) {
  const source = build([...files, ...later], TEMPLATE, later)
  const listeners: Record<string, (e: unknown) => void> = {}
  const stores = new Map<string, Map<string, Response>>()
  const key = (r: string | FakeRequest) => new URL(typeof r === 'string' ? r : r.url, scope).href
  const caches = {
    async open(name: string) {
      if (!stores.has(name)) stores.set(name, new Map())
      const store = stores.get(name)!
      return {
        async addAll(urls: string[]) {
          for (const u of urls) store.set(key(u), new Response(`kept ${new URL(key(u)).pathname}`))
        },
        async match(r: string | FakeRequest) {
          return store.get(key(r))?.clone()
        },
        async put(r: string | FakeRequest, res: Response) {
          store.set(key(r), res)
        },
        async add(u: string) {
          store.set(key(u), await net({ url: key(u) }))
        },
        keys: async () => [...store.keys()].map((url) => ({ url })),
      }
    },
    keys: async () => [...stores.keys()],
    delete: async (k: string) => stores.delete(k),
    async match(r: string | FakeRequest) {
      for (const s of stores.values()) {
        const hit = s.get(key(r))
        if (hit) return hit.clone()
      }
      return undefined
    },
  }
  const self = {
    location: new URL('sw.js', scope),
    addEventListener: (t: string, f: (e: unknown) => void) => (listeners[t] = f),
    skipWaiting: vi.fn(),
    registration: { showNotification: vi.fn(async (_title: string, _options: NotificationOptions) => {}) },
    clients: {
      claim: vi.fn(async () => {}),
      open: [] as { url: string; focus: () => Promise<unknown>; navigate: (u: string) => Promise<unknown> }[],
      matchAll: vi.fn(async () => self.clients.open),
      openWindow: vi.fn(async (_url: string) => null),
    },
  }
  const net = vi.fn(async (r: FakeRequest) => new Response(`fresh ${new URL(r.url).pathname}`))
  new Function('self', 'caches', 'fetch', source)(self, caches, net)

  async function lifecycle(type: 'install' | 'activate') {
    let done: Promise<unknown> = Promise.resolve()
    listeners[type]!({ waitUntil: (p: Promise<unknown>) => (done = p) })
    await done
  }
  /** What the worker answers, or null when it leaves the request to the browser. */
  async function get(path: string, init: Omit<FakeRequest, 'url'> = {}): Promise<string | null> {
    let answer: Promise<Response> | null = null
    const after: Promise<unknown>[] = []
    const request = { method: 'GET', mode: 'cors', ...init, url: new URL(path, scope).href }
    listeners.fetch!({ request, respondWith: (p: Promise<Response>) => (answer = p), waitUntil: (p: Promise<unknown>) => after.push(p) })
    if (!answer) return null
    const r: Response = await answer
    await Promise.all(after)
    return `${r.status} ${await r.text()}`
  }
  /** Deliver a push with `data` (JSON, or text), waiting for what it does. */
  async function push(data: unknown) {
    let done: Promise<unknown> = Promise.resolve()
    const text = typeof data === 'string' ? data : JSON.stringify(data)
    const payload = data === undefined ? null : { json: () => JSON.parse(text), text: () => text }
    listeners.push!({ data: payload, waitUntil: (p: Promise<unknown>) => (done = p) })
    await done
  }
  /** Tap a notification whose page is `url` (or with this `data`), or one of its buttons. */
  async function tap(url: unknown, action = '', data: Record<string, unknown> = { url }) {
    let done: Promise<unknown> = Promise.resolve()
    const notification = { close: vi.fn(), data }
    listeners.notificationclick!({ notification, action, waitUntil: (p: Promise<unknown>) => (done = p) })
    await done
    return notification
  }
  /** Send the worker a message, waiting for what it does. */
  async function message(data: unknown) {
    let done: Promise<unknown> = Promise.resolve()
    listeners.message!({ data, waitUntil: (p: Promise<unknown>) => (done = p) })
    await done
  }
  return { self, stores, net, listeners, lifecycle, get, source, push, tap, message }
}

describe('the service worker build', () => {
  it('lists the build’s files, without the page or source maps, and names its cache after them', () => {
    const one = build(['index.html', 'assets/app-1.js', 'assets/app-1.js.map', 'assets/app-1.css'])
    expect(one).toContain('const FILES = ["assets/app-1.css","assets/app-1.js"]')
    expect(one).not.toContain('__RUNEWATT_')
    const again = build(['assets/app-1.css', 'index.html', 'assets/app-1.js'])
    const next = build(['index.html', 'assets/app-2.js', 'assets/app-1.css'])
    const cache = (s: string) => /const CACHE = `runewatt-([0-9a-f]{12})`/.exec(s)?.[1]
    expect(cache(one)).toBeDefined()
    expect(cache(one)).toBe(cache(again))
    expect(cache(one)).not.toBe(cache(next))
  })

  it('keeps on first use only what the app can open without', () => {
    const chunk = (c: Partial<Emitted> = {}): Emitted => ({ type: 'chunk', imports: [], dynamicImports: [], ...c })
    const asset: Emitted = { type: 'asset' }
    const bundle: Record<string, Emitted> = {
      'index.html': { type: 'asset', source: '<link rel="preload" href="/assets/outfit-1.woff2"><script src="/assets/index-1.js">' },
      'assets/index-1.js': chunk({
        isEntry: true, imports: ['assets/shared-1.js'],
        dynamicImports: ['assets/DashboardView-1.js', 'assets/mock-1.js', 'assets/fr-1.js', 'assets/mdi-1.js'],
        viteMetadata: { importedCss: new Set(['assets/index-1.css']), importedAssets: new Set(['assets/skyline-1.jpg']) },
      }),
      'assets/index-1.js.map': asset,
      'assets/shared-1.js': chunk(),
      'assets/DashboardView-1.js': chunk({ facadeModuleId: '/r/web/src/views/DashboardView.vue', imports: ['assets/shared-1.js'], dynamicImports: ['assets/LocationPicker-1.js'] }),
      'assets/LocationPicker-1.js': chunk({ facadeModuleId: '/r/web/src/components/settings/LocationPicker.vue', dynamicImports: ['assets/leaflet-1.js'], viteMetadata: { importedCss: new Set(['assets/LocationPicker-1.css']) } }),
      'assets/leaflet-1.js': chunk({ facadeModuleId: '/r/web/node_modules/leaflet/dist/leaflet-src.js' }),
      'assets/mock-1.js': chunk({ facadeModuleId: 'C:\\r\\web\\src\\ha\\mock.ts', imports: ['assets/shared-1.js', 'assets/demo-1.js'] }),
      'assets/demo-1.js': chunk(),
      'assets/fr-1.js': chunk({ facadeModuleId: '/r/web/src/i18n/locales/fr.json' }),
      'assets/mdi-1.js': chunk({ facadeModuleId: '/r/web/src/icons/mdi.json?raw' }),
      'assets/index-1.css': asset,
      'assets/LocationPicker-1.css': asset,
      'assets/outfit-1.woff2': asset,
      'assets/lobster-1.woff2': asset,
      'assets/lobster-1.woff': asset,
      'assets/skyline-1.jpg': asset,
    }
    const later = firstUseFiles(bundle)
    expect(later).toEqual([
      'assets/LocationPicker-1.css', 'assets/LocationPicker-1.js', 'assets/demo-1.js', 'assets/fr-1.js', 'assets/leaflet-1.js',
      'assets/lobster-1.woff', 'assets/lobster-1.woff2', 'assets/mdi-1.js', 'assets/mock-1.js', 'assets/skyline-1.jpg',
    ])
    const source = serviceWorkerSource(TEMPLATE, Object.keys(bundle), later)
    expect(source).toContain('const FILES = ["assets/DashboardView-1.js","assets/index-1.css","assets/index-1.js","assets/outfit-1.woff2","assets/shared-1.js"]')
    expect(source).toContain(`const LATER = ${JSON.stringify(later)}`)
    // A new release of a file kept on first use is still a new release.
    const cache = (s: string) => /const CACHE = `runewatt-([0-9a-f]{12})`/.exec(s)?.[1]
    const changed = serviceWorkerSource(TEMPLATE, [...Object.keys(bundle), 'assets/fr-2.js'].filter((f) => f !== 'assets/fr-1.js'), later)
    expect(cache(changed)).not.toBe(cache(source))
  })

  it('refuses a template that lost its placeholders', () => {
    expect(() => build(['assets/a.js'], 'const FILES = []')).toThrow(/placeholders/)
  })
})

describe('the service worker', () => {
  it('keeps the page and the build’s files, under the folder it’s served from', async () => {
    const w = worker(['assets/a.js', 'assets/a.css'], 'https://example.github.io/Runewatt/')
    await w.lifecycle('install')
    const [name, store] = [...w.stores.entries()][0]!
    expect(name).toMatch(/^runewatt-[0-9a-f]{12}$/)
    expect([...store.keys()].sort()).toEqual([
      'https://example.github.io/Runewatt/',
      'https://example.github.io/Runewatt/assets/a.css',
      'https://example.github.io/Runewatt/assets/a.js',
    ])
  })

  it('drops older releases’ files when it takes over, and leaves other caches alone', async () => {
    const w = worker(['assets/a.js'])
    await (await caches_(w, 'runewatt-0123456789ab')).addAll(['/old.js'])
    await (await caches_(w, 'someone-else')).addAll(['/x'])
    await w.lifecycle('install')
    await w.lifecycle('activate')
    const left = [...w.stores.keys()]
    expect(left).toHaveLength(2)
    expect(left).toContain('someone-else')
    expect(left).not.toContain('runewatt-0123456789ab')
    expect(w.self.clients.claim).toHaveBeenCalled()
  })

  it('answers the build’s files from what it kept, and asks the server for the page first', async () => {
    const w = worker(['assets/a.js'])
    await w.lifecycle('install')
    expect(await w.get('/assets/a.js')).toBe('200 kept /assets/a.js')
    expect(w.net).not.toHaveBeenCalled()
    expect(await w.get('/settings/accounts', { mode: 'navigate' })).toBe('200 fresh /settings/accounts')
  })

  it('opens the kept page when the server can’t be reached, and says so when there’s none', async () => {
    const w = worker(['assets/a.js'])
    w.net.mockRejectedValue(new TypeError('offline'))
    expect(await w.get('/dashboards/home', { mode: 'navigate' })).toBe('503 Runewatt can’t be reached.')
    await w.lifecycle('install')
    expect(await w.get('/dashboards/home', { mode: 'navigate' })).toBe('200 kept /')
  })

  it('keeps a file few homes use when it’s first used, and opens it with no connection after', async () => {
    const w = worker(['assets/a.js'], 'https://example.github.io/Runewatt/', ['assets/mock.js', 'assets/fr.js'])
    await w.lifecycle('install')
    const store = [...w.stores.values()][0]!
    expect([...store.keys()]).not.toContain('https://example.github.io/Runewatt/assets/mock.js')
    expect(await w.get('/Runewatt/assets/mock.js')).toBe('200 fresh /Runewatt/assets/mock.js')
    w.net.mockRejectedValue(new TypeError('offline'))
    expect(await w.get('/Runewatt/assets/mock.js')).toBe('200 fresh /Runewatt/assets/mock.js')
    expect(await w.get('/Runewatt/assets/a.js')).toBe('200 kept /Runewatt/assets/a.js')
    // A failed answer isn't kept.
    w.net.mockResolvedValue(new Response('gone', { status: 404 }))
    expect(await w.get('/Runewatt/assets/fr.js')).toBe('404 gone')
    expect([...store.keys()]).not.toContain('https://example.github.io/Runewatt/assets/fr.js')
  })

  it('keeps what the page loaded before it looked after it, and only its own files kept on first use', async () => {
    const w = worker(['assets/a.js'], 'https://home.example/', ['assets/mock.js', 'assets/fr.js'])
    await w.lifecycle('install')
    await w.message({ keep: ['https://home.example/assets/mock.js', 'https://home.example/assets/a.js', 'https://elsewhere.example/assets/fr.js', 'https://home.example/api/states', 42] })
    const store = [...w.stores.values()][0]!
    expect([...store.keys()].sort()).toEqual(['https://home.example/', 'https://home.example/assets/a.js', 'https://home.example/assets/mock.js'])
    expect(w.net).toHaveBeenCalledTimes(1)
    await w.message({ keep: ['https://home.example/assets/mock.js'] })
    expect(w.net).toHaveBeenCalledTimes(1)
  })

  it('carries files kept on first use over to a release that still has them', async () => {
    const w = worker(['assets/a-2.js'], 'https://home.example/', ['assets/mock-1.js', 'assets/fr-2.js'])
    const old = await caches_(w, 'runewatt-0123456789ab')
    await old.addAll(['/assets/a-1.js', '/assets/mock-1.js', '/assets/fr-1.js'])
    await w.lifecycle('install')
    await w.lifecycle('activate')
    expect([...w.stores.keys()]).toHaveLength(1)
    const store = [...w.stores.values()][0]!
    expect([...store.keys()].sort()).toEqual(['https://home.example/', 'https://home.example/assets/a-2.js', 'https://home.example/assets/mock-1.js'])
    w.net.mockRejectedValue(new TypeError('offline'))
    expect(await w.get('/assets/mock-1.js')).toBe('200 /assets/mock-1.js')
  })

  it('reports its own build files, including a subpath deployment', () => {
    const w = worker(['assets/current.js'], 'https://example.github.io/Runewatt/')
    const postMessage = vi.fn()
    w.listeners.message!({data:'build-files', ports:[{postMessage}]})
    expect(postMessage).toHaveBeenCalledWith(['https://example.github.io/Runewatt/assets/current.js'])
  })

  it('never answers the API, sign-in, changes, other sites or files it doesn’t know', async () => {
    const w = worker(['assets/a.js'])
    await w.lifecycle('install')
    expect(await w.get('/api/states')).toBeNull()
    expect(await w.get('/api/websocket', { mode: 'navigate' })).toBeNull()
    expect(await w.get('/auth/authorize', { mode: 'navigate' })).toBeNull()
    expect(await w.get('/assets/a.js', { method: 'POST' })).toBeNull()
    expect(await w.get('https://elsewhere.example/assets/a.js')).toBeNull()
    expect(await w.get('/assets/b.js')).toBeNull()
    expect(await w.get('/demo/camera-front-door.jpg')).toBeNull()
    expect(await w.get('/apiary', { mode: 'navigate' })).toBe('200 fresh /apiary')
  })

  it('shows a notification the server sent, with only the app’s own pages to open', async () => {
    const w = worker(['assets/a.js'], 'https://example.github.io/Runewatt/')
    await w.push({ title: 'Garage', body: 'The door is open.', url: '/dashboards/home', tag: 'garage' })
    expect(w.self.registration.showNotification).toHaveBeenLastCalledWith('Garage', {
      body: 'The door is open.',
      tag: 'garage',
      icon: '/Runewatt/icon-192.png',
      actions: [],
      data: { url: '/dashboards/home', answer: undefined, actions: [] },
    })
    await w.push({ body: 'x', url: 'https://evil.example/' })
    expect(w.self.registration.showNotification.mock.lastCall![1].data).toEqual({ url: '/', actions: [] })
    await w.push({ body: 'x', url: '//evil.example/' })
    expect(w.self.registration.showNotification.mock.lastCall![1].data).toEqual({ url: '/', actions: [] })
    await w.push('plain words')
    expect(w.self.registration.showNotification).toHaveBeenLastCalledWith('Runewatt', expect.objectContaining({ body: 'plain words' }))
    await w.push(undefined)
    expect(w.self.registration.showNotification).toHaveBeenLastCalledWith('Runewatt', expect.objectContaining({ body: '' }))
  })

  it('opens the notification’s page: in the app when it’s open, in a new window when not', async () => {
    const w = worker(['assets/a.js'], 'https://example.github.io/Runewatt/')
    const n = await w.tap('/dashboards/home')
    expect(n.close).toHaveBeenCalled()
    expect(w.self.clients.openWindow).toHaveBeenCalledWith('https://example.github.io/Runewatt/dashboards/home')

    const navigate = vi.fn(async () => null)
    const tab = { url: 'https://example.github.io/Runewatt/settings', focus: vi.fn(async () => tab), navigate }
    w.self.clients.open.push({ url: 'https://example.github.io/elsewhere/', focus: vi.fn(), navigate: vi.fn() }, tab)
    await w.tap('/automations')
    expect(tab.focus).toHaveBeenCalled()
    expect(navigate).toHaveBeenCalledWith('https://example.github.io/Runewatt/automations')
    expect(w.self.clients.openWindow).toHaveBeenCalledOnce()
  })

  it('shows a notification’s buttons and sends a tapped one back to the server', async () => {
    const w = worker(['assets/a.js'], 'https://home.example/')
    await w.push({
      title: 'Garage',
      body: 'Open',
      url: '/dashboards/home',
      answer: 'signed',
      actions: [
        { action: 'CLOSE_GARAGE', title: 'Close it', uri: null },
        { action: 'URI', title: 'Show', uri: '/dashboards/garage' },
        { title: 'No action' },
      ],
    })
    const options = w.self.registration.showNotification.mock.lastCall![1] as NotificationOptions & {
      actions: unknown[]
      data: Record<string, unknown>
    }
    expect(options.actions).toEqual([
      { action: 'CLOSE_GARAGE', title: 'Close it' },
      { action: 'URI', title: 'Show' },
    ])
    const data = options.data

    // A button that fires an action: posted to the server, the app stays closed.
    w.net.mockResolvedValueOnce(new Response(null, { status: 204 }))
    await w.tap(null, 'CLOSE_GARAGE', data)
    const [url, init] = w.net.mock.lastCall! as unknown as [string, RequestInit]
    expect(url).toBe('https://home.example/api/runewatt/push/action')
    expect(init.method).toBe('POST')
    expect(JSON.parse(String(init.body))).toEqual({ answer: 'signed', action: 'CLOSE_GARAGE' })
    expect(w.self.clients.openWindow).not.toHaveBeenCalled()

    // Turned down (answered already, too old): the notification's page opens instead.
    w.net.mockResolvedValueOnce(new Response('answered already', { status: 403 }))
    await w.tap(null, 'CLOSE_GARAGE', data)
    expect(w.self.clients.openWindow).toHaveBeenLastCalledWith('https://home.example/dashboards/home')

    // A URI button only opens its page, and only one of the app's own.
    const calls = w.net.mock.calls.length
    await w.tap(null, 'URI', data)
    expect(w.self.clients.openWindow).toHaveBeenLastCalledWith('https://home.example/dashboards/garage')
    await w.push({ body: 'x', url: '/a', actions: [{ action: 'URI', title: 'Away', uri: 'https://evil.example/' }] })
    await w.tap(null, 'URI', w.self.registration.showNotification.mock.lastCall![1].data as Record<string, unknown>)
    expect(w.self.clients.openWindow).toHaveBeenLastCalledWith('https://home.example/a')
    expect(w.net.mock.calls.length).toBe(calls)
  })

  it('never opens another site, even with characters a web address drops', async () => {
    const w = worker(['assets/a.js'], 'https://home.example/')
    for (const url of ['/\t/evil.example', '/\n/evil.example/x', '/\\evil.example']) {
      await w.push({ body: 'x', url, actions: [{ action: 'URI', title: 'Go', uri: url }] })
      const data = w.self.registration.showNotification.mock.lastCall![1].data as Record<string, unknown>
      expect(data.url).toBe('/')
      await w.tap(null, '', data)
      expect(w.self.clients.openWindow).toHaveBeenLastCalledWith('https://home.example/')
      await w.tap(null, 'URI', data)
      expect(w.self.clients.openWindow).toHaveBeenLastCalledWith('https://home.example/')
    }
    // Tapped on a notification shown before this check: still the app's own page.
    await w.tap('/\t/evil.example')
    expect(w.self.clients.openWindow).toHaveBeenLastCalledWith('https://home.example/')
  })

  it('counts notifications on the app’s icon until the app is seen, or sets the number it was given', async () => {
    const w = worker(['assets/a.js'], 'https://home.example/')
    const setAppBadge = vi.fn(async (_n?: number) => {})
    const clearAppBadge = vi.fn(async () => {})
    Object.assign(w.self, { navigator: { setAppBadge, clearAppBadge } })
    await w.push({ body: 'one' })
    await w.push({ body: 'two' })
    expect(setAppBadge).toHaveBeenLastCalledWith(2)
    await w.push({ body: 'set', badge: 7 })
    expect(setAppBadge).toHaveBeenLastCalledWith(7)
    await w.push({ body: 'cleared', badge: 0 })
    expect(clearAppBadge).toHaveBeenCalledTimes(1)
    await w.push({ body: 'again', badge: -3 })
    expect(setAppBadge).toHaveBeenLastCalledWith(1)

    let done: Promise<unknown> = Promise.resolve()
    w.listeners.message!({ data: 'seen', waitUntil: (p: Promise<unknown>) => (done = p) })
    await done
    expect(clearAppBadge).toHaveBeenCalledTimes(2)
    await w.push({ body: 'after' })
    expect(setAppBadge).toHaveBeenLastCalledWith(1)
  })

  it('waits for the page to say switch before taking over', () => {
    const w = worker(['assets/a.js'])
    w.listeners.message!({ data: 'hello' })
    expect(w.self.skipWaiting).not.toHaveBeenCalled()
    w.listeners.message!({ data: 'switch' })
    expect(w.self.skipWaiting).toHaveBeenCalledOnce()
  })
})

/** A cache of the worker's pretend storage, for setting up older releases. */
async function caches_(w: ReturnType<typeof worker>, name: string) {
  if (!w.stores.has(name)) w.stores.set(name, new Map())
  const store = w.stores.get(name)!
  return {
    async addAll(urls: string[]) {
      for (const u of urls) store.set(new URL(u, 'https://home.example/').href, new Response(u))
    },
  }
}

describe('Runewatt as an app', () => {
  afterEach(() => {
    document.querySelectorAll('script[data-update-test]').forEach(s => s.remove())
    vi.unstubAllGlobals()
    vi.restoreAllMocks()
    vi.resetModules()
  })

  async function fresh() {
    vi.resetModules()
    setActivePinia(createPinia())
    return await import('./pwa')
  }

  it('says how to install on each kind of device', async () => {
    const { installHow, app } = await fresh()
    expect(installHow('Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Safari/604.1')).toBe('ios')
    expect(installHow('Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0')).toBe('menu')
    app.installable = true
    expect(installHow('Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)')).toBe('prompt')
  })

  it('keeps the browser’s install offer for the Install button, and notices once installed', async () => {
    const { startApp, install, app } = await fresh()
    await startApp({ register: false })
    expect(app.installable).toBe(false)
    expect(await install()).toBe(false)

    const offer = Object.assign(new Event('beforeinstallprompt', { cancelable: true }), {
      prompt: vi.fn(async () => {}),
      userChoice: Promise.resolve({ outcome: 'accepted' as const }),
    })
    window.dispatchEvent(offer)
    expect(offer.defaultPrevented).toBe(true)
    expect(app.installable).toBe(true)
    expect(await install()).toBe(true)
    expect(offer.prompt).toHaveBeenCalledOnce()
    expect(app.installable).toBe(false)

    window.dispatchEvent(new Event('appinstalled'))
    expect(app.installed).toBe(true)
  })

  it.each([false, true])('offers a reload only when the waiting build differs (already loaded: %s)', async (alreadyLoaded) => {
    const mod = await fresh()
    const { useToasts } = await import('@/stores/toasts')
    const entry = document.createElement('script')
    entry.type = 'module'
    entry.src = '/assets/current.js'
    entry.dataset.updateTest = ''
    document.head.append(entry)
    class Channel {
      port1 = { onmessage: null as null | ((e: {data: string[]}) => void), close() {} }
      port2 = { postMessage: (data: string[]) => this.port1.onmessage?.({data}), close() {} }
    }
    vi.stubGlobal('MessageChannel', Channel)
    const waiting = { postMessage: vi.fn((message: string, ports?: Channel['port2'][]) => {
      if (message === 'build-files') ports?.[0]?.postMessage([alreadyLoaded ? entry.src : new URL('/assets/new.js', entry.src).href])
    }), state: 'installed' }
    const reg = { waiting, installing: null, addEventListener: vi.fn(), update: vi.fn(async () => {}) }
    const container = { controller: {}, register: vi.fn(async () => reg), addEventListener: vi.fn() }
    vi.stubGlobal('navigator', { ...navigator, serviceWorker: container })
    vi.stubGlobal('isSecureContext', true)
    vi.useFakeTimers()
    try {
      await mod.startApp({ register: true })
    } finally {
      vi.useRealTimers()
    }
    expect(container.register).toHaveBeenCalledWith('/sw.js', { scope: '/' })
    await vi.waitFor(() => expect(mod.app.updateReady).toBe(!alreadyLoaded))
    if (alreadyLoaded) {
      expect(useToasts().items).toHaveLength(0)
      expect(waiting.postMessage).not.toHaveBeenCalledWith('switch')
      return
    }
    const toast = useToasts().items.at(-1)!
    expect(toast.message).toMatch(/new version/)
    toast.action!.run()
    expect(waiting.postMessage).toHaveBeenCalledWith('switch')
    expect(container.addEventListener).toHaveBeenCalledWith('controllerchange', expect.any(Function), { once: true })
  })

  it('doesn’t offer anything on the first visit, with no page to replace', async () => {
    const mod = await fresh()
    const reg = { waiting: { postMessage: vi.fn() }, installing: null, addEventListener: vi.fn(), update: vi.fn(async () => {}) }
    const container = { controller: null, register: vi.fn(async () => reg), addEventListener: vi.fn() }
    vi.stubGlobal('navigator', { ...navigator, serviceWorker: container })
    vi.stubGlobal('isSecureContext', true)
    vi.useFakeTimers()
    try {
      await mod.startApp({ register: true })
    } finally {
      vi.useRealTimers()
    }
    expect(mod.app.updateReady).toBe(false)
  })

  it('hands a new worker the files the first visit loaded before it looked after the page', async () => {
    const mod = await fresh()
    const reg = { waiting: null, installing: null, addEventListener: vi.fn(), update: vi.fn(async () => {}) }
    const listeners: Record<string, () => void> = {}
    const container = {
      controller: null as null | { postMessage: ReturnType<typeof vi.fn> },
      register: vi.fn(async () => reg),
      addEventListener: vi.fn((type: string, f: () => void) => (listeners[type] = f)),
    }
    vi.stubGlobal('navigator', { ...navigator, serviceWorker: container })
    vi.stubGlobal('isSecureContext', true)
    const here = location.origin
    vi.spyOn(performance, 'getEntriesByType').mockReturnValue([{ name: `${here}/assets/mock.js` }, { name: 'https://elsewhere.example/x.js' }] as PerformanceEntry[])
    vi.useFakeTimers()
    try {
      await mod.startApp({ register: true })
    } finally {
      vi.useRealTimers()
    }
    container.controller = { postMessage: vi.fn() }
    listeners.controllerchange!()
    expect(container.controller.postMessage).toHaveBeenCalledWith({ keep: [`${here}/assets/mock.js`] })
  })

  it('doesn’t start a service worker on a page that isn’t secure', async () => {
    const mod = await fresh()
    const container = { controller: null, register: vi.fn(), addEventListener: vi.fn() }
    vi.stubGlobal('navigator', { ...navigator, serviceWorker: container })
    vi.stubGlobal('isSecureContext', false)
    await mod.startApp({ register: true })
    expect(container.register).not.toHaveBeenCalled()
  })
})
