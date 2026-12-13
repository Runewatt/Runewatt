// Runewatt as an app (docs/ui.md, "The app"): the service worker that keeps the app's files
// (built from sw.template.js), offering a new release once it's ready, and installing the app on
// this device. Browsers allow all of it only on secure pages: https, or localhost.
import { reactive } from 'vue'
import { useToasts } from '@/stores/toasts'
import { t } from '@/i18n'

interface InstallPrompt extends Event {
  prompt(): Promise<void>
  userChoice: Promise<{ outcome: 'accepted' | 'dismissed' }>
}

export const app = reactive({
  /** The browser offered to install the app (Chrome, Edge, Samsung Internet on Android). */
  installable: false,
  /** Running as an installed app, in its own window. */
  installed: false,
  /** A new release is ready: reload to use it. */
  updateReady: false,
  /** The service worker is registered, so notifications can be turned on. */
  worker: false,
})

let prompt: InstallPrompt | null = null
let waiting: ServiceWorker | null = null

/** Installed, and opened from the home screen or app list. */
export function runningInstalled(): boolean {
  if (typeof window === 'undefined') return false
  return window.matchMedia?.('(display-mode: standalone)').matches === true || (navigator as Navigator & { standalone?: boolean }).standalone === true
}

/** Which way installing goes on this device. */
export function installHow(ua = typeof navigator !== 'undefined' ? navigator.userAgent : ''): 'prompt' | 'ios' | 'menu' {
  if (app.installable) return 'prompt'
  if (/iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && typeof navigator !== 'undefined' && navigator.maxTouchPoints > 1)) return 'ios'
  return 'menu'
}

/** Ask the browser to install the app. Answers whether it was. */
export async function install(): Promise<boolean> {
  const p = prompt
  if (!p) return false
  prompt = null
  app.installable = false
  await p.prompt()
  return (await p.userChoice).outcome === 'accepted'
}

/** Switch to the release that's ready: the page reloads once the new service worker has taken over. */
export function useNewRelease() {
  if (!waiting) return location.reload()
  navigator.serviceWorker.addEventListener('controllerchange', () => location.reload(), { once: true })
  waiting.postMessage('switch')
}

/** Compare the waiting cache with the actual entry script already running in this tab.
 * Navigation is network-first, so the page can be newer than its controlling worker.
 * Unknown/old workers must not produce an unverified update claim.
 */
async function containsCurrentPage(w: ServiceWorker): Promise<boolean | null> {
  const entry = document.querySelector<HTMLScriptElement>('script[type="module"][src]')?.src
  if (!entry) return null
  return new Promise(resolve => {
    const channel = new MessageChannel()
    const finish = (result: boolean | null) => {
      clearTimeout(timeout)
      channel.port1.close()
      channel.port2.close()
      resolve(result)
    }
    const timeout = setTimeout(() => finish(null), 2000)
    channel.port1.onmessage = event => finish(Array.isArray(event.data) && event.data.every((f: unknown) => typeof f === 'string') ? event.data.includes(entry) : null)
    try { w.postMessage('build-files', [channel.port2]) } catch { finish(null) }
  })
}

async function offerUpdate(w: ServiceWorker) {
  waiting = w
  const current = await containsCurrentPage(w)
  if (waiting !== w || w.state !== 'installed' || current !== false) return
  if (app.updateReady) return
  app.updateReady = true
  useToasts().push(t('dv.ready'), 'info', { label: t('dv.reload'), run: useNewRelease }, 60_000)
}

function watch(reg: ServiceWorkerRegistration) {
  // Only an update: the first install has no page to replace.
  const consider = (w: ServiceWorker | null) => {
    if (w && navigator.serviceWorker.controller) void offerUpdate(w)
  }
  consider(reg.waiting)
  reg.addEventListener('updatefound', () => {
    const w = reg.installing
    w?.addEventListener('statechange', () => {
      if (w.state === 'installed') consider(w)
    })
  })
  // An app left open for days still hears about releases.
  setInterval(() => void reg.update().catch(() => {}), 60 * 60 * 1000)
}

/** The files of this site the page has loaded so far. */
export function loadedFiles(): string[] {
  const entries = typeof performance !== 'undefined' ? performance.getEntriesByType?.('resource') ?? [] : []
  return entries.map((e) => e.name).filter((u) => u.startsWith(`${location.origin}/`))
}

/** Start the service worker and listen for the install offer. Call once, after the app mounts. */
export async function startApp(opts: { register?: boolean } = {}) {
  app.installed = runningInstalled()
  window.addEventListener('beforeinstallprompt', (e) => {
    e.preventDefault()
    prompt = e as InstallPrompt
    app.installable = true
  })
  window.addEventListener('appinstalled', () => {
    prompt = null
    app.installable = false
    app.installed = true
  })
  const register = opts.register ?? import.meta.env.PROD
  if (!register || !('serviceWorker' in navigator) || !window.isSecureContext) return
  try {
    // The first visit loads before the worker looks after the page: once it does, hand it what
    // was loaded, so files it keeps only on first use (the demo, a language) are kept now too.
    if (!navigator.serviceWorker.controller) {
      navigator.serviceWorker.addEventListener('controllerchange', () => navigator.serviceWorker.controller?.postMessage({ keep: loadedFiles() }), { once: true })
    }
    const reg = await navigator.serviceWorker.register(`${import.meta.env.BASE_URL}sw.js`, { scope: import.meta.env.BASE_URL })
    app.worker = true
    watch(reg)
    seen()
    document.addEventListener('visibilitychange', seen)
  } catch (e) {
    console.warn('Runewatt: the service worker didn’t start', e)
  }
}

/**
 * The app is in front of someone: clear the number on its icon. The service worker counts
 * notifications that came while it wasn't (web/sw.template.js, `badge`).
 */
export function seen() {
  if (document.visibilityState !== 'visible') return
  // A badge is a nicety: never let it get in the way.
  try {
    navigator.serviceWorker?.controller?.postMessage('seen')
    const nav = navigator as Navigator & { clearAppBadge?: () => Promise<void> }
    nav.clearAppBadge?.().catch(() => {})
  } catch {
    // An old browser, or no worker yet.
  }
}
