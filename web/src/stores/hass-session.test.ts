import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { useHass } from './hass'

const KEY = 'runewatt.session.v1'

function stored() {
  return JSON.parse(localStorage.getItem(KEY) ?? 'null')
}

/** A signed-in session in this browser, whose access token has `left` ms to go. */
function signedIn(left: number) {
  localStorage.setItem(
    KEY,
    JSON.stringify({ mode: 'live', url: 'http://h', token: 'old', refresh: 'r1', expires: Date.now() + left, clientId: 'http://h/' }),
  )
}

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

let calls: { url: string; body: string }[] = []
beforeEach(() => {
  setActivePinia(createPinia())
  vi.stubGlobal('localStorage', fakeStorage())
  calls = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init: RequestInit) => {
      calls.push({ url, body: String(init.body ?? '') })
      return new Response(JSON.stringify({ access_token: 'new', token_type: 'Bearer', expires_in: 1800 }), { status: 200 })
    }),
  )
})
afterEach(() => vi.unstubAllGlobals())

describe('a signed-in session', () => {
  it('revokes radio grants before clearing even a pasted-token sign-in', async () => {
    const hass = useHass()
    hass.mode = 'live'
    localStorage.setItem(KEY, JSON.stringify({ mode: 'live', url: 'https://h', token: 'pasted' }))
    localStorage.setItem('runewatt.radio-session.v1', JSON.stringify('https://h'))
    await hass.logout()
    expect(calls[0]!.url).toBe('https://h/api/radios/session/logout')
    expect(stored()).toBeNull()
    expect(JSON.parse(localStorage.getItem('runewatt.radio-session.v1')!)).toBeNull()
  })

  it('does not pretend to sign out while radio revocation is failing', async () => {
    const hass = useHass()
    hass.mode = 'live'
    localStorage.setItem(KEY, JSON.stringify({ mode: 'live', url: 'https://h', token: 'pasted' }))
    localStorage.setItem('runewatt.radio-session.v1', JSON.stringify('https://h'))
    vi.mocked(fetch).mockResolvedValueOnce(new Response('', { status: 500 }))
    await expect(hass.logout()).rejects.toThrow('Could not close the radio sessions')
    expect(stored().token).toBe('pasted')
    expect(hass.mode).toBe('live')
  })
  it('refreshes its access token before a request when it is about to run out', async () => {
    const hass = useHass()
    hass.mode = 'live'
    signedIn(30_000)
    const s = await hass.freshHttpSession()
    expect(s).toEqual({ baseUrl: 'http://h', token: 'new' })
    expect(new URLSearchParams(calls[0]!.body).get('refresh_token')).toBe('r1')
    expect(stored().token).toBe('new')
    expect(stored().expires).toBeGreaterThan(Date.now() + 1700_000)
    expect(stored().refresh).toBe('r1')
  })

  it('leaves a token with time left alone', async () => {
    const hass = useHass()
    hass.mode = 'live'
    signedIn(20 * 60_000)
    expect((await hass.freshHttpSession())?.token).toBe('old')
    expect(calls).toEqual([])
  })

  it('refreshes once for several requests at the same time', async () => {
    const hass = useHass()
    hass.mode = 'live'
    signedIn(0)
    const all = await Promise.all([hass.freshHttpSession(), hass.freshHttpSession(), hass.freshHttpSession()])
    expect(all.map((s) => s?.token)).toEqual(['new', 'new', 'new'])
    expect(calls.length).toBe(1)
  })

  it('a pasted token is never refreshed', async () => {
    const hass = useHass()
    hass.mode = 'live'
    localStorage.setItem(KEY, JSON.stringify({ mode: 'live', url: 'http://h', token: 'pasted' }))
    expect((await hass.freshHttpSession())?.token).toBe('pasted')
    expect(calls).toEqual([])
  })

  it('signing out ends the session on the server', async () => {
    const hass = useHass()
    signedIn(20 * 60_000)
    await hass.logout()
    expect(stored()).toBeNull()
    expect(calls.map((c) => [c.url, Object.fromEntries(new URLSearchParams(c.body))])).toEqual([
      ['http://h/auth/token', { action: 'revoke', token: 'r1' }],
    ])
  })
})

describe('inside Home Assistant’s phone app', () => {
  it('asks the app for a new token instead of refreshing, and signs out through it', async () => {
    const asked: string[] = []
    const answer = (payload: string) => {
      const p = JSON.parse(payload) as { callback: string }
      asked.push(p.callback)
      const fn = (window as unknown as Record<string, (...a: unknown[]) => void>)[p.callback]!
      setTimeout(() => fn(true, p.callback.startsWith('externalAuthSet') ? { access_token: `app${asked.length}`, expires_in: 1800 } : undefined), 1)
    }
    ;(window as unknown as Record<string, unknown>).externalApp = { getExternalAuth: answer, revokeExternalAuth: answer }
    try {
      const hass = useHass()
      hass.mode = 'live'
      localStorage.setItem(KEY, JSON.stringify({ mode: 'live', url: 'http://h', token: 'old', expires: Date.now() + 10_000, external: true }))
      expect((await hass.freshHttpSession())?.token).toBe('app1')
      expect(stored()).toMatchObject({ token: 'app1', external: true })
      expect(calls, 'nothing goes to /auth/token').toEqual([])
      await hass.logout()
      expect(stored()).toBeNull()
      expect(asked[1]).toMatch(/^externalAuthRevokeToken_/)
    } finally {
      delete (window as unknown as Record<string, unknown>).externalApp
    }
  })
})
