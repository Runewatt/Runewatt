import { defineStore } from 'pinia'
import { computed, ref, shallowRef, watch } from 'vue'
import { HassCommandError, HassConnection, websocketUrl, type ConnectionStatus } from '@/ha/client'
import { applyEntitiesMessage } from '@/ha/entities'
import {
  ERR_CANNOT_CONNECT,
  ERR_INVALID_AUTH,
  type AreaRegistryEntry,
  type EntityRegistryDisplay,
  type FloorRegistryEntry,
  type LabelRegistryEntry,
  type HassAttributes,
  type HassConfig,
  type HassEntities,
  type HassEntity,
  type HassServices,
} from '@/ha/types'
import type { DeviceRegistryEntry, EntityRegistryEntry } from '@/ha/registry'
import { domainOf } from '@/utils/entity'
import { loadJSON, saveJSON } from '@/utils/storage'
import { clearLastState, loadLastState, saveLastState, type LastState } from '@/utils/lastState'
import { shareVerdict, type ShareInfo } from '@/share/link'
import { externalToken, revokeExternal } from '@/ha/externalAuth'
import { clientIdFor, refresh as refreshTokens, revoke, signIn as signInFlow, signInWithPasskey as passkeyFlow, type Tokens } from '@/ha/signin'
import { frame, type OpenMic } from '@/voice/listen'
import { useToasts } from './toasts'
import { useUi } from './ui'
import { readerLanguage, t as tr } from '@/i18n'
import { loadNameSwaps, nameSwaps, swapName, type Nameable } from '@/ha/entityNames'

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

/** What push-to-talk heard and what the home answered (`talk`). */
export interface TalkAnswer {
  heard: string
  speech: string
  ok: boolean
  /** Set when the answer asks a question ("are you sure?"): `converse` answers it with this. */
  conversationId?: string
  /** The spoken answer, when it was asked for and could be made. */
  audio: string | null
}

const SESSION_KEY = 'runewatt.session.v1'
/** A share link is kept apart from the owner's own session, so opening one never signs them out. */
const SHARE_KEY = 'runewatt.share.v1'
/** The last-known state is kept at most this often while states change. */
const SAVE_EVERY = 30_000
/** Opening the app: how long to wait for the server before showing the last-known state. */
const SLOW_MS = 6_000
/** A connection attempt that was overtaken (signed out, or another session opened meanwhile). */
const SUPERSEDED = 'superseded'

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms))

