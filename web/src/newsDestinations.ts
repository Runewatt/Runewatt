import { NEW_PLUGINS, NEW_SETTINGS, type NewThing } from './news'

export interface NewsDestination { path: string; target?: string }

// Only offer an action when it opens the feature itself. Contextual card improvements
// remain readable notes; an unrelated page is not a useful destination.
const pages = new Set(['scenes', 'scripts', 'energy', 'history', 'logbook', 'batteries', 'performance', 'audit', 'server-logs', 'areas', 'accounts', 'code-cards', 'health-restart', 'zones'])
export function newsDestination(n: NewThing): NewsDestination | undefined {
  if (n.kind === 'intro' || pages.has(n.id)) return { path: n.where }
  const plugin = Object.entries(NEW_PLUGINS).find(([, ids]) => ids.includes(n.id))?.[0]
  if (plugin) return { path: `/plugins?plugin=${encodeURIComponent(plugin)}`, target: `feature-plugin-${plugin}` }
  const setting = Object.entries(NEW_SETTINGS).find(([, id]) => id === n.id)?.[0]
  if (setting) return { path: `${n.where}#setting-${setting}`, target: `setting-${setting}` }
  if (n.id === 'network-map') return { path: '/plugins?network=map', target: 'network-panel' }
  if (['network-groups', 'network-device-icons', 'network-tab', 'network-consoles'].includes(n.id)) {
    return { path: '/plugins?network', target: 'network-panel' }
  }
}

/** Route components and server settings can arrive after navigation has completed. */
export function waitForNewsTarget(id: string, timeout = 10_000): Promise<HTMLElement | null> {
  return new Promise(resolve => {
    const find = () => document.getElementById(id)
    const existing = find()
    if (existing) { resolve(existing); return }
    const observer = new MutationObserver(() => {
      const el = find()
      if (el) finish(el)
    })
    const timer = setTimeout(() => finish(null), timeout)
    function finish(el: HTMLElement | null) {
      clearTimeout(timer)
      observer.disconnect()
      resolve(el)
    }
    observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['id'] })
  })
}
