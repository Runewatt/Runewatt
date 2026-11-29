import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

/** A pretend Screen Wake Lock: counts requests, and lets the test take the lock away as the browser does. */
function fakeWakeLock() {
  const sentinels: EventTarget[] = []
  const api = {
    requests: 0,
    refuse: false,
    async request() {
      api.requests++
      if (api.refuse) throw new DOMException('no', 'NotAllowedError')
      const s = new EventTarget() as EventTarget & { release(): Promise<void>; released: boolean }
      s.released = false
      s.release = async () => {
        if (s.released) return
        s.released = true
        s.dispatchEvent(new Event('release'))
      }
      sentinels.push(s)
      return s
    },
    /** The browser lets go, as when the page is hidden. */
    drop() {
      const s = sentinels.at(-1) as unknown as { release(): Promise<void> }
      return s.release()
    },
  }
  return api
}

let visibility: DocumentVisibilityState = 'visible'

/** A localStorage that keeps what it's given. */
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

async function load() {
  vi.resetModules()
  return import('./wakeLock')
}

describe('keeping the screen on', () => {
  let wl: ReturnType<typeof fakeWakeLock>
  beforeEach(() => {
    vi.stubGlobal('localStorage', fakeStorage())
    wl = fakeWakeLock()
    visibility = 'visible'
    Object.defineProperty(navigator, 'wakeLock', { value: wl, configurable: true })
    Object.defineProperty(document, 'visibilityState', { get: () => visibility, configurable: true })
  })
  afterEach(() => {
    vi.unstubAllGlobals()
    delete (navigator as unknown as Record<string, unknown>).wakeLock
  })

  it('is off until asked for, and remembered on this device', async () => {
    let m = await load()
    expect(m.awake.supported).toBe(true)
    await m.startWakeLock()
    expect(wl.requests).toBe(0)
    await m.setAwake(true)
    expect(m.awake.held).toBe(true)
    expect(localStorage.getItem('runewatt.awake.v1')).toBe('true')

    m = await load()
    await m.startWakeLock()
    expect(m.awake.on).toBe(true)
    expect(m.awake.held).toBe(true)
  })

  it('asks again when the page comes back', async () => {
    const m = await load()
    await m.startWakeLock()
    await m.setAwake(true)
    visibility = 'hidden'
    await wl.drop()
    expect(m.awake.held).toBe(false)
    document.dispatchEvent(new Event('visibilitychange'))
    await Promise.resolve()
    expect(wl.requests).toBe(1) // hidden: not asked
    visibility = 'visible'
    document.dispatchEvent(new Event('visibilitychange'))
    await vi.waitFor(() => expect(m.awake.held).toBe(true))
    expect(wl.requests).toBe(2)
  })

  it('lets go when turned off, and copes with a refusal', async () => {
    const m = await load()
    await m.startWakeLock()
    await m.setAwake(true)
    await m.setAwake(false)
    expect(m.awake.held).toBe(false)
    expect(localStorage.getItem('runewatt.awake.v1')).toBeNull()
    wl.refuse = true
    await m.setAwake(true)
    expect(m.awake.on).toBe(true)
    expect(m.awake.held).toBe(false)
  })
})
