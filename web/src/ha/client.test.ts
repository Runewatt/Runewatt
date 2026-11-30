import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { HassCommandError, HassConnection, websocketUrl } from './client'
import type { SocketLike } from './types'

/** A scripted fake server socket. */
class FakeSocket implements SocketLike {
  static all: FakeSocket[] = []
  readyState = 0
  sent: Record<string, unknown>[] = []
  onopen: SocketLike['onopen'] = null
  onmessage: SocketLike['onmessage'] = null
  onclose: SocketLike['onclose'] = null
  onerror: SocketLike['onerror'] = null
  constructor(public token = 'good') {
    FakeSocket.all.push(this)
    queueMicrotask(() => {
      this.readyState = 1
      this.onopen?.({})
      this.serverSend({ type: 'auth_required', ha_version: 'test' })
    })
  }
  serverSend(m: unknown) {
    this.onmessage?.({ data: JSON.stringify(m) })
  }
  binary: Uint8Array[] = []
  send(data: string | Uint8Array) {
    if (typeof data !== 'string') return void this.binary.push(data)
    const m = JSON.parse(data)
    this.sent.push(m)
    if (m.type === 'auth') this.serverSend(m.access_token === 'good' ? { type: 'auth_ok', ha_version: 'test' } : { type: 'auth_invalid', message: 'nope' })
    else if (m.type === 'ping') this.serverSend({ id: m.id, type: 'pong' })
    else if (m.type === 'get_config') this.serverSend({ id: m.id, type: 'result', success: true, result: { location_name: 'Home' } })
    else if (m.type === 'bad') this.serverSend({ id: m.id, type: 'result', success: false, error: { code: 'nope', message: 'Nope.' } })
    else this.serverSend({ id: m.id, type: 'result', success: true, result: null })
  }
  close() {
    this.readyState = 3
    queueMicrotask(() => this.onclose?.({ code: 1000, reason: '' }))
  }
}

const flush = () => new Promise((r) => setTimeout(r, 0))

