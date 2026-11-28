// Inside Home Assistant's phone apps (docs/mobile-app.md). The app shows this web app in a web view, opened
// with `?external_auth=1`, and signs it in itself: asked through a bridge, it hands over an access token
// for the session the app signed in with, the way Home Assistant's own frontend gets one. No second
// sign-in, and signing out goes back to the app's own sign-in.
//
// Android puts `window.externalApp` on the page, taking a JSON string; the iPhone app takes messages
// through `window.webkit.messageHandlers`. Both answer by calling a function of ours by name with
// `(ok, {access_token, expires_in})`.
import { ERR_CANNOT_CONNECT, ERR_INVALID_AUTH } from './types'

type Answer = (ok: boolean, data?: { access_token?: string; expires_in?: number } | string) => void

interface AndroidBridge {
  getExternalAuth?: (payload: string) => void
  revokeExternalAuth?: (payload: string) => void
}
interface IosHandler {
  postMessage: (msg: unknown) => void
}
interface Bridged {
  externalApp?: AndroidBridge
  webkit?: { messageHandlers?: Record<string, IosHandler | undefined> }
  [callback: string]: unknown
}

const win = () => (typeof window === 'undefined' ? null : (window as unknown as Bridged))

/** How long the app has to answer. */
const WAIT_MS = 10_000

/** Running inside Home Assistant's app, which signs this page in. */
export function inExternalApp(): boolean {
  const w = win()
  if (!w) return false
  return !!(w.externalApp?.getExternalAuth || w.webkit?.messageHandlers?.getExternalAuth)
}

/** The page was opened by the app asking it to use the app's sign-in. */
export function askedForExternalAuth(search = typeof location === 'undefined' ? '' : location.search): boolean {
  return new URLSearchParams(search).get('external_auth') === '1'
}

let next = 0

function ask(method: 'getExternalAuth' | 'revokeExternalAuth', extra: Record<string, unknown>): Promise<Parameters<Answer>> {
  const w = win()
  return new Promise((resolve, reject) => {
    if (!w) return reject(new Error(ERR_CANNOT_CONNECT))
    const callback = `${method === 'getExternalAuth' ? 'externalAuthSetToken' : 'externalAuthRevokeToken'}_${++next}`
    const done = () => {
      clearTimeout(timer)
      delete w[callback]
    }
    const timer = setTimeout(() => {
      done()
      reject(new Error(ERR_CANNOT_CONNECT))
    }, WAIT_MS)
    w[callback] = ((ok, data) => {
      done()
      resolve([ok, data])
    }) satisfies Answer
    const payload = { callback, ...extra }
    try {
      const android = w.externalApp?.[method]
      const ios = w.webkit?.messageHandlers?.[method]
      if (android) android.call(w.externalApp, JSON.stringify(payload))
      else if (ios) ios.postMessage(payload)
      else {
        done()
        reject(new Error(ERR_CANNOT_CONNECT))
      }
    } catch {
      done()
      reject(new Error(ERR_CANNOT_CONNECT))
    }
  })
}

/**
 * An access token from the app, and when it stops working (ms since the epoch). `force` asks for
 * a new one even if the app's is still good. Throws `ERR_INVALID_AUTH` when the app has no session
 * (signed out there), `ERR_CANNOT_CONNECT` when it doesn't answer.
 */
export async function externalToken(force = false): Promise<{ access: string; expires: number }> {
  const [ok, data] = await ask('getExternalAuth', { force })
  if (!ok || typeof data !== 'object' || !data?.access_token) throw new Error(ERR_INVALID_AUTH)
  return { access: data.access_token, expires: Date.now() + (data.expires_in ?? 1800) * 1000 }
}

/** Sign out in the app: it ends its session and shows its own sign-in. Never throws. */
export async function revokeExternal(): Promise<void> {
  await ask('revokeExternalAuth', {}).catch(() => {})
}
