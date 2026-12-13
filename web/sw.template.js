// Runewatt's service worker (docs/ui.md, "The app"). The build (vite.config.ts) writes it to
// sw.js with the files of that build in place of the two names below, so each release keeps
// exactly its own files.
//
// - The page and its files are kept, so the app opens at once and on a bad connection. The page
//   itself is always asked for first, and the kept copy only used when the server can't be
//   reached, so a new release shows as soon as it's out.
// - Files few homes use (LATER: other languages, the demo's pretend home, the full icon
//   catalogs, theme fonts and pictures) are kept the first time they're used, not at install,
//   and carried over to the next release when they haven't changed.
// - The API, sign-in and everything else go straight to the server, never kept.
// - A new release waits until the page says to switch (it shows "Reload"), so a page never
//   finds the files it was built with gone.

const FILES = __RUNEWATT_FILES__
const LATER = __RUNEWATT_LATER__
const KNOWN = new Set([...FILES, ...LATER])
const ON_USE = new Set(LATER)
const CACHE = `runewatt-${__RUNEWATT_VERSION__}`
/** The folder the app is served from ("/", or "/Runewatt/" for the demo site). */
const BASE = new URL('./', self.location.href).pathname
const PAGE = BASE

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE).then(async (cache) => {
      await cache.addAll([PAGE, ...FILES.map((f) => BASE + f)])
      await carryOver(cache)
    }),
  )
})

/** The path of a URL under BASE, if it's one of this build's files kept on first use. */
function onUse(url) {
  const u = new URL(url, self.location.href)
  if (u.origin !== self.location.origin || !u.pathname.startsWith(BASE)) return undefined
  const path = u.pathname.slice(BASE.length)
  return ON_USE.has(path) ? path : undefined
}

/** Files kept on first use by an older release that this one has too (same name, same file). */
async function carryOver(cache) {
  try {
    for (const name of await caches.keys()) {
      if (!name.startsWith('runewatt-') || name === CACHE) continue
      const old = await caches.open(name)
      for (const request of await old.keys()) {
        if (!onUse(request.url) || (await cache.match(request))) continue
        const hit = await old.match(request)
        if (hit) await cache.put(request, hit)
      }
    }
  } catch {
    // Only saves a download: never let it stop the install.
  }
}

/** Keep `urls` that this build keeps on first use and doesn't have yet. */
async function keep(urls) {
  const cache = await caches.open(CACHE)
  for (const url of urls) {
    const path = typeof url === 'string' ? onUse(url) : undefined
    if (!path || (await cache.match(BASE + path))) continue
    try {
      await cache.add(BASE + path)
    } catch {
      // Gone from the server, or the connection dropped: kept on its next use instead.
    }
  }
}

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k.startsWith('runewatt-') && k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  )
})

// A notification from the server (notify.runewatt; crates/runewatt-server/src/notify.rs).
self.addEventListener('push', (event) => {
  let n = {}
  try {
    n = event.data ? event.data.json() : {}
  } catch {
    n = { body: event.data ? event.data.text() : '' }
  }
  const text = (v) => (typeof v === 'string' && v.trim() ? v : undefined)
  // A web address drops tabs and line breaks and reads a backslash as /, so `/<tab>/host` is another site.
  const page = (v) => (text(v) && v.startsWith('/') && !v.startsWith('//') && !/[\\\u0000-\u001f\u007f]/.test(v) ? v : undefined)
  const url = page(n.url) ?? '/'
  // Buttons (data.actions): each is {action, title, uri}; a URI one only opens its page.
  const actions = (Array.isArray(n.actions) ? n.actions : [])
    .filter((a) => text(a?.action) && text(a?.title))
    .map((a) => ({ action: a.action, title: a.title, uri: page(a.uri) }))
  event.waitUntil(
    Promise.all([
      self.registration.showNotification(text(n.title) ?? 'Runewatt', {
        body: text(n.body) ?? '',
        tag: text(n.tag),
        icon: `${BASE}icon-192.png`,
        actions: actions.map(({ action, title }) => ({ action, title })),
        data: { url, answer: text(n.answer), actions },
      }),
      badge(Number.isInteger(n.badge) && n.badge >= 0 ? n.badge : undefined),
    ]),
  )
})

