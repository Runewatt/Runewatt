import { afterEach, describe, expect, it, vi } from 'vitest'
import { askedForExternalAuth, externalToken, inExternalApp, revokeExternal } from './externalAuth'
import { ERR_CANNOT_CONNECT, ERR_INVALID_AUTH } from './types'

type W = Record<string, unknown>
const w = () => window as unknown as W

/** The Android app's bridge: answers by calling the named function, as the app does from Kotlin. */
function android(answer: (payload: { callback: string; force?: boolean }) => [boolean, unknown]) {
  const seen: unknown[] = []
  const bridge = (payload: string) => {
    const p = JSON.parse(payload) as { callback: string; force?: boolean }
    seen.push(p)
    setTimeout(() => (w()[p.callback] as (...a: unknown[]) => void)(...answer(p)), 5)
  }
  w().externalApp = { getExternalAuth: bridge, revokeExternalAuth: bridge }
  return seen
}

afterEach(() => {
  delete w().externalApp
  delete w().webkit
  vi.useRealTimers()
})

describe('inside Home Assistant’s phone app', () => {
  it('knows when it’s there', () => {
    expect(inExternalApp()).toBe(false)
    expect(askedForExternalAuth('?external_auth=1')).toBe(true)
    expect(askedForExternalAuth('?other=1')).toBe(false)
    android(() => [true, {}])
    expect(inExternalApp()).toBe(true)
  })

  it('gets the Android app’s token, and cleans up after itself', async () => {
    const seen = android(() => [true, { access_token: 'tok', expires_in: 600 }])
    const t = await externalToken(true)
    expect(t.access).toBe('tok')
    expect(t.expires).toBeGreaterThan(Date.now() + 590_000)
    const p = seen[0] as { callback: string; force: boolean }
    expect(p.force).toBe(true)
    expect(w()[p.callback], 'the callback is gone once answered').toBeUndefined()
  })

  it('gets the iPhone app’s token through its message handler', async () => {
    const posted: unknown[] = []
    w().webkit = {
      messageHandlers: {
        getExternalAuth: {
          postMessage: (m: { callback: string }) => {
            posted.push(m)
            setTimeout(() => (w()[m.callback] as (...a: unknown[]) => void)(true, { access_token: 'ios', expires_in: 1800 }), 5)
          },
        },
      },
    }
    expect(inExternalApp()).toBe(true)
    expect((await externalToken()).access).toBe('ios')
    expect(posted[0]).toMatchObject({ force: false })
  })

  it('says when the app isn’t signed in, or isn’t there', async () => {
    android(() => [false, 'not signed in'])
    await expect(externalToken()).rejects.toThrow(ERR_INVALID_AUTH)
    delete w().externalApp
    await expect(externalToken()).rejects.toThrow(ERR_CANNOT_CONNECT)
  })

  it('gives up on an app that never answers', async () => {
    vi.useFakeTimers()
    w().externalApp = { getExternalAuth: () => {} }
    const t = externalToken()
    vi.advanceTimersByTime(10_001)
    await expect(t).rejects.toThrow(ERR_CANNOT_CONNECT)
  })

  it('signs out through the app', async () => {
    const seen = android(() => [true, undefined])
    await revokeExternal()
    expect((seen[0] as { callback: string }).callback).toMatch(/^externalAuthRevokeToken_/)
  })
})
