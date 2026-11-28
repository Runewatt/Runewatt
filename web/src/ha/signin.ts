// Signing in with a username and password, the way Home Assistant's own frontend does
// (docs/accounts.md): a login flow gives a code, the code gives a refresh token, and the refresh
// token gives access tokens that last half an hour. Works with Runewatt and Home Assistant.
import { ERR_CANNOT_CONNECT, ERR_INVALID_AUTH } from './types'

export interface Tokens {
  access: string
  refresh: string
  /** When the access token stops working (ms since the epoch). */
  expires: number
  /** The app that signed in: this web app's address. */
  clientId: string
}

/** Signing in didn't work, in words for the person signing in. */
export class SignInError extends Error {
  constructor(
    message: string,
    readonly reason: 'wrong' | 'banned' | 'unreachable' | 'other',
  ) {
    super(message)
    this.name = 'SignInError'
  }
}

const trim = (base: string) => base.replace(/\/+$/, '')

/** This web app, as the app signing in: its address. */
export function clientIdFor(): string {
  return typeof location !== 'undefined' && location.protocol.startsWith('http') ? `${location.origin}/` : 'http://localhost/'
}

async function post(url: string, init: RequestInit, base: string): Promise<Response> {
  let res: Response
  try {
    res = await fetch(url, { ...init, method: 'POST', credentials: 'omit' })
  } catch {
    throw new SignInError(`Couldn't reach ${base}. Check the address and that the server is running.`, 'unreachable')
  }
  if (res.status === 403) throw new SignInError('Too many wrong tries from this device. Wait 15 minutes and try again.', 'banned')
  return res
}

const json = (body: unknown): RequestInit => ({ headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })
const form = (fields: Record<string, string>): RequestInit => ({
  headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
  body: new URLSearchParams(fields).toString(),
})

interface TokenAnswer {
  access_token?: string
  refresh_token?: string
  expires_in?: number
  error?: string
}

/** Sign in with a username and password. */
export async function signIn(base: string, username: string, password: string, clientId = clientIdFor()): Promise<Tokens> {
  const b = trim(base)
  const start = await post(`${b}/auth/login_flow`, json({ client_id: clientId, redirect_uri: clientId, handler: ['homeassistant', null] }), b)
  const flow = (await start.json().catch(() => null)) as { flow_id?: string } | null
  if (!start.ok || !flow?.flow_id) throw new SignInError(`${b} doesn't offer signing in with a password. Use an access token instead.`, 'other')
  const step = await post(`${b}/auth/login_flow/${encodeURIComponent(flow.flow_id)}`, json({ client_id: clientId, username, password }), b)
  const done = (await step.json().catch(() => null)) as { type?: string; result?: string; errors?: { base?: string } } | null
  if (done?.type !== 'create_entry' || !done.result) {
    if (done?.errors?.base === 'invalid_auth') throw new SignInError('That username or password isn’t right.', 'wrong')
    throw new SignInError('Signing in didn’t work. Try again.', 'other')
  }
  const res = await post(`${b}/auth/token`, form({ grant_type: 'authorization_code', code: done.result, client_id: clientId }), b)
  const t = (await res.json().catch(() => ({}))) as TokenAnswer
  if (!res.ok || !t.access_token || !t.refresh_token) throw new SignInError('Signing in didn’t work. Try again.', 'other')
  return { access: t.access_token, refresh: t.refresh_token, expires: Date.now() + (t.expires_in ?? 1800) * 1000, clientId }
}

/**
 * A new access token. Throws `ERR_INVALID_AUTH` when the session has ended (signed out
 * elsewhere, account turned off, password changed), `ERR_CANNOT_CONNECT` when the server
 * can't be reached.
 */
export async function refresh(base: string, t: Tokens): Promise<Tokens> {
  const b = trim(base)
  let res: Response
  try {
    res = await fetch(`${b}/auth/token`, {
      ...form({ grant_type: 'refresh_token', refresh_token: t.refresh, client_id: t.clientId }),
      method: 'POST',
      credentials: 'omit',
    })
  } catch {
    throw new Error(ERR_CANNOT_CONNECT)
  }
  const a = (await res.json().catch(() => ({}))) as TokenAnswer
  if (res.ok && a.access_token) return { ...t, access: a.access_token, expires: Date.now() + (a.expires_in ?? 1800) * 1000 }
  // A ban or a server error isn't the end of the session.
  if (res.status === 400) throw new Error(ERR_INVALID_AUTH)
  throw new Error(ERR_CANNOT_CONNECT)
}

/** Sign out: end the session on the server. Never throws. */
export async function revoke(base: string, refreshToken: string): Promise<void> {
  try {
    await fetch(`${trim(base)}/auth/token`, { ...form({ action: 'revoke', token: refreshToken }), method: 'POST', credentials: 'omit' })
  } catch {
    // Signed out here all the same; the session ends on its own after 90 days unused.
  }
}