describe('HassConnection', () => {
  beforeEach(() => (FakeSocket.all = []))
  afterEach(() => vi.useRealTimers())

  it('derives the websocket url', () => {
    expect(websocketUrl('https://h.local:8123')).toBe('wss://h.local:8123/api/websocket')
    expect(websocketUrl('http://h.local')).toBe('ws://h.local/api/websocket')
  })

  it('authenticates, sends id-tagged commands and resolves results', async () => {
    const c = new HassConnection({ url: 'ws://x', token: 'good', socketFactory: () => new FakeSocket(), pingInterval: 0 })
    await c.connect()
    expect(c.status).toBe('connected')
    const cfg = await c.getConfig()
    expect(cfg.location_name).toBe('Home')
    const sock = FakeSocket.all[0]!
    const ids = sock.sent.filter((m) => 'id' in m).map((m) => m.id as number)
    expect(new Set(ids).size).toBe(ids.length)
  })

  it('rejects connect on invalid auth', async () => {
    const c = new HassConnection({ url: 'ws://x', token: 'bad', socketFactory: () => new FakeSocket(), pingInterval: 0 })
    await expect(c.connect()).rejects.toThrow('invalid_auth')
    expect(c.status).toBe('auth_invalid')
  })

  it('surfaces command errors as HassCommandError', async () => {
    const c = new HassConnection({ url: 'ws://x', token: 'good', socketFactory: () => new FakeSocket(), pingInterval: 0 })
    await c.connect()
    const err = (await c.sendMessagePromise({ type: 'bad' }).catch((e: unknown) => e)) as HassCommandError
    expect(err).toBeInstanceOf(HassCommandError)
    expect(err.code).toBe('nope')
  })

  it('handles coalesced arrays and routes events to subscribers', async () => {
    const c = new HassConnection({ url: 'ws://x', token: 'good', socketFactory: () => new FakeSocket(), pingInterval: 0 })
    await c.connect()
    const got: unknown[] = []
    await c.subscribeEvents((e) => got.push(e), 'state_changed')
    const sock = FakeSocket.all[0]!
    const subId = sock.sent.find((m) => m.type === 'subscribe_events')!.id
    sock.serverSend([
      { id: subId, type: 'event', event: { n: 1 } },
      { id: subId, type: 'event', event: { n: 2 } },
    ])
    expect(got).toEqual([{ n: 1 }, { n: 2 }])
  })

  it('re-subscribes after a dropped connection', async () => {
    const c = new HassConnection({ url: 'ws://x', token: 'good', socketFactory: () => new FakeSocket(), pingInterval: 0, maxBackoff: 1 })
    await c.connect()
    const got: unknown[] = []
    await c.subscribeEntities((m) => got.push(m))
    let reconnected = false
    c.onReconnect(() => (reconnected = true))
    FakeSocket.all[0]!.close()
    await new Promise((r) => setTimeout(r, 30))
    await flush()
    expect(reconnected).toBe(true)
    const second = FakeSocket.all[1]!
    const sub = second.sent.find((m) => m.type === 'subscribe_entities')
    expect(sub).toBeTruthy()
    second.serverSend({ id: sub!.id, type: 'event', event: { a: {} } })
    expect(got).toEqual([{ a: {} }])
  })

  // Push-to-talk (docs/voice.md, step 7): a spoken command mustn't be done twice.
  it('sends binary frames, and tells a one-shot subscription it was lost instead of sending it again', async () => {
    const c = new HassConnection({ url: 'ws://x', token: 'good', socketFactory: () => new FakeSocket(), pingInterval: 0, maxBackoff: 1 })
    await c.connect()
    let lost = 0
    await c.subscribeMessage(() => {}, { type: 'assist_pipeline/run', start_stage: 'stt' }, () => lost++)
    expect(c.sendBinary(new Uint8Array([1, 2]))).toBe(true)
    expect(FakeSocket.all[0]!.binary).toEqual([new Uint8Array([1, 2])])
    FakeSocket.all[0]!.close()
    expect(c.sendBinary(new Uint8Array([1]))).toBe(false)
    await new Promise((r) => setTimeout(r, 30))
    await flush()
    expect(lost).toBe(1)
    expect(FakeSocket.all[1]!.sent.some((m) => m.type === 'assist_pipeline/run')).toBe(false)
  })

  // A signed-in session's access token lasts half an hour: each (re)connect asks for a fresh one.
  it('asks for the token again at every connect', async () => {
    let asked = 0
    const token = async () => {
      asked++
      return 'good'
    }
    const c = new HassConnection({ url: 'ws://x', token, socketFactory: () => new FakeSocket(), pingInterval: 0, maxBackoff: 1 })
    await c.connect()
    expect(asked).toBe(1)
    FakeSocket.all[0]!.close()
    await new Promise((r) => setTimeout(r, 30))
    await flush()
    expect(asked).toBe(2)
    expect(c.status).toBe('connected')
    expect(FakeSocket.all[1]!.sent[0]).toEqual({ type: 'auth', access_token: 'good' })
    c.close()
  })

  it('ends when the session behind the token has ended', async () => {
    const c = new HassConnection({
      url: 'ws://x',
      token: () => Promise.reject(new Error('invalid_auth')),
      socketFactory: () => new FakeSocket(),
      pingInterval: 0,
    })
    await expect(c.connect()).rejects.toThrow('invalid_auth')
    expect(c.status).toBe('auth_invalid')
  })

  it('tries again later when a token could not be fetched', async () => {
    let calls = 0
    const token = async () => {
      calls++
      if (calls === 2) throw new Error('cannot_connect')
      return 'good'
    }
    const c = new HassConnection({ url: 'ws://x', token, socketFactory: () => new FakeSocket(), pingInterval: 0, maxBackoff: 1 })
    await c.connect()
    FakeSocket.all[0]!.close()
    await new Promise((r) => setTimeout(r, 60))
    await flush()
    expect(calls).toBe(3)
    expect(c.status).toBe('connected')
    c.close()
  })

  it('rejects in-flight commands when the socket drops', async () => {
    let sock: FakeSocket | null = null
    const c = new HassConnection({
      url: 'ws://x',
      token: 'good',
      pingInterval: 0,
      maxBackoff: 1,
      socketFactory: () => {
        sock = new FakeSocket()
        // swallow the next command so it stays pending
        const orig = sock.send.bind(sock)
        sock.send = (d: string) => (JSON.parse(d).type === 'slow' ? undefined : orig(d))
        return sock
      },
    })
    await c.connect()
    const p = c.sendMessagePromise({ type: 'slow' })
    sock!.close()
    await expect(p).rejects.toThrow('connection_lost')
    c.close()
  })
})