export const useHass = defineStore('hass', () => {
  const toasts = useToasts()
  const conn = shallowRef<HassConnection | null>(null)
  const mode = ref<Session['mode'] | null>(null)
  const status = ref<ConnectionStatus>('idle')
  const config = ref<HassConfig | null>(null)
  const services = shallowRef<HassServices>({})
  const raw = shallowRef<HassEntities>({})
  const areas = ref<AreaRegistryEntry[]>([])
  const floors = shallowRef<FloorRegistryEntry[]>([])
  const labels = shallowRef<LabelRegistryEntry[]>([])
  const entityArea = shallowRef<Record<string, string>>({})
  /** Each entity's device, from the display registry (which members may read too). */
  const entityDevice = shallowRef<Record<string, string>>({})
  const hiddenEntities = shallowRef<Set<string>>(new Set())
  /** Every entity registry entry this session may read, disabled ones included. */
  const registry = shallowRef<EntityRegistryEntry[]>([])
  const devices = shallowRef<DeviceRegistryEntry[]>([])
  const optimistic = shallowRef<Record<string, Optimistic>>({})
  /** Entities with a service call on its way that shows no optimistic state: how many calls, by entity id. */
  const inFlight = shallowRef<Record<string, number>>({})
  /** Whether a call on `entityId` is waiting for the server (its tile shows it working). */
  const pending = (entityId: string) => !!inFlight.value[entityId]
  function track(ids: string[], step: 1 | -1) {
    if (!ids.length) return
    const next = { ...inFlight.value }
    for (const id of ids) {
      const n = (next[id] ?? 0) + step
      if (n > 0) next[id] = n
      else delete next[id]
    }
    inFlight.value = next
  }
  const ready = ref(false)
  /** Share links: what the link shows and may do (null otherwise). */
  const share = ref<ShareInfo | null>(null)
  /** Why a share link couldn't be opened. */
  const shareError = ref<string | null>(null)
  /** Why this browser was signed out, for the sign-in page. */
  const signedOutWhy = ref<string | null>(null)
  /** Bumped when a share link reconnects (its dashboard changed): views reload. */
  const shareEpoch = ref(0)
  /**
   * Offline: the server can't be reached, and the page shows the last-known state, taken at this
   * time (0 when there was none to show). null when connected, or not signed in.
   */
  const stale = ref<number | null>(null)
  const offline = computed(() => stale.value !== null)
  let unsubs: (() => Promise<void>)[] = []
  let resetOnNextFull = false
  /** What other parts of the app keep in the last-known state (keep / kept). */
  let extras: Record<string, unknown> = {}
  /** Bumped by every disconnect, so a connection attempt from before it can tell it's been overtaken. */
  let epoch = 0

  /** Entities with optimistic overrides merged in. */
  const entities = computed<HassEntities>(() => {
    const o = optimistic.value
    const swaps = nameSwaps.value
    if (Object.keys(o).length === 0 && swaps.size === 0) return raw.value
    const merged: HassEntities = { ...raw.value }
    for (const [id, ov] of Object.entries(o)) {
      const base = merged[id]
      if (!base) continue
      merged[id] = { ...base, state: ov.state, attributes: ov.attributes ? { ...base.attributes, ...ov.attributes } : base.attributes }
    }
    // Plugin entities' names in the reader's language, where the server named them in its own.
    for (const id of swaps.keys()) {
      const base = merged[id]
      const name = base?.attributes.friendly_name
      if (!base || typeof name !== 'string') continue
      const swapped = swapName(id, name)
      if (swapped !== name) merged[id] = { ...base, attributes: { ...base.attributes, friendly_name: swapped } }
    }
    return merged
  })

  /** Registry entries a plugin named by translation key, for [`nameSwaps`]. */
  const nameables = shallowRef<Nameable[]>([])
  let swapEpoch = 0
  watch([nameables, readerLanguage], async ([list, language]) => {
    const n = ++swapEpoch
    const c = conn.value
    if (!c || !list.length) {
      nameSwaps.value = new Map()
      return
    }
    try {
      const swaps = await loadNameSwaps((m) => c.sendMessagePromise(m), list, language)
      if (n === swapEpoch) nameSwaps.value = swaps
    } catch {
      // A server without plugin translations: names stay as it gave them.
      if (n === swapEpoch) nameSwaps.value = new Map()
    }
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
    scheduleSave()
  }

  /** `current` says whether this attempt still matters (see connectSaved). */
  async function start(c: HassConnection, current: () => boolean = () => true) {
    c.onStatus((s) => {
      if (!current()) return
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
      else toasts.push(tr('ok.reconnected'), 'success')
    })
    try {
      await c.connect()
    } catch (e) {
      c.close()
      throw e
    }
    if (!current()) {
      c.close()
      throw new Error(SUPERSEDED)
    }
    conn.value = c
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
      for (const ev of ['area_registry_updated', 'entity_registry_updated', 'device_registry_updated', 'floor_registry_updated', 'label_registry_updated']) {
        try {
          unsubs.push(await c.subscribeEvents(() => registriesChanged(), ev))
        } catch {
          /* not allowed to watch these: edits made here still reload */
        }
      }
    }
    if (!current()) throw new Error(SUPERSEDED)
    // Live data has replaced the last-known state. Dropping it in the same tick as setting ready
    // means views always see one or the other, never a gap between them.
    stale.value = null
    ready.value = true
    scheduleSave()
  }

  /** Areas, devices and entities; optional, since older servers may not support list_for_display. */
  async function loadRegistries() {
    const c = conn.value
    if (!c) return
    try {
      const [areaList, reg, deviceList, full, floorList, labelList] = await Promise.all([
        c.sendMessagePromise<AreaRegistryEntry[]>({ type: 'config/area_registry/list' }),
        c.sendMessagePromise<EntityRegistryDisplay>({ type: 'config/entity_registry/list_for_display' }),
        // Like HA's frontend: an entity without its own area inherits its device's.
        c.sendMessagePromise<DeviceRegistryEntry[]>({ type: 'config/device_registry/list' }).catch(() => []),
        c.sendMessagePromise<EntityRegistryEntry[]>({ type: 'config/entity_registry/list' }).catch(() => []),
        c.sendMessagePromise<FloorRegistryEntry[]>({ type: 'config/floor_registry/list' }).catch(() => []),
        c.sendMessagePromise<LabelRegistryEntry[]>({ type: 'config/label_registry/list' }).catch(() => []),
      ])
      if (c !== conn.value) return
      areas.value = areaList
      floors.value = floorList
      labels.value = labelList
      devices.value = deviceList
      const deviceArea: Record<string, string> = {}
      for (const d of deviceList) if (d.area_id) deviceArea[d.id] = d.area_id
      const map: Record<string, string> = {}
      const hidden = new Set<string>()
      const owner: Record<string, string> = {}
      for (const en of reg.entities) {
        const area = en.ai ?? (en.di ? deviceArea[en.di] : undefined)
        if (area) map[en.ei] = area
        if (en.di) owner[en.ei] = en.di
        if (en.hb || en.ec !== undefined) hidden.add(en.ei)
      }
      entityArea.value = map
      entityDevice.value = owner
      hiddenEntities.value = hidden
      registry.value = full
      const named = reg.entities
        .filter((en) => en.tk && en.pl && !en.en)
        .map((en) => ({ entity_id: en.ei, platform: en.pl, translation_key: en.tk }))
      // Only a change asks the server again.
      if (named.length !== nameables.value.length || named.some((x, i) => x.entity_id !== nameables.value[i]?.entity_id || x.translation_key !== nameables.value[i]?.translation_key))
        nameables.value = named
      scheduleSave()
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
    if (!c || stale.value !== null) {
      if (stale.value !== null) cantReach()
      throw new Error(tr('aus.not_connected'))
    }
    try {
      return await c.sendMessagePromise<T>(msg)
    } catch (e) {
      toasts.push(e instanceof HassCommandError ? e.message : tr('hx.dropped_save'), 'error')
      throw e
    } finally {
      registriesChanged()
    }
  }

  async function connectDemo() {
    await disconnect()
    mode.value = 'demo'
    saveJSON(SESSION_KEY, { mode: 'demo' } satisfies Session)
    // The demo's made-up home is a large module of its own, loaded only when someone opens the demo.
    const { mockSocketFactory } = await import('@/ha/mock')
    await start(new HassConnection({ url: 'demo://runewatt', token: 'demo', socketFactory: mockSocketFactory }))
  }

  /** Throws a user-facing Error on failure. */
  async function connectLive(baseUrl: string, token: string) {
    await disconnect()
    let url: string
    try {
      url = websocketUrl(baseUrl)
    } catch {
      throw new Error(tr('cx.full_address', { example: 'http://192.168.1.20:9288' }))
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
      if (code === ERR_INVALID_AUTH) throw new Error(tr('cx.bad_token'))
      if (code === ERR_CANNOT_CONNECT) throw new Error(tr('cx.cant_reach', { url: baseUrl }))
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
      throw new Error(tr('cx.full_address', { example: 'http://192.168.1.20:9288' }))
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
        throw new Error(tr('cx.signed_out'))
      }
      if (code === ERR_CANNOT_CONNECT) throw new Error(tr('cx.cant_reach', { url: baseUrl }))
      throw new Error(code)
    }
  }

  /** Sign in with a username and password. Throws a user-facing Error. */
  async function signIn(baseUrl: string, username: string, password: string) {
    await disconnect()
    try {
      websocketUrl(baseUrl)
    } catch {
      throw new Error(tr('cx.full_address', { example: 'http://192.168.1.20:9288' }))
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
      throw new Error(tr('cx.full_address', { example: 'https://home.tail1234.ts.net' }))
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
      throw new Error((e as Error).message === ERR_INVALID_AUTH ? tr('hx.app_signed_out') : tr('hx.app_no_handover'))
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
    await clearLastState()
    signedOutWhy.value = tr('cx.signed_out')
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
      shareError.value = tr('sg.incomplete')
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
        shareError.value = tr('sg.expired')
      } else shareError.value = tr('sg.unreachable')
      return false
    }
  }

  async function endShare() {
    await disconnect()
    saveJSON(SHARE_KEY, null)
    shareError.value = tr('sg.expired')
  }

  /** Reopen the share link this browser was last given. */
  async function resumeShare(): Promise<boolean> {
    const s = loadJSON<Session | null>(SHARE_KEY, null)
    if (!s?.url || !s.token) {
      shareError.value = tr('sg.incomplete')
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
    if (s.mode === 'demo') {
      try {
        await connectDemo()
        return true
      } catch {
        return false
      }
    }
    if (s.mode !== 'live' || !s.url || !(s.refresh || s.external || s.token)) return false
    try {
      websocketUrl(s.url)
    } catch {
      return false
    }
    const saved = await loadLastState(s.url)
    extras = saved?.extras ?? {}
    mode.value = 'live'
    const my = epoch
    const attempt = connectSaved(s, my)
    const outcome = (p: Promise<void>) => p.then(() => 'live' as const, (e: Error) => e)
    let first = await Promise.race([outcome(attempt), sleep(SLOW_MS).then(() => 'slow' as const)])
    // Reached the server and loading what it has: worth the wait.
    if (first === 'slow' && conn.value) first = await outcome(attempt)
    if (first === 'live') return true
    if (first instanceof Error && first.message === ERR_INVALID_AUTH) {
      await signedOut()
      return false
    }
    // The server can't be reached (or is slow to answer), but the session is still good: open on
    // what it last showed rather than the sign-in page, and keep trying.
    openOffline(saved)
    if (first === 'slow') follow(attempt, my)
    else scheduleRetry()
    return true
  }

  // ------------------------------------------------------------ the last-known state

  /**
   * Connect with the live session kept in this browser. A failure leaves what's on screen as it
   * is (the last-known state, while offline); an attempt overtaken by a disconnect gives up.
   */
  async function connectSaved(s: Session, my: number) {
    const token = s.refresh || s.external ? () => accessToken() : s.token!
    const c = new HassConnection({ url: websocketUrl(s.url!), token })
    try {
      await start(c, () => my === epoch)
    } catch (e) {
      c.close()
      if (conn.value === c) {
        conn.value = null
        unsubs = []
      }
      throw e
    }
  }

  /** Show the last-known state (if there is one), marked offline. */
  function openOffline(saved: LastState | null) {
    mode.value = 'live'
    stale.value = saved?.at ?? 0
    status.value = 'closed'
    // The first full update after reconnecting replaces it, entities gone since included.
    resetOnNextFull = true
    if (!saved) return
    config.value = saved.config
    raw.value = saved.states
    areas.value = saved.areas
    entityArea.value = saved.entityArea
    hiddenEntities.value = new Set(saved.hidden)
    devices.value = saved.devices ?? []
    registry.value = saved.registry ?? []
  }

  let retryTimer: ReturnType<typeof setTimeout> | null = null
  let retryAttempt = 0
  let retrying = false

  /** Wait on an attempt made while offline: live when it works, else try again later. */
  function follow(attempt: Promise<void>, my: number) {
    retrying = true
    attempt
      .then(
        () => {
          retryAttempt = 0
          toasts.push(tr('ok.reconnected'), 'success')
        },
        (e: Error) => {
          if (my !== epoch) return
          if (e.message === ERR_INVALID_AUTH) void signedOut()
          else scheduleRetry()
        },
      )
      .finally(() => {
        if (my === epoch) retrying = false
      })
  }

  /** Try again in a few seconds, then less and less often, up to every 30 s. */
  function scheduleRetry() {
    if (retryTimer) clearTimeout(retryTimer)
    const delay = Math.min(30_000, 3_000 * 2 ** retryAttempt++)
    retryTimer = setTimeout(retryNow, delay)
  }

  /** Offline: try to reach the server now (on the timer, when the device is back online, or when the page is shown). */
  function retryNow() {
    if (stale.value === null || retrying) return
    if (retryTimer) clearTimeout(retryTimer)
    retryTimer = null
    const s = loadJSON<Session | null>(SESSION_KEY, null)
    // Signed out in another tab meanwhile.
    if (s?.mode !== 'live' || !s.url) return void signedOut()
    resetOnNextFull = true
    follow(connectSaved(s, epoch), epoch)
  }

  /** Offline: say a change can't be made, once however often it's tried. */
  function cantReach() {
    const msg = tr('hx.offline_change', { home: config.value?.location_name ?? tr('cb.your_server') })
    if (!toasts.items.some((t) => t.message === msg)) toasts.push(msg, 'error')
  }

  /** Keep something else to show offline with the last-known state (the dashboards that were opened). */
  function keep(key: string, value: unknown) {
    extras = { ...extras, [key]: value }
    scheduleSave()
  }

  /** What was kept under `key`: by this session, or by the last one when it was picked up. */
  function kept<T>(key: string): T | undefined {
    return extras[key] as T | undefined
  }

  let saveTimer: ReturnType<typeof setTimeout> | null = null
  let lastSave = 0

  /** Keep the last-known state soon: at most every SAVE_EVERY while things change. Live sessions only. */
  function scheduleSave() {
    if (saveTimer || mode.value !== 'live' || !ready.value || stale.value !== null) return
    saveTimer = setTimeout(saveNow, Math.max(0, lastSave + SAVE_EVERY - Date.now()))
  }

  function saveNow() {
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = null
    const s = loadJSON<Session | null>(SESSION_KEY, null)
    if (mode.value !== 'live' || !ready.value || stale.value !== null || s?.mode !== 'live' || !s.url || !config.value) return
    lastSave = Date.now()
    void saveLastState({
      v: 1,
      url: s.url,
      at: lastSave,
      config: config.value,
      states: raw.value,
      areas: areas.value,
      entityArea: entityArea.value,
      hidden: [...hiddenEntities.value],
      devices: devices.value,
      registry: registry.value,
      extras,
    })
  }

  async function disconnect() {
    epoch++
    stale.value = null
    if (retryTimer) clearTimeout(retryTimer)
    if (saveTimer) clearTimeout(saveTimer)
    retryTimer = saveTimer = null
    retryAttempt = 0
    retrying = false
    lastSave = 0
    extras = {}
    // Before waiting on the unsubscribes: a state arriving meanwhile mustn't keep a half-cleared state.
    ready.value = false
    for (const u of unsubs) await u().catch(() => {})
    unsubs = []
    conn.value?.close()
    conn.value = null
    raw.value = {}
    optimistic.value = {}
    areas.value = []
    floors.value = []
    labels.value = []
    entityArea.value = {}
    hiddenEntities.value = new Set()
    registry.value = []
    devices.value = []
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
    const radioSession = await freshHttpSession()
    if (radioSession && loadJSON<string | null>('runewatt.radio-session.v1', null) === new URL(radioSession.baseUrl).origin) {
      // Close radio grants even when signing out of a manually entered long-lived token.
      // Do this before disconnect/clearing storage; ordinary sessions are also revoked below.
      const response = await fetch(`${radioSession.baseUrl}/api/radios/session/logout`, {
        method: 'POST', headers: { Authorization: `Bearer ${radioSession.token}` }, signal: AbortSignal.timeout(10000),
      })
      if (!response.ok && ![401, 403, 404].includes(response.status)) {
        throw new Error('Could not close the radio sessions. Please retry signing out.')
      }
      saveJSON('runewatt.radio-session.v1', null)
    }
    const s = loadJSON<Session | null>(SESSION_KEY, null)
    await disconnect()
    saveJSON(SESSION_KEY, null)
    await clearLastState()
    // Signing out of a session ends it on the server too.
    if (s?.mode === 'live' && s.url && s.refresh) await revoke(s.url, s.refresh)
    // Inside Home Assistant's app, the app's session: it goes back to its own sign-in.
    if (s?.external) await revokeExternal()
  }

  // A signed-in session's access token lasts half an hour: refresh it before it runs out, so
  // plain HTTP calls and the next reconnect have a good one.
  if (typeof window !== 'undefined') {
    setInterval(() => {
      if (mode.value === 'live' && stale.value === null) void accessToken(5 * 60_000).catch(() => {})
    }, 60_000)
    // Offline: try again as soon as there's reason to think it may work.
    window.addEventListener('online', () => {
      retryAttempt = 0
      retryNow()
    })
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'visible') retryNow()
      // Keep what's changed before the app is put away: it may be closed without coming back.
      else if (saveTimer) saveNow()
    })
  }

  /**
   * Call a service. If `optimistic` is given, the UI reflects it immediately and
   * rolls back (with a toast) if the call fails or the server doesn't confirm in time.
   */
  async function callService(
    domain: string,
    service: string,
    data?: Record<string, unknown>,
    target?: { entity_id?: string | string[]; area_id?: string | string[]; floor_id?: string | string[]; label_id?: string | string[] },
    opts?: { optimistic?: { entity_id: string; state: string; attributes?: HassAttributes }; quiet?: boolean },
  ) {
    const c = conn.value
    // Offline: say so, and never show a change that can't happen.
    if (!c || stale.value !== null) {
      if (stale.value !== null) cantReach()
      throw new Error(tr('aus.not_connected'))
    }
    if (mode.value === 'share') {
      // Check against what the link offers before showing anything optimistic.
      const ids = target?.entity_id === undefined ? [] : ([] as string[]).concat(target.entity_id)
      const verdict = target?.area_id ? 'no' : shareVerdict(share.value, `${domain}.${service}`, ids)
      if (verdict === 'no') {
        const notAllowed = tr('hx.not_allowed')
        if (!opts?.quiet) toasts.push(notAllowed, 'error')
        throw new Error(notAllowed)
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
    // Without an optimistic state to show, the entity's tile shows the call is on its way until it's answered.
    const waiting = ov ? [] : [...new Set(([] as unknown[]).concat(target?.entity_id ?? [], data?.entity_id ?? []).filter((x): x is string => typeof x === 'string'))]
    track(waiting, 1)
    try {
      return await c.callService(domain, service, data, target)
    } catch (e) {
      if (ov) {
        const { [ov.entity_id]: _drop, ...rest } = optimistic.value
        void _drop
        optimistic.value = rest
      }
      const msg = e instanceof HassCommandError ? e.message : tr('gen.dropped')
      if (!opts?.quiet) toasts.push(msg, 'error')
      throw e
    } finally {
      track(waiting, -1)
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
        toasts.push(e instanceof HassCommandError ? e.message : tr('gen.dropped'), 'error')
        throw e
      }
    }
  }

  /**
   * Say a sentence to the home (docs/voice.md), as the signed-in account: what it answered, and
   * whether it did what was asked.
   */
  /** Say a sentence to the home. `conversationId` answers a question it asked ("are you sure?"):
   *  a reply that asks one comes back with the id to answer it with. */
  async function converse(text: string, conversationId?: string): Promise<{ speech: string; ok: boolean; conversationId?: string }> {
    const c = conn.value
    if (!c || stale.value !== null) return { speech: tr('cx.unreachable'), ok: false }
    try {
      const r = await c.sendMessagePromise<{
        response?: { response_type?: string; speech?: { plain?: { speech?: string } } }
        conversation_id?: string | null
        continue_conversation?: boolean
      }>({
        type: 'conversation/process',
        text,
        ...(conversationId ? { conversation_id: conversationId } : {}),
      })
      const speech = r.response?.speech?.plain?.speech ?? ''
      const asks = r.continue_conversation && r.conversation_id ? r.conversation_id : undefined
      return { speech: speech || tr('hx.no_answer'), ok: r.response?.response_type !== 'error', conversationId: asks }
    } catch (e) {
      return { speech: e instanceof HassCommandError ? e.message : tr('hx.dropped_answer'), ok: false }
    }
  }

  /**
   * Say `text` aloud through the preferred pipeline's text-to-speech (docs/voice.md): the address
   * of the audio, or null when it has none or couldn't. Only the speaking runs as a pipeline, never
   * the sentence itself: a subscription is sent again after a reconnect, and saying twice is
   * harmless where doing twice isn't.
   */
  async function speak(text: string): Promise<string | null> {
    const c = conn.value
    const session = httpSession()
    if (!c || stale.value !== null || !session || !text.trim()) return null
    type RunEvent = { type: string; data?: { tts_output?: { url?: string } } | null }
    return new Promise((resolve) => {
      let stop: (() => Promise<void>) | null = null
      let done = false
      const finish = (url: string | null) => {
        if (done) return
        done = true
        clearTimeout(timer)
        void stop?.()
        resolve(url)
      }
      const timer = setTimeout(() => finish(null), 30_000)
      c.subscribeMessage<RunEvent>(
        (e) => {
          if (e.type === 'tts-end' && e.data?.tts_output?.url) finish(new URL(e.data.tts_output.url, session.baseUrl).toString())
          else if (e.type === 'error' || e.type === 'run-end') finish(null)
        },
        { type: 'assist_pipeline/run', start_stage: 'tts', end_stage: 'tts', input: { text } },
      )
        .then((unsub) => {
          stop = unsub
          if (done) void unsub()
        })
        .catch(() => finish(null))
    })
  }

  /**
   * Push-to-talk (docs/voice.md, step 7): listen through `open` and send what's heard through
   * the preferred pipeline, from speech to text to the end. Runewatt decides when the command has
   * ended, and `stop` ends it sooner. Throws when the microphone can't open. The run is never sent
   * again after a reconnect, as a spoken command mustn't be done twice.
   */
  async function talk(open: OpenMic, o: { speak: boolean; heard?: (text: string) => void; listening?: (on: boolean) => void }): Promise<{ stop: () => void; answer: Promise<TalkAnswer> }> {
    const c = conn.value
    const session = httpSession()
    if (!c || stale.value !== null || !session) throw new Error(tr('cx.unreachable'))
    let id: number | null = null
    let ended = false
    const early: Uint8Array[] = []
    const mic = await open((pcm) => {
      if (ended) return
      if (id === null) early.length < 400 && early.push(pcm)
      else c.sendBinary(frame(id, pcm))
    })
    o.listening?.(true)
    const end = () => {
      if (ended) return
      ended = true
      clearTimeout(cap)
      mic.stop()
      o.listening?.(false)
      if (id !== null) c.sendBinary(frame(id))
    }
    // However long Runewatt waits for the end of a command, the microphone isn't left open.
    const cap = setTimeout(end, 20_000)
    const a: TalkAnswer = { heard: '', speech: '', ok: false, audio: null }
    let resolve: (a: TalkAnswer) => void = () => {}
    const answer = new Promise<TalkAnswer>((r) => (resolve = r))
    let unsub: (() => Promise<void>) | null = null
    let done = false
    const finish = (fail?: string) => {
      if (done) return
      done = true
      end()
      clearTimeout(timer)
      void unsub?.()
      if (fail) Object.assign(a, { speech: fail, ok: false })
      else if (!a.speech) a.speech = tr('hx.no_answer')
      resolve(a)
    }
    // Longer than the server can take (listening, speech-to-text, the agent and speaking), so
    // it never gives up on a command that's still being done.
    const timer = setTimeout(() => finish(tr('hx.too_long')), 180_000)
    type RunEvent = {
      type: string
      data?: {
        runner_data?: { stt_binary_handler_id?: number | null }
        stt_output?: { text?: string }
        intent_output?: { response?: { response_type?: string; speech?: { plain?: { speech?: string } } }; conversation_id?: string | null; continue_conversation?: boolean }
        tts_output?: { url?: string }
        message?: string
      } | null
    }
    const dropped = tr('hx.dropped_answer')
    c.subscribeMessage<RunEvent>(
      (e) => {
        const d = e.data ?? {}
        if (e.type === 'run-start') {
          id = d.runner_data?.stt_binary_handler_id ?? null
          if (id === null) return finish(tr('hx.no_listen'))
          for (const pcm of early.splice(0)) c.sendBinary(frame(id, pcm))
          if (ended) c.sendBinary(frame(id))
        } else if (e.type === 'stt-vad-end') end()
        else if (e.type === 'stt-end') {
          end()
          a.heard = d.stt_output?.text ?? ''
          o.heard?.(a.heard)
        } else if (e.type === 'intent-end') {
          const r = d.intent_output
          a.speech = r?.response?.speech?.plain?.speech ?? ''
          a.ok = !!r && r.response?.response_type !== 'error'
          a.conversationId = r?.continue_conversation && r.conversation_id ? r.conversation_id : undefined
        } else if (e.type === 'tts-end' && d.tts_output?.url) a.audio = new URL(d.tts_output.url, session.baseUrl).toString()
        // An answer already given stands when only speaking it failed.
        else if (e.type === 'error') finish(a.speech ? undefined : d.message || tr('hb.wrong'))
        else if (e.type === 'run-end') finish()
      },
      { type: 'assist_pipeline/run', start_stage: 'stt', end_stage: o.speak ? 'tts' : 'intent', input: { sample_rate: mic.sampleRate } },
      () => finish(dropped),
    )
      .then((u) => {
        unsub = u
        if (done) void u()
      })
      .catch((e) => finish(e instanceof HassCommandError ? e.message : dropped))
    return { stop: end, answer }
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

  /** Several entities' history in one request, oldest first; an entity with none maps to []. */
  async function fetchHistories(entityIds: string[], hours = 24): Promise<Record<string, { t: number; v: string }[]>> {
    const c = conn.value
    const out: Record<string, { t: number; v: string }[]> = Object.fromEntries(entityIds.map((id) => [id, []]))
    if (!c || !entityIds.length) return out
    try {
      const res = await c.sendMessagePromise<Record<string, { s: string; lu: number }[]>>({
        type: 'history/history_during_period',
        start_time: new Date(Date.now() - hours * 3600_000).toISOString(),
        entity_ids: entityIds,
        minimal_response: true,
        no_attributes: true,
        significant_changes_only: false,
      })
      for (const id of entityIds) out[id] = (res[id] ?? []).map((p) => ({ t: p.lu * 1000, v: p.s }))
    } catch {
      /* Nothing to show beats an error on a card. */
    }
    return out
  }

  return {
    conn, mode, status, config, services, entities, entityList, areas, floors, labels, areaGroups, entityDevice, hiddenEntities, ready, share, shareError, shareEpoch,
    registry, devices, loadRegistries, edit, stale, offline, keep, kept,
    areaName, pending, connectDemo, connectLive, connectShare, resume, resumeShare, disconnect, logout, callService, converse, speak, talk, fetchHistory, fetchHistories, httpSession,
    signIn, signInWithPasskey, signedOutWhy, signedInWithPassword, freshHttpSession, connectExternal,
    domainOf,
  }
})
