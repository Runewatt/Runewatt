import {
  ERR_CANNOT_CONNECT,
  ERR_CONNECTION_LOST,
  ERR_INVALID_AUTH,
  type ClientCommand,
  type EntitiesMessage,
  type HassConfig,
  type HassEntity,
  type HassError,
  type HassServices,
  type ServerMessage,
  type SocketFactory,
  type SocketLike,
} from './types'

export type ConnectionStatus =
  | 'idle'
  | 'connecting'
  | 'authenticating'
  | 'connected'
  | 'reconnecting'
  | 'auth_invalid'
  | 'closed'

export class HassCommandError extends Error {
  readonly code: string
  /** A key the app can translate the message by, and the values for its placeholders. */
  readonly translationKey?: string
  readonly placeholders: Record<string, string | number>
  constructor(err: HassError) {
    super(err.message)
    this.code = err.code
    this.translationKey = err.translation_key
    this.placeholders = err.translation_placeholders ?? {}
    this.name = 'HassCommandError'
  }
}

export interface ConnectionOptions {
  url: string
  /**
   * The access token, or how to get one: asked again at every (re)connect, so a signed-in
   * session can refresh its short-lived token. Rejecting with `ERR_INVALID_AUTH` ends the
   * connection as a refused token does; any other rejection retries later.
   */
  token: string | (() => string | Promise<string>)
  socketFactory?: SocketFactory
  /** ms between keepalive pings; 0 disables */
  pingInterval?: number
  /** ms to wait for a pong before declaring the socket dead */
  pongTimeout?: number
  /** backoff schedule cap in ms */
  maxBackoff?: number
}

interface PendingCommand {
  kind: 'command'
  resolve: (v: unknown) => void
  reject: (e: unknown) => void
}

interface Subscription {
  kind: 'subscription'
  cmd: ClientCommand
  callback: (event: unknown) => void
  /** current wire id; changes on reconnect */
  id: number
  active: boolean
  /** Not sent again after a reconnect: told it's gone instead. */
  once?: () => void
}

type Listener = (status: ConnectionStatus) => void

const SOCKET_OPEN = 1

/** Derive the websocket URL from an http(s) base URL. */
export function websocketUrl(base: string): string {
  const u = new URL('/api/websocket', base)
  u.protocol = u.protocol === 'https:' ? 'wss:' : 'ws:'
  return u.toString()
}

/**
 * A Home Assistant WebSocket API client.
 * Handles auth, id-tagged commands, subscriptions (re-established on reconnect),
 * coalesced message arrays, keepalive pings and exponential backoff.
 */
export class HassConnection {
  status: ConnectionStatus = 'idle'
  haVersion = ''

  private opts: Required<Omit<ConnectionOptions, 'socketFactory'>> & { socketFactory: SocketFactory }
  private socket: SocketLike | null = null
  private nextId = 1
  private pending = new Map<number, PendingCommand>()
  private subs = new Map<number, Subscription>()
  private listeners = new Set<Listener>()
  private reconnectListeners = new Set<() => void>()
  private attempt = 0
  private pingTimer: ReturnType<typeof setInterval> | null = null
  private pongTimer: ReturnType<typeof setTimeout> | null = null
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null
  private closedByUser = false
  private everConnected = false

  constructor(opts: ConnectionOptions) {
    this.opts = {
      pingInterval: 30_000,
      pongTimeout: 10_000,
      maxBackoff: 30_000,
      socketFactory: (url) => new WebSocket(url) as unknown as SocketLike,
      ...opts,
    }
  }

  onStatus(fn: Listener): () => void {
    this.listeners.add(fn)
    return () => this.listeners.delete(fn)
  }

  /** Fires after a successful re-authentication following a dropped connection. */
  onReconnect(fn: () => void): () => void {
    this.reconnectListeners.add(fn)
    return () => this.reconnectListeners.delete(fn)
  }

  private setStatus(s: ConnectionStatus) {
    this.status = s
    for (const l of this.listeners) l(s)
  }

  /** Resolves once authenticated the first time; rejects on bad auth or if the server is unreachable. */
  connect(): Promise<void> {
    this.closedByUser = false
    return new Promise((resolve, reject) => this.open(resolve, reject))
  }

