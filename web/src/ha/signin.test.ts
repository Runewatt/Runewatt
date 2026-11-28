import { afterEach, describe, expect, it, vi } from 'vitest'
import { refresh, revoke, signIn, signInWithPasskey, SignInError } from './signin'

interface Call {
  url: string
  body: string
  type: string
}

/** A pretend server answering Home Assistant's login flow. */
function server(opts: { password?: string; status403?: boolean; refresh?: number } = {}) {
  const calls: Call[] = []
  const reply = (status: number, body: unknown) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init: RequestInit) => {
      const body = String(init.body ?? '')
      calls.push({ url, body, type: new Headers(init.headers).get('Content-Type') ?? '' })
      if (opts.status403) return reply(403, '403: Forbidden')
      if (url.endsWith('/auth/passkey/start')) {
        const b = JSON.parse(body)
        if (b.client_id.startsWith('http://192.')) return reply(400, { message: 'Passkeys don’t work at an IP address.' })
        return reply(200, { options: { challenge: 'AQID', rpId: 'home.example', allowCredentials: [] } })
      }
      if (url.endsWith('/auth/passkey/finish')) {
        const b = JSON.parse(body)
        return b.credential.id === 'good' ? reply(200, { result: 'code1' }) : reply(400, { message: 'That passkey didn’t work. Try again.' })
      }
      if (url.endsWith('/auth/login_flow')) return reply(200, { type: 'form', flow_id: 'f1', errors: {} })
      if (url.endsWith('/auth/login_flow/f1')) {
        const b = JSON.parse(body)
        return b.password === (opts.password ?? 'correct horse')
          ? reply(200, { type: 'create_entry', result: 'code1' })
          : reply(200, { type: 'form', flow_id: 'f1', errors: { base: 'invalid_auth' } })
      }
      if (url.endsWith('/auth/token')) {
        const f = new URLSearchParams(body)
        if (f.get('grant_type') === 'authorization_code' && f.get('code') === 'code1')
          return reply(200, { access_token: 'a1', refresh_token: 'r1', token_type: 'Bearer', expires_in: 1800 })
        if (f.get('grant_type') === 'refresh_token') {
          if (opts.refresh) return reply(opts.refresh, { error: 'invalid_grant' })
          return reply(200, { access_token: 'a2', token_type: 'Bearer', expires_in: 1800 })
        }
        if (f.get('action') === 'revoke') return new Response('', { status: 200 })
      }
      return reply(404, {})
    }),
  )
  return calls
}

afterEach(() => vi.unstubAllGlobals())

describe('signing in with a password', () => {
  it('goes through the login flow and trades the code for tokens', async () => {
    const calls = server()
    const t = await signIn('http://home.local:9288/', 'sam', 'correct horse', 'http://home.local:9288/')
    expect(t.access).toBe('a1')
    expect(t.refresh).toBe('r1')
    expect(t.expires).toBeGreaterThan(Date.now() + 1700_000)
    expect(calls.map((c) => c.url)).toEqual([
      'http://home.local:9288/auth/login_flow',
      'http://home.local:9288/auth/login_flow/f1',
      'http://home.local:9288/auth/token',
    ])
    expect(JSON.parse(calls[0]!.body)).toEqual({ client_id: 'http://home.local:9288/', redirect_uri: 'http://home.local:9288/', handler: ['homeassistant', null] })
    // OAuth's token endpoint takes a form.
    expect(calls[2]!.type).toBe('application/x-www-form-urlencoded')
    expect(Object.fromEntries(new URLSearchParams(calls[2]!.body))).toEqual({
      grant_type: 'authorization_code',
      code: 'code1',
      client_id: 'http://home.local:9288/',
    })
  })

  it('says when the username or password is wrong', async () => {
    server()
    const e = (await signIn('http://h', 'sam', 'wrong', 'http://h/').catch((x: unknown) => x)) as SignInError
    expect(e).toBeInstanceOf(SignInError)
    expect(e.reason).toBe('wrong')
    expect(e.message).toContain('username or password')
  })

  it('says when this device has been banned for too many tries', async () => {
    server({ status403: true })
    const e = (await signIn('http://h', 'sam', 'x', 'http://h/').catch((x: unknown) => x)) as SignInError
    expect(e.reason).toBe('banned')
  })

  it('says when the server can not be reached', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => Promise.reject(new TypeError('Failed to fetch'))))
    const e = (await signIn('http://h', 'sam', 'x', 'http://h/').catch((x: unknown) => x)) as SignInError
    expect(e.reason).toBe('unreachable')
  })
})

describe('keeping signed in', () => {
  const tokens = { access: 'a1', refresh: 'r1', expires: 0, clientId: 'http://h/' }

  it('gets a new access token with the refresh token', async () => {
    const calls = server()
    const t = await refresh('http://h', tokens)
    expect(t).toMatchObject({ access: 'a2', refresh: 'r1', clientId: 'http://h/' })
    expect(Object.fromEntries(new URLSearchParams(calls[0]!.body))).toEqual({ grant_type: 'refresh_token', refresh_token: 'r1', client_id: 'http://h/' })
  })

  it('tells a session that has ended from a server that is away', async () => {
    server({ refresh: 400 })
    await expect(refresh('http://h', tokens)).rejects.toThrow('invalid_auth')
    server({ refresh: 502 })
    await expect(refresh('http://h', tokens)).rejects.toThrow('cannot_connect')
    vi.stubGlobal('fetch', vi.fn(async () => Promise.reject(new TypeError('offline'))))
    await expect(refresh('http://h', tokens)).rejects.toThrow('cannot_connect')
  })

  it('signs out on the server', async () => {
    const calls = server()
    await revoke('http://h/', 'r1')
    expect(calls[0]!.url).toBe('http://h/auth/token')
    expect(Object.fromEntries(new URLSearchParams(calls[0]!.body))).toEqual({ action: 'revoke', token: 'r1' })
  })
})

describe('signing in with a passkey', () => {
  it('asks the browser for one and trades its code for tokens', async () => {
    const calls = server()
    const use = vi.fn(async () => ({ id: 'good', rawId: 'good', type: 'public-key', response: {} }))
    const t = await signInWithPasskey('https://home.example/', 'https://home.example/', use)
    expect(use).toHaveBeenCalledWith({ challenge: 'AQID', rpId: 'home.example', allowCredentials: [] })
    expect(t).toMatchObject({ access: 'a1', refresh: 'r1', clientId: 'https://home.example/' })
    expect(calls.map((c) => c.url)).toEqual(['https://home.example/auth/passkey/start', 'https://home.example/auth/passkey/finish', 'https://home.example/auth/token'])
    expect(JSON.parse(calls[1]!.body)).toMatchObject({ client_id: 'https://home.example/', credential: { id: 'good' } })
  })

  it('says what went wrong, and that closing the prompt was a choice', async () => {
    server()
    await expect(signInWithPasskey('http://192.168.1.20:9288', 'http://192.168.1.20:9288/', vi.fn())).rejects.toThrow('IP address')
    const bad = vi.fn(async () => ({ id: 'forged', response: {} }))
    await expect(signInWithPasskey('https://home.example', 'https://home.example/', bad)).rejects.toMatchObject({ reason: 'wrong', message: 'That passkey didn’t work. Try again.' })
    const closed = vi.fn(async () => {
      throw new DOMException('The operation either timed out or was not allowed.', 'NotAllowedError')
    })
    await expect(signInWithPasskey('https://home.example', 'https://home.example/', closed)).rejects.toMatchObject({ reason: 'canceled' })
  })
})
