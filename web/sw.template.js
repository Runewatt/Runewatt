// Runewatt's service worker (docs/ui.md, "The app"). The build (vite.config.ts) writes it to
// sw.js with the files of that build in place of the two names below, so each release keeps
// exactly its own files.
//
// - The page and its files are kept, so the app opens at once and on a bad connection. The page
//   itself is always asked for first, and the kept copy only used when the server can't be
//   reached, so a new release shows as soon as it's out.
// - The API, sign-in and everything else go straight to the server, never kept.
// - A new release waits until the page says to switch (it shows "Reload"), so a page never
//   finds the files it was built with gone.

const FILES = __RUNEWATT_FILES__
const CACHE = `runewatt-${__RUNEWATT_VERSION__}`
/** The folder the app is served from ("/", or "/Runewatt/" for the demo site). */
const BASE = new URL('./', self.location.href).pathname
const PAGE = BASE

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE).then((cache) => cache.addAll([PAGE, ...FILES.map((f) => BASE + f)])),
  )
})

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k.startsWith('runewatt-') && k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  )
})

self.addEventListener('message', (event) => {
  if (event.data === 'switch') self.skipWaiting()
})

/** What a request is: the app's page, one of its files, or something for the server. */
function kind(request) {
  if (request.method !== 'GET') return 'server'
  const url = new URL(request.url)
  if (url.origin !== self.location.origin || !url.pathname.startsWith(BASE)) return 'server'
  const path = url.pathname.slice(BASE.length)
  if (/^(api|auth)(\/|$)/.test(path)) return 'server'
  if (request.mode === 'navigate') return 'page'
  if (FILES.includes(path)) return 'file'
  return 'server'
}

self.addEventListener('fetch', (event) => {
  const k = kind(event.request)
  if (k === 'file') {
    event.respondWith(caches.match(event.request).then((hit) => hit ?? fetch(event.request)))
  } else if (k === 'page') {
    event.respondWith(
      fetch(event.request).catch(() =>
        caches.match(PAGE).then((hit) => hit ?? new Response('Runewatt can’t be reached.', { status: 503, headers: { 'Content-Type': 'text/plain; charset=utf-8' } })),
      ),
    )
  }
  // Anything else: not answered here, so the browser asks the server as usual.
})