  private open(onFirstReady?: () => void, onFirstFail?: (e: Error) => void) {
    this.setStatus(this.everConnected ? 'reconnecting' : 'connecting')
    let socket: SocketLike
    try {
      socket = this.opts.socketFactory(this.opts.url)
    } catch {
      onFirstFail?.(new Error(ERR_CANNOT_CONNECT))
      return
    }
    this.socket = socket
    let authed = false

    socket.onmessage = (ev) => {
      let parsed: ServerMessage | ServerMessage[]
      try {
        parsed = JSON.parse(ev.data)
      } catch {
        return
      }
      const batch = Array.isArray(parsed) ? parsed : [parsed]
      for (const msg of batch) {
        if (!authed) {
          if (msg.type === 'auth_required') {
            this.setStatus('authenticating')
            const t = this.opts.token
            Promise.resolve(typeof t === 'function' ? t() : t).then(
              (token) => {
                if (this.socket === socket) socket.send(JSON.stringify({ type: 'auth', access_token: token }))
              },
              (e: Error) => {
                if (this.socket !== socket) return
                if (e?.message === ERR_INVALID_AUTH) {
                  this.closedByUser = true
                  this.setStatus('auth_invalid')
                  onFirstFail?.(new Error(ERR_INVALID_AUTH))
                  onFirstFail = undefined
                }
                socket.close()
              },
            )
          } else if (msg.type === 'auth_ok') {
            authed = true
            this.haVersion = msg.ha_version
            this.attempt = 0
            const wasReconnect = this.everConnected
            this.everConnected = true
            this.setStatus('connected')
            this.startPing()
            // Opt in to coalesced arrays; harmless if unsupported.
            this.sendMessagePromise({ type: 'supported_features', features: { coalesce_messages: 1 } }).catch(() => {})
            this.resubscribeAll()
            if (wasReconnect) for (const l of this.reconnectListeners) l()
            onFirstReady?.()
            onFirstReady = undefined
            onFirstFail = undefined
          } else if (msg.type === 'auth_invalid') {
            this.closedByUser = true
            this.setStatus('auth_invalid')
            socket.close()
            onFirstFail?.(new Error(ERR_INVALID_AUTH))
            onFirstFail = undefined
          }
          continue
        }
        this.handleMessage(msg)
      }
    }

    socket.onclose = () => {
      this.stopPing()
      if (this.socket === socket) this.socket = null
      for (const [id, p] of this.pending) {
        p.reject(new Error(ERR_CONNECTION_LOST))
        this.pending.delete(id)
      }
      if (this.closedByUser) {
        if (this.status !== 'auth_invalid') this.setStatus('closed')
        return
      }
      if (!this.everConnected && onFirstFail) {
        onFirstFail(new Error(ERR_CANNOT_CONNECT))
        this.setStatus('closed')
        return
      }
      this.scheduleReconnect()
    }
    socket.onerror = () => {
      /* onclose follows */
    }
  }

  private scheduleReconnect() {
    this.setStatus('reconnecting')
    const base = Math.min(this.opts.maxBackoff, 1000 * 2 ** this.attempt)
    const delay = base / 2 + Math.random() * (base / 2)
    this.attempt++
    this.reconnectTimer = setTimeout(() => this.open(), delay)
  }

  private handleMessage(msg: ServerMessage) {
    if (!('id' in msg)) return
    if (msg.type === 'pong') {
      const p = this.pending.get(msg.id)
      if (p) {
        this.pending.delete(msg.id)
        p.resolve(undefined)
      }
      return
    }
    if (msg.type === 'event') {
      const sub = this.subs.get(msg.id)
      if (sub?.active) sub.callback(msg.event)
      return
    }
    if (msg.type === 'result') {
      const p = this.pending.get(msg.id)
      if (!p) return
      this.pending.delete(msg.id)
      if (msg.success) p.resolve(msg.result)
      else p.reject(new HassCommandError(msg.error))
    }
  }

  private startPing() {
    this.stopPing()
    if (!this.opts.pingInterval) return
    this.pingTimer = setInterval(() => {
      if (this.pongTimer) return
      this.pongTimer = setTimeout(() => {
        // No pong: assume the socket is dead and force a reconnect.
        this.pongTimer = null
        this.socket?.close()
      }, this.opts.pongTimeout)
      this.ping()
        .then(() => {
          if (this.pongTimer) clearTimeout(this.pongTimer)
          this.pongTimer = null
        })
        .catch(() => {})
    }, this.opts.pingInterval)
  }

