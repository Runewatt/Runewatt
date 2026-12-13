// A page left open across a release can ask for a file of its own release that the server no
// longer has (the service worker keeps rarely used files only once they're used: web/sw.template.js).
// Reloading picks up the new release. A stamp in sessionStorage stops it looping when the file
// is missing for another reason.
import type { Router } from 'vue-router'

const STAMP = 'runewatt.staleReload'
/** No second reload sooner than this after one. */
export const QUIET_MS = 60_000

/**
 * Whether to reload the page for a file that's gone, at `now`. Answers yes at most once a
 * minute, and never offline (the file isn't gone, the connection is) or without somewhere to
 * keep the stamp.
 */
export function shouldReload(now = Date.now(), storage?: Pick<Storage, 'getItem' | 'setItem'> | null): boolean {
  if (typeof navigator !== 'undefined' && navigator.onLine === false) return false
  try {
    // Reading sessionStorage itself throws where the browser blocks it.
    const store = storage === undefined ? globalThis.sessionStorage : storage
    if (!store) return false
    const last = Number(store.getItem(STAMP))
    if (Number.isFinite(last) && last > 0 && now - last < QUIET_MS && now >= last) return false
    store.setItem(STAMP, String(now))
    return true
  } catch {
    return false
  }
}

/** A failed dynamic import of one of the app's files, as each browser words it. */
export function isMissingFile(e: unknown): boolean {
  const text = e instanceof Error ? e.message : String(e)
  return /dynamically imported module|Importing a module script failed|Unable to preload CSS|Failed to load module script/i.test(text)
}

/** Reload on a file of an older release that's gone: from Vite's preloads and the router's lazy pages. */
export function startStaleReload(router: Router, reload: (href?: string) => void = (href) => (href ? location.assign(href) : location.reload())) {
  window.addEventListener('vite:preloadError', (event) => {
    if (!shouldReload()) return
    event.preventDefault()
    reload()
  })
  router.onError((e, to) => {
    if (isMissingFile(e) && shouldReload()) reload(router.resolve(to).href)
  })
}