// The number on the app's icon: how many notifications came since the app was last open, or
// the number one set (data.push.badge; 0 clears it). Kept in a cache entry, as a service worker
// can be stopped between pushes; the cache is named badge because updates clear runewatt-*.
// The page clears it when it's shown ('seen').
const BADGE = new URL('__runewatt-badge', self.location.href).href

async function badge(set) {
  if (!('setAppBadge' in (self.navigator ?? {}))) return
  try {
    const store = await caches.open('badge')
    const was = Number(await (await store.match(BADGE))?.text()) || 0
    const count = set ?? was + 1
    await store.put(BADGE, new Response(String(count)))
    await (count > 0 ? self.navigator.setAppBadge(count) : self.navigator.clearAppBadge())
  } catch {
    // A badge is a nicety: never let it stop the notification.
  }
}

/** Opens a page of the app: in the app if it's open, in a new window if not. */
function openPage(url) {
  const home = new URL(BASE, self.location.origin).href
  let target = new URL(BASE + String(url ?? '/').replace(/^\/+/, ''), self.location.origin).href
  // Only ever a page of the app itself.
  if (!target.startsWith(home)) target = home
  return self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((open) => {
    const app = open.find((c) => new URL(c.url).pathname.startsWith(BASE))
    if (!app) return self.clients.openWindow(target)
    return app.focus().then((c) => (c ?? app).navigate(target))
  })
}

// Tapping a notification opens its page. Tapping one of its buttons sends the button back to
// the server, which fires mobile_app_notification_action for automations, without opening the
// app; if the server turns it down (too old, answered already), the page opens instead.
self.addEventListener('notificationclick', (event) => {
  event.notification.close()
  const data = event.notification.data ?? {}
  const button = event.action ? (data.actions ?? []).find((a) => a.action === event.action) : undefined
  if (!button) return event.waitUntil(openPage(data.url))
  if (button.action === 'URI') return event.waitUntil(openPage(button.uri ?? data.url))
  event.waitUntil(
    fetch(new URL('/api/runewatt/push/action', self.location.origin).href, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ answer: data.answer ?? '', action: button.action }),
      credentials: 'omit',
    })
      .then((res) => (res.ok ? undefined : openPage(data.url)))
      .catch(() => openPage(data.url)),
  )
})

self.addEventListener('message', (event) => {
  if (event.data === 'build-files') event.ports?.[0]?.postMessage([...KNOWN].map((f) => new URL(BASE + f, self.location.href).href))
  // Files the page loaded before this worker looked after it (the first visit): keep the ones
  // kept on first use, so the demo, a language or a theme opened once also opens offline.
  if (Array.isArray(event.data?.keep)) event.waitUntil?.(keep(event.data.keep))
  if (event.data === 'switch') self.skipWaiting()
  if (event.data === 'seen') event.waitUntil?.(badge(0))
})

/** What a request is: the app's page, one of its files, or something for the server. */
function kind(request) {
  if (request.method !== 'GET') return 'server'
  const url = new URL(request.url)
  if (url.origin !== self.location.origin || !url.pathname.startsWith(BASE)) return 'server'
  const path = url.pathname.slice(BASE.length)
  if (/^(api|auth)(\/|$)/.test(path)) return 'server'
  if (request.mode === 'navigate') return 'page'
  if (KNOWN.has(path)) return 'file'
  return 'server'
}

/** A file from the server; one kept on first use is kept as it passes. */
async function fetched(event) {
  const response = await fetch(event.request)
  if (response.ok && onUse(event.request.url)) {
    const copy = response.clone()
    event.waitUntil?.(caches.open(CACHE).then((cache) => cache.put(event.request, copy)).catch(() => {}))
  }
  return response
}

self.addEventListener('fetch', (event) => {
  const k = kind(event.request)
  if (k === 'file') {
    event.respondWith(caches.match(event.request).then((hit) => hit ?? fetched(event)))
  } else if (k === 'page') {
    event.respondWith(
      fetch(event.request).catch(() =>
        caches.match(PAGE).then((hit) => hit ?? new Response('Runewatt can’t be reached.', { status: 503, headers: { 'Content-Type': 'text/plain; charset=utf-8' } })),
      ),
    )
  }
  // Anything else: not answered here, so the browser asks the server as usual.
})