  private stopPing() {
    if (this.pingTimer) clearInterval(this.pingTimer)
    if (this.pongTimer) clearTimeout(this.pongTimer)
    this.pingTimer = this.pongTimer = null
  }

  private resubscribeAll() {
    const subs = [...new Set(this.subs.values())]
    this.subs.clear()
    for (const sub of subs) {
      if (!sub.active) continue
      if (sub.once) {
        sub.active = false
        sub.once()
        continue
      }
      this.issueSubscription(sub).catch(() => {})
    }
  }

  private issueSubscription(sub: Subscription): Promise<unknown> {
    const id = this.nextId++
    sub.id = id
    this.subs.set(id, sub)
    return this.sendWithId(id, sub.cmd)
  }

  private sendWithId(id: number, cmd: ClientCommand): Promise<unknown> {
    return new Promise((resolve, reject) => {
      if (!this.socket || this.socket.readyState !== SOCKET_OPEN || this.status !== 'connected') {
        reject(new Error(ERR_CONNECTION_LOST))
        return
      }
      this.pending.set(id, { kind: 'command', resolve, reject })
      this.socket.send(JSON.stringify({ ...cmd, id }))
    })
  }

  sendMessagePromise<T = unknown>(cmd: ClientCommand): Promise<T> {
    return this.sendWithId(this.nextId++, cmd) as Promise<T>
  }

  /** Send a binary frame (push-to-talk audio); false when not connected. */
  sendBinary(data: Uint8Array): boolean {
    if (!this.socket || this.socket.readyState !== SOCKET_OPEN || this.status !== 'connected') return false
    this.socket.send(data)
    return true
  }

  ping(): Promise<void> {
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      if (!this.socket || this.status !== 'connected') return reject(new Error(ERR_CONNECTION_LOST))
      this.pending.set(id, { kind: 'command', resolve: () => resolve(), reject })
      this.socket.send(JSON.stringify({ id, type: 'ping' }))
    })
  }

  /**
   * Subscribe with any subscription-style command. The subscription survives reconnects, unless
   * `lost` is given: then it isn't sent again, and `lost` is called instead (for a command that
   * must not run twice, such as a spoken command). Returns an async unsubscribe function.
   */
  async subscribeMessage<T = unknown>(callback: (event: T) => void, cmd: ClientCommand, lost?: () => void): Promise<() => Promise<void>> {
    const sub: Subscription = { kind: 'subscription', cmd, callback: callback as (e: unknown) => void, id: 0, active: true, once: lost }
    try {
      await this.issueSubscription(sub)
    } catch (e) {
      this.subs.delete(sub.id)
      throw e
    }
    return async () => {
      sub.active = false
      this.subs.delete(sub.id)
      if (this.status === 'connected') {
        await this.sendMessagePromise({ type: 'unsubscribe_events', subscription: sub.id }).catch(() => {})
      }
    }
  }

  close() {
    this.closedByUser = true
    if (this.reconnectTimer) clearTimeout(this.reconnectTimer)
    this.stopPing()
    this.socket?.close()
    this.socket = null
    this.setStatus('closed')
  }

  // ---- Typed helpers ----
  getConfig() {
    return this.sendMessagePromise<HassConfig>({ type: 'get_config' })
  }
  getServices() {
    return this.sendMessagePromise<HassServices>({ type: 'get_services' })
  }
  getStates() {
    return this.sendMessagePromise<HassEntity[]>({ type: 'get_states' })
  }
  callService(
    domain: string,
    service: string,
    serviceData?: Record<string, unknown>,
    target?: { entity_id?: string | string[]; area_id?: string | string[]; device_id?: string | string[] },
  ) {
    const cmd: ClientCommand = { type: 'call_service', domain, service }
    if (serviceData) cmd.service_data = serviceData
    if (target) cmd.target = target
    return this.sendMessagePromise<{ context: { id: string } }>(cmd)
  }
  subscribeEntities(callback: (msg: EntitiesMessage) => void, entityIds?: string[]) {
    const cmd: ClientCommand = { type: 'subscribe_entities' }
    if (entityIds) cmd.entity_ids = entityIds
    return this.subscribeMessage<EntitiesMessage>(callback, cmd)
  }
  subscribeEvents<T = unknown>(callback: (event: T) => void, eventType?: string) {
    const cmd: ClientCommand = { type: 'subscribe_events' }
    if (eventType) cmd.event_type = eventType
    return this.subscribeMessage<T>(callback, cmd)
  }
}
