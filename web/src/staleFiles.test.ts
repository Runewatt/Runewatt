import { afterEach, describe, expect, it, vi } from 'vitest'
import { createMemoryHistory, createRouter } from 'vue-router'
import { isMissingFile, QUIET_MS, shouldReload, startStaleReload } from './staleFiles'

function store() {
  const m = new Map<string, string>()
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) }
}

afterEach(() => vi.unstubAllGlobals())

describe('reloading for a file an older release had', () => {
  it('reloads once, then not again for a minute', () => {
    const s = store()
    const t = 1_000_000
    expect(shouldReload(t, s)).toBe(true)
    expect(shouldReload(t + 1, s)).toBe(false)
    expect(shouldReload(t + QUIET_MS - 1, s)).toBe(false)
    expect(shouldReload(t + QUIET_MS, s)).toBe(true)
    expect(shouldReload(t + QUIET_MS + 5_000, s)).toBe(false)
  })

  it('doesn’t reload offline, or with nowhere to keep the stamp', () => {
    const throwing = { getItem: () => { throw new Error('denied') }, setItem: () => {} }
    expect(shouldReload(1, null)).toBe(false)
    expect(shouldReload(1, throwing)).toBe(false)
    vi.stubGlobal('navigator', { ...navigator, onLine: false })
    expect(shouldReload(1, store())).toBe(false)
  })

  it('tells a missing file from other errors', () => {
    expect(isMissingFile(new TypeError('Failed to fetch dynamically imported module: https://h/assets/x.js'))).toBe(true)
    expect(isMissingFile(new TypeError('Importing a module script failed.'))).toBe(true)
    expect(isMissingFile(new Error('error loading dynamically imported module'))).toBe(true)
    expect(isMissingFile(new Error('Cannot read properties of undefined'))).toBe(false)
  })

  it('reloads from a failed preload and a page that wouldn’t load, but only once', async () => {
    vi.stubGlobal('sessionStorage', store())
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', component: { render: () => null } },
        { path: '/gone', component: () => Promise.reject(new TypeError('Failed to fetch dynamically imported module')) },
      ],
    })
    const reload = vi.fn()
    startStaleReload(router, reload)
    await router.push('/gone').catch(() => {})
    expect(reload).toHaveBeenCalledWith('/gone')
    const preload = new Event('vite:preloadError', { cancelable: true })
    window.dispatchEvent(preload)
    expect(preload.defaultPrevented).toBe(false)
    expect(reload).toHaveBeenCalledTimes(1)
  })
})
