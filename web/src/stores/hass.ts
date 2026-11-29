import { defineStore } from 'pinia'
import { computed, ref, shallowRef } from 'vue'
import { HassCommandError, HassConnection, websocketUrl, type ConnectionStatus } from '@/ha/client'
import { applyEntitiesMessage } from '@/ha/entities'
import { mockSocketFactory } from '@/ha/mock'
import {
  ERR_CANNOT_CONNECT,
  ERR_INVALID_AUTH,
  type AreaRegistryEntry,
  type EntityRegistryDisplay,
  type HassAttributes,
  type HassConfig,
  type HassEntities,
  type HassEntity,
  type HassServices,
} from '@/ha/types'
import type { EntityRegistryEntry } from '@/ha/registry'
import { domainOf } from '@/utils/entity'
import { loadJSON, saveJSON } from '@/utils/storage'
import { shareVerdict, type ShareInfo } from '@/share/link'
import { externalToken, revokeExternal } from '@/ha/externalAuth'
import { clientIdFor, refresh as refreshTokens, revoke, signIn as signInFlow, signInWithPasskey as passkeyFlow, type Tokens } from '@/ha/signin'
import { useToasts } from './toasts'
import { useUi } from './ui'

interface Session {
  mode: 'demo' | 'live' | 'share'
  url?: string
  /** The access token: a long-lived one pasted in, or a signed-in session's current one. */
  token?: string
  /** Signed in with a password: the session's refresh token. */
  refresh?: string
  /** When `token` stops working (ms since the epoch), for a signed-in session. */
  expires?: number
  /** The app that signed in (this web app's address). */
  clientId?: string
  /** Signed in by Home Assistant's phone app around this page, which hands out its tokens. */
  external?: boolean
}

interface Optimistic {
  state: string
  attributes?: HassAttributes
  expires: number
  baseUpdated: string
}

const SESSION_KEY = 'runewatt.session.v1'
/** A share link is kept apart from the owner's own session, so opening one never signs them out. */
const SHARE_KEY = 'runewatt.share.v1'
const NOT_ALLOWED = 'This shared dashboard can’t do that.'

export const useHass = defineStore('hass', () => {
  const toasts = useToasts()
  const conn = shallowRef<HassConnection | null>(null)
  const mode = ref<Session['mode'] | null>(null)
  const status = ref<ConnectionStatus>('idle')
  const config = ref<HassConfig | null>(null)
  const services = shallowRef<HassServices>({})
  const raw = shallowRef<HassEntities>({})
  const areas = ref<AreaRegistryEntry[]>([])
  const entityArea = shallowRef<Record<string, string>>({})
  const hiddenEntities = shallowRef<Set<string>>(new Set())
  /** Every entity registry entry this session may read, disabled ones included. */
  const registry = shallowRef<EntityRegistryEntry[]>([])
  const optimistic = shallowRef<Record<string, Optimistic>>({})
  const ready = ref(false)
  /** Share links: what the link shows and may do (null otherwise). */
  const share = ref<ShareInfo | null>(null)
  /** Why a share link couldn't be opened. */
  const shareError = ref<string | null>(null)
  /** Why this browser was signed out, for the sign-in page. */
  const signedOutWhy = ref<string | null>(null)
  /** Bumped when a share link reconnects (its dashboard changed): views reload. */
  const shareEpoch = ref(0)
  let unsubs: (() => Promise<void>)[] = []
  let resetOnNextFull = false

  /** Entities with optimistic overrides merged in. */
  const entities = computed<HassEntities>(() => {
    const o = optimistic.value
    if (Object.keys(o).length === 0) return raw.value
    const merged: HassEntities = { ...raw.value }
    for (const [id, ov] of Object.entries(o)) {
      const base = merged[id]
      if (!base) continue
      merged[id] = { ...base, state: ov.state, attributes: ov.attributes ? { ...base.attributes, ...ov.attributes } : base.attributes }
    }
    return merged
  })

  const entityList = computed(() => Object.values(entities.value).sort((a, b) => a.entity_id.localeCompare(b.entity_id)))

  const areaGroups = computed(() => {
    const groups = new Map<string, HassEntity[]>()
    const ungrouped: HassEntity[] = []
    for (const e of entityList.value) {
      if (hiddenEntities.value.has(e.entity_id)) continue
      const a = entityArea.value[e.entity_id]
      if (a && areas.value.some((x) => x.area_id === a)) {
        if (!groups.has(a)) groups.set(a, [])
        groups.get(a)!.push(e)
      } else ungrouped.push(e)
    }
    return { groups, ungrouped }
  })

  function areaName(entityId: string): string | undefined {
    const a = entityArea.value[entityId]
    return a ? areas.value.find((x) => x.area_id === a)?.name : undefined
  }

  function setRaw(next: HassEntities) {
    raw.value = next
    // Drop optimistic overrides once the server has caught up (state changed or a newer update landed).
    const o = optimistic.value
    if (Object.keys(o).length) {
      const now = Date.now()
      const kept: Record<string, Optimistic> = {}
      for (const [id, ov] of Object.entries(o)) {
        const e = next[id]
        if (e && e.last_updated === ov.baseUpdated && ov.expires > now) kept[id] = ov
      }
      optimistic.value = kept
    }
  }

  async function start(c: HassConnection) {
    conn.value = c
    c.onStatus((s) => {
      status.value = s
      // A share link that was turned off or ran out: say so instead of a stale dashboard.
      if (s === 'auth_invalid' && mode.value === 'share' && ready.value) void endShare()
      // A token revoked, or a session ended elsewhere: back to signing in, saying why.
      if (s === 'auth_invalid' && mode.value === 'live' && ready.value) void signedOut()
    })
    c.onReconnect(() => {
      resetOnNextFull = true
      // A share link's session ends whenever its dashboard is edited; pick up the new one quietly.
      if (mode.value === 'share') void refreshShare()
      else toasts.push('Reconnected', 'success')
    })
    await c.connect()
    const [cfg, svc] = await Promise.all([c.getConfig(), c.getServices()])
    config.value = cfg
    services.value = svc
    unsubs.push(
      await c.subscribeEntities((msg) => {
        if (resetOnNextFull && msg.a) {
          resetOnNextFull = false
          setRaw(applyEntitiesMessage({}, msg))
        } else setRaw(applyEntitiesMessage(raw.value, msg))
      }),
    )
    await loadRegistries()
    // Edits from anywhere (another tab, an app, an agent) show here too.
    if (mode.value !== 'share') {
      for (const ev of ['area_registry_updated', 'entity_registry_updated', 'device_registry_updated']) {
        try {
          unsubs.push(await c.subscribeEvents(() => registriesChanged(), ev))
        } catch {
          /* not allowed to watch these: edits made here still reload */
        }
      }
    }
    ready.value = true
  }

  /** Areas, devices and entities; optional, since older servers may not support list_for_display. */
  async function loadRegistries() {
    const c = conn.value
    if (!c) return
    try {
      const [areaList, reg, devices, full] = await Promise.all([
        c.sendMessagePromise<AreaRegistryEntry[]>({ type: 'config/area_registry/list' }),
        c.sendMessagePromise<EntityRegistryDisplay>({ type: 'config/entity_registry/list_for_display' }),
        // Like HA's frontend: an entity without its own area inherits its device's.
        c.sendMessagePromise<{ id: string; area_id?: string | null }[]>({ type: 'config/device_registry/list' }).catch(() => []),
        c.sendMessagePromise<EntityRegistryEntry[]>({ type: 'config/entity_registry/list' }).catch(() => []),
      ])
      areas.value = areaList
      const deviceArea: Record<string, string> = {}
      for (const d of devices) if (d.area_id) deviceArea[d.id] = d.area_id
      const map: Record<string, string> = {}
      const hidden = new Set<string>()
      for (const en of reg.entities) {
        const area = en.ai ?? (en.di ? deviceArea[en.di] : undefined)
        if (area) map[en.ei] = area
        if (en.hb || en.ec !== undefined) hidden.add(en.ei)
      }
      entityArea.value = map
      hiddenEntities.value = hidden
      registry.value = full
    } catch {
      areas.value = []
    }
  }

  let reloadTimer: ReturnType<typeof setTimeout> | null = null
  /** Reload the registries soon, once for a burst of changes. */
  function registriesChanged() {
    if (reloadTimer) clearTimeout(reloadTimer)
    reloadTimer = setTimeout(() => {
      reloadTimer = null
      void loadRegistries()
    }, 150)
  }

  /**
   * Send a registry or helper edit. Failures are toasted (in the server's words) and rethrown;
   * either way the registries reload so the page shows what's really there.
   */
  async function edit<T = unknown>(msg: Record<string, unknown> & { type: string }): Promise<T> {
    const c = conn.value
    if (!c) throw new Error('Not connected')
    try {
      return await c.sendMessagePromise<T>(msg)
    } catch (e) {
      toasts.push(e instanceof HassCommandError ? e.message : 'The connection dropped before the change was saved.', 'error')
      throw e
    } finally {
      registriesChanged()
    }
  }

  async function connectDemo() {
    await disconnect()
    mode.value = 'demo'
    saveJSON(SESSION_KEY, { mode: 'demo' } satisfies Session)
    await start(new HassConnection({ url: 'demo://runewatt', token: 'demo', socketFactory: mockSocketFactory }))
  }

  /** Throws a user-facing Error on failure. */
  async function connectLive(baseUrl: string, token: string) {
    await disconnect()
    let url: string
    try {
      url = websocketUrl(baseUrl)
    } catch {
      throw new Error('Enter a full address, like http://192.168.1.20:9288.')
    }
    mode.value = 'live'
    try {
      await start(new HassConnection({ url, token }))
      saveJSON(SESSION_KEY, { mode: 'live', url: baseUrl, token } satisfies Session)
    } catch (e) {
      mode.value = null
      conn.value?.close()
      conn.value = null
      const code = (e as Error).message
      if (code === ERR_INVALID_AUTH) throw new Error('The server rejected that token. Create a new long-lived access token in your profile and try again.')
      if (code === ERR_CANNOT_CONNECT) throw new Error(`Couldn't reach ${baseUrl}. Check the address and that the server is running.`)
      throw new Error((e as Error).message)
    }
  }

  let refreshing: Promise<string> | null = null

  /**
   * The live session's access token. A signed-in session's is refreshed first when it has less
   * than `margin` ms left. Throws `ERR_INVALID_AUTH` when the session has ended.
   */
  async function accessToken(margin = 60_000): Promise<string> {
    const s = loadJSON<Session | null>(SESSION_KEY, null)
    if (!s?.url || !s.token) throw new Error(ERR_INVALID_AUTH)
    if (s.external) {
      if ((s.expires ?? 0) - Date.now() > margin) return s.token
      refreshing ??= (async () => {
        try {
          const t = await externalToken()
          const now = loadJSON<Session | null>(SESSION_KEY, null)
          if (now?.external) saveJSON(SESSION_KEY, { ...now, token: t.access, expires: t.expires } satisfies Session)
          return t.access
        } finally {
          refreshing = null
        }
      })()
      return refreshing
    }
    if (!s.refresh || (s.expires ?? 0) - Date.now() > margin) return s.token
    const { url, token, refresh } = s
    refreshing ??= (async () => {
      try {
        const t = await refreshTokens(url, { access: token, refresh, expires: s.expires ?? 0, clientId: s.clientId ?? clientIdFor() })
        const now = loadJSON<Session | null>(SESSION_KEY, null)
        if (now?.refresh === refresh) saveJSON(SESSION_KEY, { ...now, token: t.access, expires: t.expires } satisfies Session)
        return t.access
      } finally {
        refreshing = null
      }
    })()
    return refreshing
  }

  /** Connect with the signed-in session kept in this browser. Throws a user-facing Error. */
  async function openSession(baseUrl: string) {
    let url: string
    try {
      url = websocketUrl(baseUrl)
    } catch {
      throw new Error('Enter a full address, like http://192.168.1.20:9288.')
    }
    mode.value = 'live'
    try {
      await start(new HassConnection({ url, token: () => accessToken() }))
    } catch (e) {
      mode.value = null
      conn.value?.close()
      conn.value = null
      const code = (e as Error).message
      if (code === ERR_INVALID_AUTH) {
        saveJSON(SESSION_KEY, null)
        throw new Error('You’ve been signed out. Sign in again.')
      }
      if (code === ERR_CANNOT_CONNECT) throw new Error(`Couldn't reach ${baseUrl}. Check the address and that the server is running.`)
      throw new Error(code)
    }
  }

  /** Sign in with a username and password. Throws a user-facing Error. */
  async function signIn(baseUrl: string, username: string, password: string) {
    await disconnect()
    try {
      websocketUrl(baseUrl)
    } catch {
      throw new Error('Enter a full address, like http://192.168.1.20:9288.')
    }
    await startSession(baseUrl, await signInFlow(baseUrl, username, password))
  }

  /**
   * Sign in with a passkey made at this page's address. Throws a user-facing Error. `use` asks
   * the browser for it (the login page's autofill passes its own).
   */
  async function signInWithPasskey(baseUrl: string, use?: Parameters<typeof passkeyFlow>[2]) {
    await disconnect()
    try {
      websocketUrl(baseUrl)
    } catch {
      throw new Error('Enter a full address, like https://home.tail1234.ts.net.')
    }
    await startSession(baseUrl, await passkeyFlow(baseUrl, undefined, use))
  }

  async function startSession(baseUrl: string, t: Tokens) {
    signedOutWhy.value = null
    saveJSON(SESSION_KEY, { mode: 'live', url: baseUrl, token: t.access, refresh: t.refresh, expires: t.expires, clientId: t.clientId } satisfies Session)
    await openSession(baseUrl)
  }

  /**
   * Inside Home Assistant's phone app: sign in with the app's own session (src/ha/externalAuth.ts).
   * Throws a user-facing Error.
   */
  async function connectExternal(baseUrl = location.origin) {
    await disconnect()
    let t: { access: string; expires: number }
    try {
      t = await externalToken()
    } catch (e) {
      throw new Error((e as Error).message === ERR_INVALID_AUTH ? 'The app isn’t signed in. Sign in in the app.' : 'The app didn’t hand over its sign-in.')
    }
    signedOutWhy.value = null
    saveJSON(SESSION_KEY, { mode: 'live', url: baseUrl, token: t.access, expires: t.expires, external: true } satisfies Session)
    await openSession(baseUrl)
  }

  /** Signed in with a password, rather than with a pasted token. */
  function signedInWithPassword(): boolean {
    return mode.value === 'live' && !!loadJSON<Session | null>(SESSION_KEY, null)?.refresh
  }

  async function signedOut() {
    await disconnect()
    saveJSON(SESSION_KEY, null)
    signedOutWhy.value = 'You’ve been signed out. Sign in again.'
  }

  async function refreshShare() {
    const c = conn.value
    if (!c) return
    try {
      const [info, svc] = await Promise.all([c.sendMessagePromise<ShareInfo | null>({ type: 'runewatt/share/info' }), c.getServices()])
      share.value = info
      services.value = svc
      shareEpoch.value++
    } catch {
      /* the next reconnect tries again */
    }
  }

  /** Open a share link. On failure `shareError` says why (in words for whoever got the link). */
  async function connectShare(baseUrl: string, token: string): Promise<boolean> {
    await disconnect()
    shareError.value = null
    let url: string
    try {
      url = websocketUrl(baseUrl)
    } catch {
      shareError.value = 'This link is incomplete. Ask whoever sent it for a new one.'
      return false
    }
    mode.value = 'share'
    // Kept even if the home is unreachable right now, so "Try again" and reloads work.
    saveJSON(SHARE_KEY, { mode: 'share', url: baseUrl, token } satisfies Session)
    try {
      const c = new HassConnection({ url, token })
      await start(c)
      const info = await c.sendMessagePromise<ShareInfo | null>({ type: 'runewatt/share/info' })
      if (!info) throw new Error(ERR_INVALID_AUTH)
      share.value = info
      return true
    } catch (e) {
      conn.value?.close()
      conn.value = null
      mode.value = null
      ready.value = false
      const code = (e as Error).message
      if (code === ERR_INVALID_AUTH) {
        saveJSON(SHARE_KEY, null)
        shareError.value = 'This link has expired or was turned off. Ask whoever sent it for a new one.'
      } else shareError.value = 'Couldn’t reach this home right now. Check your connection and try again.'
      return false
    }
  }

  async function endShare() {
    await disconnect()
    saveJSON(SHARE_KEY, null)
    shareError.value = 'This link has expired or was turned off. Ask whoever sent it for a new one.'
  }

  /** Reopen the share link this browser was last given. */
  async function resumeShare(): Promise<boolean> {
    const s = loadJSON<Session | null>(SHARE_KEY, null)
    if (!s?.url || !s.token) {
      shareError.value = 'This link is incomplete. Ask whoever sent it for a new one.'
      return false
    }
    return connectShare(s.url, s.token)
  }

  /** Pick up the saved session. `demo: false` forgets a saved demo house instead. */
  async function resume(opts: { demo?: boolean } = {}): Promise<boolean> {
    const s = loadJSON<Session | null>(SESSION_KEY, null)
    if (!s) return false
    if (s.mode === 'demo' && opts.demo === false) {
      saveJSON(SESSION_KEY, null)
      return false
    }
    try {
      if (s.mode === 'demo') await connectDemo()
      else if (s.url && (s.refresh || s.external)) await openSession(s.url)
      else if (s.url && s.token) await connectLive(s.url, s.token)
      else return false
      return true
    } catch {
      return false
    }
  }

  async function disconnect() {
    for (const u of unsubs) await u().catch(() => {})
    unsubs = []
    conn.value?.close()
    conn.value = null
    ready.value = false
    raw.value = {}
    optimistic.value = {}
    areas.value = []
    entityArea.value = {}
    registry.value = []
    config.value = null
    mode.value = null
    share.value = null
  }

  /**
   * Base URL and token of the live session, for plain HTTP calls (OpenAPI document, MCP). A
   * signed-in session's token is kept fresh in the background; `freshHttpSession` makes sure
   * right before a request.
   */
  function httpSession(): { baseUrl: string; token: string } | null {
    if (mode.value !== 'live') return null
    const s = loadJSON<Session | null>(SESSION_KEY, null)
    return s?.url && s.token ? { baseUrl: s.url.replace(/\/+$/, ''), token: s.token } : null
  }

  /** Like `httpSession`, with the token refreshed first if it's about to run out. */
  async function freshHttpSession(): Promise<{ baseUrl: string; token: string } | null> {
    const s = httpSession()
    if (!s) return null
    try {
      return { baseUrl: s.baseUrl, token: await accessToken() }
    } catch {
      return s
    }
  }

  async function logout() {
    const s = loadJSON<Session | null>(SESSION_KEY, null)
    await disconnect()
    saveJSON(SESSION_KEY, null)
    // Signing out of a session ends it on the server too.
    if (s?.mode === 'live' && s.url && s.refresh) await revoke(s.url, s.refresh)
    // Inside Home Assistant's app, the app's session: it goes back to its own sign-in.
    if (s?.external) await revokeExternal()
  }

  // A signed-in session's access token lasts half an hour: refresh it before it runs out, so
  // plain HTTP calls and the next reconnect have a good one.
  if (typeof window !== 'undefined') {
    setInterval(() => {
      if (mode.value === 'live') void accessToken(5 * 60_000).catch(() => {})
    }, 60_000)
  }

  /**
   * Call a service. If `optimistic` is given, the UI reflects it immediately and
   * rolls back (with a toast) if the call fails or the server doesn't confirm in time.
   */
  async function callService(
    domain: string,
    service: string,
    data?: Record<string, unknown>,
    target?: { entity_id?: string | string[]; area_id?: string | string[] },
    opts?: { optimistic?: { entity_id: string; state: string; attributes?: HassAttributes }; quiet?: boolean },
  ) {
    const c = conn.value
    if (!c) throw new Error('Not connected')
    if (mode.value === 'share') {
      // Check against what the link offers before showing anything optimistic.
      const ids = target?.entity_id === undefined ? [] : ([] as string[]).concat(target.entity_id)
      const verdict = target?.area_id ? 'no' : shareVerdict(share.value, `${domain}.${service}`, ids)
      if (verdict === 'no') {
        if (!opts?.quiet) toasts.push(NOT_ALLOWED, 'error')
        throw new Error(NOT_ALLOWED)
      }
      if (verdict === 'pin') return callWithPin(c, domain, service, data, target, ids)
    }
    const ov = opts?.optimistic
    if (ov && raw.value[ov.entity_id]) {
      optimistic.value = {
        ...optimistic.value,
        [ov.entity_id]: { state: ov.state, attributes: ov.attributes, expires: Date.now() + 5000, baseUpdated: raw.value[ov.entity_id]!.last_updated },
      }
      setTimeout(() => {
        const cur = optimistic.value[ov.entity_id]
        if (cur && cur.expires <= Date.now()) {
          const { [ov.entity_id]: _drop, ...rest } = optimistic.value
          void _drop
          optimistic.value = rest
        }
      }, 5100)
    }
    try {
      return await c.callService(domain, service, data, target)
    } catch (e) {
      if (ov) {
        const { [ov.entity_id]: _drop, ...rest } = optimistic.value
        void _drop
        optimistic.value = rest
      }
      const msg = e instanceof HassCommandError ? e.message : 'The connection dropped before the action finished.'
      if (!opts?.quiet) toasts.push(msg, 'error')
      throw e
    }
  }

  /** A share link's sensitive control: ask for the PIN, then `runewatt/share/call`. */
  async function callWithPin(
    c: HassConnection,
    domain: string,
    service: string,
    data: Record<string, unknown> | undefined,
    target: { entity_id?: string | string[] } | undefined,
    ids: string[],
  ) {
    const ui = useUi()
    const names = ids.map((id) => (raw.value[id]?.attributes.friendly_name as string | undefined) ?? id).join(', ')
    const verb = service.replace(/_/g, ' ')
    let error: string | undefined
    for (;;) {
      const pin = await ui.askPin(`${verb.charAt(0).toUpperCase()}${verb.slice(1)} ${names}`, error)
      if (pin === null) throw new Error('canceled')
      try {
        return await c.sendMessagePromise({ type: 'runewatt/share/call', domain, service, service_data: data ?? {}, target, pin })
      } catch (e) {
        if (e instanceof HassCommandError && e.code === 'pin_wrong') {
          error = e.message
          continue
        }
        toasts.push(e instanceof HassCommandError ? e.message : 'The connection dropped before the action finished.', 'error')
        throw e
      }
    }
  }

  async function fetchHistory(entityId: string, hours = 24): Promise<{ t: number; v: string }[]> {
    const c = conn.value
    if (!c) return []
    try {
      const res = await c.sendMessagePromise<Record<string, { s: string; lu: number }[]>>({
        type: 'history/history_during_period',
        start_time: new Date(Date.now() - hours * 3600_000).toISOString(),
        entity_ids: [entityId],
        minimal_response: true,
        no_attributes: true,
        significant_changes_only: false,
      })
      return (res[entityId] ?? []).map((p) => ({ t: p.lu * 1000, v: p.s }))
    } catch {
      return []
    }
  }

  return {
    conn, mode, status, config, services, entities, entityList, areas, areaGroups, ready, share, shareError, shareEpoch,
    registry, loadRegistries, edit,
    areaName, connectDemo, connectLive, connectShare, resume, resumeShare, disconnect, logout, callService, fetchHistory, httpSession,
    signIn, signInWithPasskey, signedOutWhy, signedInWithPassword, freshHttpSession, connectExternal,
    domainOf,
  }
})
