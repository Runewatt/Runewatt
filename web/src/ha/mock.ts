// An in-browser stand-in for a Runewatt / Home Assistant server.
// It speaks the real WebSocket protocol over a fake socket, so the app's client code
// is identical in demo mode and against a real backend.

import { diffEntities } from './entities'
import { DEMO_CONFIG, DEMO_NOTE, DEMO_SEEDS, DEMO_SERVICES, PLAYLIST } from './mockData'
import { mockCalendarEvents } from './mockCalendar'
import { RegistriesMock, RegistryError } from './mockRegistries'
import type { HassAttributes, HassContext, HassEntity, SocketLike } from './types'
import { inHomeUnits, nativeUnit, toNative, type TempUnit } from '@/utils/units'
import { DEMO_SIGN_IN, MOCK_GITHUB_LATEST, MOCK_REGISTRY, MOCK_UPDATES, initialInstalled, mockDiscovered, mockGithubPlugin, mockUpdateDiff, mockUpdateFor } from '@/plugins/mockRegistry'
import { mockInspect, mockNetwork } from '@/plugins/mockNetwork'
import type { InstalledPlugin, RegistryPlugin, SetupStatus } from '@/plugins/types'
import { initialTokens, mockActivity, mockAudit, mockCreate, mockScopes } from '@/tokens/mockTokens'
import { DashboardsMock } from '@/dashboards/mock'
import { PictureSourcesMock } from '@/dashboards/pictureSourcesMock'
import { AutomationsMock } from '@/automations/mock'
import { ScriptsError, ScriptsMock } from '@/scripts/mock'
import { ScenesError, ScenesMock } from '@/scenes/mock'
import { descendants, type CreateTokenRequest, type TokenRecord } from '@/tokens/model'
import { SettingsError, SettingsMock } from '@/settings/mock'
import { BackupsMock } from './mockBackups'
import { EnergyMock } from '@/energy/mock'
import { AccountsError, AccountsMock } from './mockAccounts'
import { PluginUiDemo } from '@/plugin-ui/demo'
import { mockLiveEntry, mockLogbook } from '@/logbook/mock'

/** The demo's Zigbee stick (Settings › Radios). */
const STICK = '/host/dev/serial/by-id/usb-ITead_Sonoff_Zigbee_3.0_USB_Dongle_Plus_ce8aa0b1ad4bed11-if00-port0'
const ZWAVE_STICK = '/host/dev/serial/by-id/usb-Zooz_800_Z-Wave_Stick_533D004242-if00'

type Sub =
  | { kind: 'entities'; ids?: string[] }
  | { kind: 'events'; eventType?: string }
  | { kind: 'plugins' }
  | { kind: 'attention'; last: string }
  | { kind: 'notes' }
  | { kind: 'logbook'; ids?: string[]; until?: number }
  | { kind: 'todo'; entityId: string }

interface Note {
  notification_id: string
  title: string | null
  message: string
  created_at: string
}

interface Cmd {
  id: number
  type: string
  [k: string]: unknown
}

class ServiceError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

const rid = () => Math.random().toString(36).slice(2, 12).toUpperCase().padEnd(10, '0') + Date.now().toString(36).toUpperCase()
const now = () => new Date().toISOString()
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v))
const round = (v: number, step: number) => Math.round(v / step) * step
const asArray = (v: unknown): string[] => (Array.isArray(v) ? (v as string[]) : typeof v === 'string' ? [v] : [])

export function kelvinToRgb(k: number): [number, number, number] {
  const t = k / 100
  let r: number, g: number, b: number
  if (t <= 66) {
    r = 255
    g = 99.47 * Math.log(t) - 161.12
    b = t <= 19 ? 0 : 138.52 * Math.log(t - 10) - 305.04
  } else {
    r = 329.7 * (t - 60) ** -0.1332
    g = 288.12 * (t - 60) ** -0.0755
    b = 255
  }
  return [r, g, b].map((x) => Math.round(clamp(x, 0, 255))) as [number, number, number]
}

export function hsToRgb(h: number, s: number): [number, number, number] {
  const sat = s / 100
  const f = (n: number) => {
    const k = (n + h / 60) % 6
    return 1 - sat * Math.max(0, Math.min(k, 4 - k, 1))
  }
  return [f(5), f(3), f(1)].map((x) => Math.round(x * 255)) as [number, number, number]
}

class MockServer {
  entities = new Map<string, HassEntity>()
  history = new Map<string, { s: string; lu: number }[]>()
  sockets = new Set<MockSocket>()
  plugins: InstalledPlugin[] = initialInstalled()
  /** When the demo's sign-in code runs out; "Get a new code" starts it again. */
  signInUntil = Date.now() + DEMO_SIGN_IN.lasts_ms
  notes: Note[] = [{ ...DEMO_NOTE, created_at: new Date(Date.now() - 12 * 60_000).toISOString() }]
  /** Releases looked up with "Install from GitHub". */
  githubFound: RegistryPlugin[] = []
  /** Demo "Install from GitHub" sign-in (never a real token). */
  githubLogin: string | null = null
  /** When the demo's catalog was last checked (seconds since 1970): at start, and on Check now. */
  updatesChecked = Math.floor(Date.now() / 1000)
  /** Private registries signed in to (never the token). */
  registryLogins: { registry: string; username: string }[] = []
  zwave: Record<string, unknown> = {
    version: '11.27.0',
    supported: true,
    why_not: null,
    download_bytes: 73_878_607,
    enabled: false,
    stick: null,
    state: 'off',
    error: null,
    progress: null,
    retry_in: null,
    online: false,
    pairing: null,
    pairing_left: null,
    prompt: null,
    last: null,
  }
  zigbee: Record<string, unknown> = {
    version: '2.14.3',
    supported: true,
    why_not: null,
    download_bytes: 61_671_639,
    enabled: false,
    stick: null,
    state: 'off',
    error: null,
    progress: null,
    retry_in: null,
    online: false,
    permit_join_end: null,
    devices: null,
  }
  dashboards = new DashboardsMock(() => this.plugins)
  pictureSources = new PictureSourcesMock(this.dashboards)
  automations = new AutomationsMock({
    state: (id) => this.entities.get(id)?.state,
    friendlyName: (id) => (this.entities.get(id)?.attributes.friendly_name as string | undefined) ?? id,
    history: (id) => this.history.get(id) ?? [],
    call: (domain, service, data, target) => void this.callService(domain, service, data, target),
  })
  tokens: TokenRecord[] = initialTokens()
  config = structuredClone(DEMO_CONFIG)
  settings = new SettingsMock(this.config)
  backups = new BackupsMock()
  energy = new EnergyMock(() => [...this.entities.values()])
  accounts = new AccountsMock()
  pluginUi = new PluginUiDemo(() => [...this.entities.values()])
  registries = new RegistriesMock(this)
  scripts = new ScriptsMock({
    engine: this.automations,
    addEntity: (id, state, attrs) => this.addEntity(id, state, attrs as HassAttributes),
    removeEntity: (id) => this.removeEntity(id),
    setState: (id, state, attrs) => this.setState(id, state, attrs as HassAttributes, undefined, true),
    hasEntity: (id) => this.entities.has(id),
  })
  scenes = new ScenesMock({
    addEntity: (id, state, attrs) => this.addEntity(id, state, attrs as HassAttributes),
    removeEntity: (id) => this.removeEntity(id),
    setState: (id, state, attrs) => this.setState(id, state, attrs as HassAttributes, undefined, true),
    entity: (id) => this.entities.get(id),
    call: (domain, service, data, id) => {
      this.callService(domain, service, data, { entity_id: id })
      this.fireEvent('call_service', { domain, service, service_data: { ...data, entity_id: id } })
    },
    fire: (type, data) => this.fireEvent(type, data),
  })
  private timer: ReturnType<typeof setInterval> | null = null
  private lastBrightness = new Map<string, number>()
  private motionOffAt = 0
  private coverTimers = new Map<string, ReturnType<typeof setInterval>>()

  constructor() {
    const t = now()
    for (const seed of DEMO_SEEDS) {
      this.entities.set(seed.entity_id, {
        entity_id: seed.entity_id,
        state: seed.state,
        attributes: { ...seed.attributes },
        last_changed: new Date(Date.now() - Math.random() * 3_600_000 * 5).toISOString(),
        last_updated: t,
        context: { id: rid(), parent_id: null, user_id: null },
      })
    }
    this.seedHistory()
    this.registries.seedList()
    this.scripts.start()
    this.scenes.start()
  }

  private seedHistory() {
    const nowS = Date.now() / 1000
    // On/off devices: a believable day of changes, so the logbook has a story to tell.
    const SCRIPT: Record<string, [number, string][]> = {
      'binary_sensor.hallway_motion': [[23.5, 'on'], [23.4, 'off'], [9.2, 'on'], [9.1, 'off'], [2.1, 'on'], [2.05, 'off'], [0.6, 'on'], [0.55, 'off']],
      'binary_sensor.front_door': [[10.4, 'on'], [10.38, 'off'], [2.2, 'on'], [2.18, 'off']],
      'lock.front_door': [[10.5, 'unlocked'], [10.3, 'locked'], [2.3, 'unlocked'], [2.1, 'locked']],
      'light.kitchen_counter': [[12, 'on'], [9.5, 'off'], [1.4, 'on']],
      'light.living_room_ceiling': [[5.5, 'on']],
      'switch.coffee_machine': [[11.8, 'on'], [11.2, 'off']],
      'cover.garage_door': [[10.2, 'open'], [10.1, 'closed']],
      'binary_sensor.kitchen_window': [[6, 'on'], [4.5, 'off']],
    }
    for (const [id, steps] of Object.entries(SCRIPT)) {
      const e = this.entities.get(id)
      if (!e) continue
      const first = steps[0]![1]
      const before = first === 'on' ? 'off' : first === 'off' ? 'on' : first === 'locked' ? 'unlocked' : first === 'unlocked' ? 'locked' : first === 'open' ? 'closed' : 'open'
      this.history.set(id, [{ s: before, lu: nowS - 24 * 3600 }, ...steps.map(([h, s]) => ({ s, lu: nowS - h * 3600 })), { s: e.state, lu: nowS }])
    }
    for (const e of this.entities.values()) {
      if (!e.entity_id.startsWith('sensor.')) continue
      const base = Number(e.state)
      if (Number.isNaN(base)) continue
      const pts: { s: string; lu: number }[] = []
      const dc = e.attributes.device_class
      for (let i = 144; i >= 1; i--) {
        const ts = nowS - i * 600
        const hour = new Date(ts * 1000).getHours() + new Date(ts * 1000).getMinutes() / 60
        let v: number
        if (dc === 'temperature') {
          const amp = e.entity_id.includes('outdoor') ? 4 : 0.9
          v = base + amp * Math.sin(((hour - 15) / 24) * Math.PI * 2) * 0.9 - amp * 0.2 + (Math.random() - 0.5) * 0.25
          v = round(v, 0.1)
        } else if (dc === 'power') {
          const evening = hour > 17 && hour < 23 ? 380 : 0
          const spike = Math.random() < 0.06 ? 1100 + Math.random() * 600 : 0
          v = e.entity_id.includes('dishwasher') ? (hour > 20 && hour < 22 ? 1800 : 2 + Math.random() * 2) : 280 + evening + spike + Math.random() * 90
          v = Math.round(v)
        } else if (dc === 'carbon_dioxide') {
          v = Math.round(480 + (hour > 9 && hour < 18 ? 250 * Math.sin(((hour - 9) / 9) * Math.PI) : 0) + Math.random() * 40)
        } else if (dc === 'humidity') {
          v = Math.round(base + 5 * Math.sin((hour / 24) * Math.PI * 2) + (Math.random() - 0.5) * 2)
        } else {
          v = base
        }
        pts.push({ s: String(v), lu: ts })
      }
      pts.push({ s: e.state, lu: nowS })
      this.history.set(e.entity_id, pts)
    }
  }

  attach(sock: MockSocket) {
    this.sockets.add(sock)
    if (!this.timer) this.timer = setInterval(() => this.tick(), 2000)
  }

  detach(sock: MockSocket) {
    this.sockets.delete(sock)
    if (this.sockets.size === 0 && this.timer) {
      clearInterval(this.timer)
      this.timer = null
    }
  }

  // ---------- state machine ----------
  setState(entityId: string, state: string, attrs: HassAttributes = {}, ctx?: HassContext, replaceAttrs = false) {
    const prev = this.entities.get(entityId)
    if (!prev) return
    const t = now()
    const next: HassEntity = {
      ...prev,
      state,
      attributes: replaceAttrs ? attrs : { ...prev.attributes, ...attrs },
      last_updated: t,
      last_changed: prev.state !== state ? t : prev.last_changed,
      context: ctx ?? { id: rid(), parent_id: null, user_id: null },
    }
    if (prev.state === state && JSON.stringify(prev.attributes) === JSON.stringify(next.attributes)) return
    this.entities.set(entityId, next)
    const h = this.history.get(entityId)
    if (h && prev.state !== state) {
      h.push({ s: state, lu: Date.parse(t) / 1000 })
      if (h.length > 400) h.shift()
    }
    this.announce(prev, next, t)
  }

  // ---------- the home's units ----------
  /** The unit the visitor picked (Settings › Home › Units). */
  private get homeUnit(): TempUnit {
    return this.config.unit_system.temperature === '°F' ? '°F' : '°C'
  }

  /** States are kept in °C, as the devices write them; this is how they're shown. */
  shown(e: HassEntity, unit: TempUnit = this.homeUnit): HassEntity {
    return inHomeUnits(e, unit)
  }

  /** A history point's state, shown in the home's units like the entity it belongs to. */
  private shownPoint(e: HassEntity | undefined, s: string): string {
    return e && e.entity_id.startsWith('sensor.') && nativeUnit(e) ? this.shown({ ...e, state: s }).state : s
  }

  /** Tell everyone listening that an entity changed. */
  private announce(prevNative: HassEntity, nextNative: HassEntity, t: string, unitBefore: TempUnit = this.homeUnit) {
    const prev = this.shown(prevNative, unitBefore)
    const next = this.shown(nextNative)
    const entityId = next.entity_id
    const diff = diffEntities(prev, next)
    const event = {
      event_type: 'state_changed',
      data: { entity_id: entityId, old_state: prev, new_state: next },
      origin: 'LOCAL',
      time_fired: t,
      context: next.context,
    }
    for (const sock of this.sockets) {
      for (const [id, sub] of sock.subs) {
        if (sub.kind === 'entities' && (!sub.ids || sub.ids.includes(entityId))) sock.push({ id, type: 'event', event: { c: diff } })
        if (sub.kind === 'events' && (!sub.eventType || sub.eventType === 'state_changed')) sock.push({ id, type: 'event', event })
        if (sub.kind === 'todo' && sub.entityId === entityId) sock.push({ id, type: 'event', event: { items: this.registries.todoItems(entityId) ?? null } })
        if (sub.kind === 'logbook' && (sub.until === undefined || Date.parse(t) / 1000 <= sub.until)) {
          const entry = mockLiveEntry(prev, next, sub.ids)
          if (entry) sock.push({ id, type: 'event', event: { events: [entry] } })
        }
      }
    }
  }

  /** The visitor changed the home's units: everything with a temperature is shown again. */
  private unitsChanged(before: TempUnit) {
    if (before === this.homeUnit) return
    for (const e of this.entities.values()) if (nativeUnit(e)) this.announce(e, e, now(), before)
  }

  /** A new entity (a helper, or one enabled again). */
  addEntity(entityId: string, state: string, attributes: HassAttributes) {
    const t = now()
    const e: HassEntity = { entity_id: entityId, state, attributes, last_changed: t, last_updated: t, context: { id: rid(), parent_id: null, user_id: null } }
    this.entities.set(entityId, e)
    const lu = Date.parse(t) / 1000
    const shown = this.shown(e)
    for (const sock of this.sockets)
      for (const [id, sub] of sock.subs) {
        if (sub.kind === 'entities' && (!sub.ids || sub.ids.includes(entityId)))
          sock.push({ id, type: 'event', event: { a: { [entityId]: { s: shown.state, a: shown.attributes, c: e.context.id, lc: lu } } } })
        if (sub.kind === 'events' && (!sub.eventType || sub.eventType === 'state_changed'))
          sock.push({ id, type: 'event', event: { event_type: 'state_changed', data: { entity_id: entityId, old_state: null, new_state: shown }, origin: 'LOCAL', time_fired: t, context: e.context } })
      }
  }

  /** Zones made in Settings › Zones (they carry an `id`), not zone.home. */
  private madeZones(): HassEntity[] {
    return [...this.entities.values()].filter((e) => e.entity_id.startsWith('zone.') && typeof e.attributes.id === 'string')
  }

  /** An entity that's gone (deleted, disabled or renamed). */
  removeEntity(entityId: string) {
    const prev = this.entities.get(entityId)
    if (!prev) return
    this.entities.delete(entityId)
    for (const sock of this.sockets)
      for (const [id, sub] of sock.subs) {
        if (sub.kind === 'entities' && (!sub.ids || sub.ids.includes(entityId))) sock.push({ id, type: 'event', event: { r: [entityId] } })
        if (sub.kind === 'events' && (!sub.eventType || sub.eventType === 'state_changed'))
          sock.push({ id, type: 'event', event: { event_type: 'state_changed', data: { entity_id: entityId, old_state: this.shown(prev), new_state: null }, origin: 'LOCAL', time_fired: now(), context: prev.context } })
      }
  }

  fireEvent(eventType: string, data: Record<string, unknown>) {
    const event = { event_type: eventType, data, origin: 'LOCAL', time_fired: now(), context: { id: rid(), parent_id: null, user_id: null } }
    for (const sock of this.sockets)
      for (const [id, sub] of sock.subs) if (sub.kind === 'events' && (!sub.eventType || sub.eventType === eventType)) sock.push({ id, type: 'event', event })
  }

  private get(id: string): HassEntity {
    const e = this.entities.get(id)
    if (!e) throw new ServiceError('not_found', `Entity ${id} not found.`)
    return e
  }

  private tick() {
    const jitter = (id: string, step: number, lo: number, hi: number, precision = 1) => {
      const e = this.entities.get(id)
      if (!e) return
      const v = clamp(Number(e.state) + (Math.random() - 0.5) * step, lo, hi)
      this.setState(id, v.toFixed(precision))
    }
    // climate converges on target
    const climate = this.entities.get('climate.living_room')
    if (climate) {
      const cur = Number(climate.attributes.current_temperature)
      const target = Number(climate.attributes.temperature)
      const mode = climate.state
      let next = cur
      let action = 'idle'
      if (mode === 'heat' || mode === 'auto') {
        if (cur < target - 0.1) {
          next = cur + 0.05
          action = 'heating'
        } else next = cur - 0.01
      }
      if (mode === 'cool' || mode === 'auto') {
        if (cur > target + 0.1) {
          next = cur - 0.05
          action = 'cooling'
        }
      }
      if (mode === 'off') {
        next = cur - 0.01
        action = 'off'
      }
      next = round(next, 0.01)
      this.setState('climate.living_room', mode, { current_temperature: Number(next.toFixed(2)), hvac_action: action })
      this.setState('sensor.living_room_temperature', next.toFixed(1))
    }
    jitter('sensor.bedroom_temperature', 0.08, 17, 23)
    jitter('sensor.office_temperature', 0.08, 18, 25)
    jitter('sensor.outdoor_temperature', 0.1, -20, 35)
    jitter('sensor.living_room_humidity', 0.6, 30, 70, 0)
    jitter('sensor.office_co2', 18, 420, 1400, 0)
    const outdoor = this.entities.get('sensor.outdoor_temperature')
    if (outdoor) this.setState('weather.home', 'partlycloudy', { temperature: Number(outdoor.state) })

    // power draw follows what's on
    let watts = 210
    for (const e of this.entities.values()) {
      if (e.entity_id.startsWith('light.') && e.state === 'on') watts += 4 + (Number(e.attributes.brightness ?? 0) / 255) * 9
      if (e.entity_id === 'switch.coffee_machine' && e.state === 'on') watts += 1180
      if (e.entity_id === 'switch.office_monitor' && e.state === 'on') watts += 38
      if (e.entity_id === 'media_player.living_room_speaker' && e.state === 'playing') watts += 14
      if (e.entity_id === 'climate.living_room' && e.attributes.hvac_action === 'heating') watts += 240
    }
    this.setState('sensor.home_power', String(Math.round(watts + Math.random() * 25)))

    // motion
    const motion = this.entities.get('binary_sensor.hallway_motion')
    if (motion) {
      if (motion.state === 'off' && Math.random() < 0.07) {
        this.setState(motion.entity_id, 'on')
        this.motionOffAt = Date.now() + 8000 + Math.random() * 10000
      } else if (motion.state === 'on' && Date.now() > this.motionOffAt) this.setState(motion.entity_id, 'off')
    }

    // media track rollover
    const mp = this.entities.get('media_player.living_room_speaker')
    if (mp && mp.state === 'playing') {
      const pos = Number(mp.attributes.media_position) + (Date.now() - Date.parse(String(mp.attributes.media_position_updated_at))) / 1000
      if (pos >= Number(mp.attributes.media_duration)) this.changeTrack(1)
    }

    // plugin stats
    for (const p of this.plugins) {
      if (p.status === 'running') {
        p.resources = {
          ...p.resources,
          cpu_pct: Number(clamp(p.resources.cpu_pct + (Math.random() - 0.5) * 0.3, 0.02, 4).toFixed(2)),
          mem_bytes: Math.round(clamp(p.resources.mem_bytes + (Math.random() - 0.5) * 120_000, 1_000_000, p.resources.mem_limit_bytes * 0.9)),
        }
      }
      for (const sock of this.sockets)
        for (const [id, sub] of sock.subs)
          if (sub.kind === 'plugins') sock.push({ id, type: 'event', event: { plugin_id: p.plugin_id, status: p.status, needs_setup: !!p.needs_setup, resources: p.resources } })
    }
    this.pushAttention()
  }

  /** A plugin's setup step: demo Plex waits for its sign-in code, the others are connected. */
  setupStatus(p: InstalledPlugin): SetupStatus {
    if (p.plugin_id === DEMO_SIGN_IN.plugin_id && p.needs_setup) {
      const left = Math.max(0, Math.round((this.signInUntil - Date.now()) / 1000))
      return { state: 'needs_setup', runtime: 'running', detail: DEMO_SIGN_IN.detail, sign_in: { url: DEMO_SIGN_IN.url, code: DEMO_SIGN_IN.code, expires_in: left } }
    }
    return { state: p.status === 'running' ? 'connected' : 'installed', runtime: p.status }
  }

  /** Enabled plugins waiting for setup, and ones that stopped (runewatt/plugins/attention). */
  private attention() {
    const on = this.plugins.filter((p) => p.status !== 'disabled')
    const setup = on.filter((p) => p.needs_setup).length
    const broken = on.filter((p) => !p.needs_setup && (p.status === 'crashed' || p.status === 'invalid')).length
    const updates = this.plugins.flatMap((p) => {
      const u = mockUpdateFor(p)
      return u?.needs_ok ? [{ id: p.plugin_id, version: u.version }] : []
    })
    return { plugins: { setup, broken, updates } }
  }

  /** What the demo's last catalog check did with each plugin that has a newer release (the Updates panel). */
  private pluginCheck() {
    const plugins = this.plugins.flatMap((p) => {
      const u = mockUpdateFor(p)
      return u ? [{ id: p.id, from: p.version, to: u.version, outcome: 'review', reason: u.reason }] : []
    })
    return { at: this.updatesChecked, plugins }
  }

  private pushAttention() {
    const now = this.attention()
    const text = JSON.stringify(now)
    for (const sock of this.sockets)
      for (const [id, sub] of sock.subs)
        if (sub.kind === 'attention' && sub.last !== text) {
          sub.last = text
          sock.push({ id, type: 'event', event: now })
        }
  }

  private changeTrack(delta: number) {
    const mp = this.get('media_player.living_room_speaker')
    const idx = PLAYLIST.findIndex((t) => t.title === mp.attributes.media_title)
    const next = PLAYLIST[(idx + delta + PLAYLIST.length) % PLAYLIST.length]!
    this.setState(mp.entity_id, mp.state, {
      media_title: next.title,
      media_artist: next.artist,
      media_album_name: next.album,
      entity_picture: next.art,
      media_duration: next.duration,
      media_position: 0,
      media_position_updated_at: now(),
    })
  }

  private animateCover(id: string, target: number) {
    const existing = this.coverTimers.get(id)
    if (existing) clearInterval(existing)
    const e = this.get(id)
    const start = Number(e.attributes.current_position ?? 0)
    if (start === target) return
    const opening = target > start
    this.setState(id, opening ? 'opening' : 'closing')
    const step = e.attributes.device_class === 'garage' ? 10 : 20
    const timer = setInterval(() => {
      const cur = Number(this.get(id).attributes.current_position ?? 0)
      const next = opening ? Math.min(target, cur + step) : Math.max(target, cur - step)
      const done = next === target
      this.setState(id, done ? (next === 0 ? 'closed' : 'open') : opening ? 'opening' : 'closing', { current_position: next })
      if (done) {
        clearInterval(timer)
        this.coverTimers.delete(id)
      }
    }, 600)
    this.coverTimers.set(id, timer)
  }

  private stopCover(id: string) {
    const t = this.coverTimers.get(id)
    if (t) clearInterval(t)
    this.coverTimers.delete(id)
    const pos = Number(this.get(id).attributes.current_position ?? 0)
    this.setState(id, pos === 0 ? 'closed' : 'open')
  }

  private lightOn(id: string, data: Record<string, unknown>, ctx: HassContext) {
    const e = this.get(id)
    const attrs: HassAttributes = {}
    let brightness = Number(e.attributes.brightness ?? this.lastBrightness.get(id) ?? 255)
    if (typeof data.brightness === 'number') brightness = data.brightness
    if (typeof data.brightness_pct === 'number') brightness = Math.round((data.brightness_pct / 100) * 255)
    if (typeof data.brightness_step_pct === 'number') brightness = brightness + Math.round((data.brightness_step_pct / 100) * 255)
    brightness = Math.min(255, brightness)
    if (brightness <= 0) return this.lightOff(id, ctx)
    attrs.brightness = brightness
    const modes = (e.attributes.supported_color_modes as string[] | undefined) ?? []
    if (Array.isArray(data.hs_color) && modes.includes('hs')) {
      const [h, s] = data.hs_color as [number, number]
      Object.assign(attrs, { color_mode: 'hs', hs_color: [h, s], rgb_color: hsToRgb(h, s), color_temp_kelvin: null })
    } else if (typeof data.color_temp_kelvin === 'number' && modes.includes('color_temp')) {
      const k = clamp(data.color_temp_kelvin, 2000, 6500)
      Object.assign(attrs, { color_mode: 'color_temp', color_temp_kelvin: k, rgb_color: kelvinToRgb(k), hs_color: null })
    } else if (!e.attributes.color_mode) {
      if (modes.includes('color_temp')) Object.assign(attrs, { color_mode: 'color_temp', color_temp_kelvin: 2700, rgb_color: kelvinToRgb(2700) })
      else Object.assign(attrs, { color_mode: 'brightness', rgb_color: kelvinToRgb(2700) })
    }
    this.setState(id, 'on', attrs, ctx)
  }

  private lightOff(id: string, ctx: HassContext) {
    const e = this.get(id)
    if (typeof e.attributes.brightness === 'number') this.lastBrightness.set(id, e.attributes.brightness)
    this.setState(id, 'off', { brightness: null, color_mode: null }, ctx)
  }

  /** persistent_notification: the list changed, so tell every app showing it. */
  private notesChanged(type: 'added' | 'updated' | 'removed', notes: Note[]) {
    if (!notes.length) return
    const notifications = Object.fromEntries(notes.map((n) => [n.notification_id, n]))
    for (const sock of this.sockets) for (const [id, sub] of sock.subs) if (sub.kind === 'notes') sock.push({ id, type: 'event', event: { type, notifications } })
  }

  private noteService(service: string, data: Record<string, unknown>) {
    if (service === 'create') {
      if (data.message === undefined || data.message === null || data.message === '') throw new ServiceError('invalid_format', 'message is required')
      const id = String(data.notification_id || rid())
      const was = this.notes.findIndex((n) => n.notification_id === id)
      if (was >= 0) this.notes.splice(was, 1)
      const note: Note = { notification_id: id, title: data.title ? String(data.title) : null, message: String(data.message), created_at: now() }
      this.notes.push(note)
      this.notesChanged(was >= 0 ? 'updated' : 'added', [note])
    } else if (service === 'dismiss') {
      const id = String(data.notification_id ?? '')
      this.notesChanged('removed', this.notes.filter((n) => n.notification_id === id))
      this.notes = this.notes.filter((n) => n.notification_id !== id)
    } else {
      this.notesChanged('removed', this.notes)
      this.notes = []
    }
  }

  callService(domain: string, service: string, data: Record<string, unknown>, target: Record<string, unknown> | undefined): HassContext {
    if (domain === 'persistent_notification' && DEMO_SERVICES[domain]?.[service]) {
      this.noteService(service, data)
      return { id: rid(), parent_id: null, user_id: 'demo-user' }
    }
    if (domain === 'script') {
      this.scripts.call(service, data, [...asArray(target?.entity_id), ...asArray(data.entity_id)])
      return { id: rid(), parent_id: null, user_id: 'demo-user' }
    }
    if (domain === 'scene') {
      this.scenes.call(service, data, [...asArray(target?.entity_id), ...asArray(data.entity_id)])
      return { id: rid(), parent_id: null, user_id: 'demo-user' }
    }
    if (!DEMO_SERVICES[domain]?.[service]) throw new ServiceError('not_found', `Action ${domain}.${service} not found.`)
    const ctx: HassContext = { id: rid(), parent_id: null, user_id: 'demo-user' }
    let ids = [...asArray(target?.entity_id), ...asArray(data.entity_id)]
    const areas = [...asArray(target?.area_id), ...asArray(data.area_id)]
    const floors = [...asArray(target?.floor_id), ...asArray(data.floor_id)]
    const labels = [...asArray(target?.label_id), ...asArray(data.label_id)]
    ids.push(...this.registries.indirect(areas, floors, labels).filter((id) => this.entities.has(id)))
    ids = [...new Set(ids)]
    const { entity_id: _e, area_id: _a, floor_id: _f, label_id: _l, ...rest } = data
    void _e
    void _a
    void _f
    void _l

    if (domain === 'homeassistant') {
      for (const id of ids) {
        const d = id.split('.')[0]!
        const svc = service === 'toggle' ? 'toggle' : service
        if (DEMO_SERVICES[d]?.[svc]) this.callService(d, svc, rest, { entity_id: id })
        else if (d === 'cover') this.callService('cover', service === 'turn_on' ? 'open_cover' : service === 'turn_off' ? 'close_cover' : this.get(id).state === 'closed' ? 'open_cover' : 'close_cover', {}, { entity_id: id })
        else if (d === 'lock') this.callService('lock', this.get(id).state === 'locked' ? 'unlock' : 'lock', {}, { entity_id: id })
      }
      return ctx
    }

    for (const id of ids) {
      if (!id.startsWith(domain + '.')) throw new ServiceError('invalid_format', `${id} is not a ${domain} entity.`)
      const e = this.get(id)
      if (this.registries.callHelper(domain, service, id, rest)) continue
      switch (`${domain}.${service}`) {
        case 'light.turn_on': this.lightOn(id, rest, ctx); break
        case 'light.turn_off': this.lightOff(id, ctx); break
        case 'light.toggle': e.state === 'on' ? this.lightOff(id, ctx) : this.lightOn(id, rest, ctx); break
        case 'switch.turn_on': this.setState(id, 'on', {}, ctx); break
        case 'switch.turn_off': this.setState(id, 'off', {}, ctx); break
        case 'switch.toggle': this.setState(id, e.state === 'on' ? 'off' : 'on', {}, ctx); break
        case 'climate.set_temperature': {
          const asked = Number(rest.temperature)
          if (Number.isNaN(asked)) throw new ServiceError('invalid_format', 'temperature is required.')
          // Asked for in the home's units; the thermostat speaks its own.
          const native = nativeUnit(e)
          const t = native ? toNative(asked, this.homeUnit, native, Number(e.attributes.target_temp_step) || undefined) : asked
          this.setState(id, typeof rest.hvac_mode === 'string' ? rest.hvac_mode : e.state, { temperature: clamp(round(t, 0.5), 7, 30) }, ctx)
          break
        }
        case 'climate.set_hvac_mode': {
          const mode = String(rest.hvac_mode)
          if (!(e.attributes.hvac_modes as string[]).includes(mode)) throw new ServiceError('invalid_format', `Mode ${mode} is not supported.`)
          this.setState(id, mode, { hvac_action: mode === 'off' ? 'off' : 'idle' }, ctx)
          break
        }
        case 'cover.open_cover': this.animateCover(id, 100); break
        case 'cover.close_cover': this.animateCover(id, 0); break
        case 'cover.stop_cover': this.stopCover(id); break
        case 'cover.set_cover_position': this.animateCover(id, clamp(Number(rest.position), 0, 100)); break
        case 'media_player.media_play_pause': {
          const pos = Number(e.attributes.media_position) + (e.state === 'playing' ? (Date.now() - Date.parse(String(e.attributes.media_position_updated_at))) / 1000 : 0)
          this.setState(id, e.state === 'playing' ? 'paused' : 'playing', { media_position: Math.round(pos), media_position_updated_at: now() }, ctx)
          break
        }
        case 'media_player.media_next_track':
        case 'media_player.media_previous_track':
          if (id === 'media_player.living_room_speaker') this.changeTrack(service === 'media_next_track' ? 1 : -1)
          else this.setState(id, e.state, { media_position: 0, media_position_updated_at: now() }, ctx)
          break
        case 'media_player.media_seek': this.setState(id, e.state, { media_position: Math.max(0, Number(rest.seek_position)), media_position_updated_at: now() }, ctx); break
        case 'media_player.media_stop': this.setState(id, 'idle', {}, ctx); break
        case 'media_player.turn_on': this.setState(id, 'on', {}, ctx); break
        case 'media_player.turn_off': this.setState(id, 'off', {}, ctx); break
        case 'media_player.volume_set': this.setState(id, e.state, { volume_level: clamp(Number(rest.volume_level), 0, 1) }, ctx); break
        case 'media_player.volume_up':
        case 'media_player.volume_down': {
          const step = service === 'volume_up' ? 0.05 : -0.05
          this.setState(id, e.state, { volume_level: clamp(Number(e.attributes.volume_level ?? 0) + step, 0, 1) }, ctx)
          break
        }
        case 'media_player.volume_mute': this.setState(id, e.state, { is_volume_muted: !!rest.is_volume_muted }, ctx); break
        case 'media_player.shuffle_set': this.setState(id, e.state, { shuffle: !!rest.shuffle }, ctx); break
        case 'media_player.repeat_set': this.setState(id, e.state, { repeat: String(rest.repeat) }, ctx); break
        case 'media_player.select_source': this.setState(id, e.state, { source: String(rest.source) }, ctx); break
        case 'media_player.select_sound_mode': this.setState(id, e.state, { sound_mode: String(rest.sound_mode) }, ctx); break
        case 'lock.lock':
        case 'lock.unlock': {
          const final = service === 'lock' ? 'locked' : 'unlocked'
          this.setState(id, service === 'lock' ? 'locking' : 'unlocking', {}, ctx)
          setTimeout(() => this.setState(id, final, {}, ctx), 900)
          break
        }
        case 'fan.turn_on':
        case 'fan.set_percentage': {
          const pct = rest.percentage != null ? Number(rest.percentage) : Number(e.attributes.last_percentage ?? 50)
          if (pct <= 0) this.setState(id, 'off', { percentage: 0, last_percentage: e.attributes.percentage || e.attributes.last_percentage }, ctx)
          else this.setState(id, 'on', { percentage: pct, ...(rest.preset_mode ? { preset_mode: String(rest.preset_mode) } : {}) }, ctx)
          break
        }
        case 'fan.turn_off': this.setState(id, 'off', { percentage: 0, last_percentage: e.attributes.percentage || e.attributes.last_percentage }, ctx); break
        case 'fan.toggle':
          if (e.state === 'on') this.setState(id, 'off', { percentage: 0, last_percentage: e.attributes.percentage || e.attributes.last_percentage }, ctx)
          else this.setState(id, 'on', { percentage: Number(e.attributes.last_percentage ?? 50) }, ctx)
          break
        case 'fan.set_direction': this.setState(id, e.state, { direction: rest.direction === 'reverse' ? 'reverse' : 'forward' }, ctx); break
        case 'fan.oscillate': this.setState(id, e.state, { oscillating: !!rest.oscillating }, ctx); break
        case 'fan.set_preset_mode': this.setState(id, 'on', { preset_mode: String(rest.preset_mode) }, ctx); break
        case 'number.set_value': {
          const v = Number(rest.value)
          const min = Number(e.attributes.min ?? 0)
          const max = Number(e.attributes.max ?? 100)
          if (!Number.isFinite(v) || v < min || v > max) throw new ServiceError('invalid_format', `${String(rest.value)} isn't between ${min} and ${max}.`)
          this.setState(id, String(v), {}, ctx)
          break
        }
        case 'button.press': this.setState(id, new Date().toISOString(), {}, ctx); break
        case 'alarm_control_panel.alarm_arm_home':
        case 'alarm_control_panel.alarm_arm_away':
        case 'alarm_control_panel.alarm_arm_night':
        case 'alarm_control_panel.alarm_arm_vacation': {
          const mode = service.replace('alarm_arm_', '')
          this.setState(id, 'arming', {}, ctx)
          setTimeout(() => this.setState(id, `armed_${mode}`, {}, ctx), 1200)
          break
        }
        case 'alarm_control_panel.alarm_disarm':
          // The demo code is 1234.
          if (e.attributes.code_format && rest.code !== '1234') throw new ServiceError('invalid_code', 'Wrong code. (The demo code is 1234.)')
          this.setState(id, 'disarmed', {}, ctx)
          break
        case 'select.select_option': {
          const options = asArray(e.attributes.options)
          if (!options.includes(String(rest.option))) throw new ServiceError('invalid_format', `${String(rest.option)} isn't one of ${options.join(', ')}.`)
          this.setState(id, String(rest.option), {}, ctx)
          break
        }
        default: throw new ServiceError('not_supported', `${domain}.${service} is not supported in demo mode.`)
      }
    }
    return ctx
  }

  /**
   * The demo's stand-in for the conversation agent: "turn on/off" and an entity's name or alias,
   * nothing more. The server's agent knows areas, brightness, temperatures and questions.
   */
  converse(text: string) {
    const said = ` ${text.toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim()} `
    const answer = (speech: string, type = 'error', success: { id: string; name: string }[] = []) => ({
      response: { speech: { plain: { speech, extra_data: null } }, card: {}, language: 'en', response_type: type, data: { targets: [], success, failed: [] } },
      conversation_id: null,
      continue_conversation: false,
    })
    const on = /^ (turn|switch) on /.test(said) || / on $/.test(said)
    const off = /^ (turn|switch) off /.test(said) || / off $/.test(said)
    if (on === off) return answer('In the demo, voice only turns things on and off. Try “turn on the reading lamp”.')
    const words = (s: string) => ` ${s.toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim()} `
    let best: { id: string; name: string; len: number } | null = null
    for (const e of this.entities.values()) {
      const domain = e.entity_id.split('.')[0]!
      if (!['light', 'switch', 'fan', 'input_boolean'].includes(domain)) continue
      const entry = this.registries.entries.get(e.entity_id)
      if (entry?.options?.conversation?.should_expose === false || entry?.hidden_by) continue
      const name = String(e.attributes.friendly_name ?? e.entity_id)
      for (const n of [name, ...(entry?.aliases ?? [])]) {
        const w = words(n)
        if (w.trim() && said.includes(w) && (!best || w.length > best.len)) best = { id: e.entity_id, name, len: w.length }
      }
    }
    if (!best) return answer('Sorry, I couldn’t find that.', 'error')
    this.callService(best.id.split('.')[0]!, on ? 'turn_on' : 'turn_off', { entity_id: best.id }, undefined)
    return answer(`Turned ${on ? 'on' : 'off'} ${best.name}.`, 'action_done', [{ id: best.id, name: best.name }])
  }

  // ---------- protocol ----------
  handle(sock: MockSocket, msg: Cmd) {
    const ok = (result: unknown = null) => sock.push({ id: msg.id, type: 'result', success: true, result })
    const fail = (code: string, message: string, extra?: { translation_key: string; translation_placeholders: Record<string, string | number> }) =>
      sock.push({ id: msg.id, type: 'result', success: false, error: { code, message, ...extra } })
    try {
      if (msg.type.startsWith('runewatt/plugin_ui/')) {
        void this.pluginUi.handle(msg).then(ok, e => fail('not_allowed', String(e)))
        return
      }
      switch (msg.type) {
        case 'ping': return sock.push({ id: msg.id, type: 'pong' })
        case 'supported_features': return ok()
        case 'get_config': return ok(this.config)
        case 'get_services': return ok({ ...DEMO_SERVICES, script: this.scripts.services(), scene: this.scenes.services() })
        case 'get_states': return ok([...this.entities.values()].map((e) => this.shown(e)))
        case 'conversation/process': return ok(this.converse(String(msg.text ?? '')))
        case 'call_service': {
          const ctx = this.callService(String(msg.domain), String(msg.service), (msg.service_data as Record<string, unknown>) ?? {}, msg.target as Record<string, unknown> | undefined)
          return ok({ context: ctx })
        }
        case 'subscribe_entities': {
          const ids = msg.entity_ids as string[] | undefined
          sock.subs.set(msg.id, { kind: 'entities', ids })
          ok()
          const a: Record<string, unknown> = {}
          for (const native of this.entities.values()) {
            if (ids && !ids.includes(native.entity_id)) continue
            const e = this.shown(native)
            const lu = Date.parse(e.last_updated) / 1000
            const lc = Date.parse(e.last_changed) / 1000
            a[e.entity_id] = { s: e.state, a: e.attributes, c: e.context.id, lc, ...(lu !== lc ? { lu } : {}) }
          }
          return sock.push({ id: msg.id, type: 'event', event: { a } })
        }
        case 'todo/item/list':
        case 'todo/item/subscribe': {
          const entityId = String(msg.entity_id)
          const items = this.registries.todoItems(entityId)
          if (!items) return fail('not_found', 'To-do list not found')
          if (msg.type === 'todo/item/list') return ok({ items })
          sock.subs.set(msg.id, { kind: 'todo', entityId })
          ok()
          return sock.push({ id: msg.id, type: 'event', event: { items } })
        }
        case 'weather/subscribe_forecast': {
          // Like Home Assistant's, from the demo entity's forecasts (kept in its attributes here).
          const e = this.entities.get(String(msg.entity_id))
          const kind = String(msg.forecast_type)
          const list = e?.attributes[kind === 'hourly' ? 'forecast_hourly' : 'forecast']
          if (!e || !e.entity_id.startsWith('weather.')) return fail('not_found', 'Weather entity not found')
          if (!Array.isArray(list) || kind === 'twice_daily') return fail('not_supported', `${e.entity_id} has no ${kind} forecast`)
          ok()
          return sock.push({ id: msg.id, type: 'event', event: { type: kind, forecast: list } })
        }
        case 'subscribe_events':
          sock.subs.set(msg.id, { kind: 'events', eventType: msg.event_type as string | undefined })
          return ok()
        case 'unsubscribe_events': {
          const sid = Number(msg.subscription)
          if (!sock.subs.delete(sid)) return fail('not_found', 'Subscription not found.')
          return ok()
        }
        case 'history/history_during_period': {
          const start = Date.parse(String(msg.start_time)) / 1000
          const end = msg.end_time ? Date.parse(String(msg.end_time)) / 1000 : Infinity
          const out: Record<string, { s: string; lu: number; a?: HassAttributes }[]> = {}
          for (const id of asArray(msg.entity_ids)) {
            const all = this.history.get(id) ?? []
            // Like the server: the window starts with the state held when it opens.
            const held = all.findLast((p) => p.lu < start)
            const inside = all.filter((p) => p.lu >= start && p.lu <= end)
            const pts = held && inside[0]?.lu !== start ? [{ ...held, lu: start }, ...inside] : inside
            const e = this.entities.get(id)
            if (pts.length) out[id] = pts.map((p, i) => ({ ...p, s: this.shownPoint(e, p.s), ...(i === 0 ? { a: {} } : {}) }))
          }
          return ok(out)
        }
        case 'logbook/get_events':
        case 'logbook/event_stream': {
          const start = Date.parse(String(msg.start_time)) / 1000
          const until = msg.end_time ? Date.parse(String(msg.end_time)) / 1000 : undefined
          if (!Number.isFinite(start)) return fail('invalid_format', 'start_time is required')
          const ids = msg.entity_ids === undefined ? undefined : asArray(msg.entity_ids)
          const list = mockLogbook(this.history, (id) => this.entities.get(id), start, until ?? Date.now() / 1000, ids).slice(-5000)
          if (msg.type === 'logbook/get_events') return ok(list)
          sock.subs.set(msg.id, { kind: 'logbook', ids, until })
          ok()
          return sock.push({ id: msg.id, type: 'event', event: { events: list, start_time: start, end_time: until ?? Date.now() / 1000 } })
        }
        case 'runewatt/calendars/events': {
          const ids = asArray(msg.entity_ids)
          const start = Date.parse(String(msg.start))
          const end = Date.parse(String(msg.end))
          if (!ids.length || ids.length > 24 || !(start < end) || end - start > 366 * 86_400_000) return fail('invalid_format', 'Pick 1 to 24 calendars and a range of up to 366 days.')
          const out: Record<string, { events: unknown[] }> = {}
          for (const id of ids) {
            const events = this.entities.has(id) ? mockCalendarEvents(id, start, end, Date.now(), this.config.time_zone) : null
            if (!events) return fail('not_found', `Calendar ${id} not found`)
            out[id] = { events }
          }
          return ok(out)
        }
        // ---- Runewatt plugin API (proposed) ----
        case 'runewatt/performance': {
          const last = Math.floor(Date.now() / 2000)
          const after = Number(msg.after ?? 0)
          return ok({ reset: after > last, samples: Array.from({ length: 300 }, (_, i) => {
            const seq = last - 299 + i
            return { seq, at: seq * 2000, process_cpu: 8 + 4 * Math.sin(seq / 9), container_cpu: 16 + 7 * Math.sin(seq / 9), host_cpu: 24,
              process_memory: (180 + 12 * Math.sin(seq / 30)) * 1048576, container_memory: (340 + 22 * Math.sin(seq / 30)) * 1048576,
              container_memory_limit: 1073741824, host_memory: 4294967296, host_memory_total: 8589934592, cpu_capacity: 2 }
          }).filter(s => after > last || s.seq > after) })
        }
        case 'runewatt/logs': return ok({ records: mockServerLog(), kept: 6, bytes: 640, dropped: 0, max_records: 2000, max_bytes: 1048576 })
        case 'runewatt/logs/subscribe': return ok()
        case 'runewatt/health': return ok(mockHealth())
        case 'runewatt/restart': return ok({ restarting: true })
        case 'zone/list': return ok(this.madeZones().map(zoneItem))
        case 'zone/create':
        case 'zone/update': {
          const zones = this.madeZones()
          const own = msg.type === 'zone/update' ? zones.find((e) => e.attributes.id === msg.zone_id) : undefined
          if (msg.type === 'zone/update' && !own) return fail('not_found', 'No such zone')
          const name = String(msg.name ?? own?.attributes.friendly_name ?? '').trim()
          if (!name || name.length > 64) return fail('invalid_format', 'A name is 1 to 64 characters')
          if (['home', 'not_home', 'unknown', 'unavailable'].includes(name.toLowerCase())) return fail('invalid_format', `"${name}" is taken: the home zone is set in Settings › Home`)
          if (zones.some((e) => e !== own && String(e.attributes.friendly_name).toLowerCase() === name.toLowerCase())) return fail('invalid_format', 'Another zone has that name')
          const pick = (k: string, d: unknown) => (msg[k] !== undefined ? msg[k] : own?.attributes[k] ?? d)
          const icon = pick('icon', null)
          const attrs: HassAttributes = {
            latitude: pick('latitude', 0), longitude: pick('longitude', 0), radius: pick('radius', 100), passive: pick('passive', false),
            editable: true, id: own?.attributes.id ?? rid().toLowerCase(), ...(icon ? { icon } : {}), friendly_name: name, persons: own?.attributes.persons ?? [],
          }
          if (own) this.setState(own.entity_id, own.state, attrs, undefined, true)
          else {
            const base = `zone.${name.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '') || 'zone'}`
            let id = base
            for (let n = 2; this.entities.has(id); n++) id = `${base}_${n}`
            this.addEntity(id, '0', attrs)
          }
          return ok(zoneItem({ attributes: attrs }))
        }
        case 'zone/delete': {
          const own = this.madeZones().find((e) => e.attributes.id === msg.zone_id)
          if (!own) return fail('not_found', 'No such zone')
          this.removeEntity(own.entity_id)
          return ok()
        }
        case 'runewatt/plugins/list': return ok(this.plugins.map((p) => ({ ...p, update: mockUpdateFor(p) })))
        case 'runewatt/plugins/search': {
          const q = String(msg.query ?? '').toLowerCase()
          return ok(MOCK_REGISTRY.filter((p) => !q || `${p.id} ${p.name} ${p.summary} ${p.publisher} ${p.category}`.toLowerCase().includes(q)))
        }
        case 'runewatt/plugins/github_account':
          return ok(this.githubLogin ? { signed_in: true, login: this.githubLogin, kind: 'token' } : { signed_in: false })
        case 'runewatt/plugins/github_set_token': {
          const t = String(msg.token ?? '').trim()
          if (!/^\w{20,255}$/.test(t)) return fail('invalid_format', "That doesn't look like a GitHub token. Copy the whole token GitHub showed you.")
          this.githubLogin = 'demo-user'
          return ok({ signed_in: true, login: this.githubLogin, kind: 'token' })
        }
        case 'runewatt/plugins/registry_accounts':
          return ok(this.registryLogins)
        case 'runewatt/plugins/registry_set_credentials': {
          const registry = String(msg.registry ?? '').trim().toLowerCase()
          const username = String(msg.username ?? '').trim()
          if (!registry || !username || !String(msg.token ?? '')) return fail('invalid_format', 'A registry, a username and a token are all needed.')
          this.registryLogins = [...this.registryLogins.filter((r) => r.registry !== registry), { registry, username }].sort((a, b) => a.registry.localeCompare(b.registry))
          return ok(this.registryLogins)
        }
        case 'runewatt/plugins/registry_remove_credentials':
          this.registryLogins = this.registryLogins.filter((r) => r.registry !== String(msg.registry ?? ''))
          return ok(this.registryLogins)
        case 'runewatt/plugins/github_sign_out':
          this.githubLogin = null
          return ok({ signed_in: false })
        case 'runewatt/plugins/from_github': {
          const m = /^(?:https?:\/\/)?(?:www\.)?(?:github\.com\/)?([\w.-]+)\/([\w.-]+)/.exec(String(msg.source ?? '').trim())
          if (!m) return fail('invalid_format', `"${String(msg.source)}" isn't a GitHub repository. Use owner/repo or a link to it.`)
          const p = mockGithubPlugin(m[1]!, m[2]!.replace(/\.git$/, ''))
          this.githubFound = [...this.githubFound.filter((g) => g.ref !== p.ref), p]
          return ok(p)
        }
        case 'runewatt/plugins/github_updates': {
          const out: Record<string, { repo: string; installed: string; latest: string }> = {}
          for (const p of this.plugins) {
            const repo = p.github?.repo
            if (repo && p.version !== MOCK_GITHUB_LATEST) out[p.id] = { repo, installed: `v${p.version}`, latest: `v${MOCK_GITHUB_LATEST}` }
          }
          return ok(out)
        }
        case 'runewatt/plugins/inspect': {
          const p = [...MOCK_REGISTRY, ...MOCK_UPDATES, ...this.githubFound].find((r) => r.ref === msg.ref)
          return p ? ok(p) : fail('not_found', `No package at ${String(msg.ref)}.`)
        }
        case 'runewatt/plugins/install': {
          const p = [...MOCK_REGISTRY, ...MOCK_UPDATES, ...this.githubFound].find((r) => r.ref === msg.ref)
          if (!p) return fail('not_found', `No package at ${String(msg.ref)}.`)
          const before = this.plugins.find((i) => i.id === p.id)
          if (before && before.version === p.version) return fail('already_installed', `${p.name} is already installed.`)
          // An update that asks for more than was approved installs only once the sheet showed what changed.
          if (before && MOCK_UPDATES.includes(p) && !msg.accept_changes && mockUpdateDiff(p, before).summary.length)
            return fail('needs_consent', `${p.name} ${p.version} asks for more than you approved; review what changed first.`)
          // A newer version: the old one makes way.
          if (before) this.plugins = this.plugins.filter((i) => i.id !== p.id)
          const grants = asArray(msg.grants)
          const missing = p.capabilities.filter((c) => !c.optional && !grants.includes(c.capability ?? c.id))
          if (missing.length) return fail('capabilities_required', `${p.name} needs ${missing.map((m) => m.id).join(', ')} to run.`)
          if (p.kind === 'theme') {
            const pack: InstalledPlugin = { ...p, plugin_id: p.id, status: 'active', grants: [], entities: 0, resources: { cpu_pct: 0, mem_bytes: 0, mem_limit_bytes: 0, restarts: 0 } }
            this.plugins = [...this.plugins, pack]
            return ok(pack)
          }
          const inst: InstalledPlugin = { ...p, plugin_id: p.id, status: 'starting', grants, entities: before?.entities ?? 0, resources: { cpu_pct: 0, mem_bytes: 0, mem_limit_bytes: 32 * 1024 * 1024, restarts: 0 } }
          if (before?.config_schema) Object.assign(inst, { config_schema: before.config_schema, config: before.config })
          this.plugins = [...this.plugins, inst]
          this.pushAttention()
          setTimeout(() => {
            inst.status = 'running'
            inst.entities = before?.entities ?? 3
            inst.resources = { ...inst.resources, cpu_pct: 0.3, mem_bytes: 3_400_000 }
          }, 2200)
          return ok(inst)
        }
        case 'runewatt/plugins/uninstall': {
          const before = this.plugins.length
          this.plugins = this.plugins.filter((p) => p.plugin_id !== msg.plugin_id)
          return before === this.plugins.length ? fail('not_found', 'Plugin not installed.') : ok()
        }
        case 'runewatt/plugins/set_enabled': {
          const p = this.plugins.find((x) => x.plugin_id === msg.plugin_id)
          if (!p) return fail('not_found', 'Plugin not installed.')
          if (msg.enabled && p.kind === 'theme') p.status = 'active'
          else if (msg.enabled) {
            p.status = 'starting'
            p.last_error = undefined
            setTimeout(() => {
              if (p.id === 'zigbee') {
                p.status = 'crashed'
                p.resources.restarts++
                p.last_error = 'serial: /dev/ttyUSB0 not found. Plug in the coordinator stick, then restart the plugin.'
              } else p.status = 'running'
            }, 1800)
          } else {
            p.status = 'disabled'
            p.resources = { ...p.resources, cpu_pct: 0, mem_bytes: 0 }
          }
          return ok(p)
        }
        case 'runewatt/plugins/set_grants': {
          const p = this.plugins.find((x) => x.plugin_id === msg.plugin_id)
          if (!p) return fail('not_found', 'Plugin not installed.')
          p.grants = asArray(msg.grants)
          return ok(p)
        }
        case 'runewatt/plugins/plan': {
          const p = [...MOCK_REGISTRY, ...MOCK_UPDATES, ...this.githubFound].find((r) => r.ref === msg.ref)
          if (!p) return fail('not_found', `No package at ${String(msg.ref)}.`)
          const before = this.plugins.find((i) => i.id === p.id)
          if (before && MOCK_UPDATES.includes(p)) {
            const diff = mockUpdateDiff(p, before)
            return ok({ kind: { kind: 'upgrade', from: before.version }, needs_consent: diff.summary.length > 0, diff, consent: p.consent ?? null })
          }
          return ok({ kind: { kind: 'fresh' }, needs_consent: true, diff: null, consent: p.consent ?? null })
        }
        case 'runewatt/plugins/set_config': {
          const p = this.plugins.find((x) => x.plugin_id === msg.plugin_id)
          if (!p) return fail('not_found', 'Plugin not installed.')
          p.config = (msg.config ?? {}) as Record<string, unknown>
          // Every required setting filled: it starts.
          const required = (p.config_schema?.required ?? []) as string[]
          if (p.needs_setup && required.every((k) => p.config?.[k] !== undefined && p.config[k] !== '')) {
            p.needs_setup = false
            p.status = 'running'
            p.last_error = undefined
            this.pushAttention()
          }
          return ok(p)
        }
        case 'runewatt/plugins/setup_status':
        case 'runewatt/plugins/setup_action': {
          const p = this.plugins.find((x) => x.plugin_id === msg.plugin_id)
          if (!p?.setup) return fail('not_found', 'Plugin not installed.')
          if (msg.type === 'runewatt/plugins/setup_action' && msg.service === 'plex.sign_in') this.signInUntil = Date.now() + DEMO_SIGN_IN.lasts_ms
          return ok(this.setupStatus(p))
        }
        case 'runewatt/plugins/worker':
          return ok(mockPluginProcess())
        case 'runewatt/plugins/discovered':
        case 'runewatt/plugins/discover':
          return ok(mockDiscovered(this.plugins.map((p) => p.id)))
        case 'runewatt/plugins/network':
          return ok(mockNetwork())
        // A real scan takes ten seconds or so, and a closer look a few.
        case 'runewatt/plugins/scan_network':
          setTimeout(() => ok(mockNetwork()), 2500)
          return
        case 'runewatt/plugins/inspect_device': {
          const found = mockInspect(String(msg.address))
          if (!found) return fail('not_found', 'The last scan didn’t see that address.')
          setTimeout(() => ok(found), 1500)
          return
        }
        case 'runewatt/plugins/catalog_status':
          return ok({ configured: true, name: 'demo', fresh: true, stale: false, signer: 'Demo catalog key', plugins: MOCK_REGISTRY.length, problem: null })
        case 'runewatt/plugins/subscribe':
          sock.subs.set(msg.id, { kind: 'plugins' })
          return ok()
        case 'runewatt/plugins/attention':
          sock.subs.set(msg.id, { kind: 'attention', last: '' })
          ok()
          return this.pushAttention()
        case 'persistent_notification/subscribe':
          sock.subs.set(msg.id, { kind: 'notes' })
          ok()
          return sock.push({ id: msg.id, type: 'event', event: { type: 'current', notifications: Object.fromEntries(this.notes.map((n) => [n.notification_id, n])) } })
        case 'runewatt/tokens/scopes': return ok(mockScopes())
        case 'runewatt/tokens/list': return ok(this.tokens)
        case 'runewatt/activity/list': return ok(msg.audit ? mockAudit(msg.before as string | undefined) : mockActivity(this.tokens, msg.token_id as string | undefined))
        case 'runewatt/tokens/create': {
          const req = msg as unknown as CreateTokenRequest
          if (!Array.isArray(req.scopes) || req.scopes.length === 0) return fail('invalid_format', 'Pick at least one permission.')
          if (typeof req.name !== 'string' || !req.name.trim()) return fail('invalid_format', 'Give the token a name.')
          const res = mockCreate(req)
          this.tokens = [res.record, ...this.tokens]
          return ok(res)
        }
        case 'runewatt/tokens/revoke': {
          // Not `id`: that field is the WebSocket message id on every command.
          const tokenId = String(msg.token_id ?? '')
          if (!this.tokens.some((t) => t.id === tokenId)) return fail('not_found', 'No token with that id.')
          const gone = new Set([tokenId, ...descendants(this.tokens, tokenId).map((t) => t.id)])
          this.tokens = this.tokens.filter((t) => !gone.has(t.id))
          return ok({})
        }
        case 'runewatt/settings/apply': return ok(this.settings.apply())
        case 'runewatt/plugins/logs': return ok([])
        case 'runewatt/settings/get': return ok(this.settings.view())
        case 'runewatt/updates/check':
          this.updatesChecked = Math.floor(Date.now() / 1000)
          return ok({ ...this.settings.updates(this.config.runewatt_version ?? '0.0.0', this.updatesChecked), plugins: this.pluginCheck() })
        // The demo always runs the newest release, so there's nothing to install.
        case 'runewatt/updates/install': return fail('unknown_error', `Runewatt ${this.config.runewatt_version ?? '0.0.0'} is the newest release`)
        case 'runewatt/updates/status': return ok({ ...this.settings.updates(this.config.runewatt_version ?? '0.0.0', this.updatesChecked), plugins: this.pluginCheck() })
        case 'runewatt/settings/update': {
          const changes = msg.changes
          if (!changes || typeof changes !== 'object' || Array.isArray(changes)) return fail('invalid_format', 'changes must be an object')
          const before = this.homeUnit
          const view = this.settings.update(changes as Record<string, unknown>)
          this.unitsChanged(before)
          return ok(view)
        }
        case 'runewatt/ha_bridge/status':
        case 'runewatt/ha_bridge/reconnect':
          return ok(this.settings.bridgeStatus())
        // The demo house has a Zigbee stick and a Z-Wave stick plugged in.
        case 'runewatt/radios/zigbee/start':
          this.zigbee = { ...this.zigbee, enabled: true, state: 'running', online: true, devices: 0, stick: String(msg.path ?? STICK) }
          return ok(this.zigbee)
        case 'runewatt/radios/zigbee/stop':
          this.zigbee = { ...this.zigbee, enabled: false, state: 'off', online: false, devices: null, permit_join_end: null }
          return ok(this.zigbee)
        case 'runewatt/radios/zigbee/permit_join':
          if (!this.zigbee.online) return fail('unknown_error', "Zigbee isn't running")
          this.zigbee = { ...this.zigbee, permit_join_end: Number(msg.seconds) > 0 ? Date.now() + Number(msg.seconds) * 1000 : null }
          return ok(this.zigbee)
        case 'runewatt/radios/zigbee/log':
          return ok({ lines: this.zigbee.enabled ? ['info: z2m: Starting Zigbee2MQTT version 2.14.3', 'info: z2m: Zigbee2MQTT started!'] : [] })
        // Adding a device in the demo: it asks for S2, then its PIN.
        case 'runewatt/radios/zwave/start':
          this.zwave = { ...this.zwave, enabled: true, state: 'running', online: true, stick: String(msg.path ?? ZWAVE_STICK) }
          return ok(this.zwave)
        case 'runewatt/radios/zwave/stop':
          this.zwave = { ...this.zwave, enabled: false, state: 'off', online: false, pairing: null, pairing_left: null, prompt: null, last: null }
          return ok(this.zwave)
        case 'runewatt/radios/zwave/add':
          if (!this.zwave.online) return fail('unknown_error', "Z-Wave isn't running")
          this.zwave = { ...this.zwave, pairing: 'adding', pairing_left: 60, last: null, prompt: { kind: 'grant', classes: [0, 1, 2], client_side_auth: false } }
          return ok(this.zwave)
        case 'runewatt/radios/zwave/remove':
          if (!this.zwave.online) return fail('unknown_error', "Z-Wave isn't running")
          this.zwave = { ...this.zwave, pairing: 'removing', pairing_left: 60, last: null, prompt: null }
          return ok(this.zwave)
        case 'runewatt/radios/zwave/stop_pairing':
          this.zwave = { ...this.zwave, pairing: null, pairing_left: null, prompt: null }
          return ok(this.zwave)
        case 'runewatt/radios/zwave/grant':
          if ((this.zwave.prompt as { kind?: string } | null)?.kind !== 'grant') return fail('unknown_error', 'No device is waiting for that')
          this.zwave = { ...this.zwave, prompt: { kind: 'pin', dsk: '-23456-34567-45678-56789-01234-12345-23456' } }
          return ok(this.zwave)
        case 'runewatt/radios/zwave/pin':
          if (!/^\d{5}$/.test(String(msg.pin ?? ''))) return fail('unknown_error', "The PIN is the first 5 digits of the device's key, on its label or QR code")
          this.zwave = { ...this.zwave, pairing: null, pairing_left: null, prompt: null, last: 'Added device 2. It shows up once Z-Wave JS has finished asking it what it is.' }
          return ok(this.zwave)
        case 'runewatt/radios/zwave/add_qr': {
          if (!this.zwave.online) return fail('unknown_error', "Z-Wave isn't running")
          const code = String(msg.code ?? '').replace(/\s+/g, '')
          if (!/^90\d{50,}$/.test(code)) return fail('unknown_error', "That isn't a Z-Wave QR code. Its text is all digits and starts with 90.")
          const listed = code.startsWith('9001')
          this.zwave = {
            ...this.zwave,
            pairing: null,
            pairing_left: null,
            prompt: null,
            last: listed
              ? 'On the SmartStart list. Power the device on, or reset it, and it joins by itself, usually within a few minutes.'
              : 'Added device 3. It shows up once Z-Wave JS has finished asking it what it is.',
          }
          return ok({ ...this.zwave, added: listed ? 'listed' : 'now' })
        }
        case 'runewatt/radios/zigbee/ui':
          return fail('unknown_error', "Zigbee2MQTT's own page opens on your own Runewatt, not in the demo")
        case 'runewatt/radios/zwave/ui':
          return fail('unknown_error', "Z-Wave JS UI's own page opens on your own Runewatt, not in the demo")
        case 'runewatt/radios/zwave/log':
          return ok({ lines: this.zwave.enabled ? ['INFO APP: Listening on port 8091', 'INFO Z-WAVE: Driver is ready'] : [] })
        case 'runewatt/radios/list':
          return ok({
            place: 'container',
            sees_serial: true,
            zigbee: this.zigbee,
            zwave: this.zwave,
            radios: [
              { path: STICK, tty: '/host/dev/ttyUSB0', kind: 'zigbee', name: 'ITead Sonoff Zigbee 3.0 USB Dongle Plus', adapter: 'zstack', usable: true, gid: 20 },
              { path: ZWAVE_STICK, tty: '/host/dev/ttyACM0', kind: 'zwave', name: 'Zooz 800 Z-Wave Stick', adapter: null, usable: true, gid: 20 },
            ],
          })
        default:
          if (msg.type.startsWith('runewatt/automations/')) {
            this.automations
              .handle(msg as unknown as Record<string, unknown>)
              .then((r) => ok(r))
              .catch((e: { code?: string; message?: string }) => fail(e.code ?? 'unknown_error', e.message ?? String(e)))
            return
          }
          if (msg.type.startsWith('runewatt/scripts/')) {
            this.scripts
              .handle(msg as unknown as Record<string, unknown>)
              .then((r) => ok(r))
              .catch((e: { code?: string; message?: string }) => fail(e.code ?? 'unknown_error', e.message ?? String(e)))
            return
          }
          if (msg.type.startsWith('runewatt/scenes/')) {
            this.scenes
              .handle(msg as unknown as Record<string, unknown>)
              .then((r) => ok(r))
              .catch((e: { code?: string; message?: string }) => fail(e.code ?? 'unknown_error', e.message ?? String(e)))
            return
          }
          if (msg.type.startsWith('runewatt/pictures/sources/')) {
            try {
              return ok(this.pictureSources.handle(msg as unknown as Record<string, unknown>))
            } catch (e) {
              const err = e as { code?: string; message?: string }
              return fail(err.code ?? 'unknown_error', err.message ?? String(e))
            }
          }
          if (msg.type.startsWith('runewatt/dashboards/')) {
            this.dashboards
              .handle(msg as unknown as Record<string, unknown>)
              .then((r) => ok(r))
              .catch((e: { code?: string; message?: string }) => fail(e.code ?? 'unknown_error', e.message ?? String(e)))
            return
          }
          if (msg.type.startsWith('energy/') || msg.type.startsWith('runewatt/energy/') || msg.type.startsWith('recorder/')) {
            try {
              return ok(this.energy.handle(msg as unknown as Record<string, unknown>))
            } catch (e) {
              const err = e as { code?: string; message?: string }
              return fail(err.code ?? 'unknown_error', err.message ?? String(e))
            }
          }
          if (msg.type.startsWith('runewatt/backups/')) {
            try {
              return ok(this.backups.handle(msg as unknown as Record<string, unknown>))
            } catch (e) {
              const err = e as { code?: string; message?: string }
              return fail(err.code ?? 'unknown_error', err.message ?? String(e))
            }
          }
          if (msg.type.startsWith('runewatt/areas/')) {
            this.registries
              .areaPhoto(msg as unknown as Record<string, unknown>)
              .then((r) => ok(r))
              .catch((e: { code?: string; message?: string }) => fail(e.code ?? 'unknown_error', e.message ?? String(e)))
            return
          }
          {
            const r = this.registries.handle(msg as unknown as Record<string, unknown>)
            if (r !== undefined) return ok(r)
          }
          {
            const r = this.accounts.handle(msg as unknown as Record<string, unknown>)
            if (r !== undefined) return ok(r)
          }
          return fail('unknown_command', `Unknown command: ${msg.type}`)
      }
    } catch (e) {
      if (e instanceof SettingsError && e.translation)
        return fail(e.code, e.message, { translation_key: e.translation.key, translation_placeholders: e.translation.placeholders ?? {} })
      if (e instanceof ServiceError || e instanceof SettingsError || e instanceof RegistryError || e instanceof ScriptsError || e instanceof ScenesError || e instanceof AccountsError)
        return fail(e.code, e.message)
      return fail('unknown_error', e instanceof Error ? e.message : String(e))
    }
  }
}

let server: MockServer | null = null
const getServer = () => (server ??= new MockServer())

export class MockSocket implements SocketLike {
  readyState = 0
  onopen: SocketLike['onopen'] = null
  onmessage: SocketLike['onmessage'] = null
  onclose: SocketLike['onclose'] = null
  onerror: SocketLike['onerror'] = null
  subs = new Map<number, Sub>()
  private authed = false
  private server = getServer()

  constructor(_url: string) {
    setTimeout(() => {
      this.readyState = 1
      this.server.attach(this)
      this.onopen?.({})
      this.push({ type: 'auth_required', ha_version: DEMO_CONFIG.version })
    }, 60)
  }

  push(msg: unknown) {
    if (this.readyState !== 1) return
    this.onmessage?.({ data: JSON.stringify(msg) })
  }

  send(data: string | Uint8Array) {
    if (this.readyState !== 1) throw new Error('socket not open')
    // The demo house has no speech-to-text, so it never opens an audio stream.
    if (typeof data !== 'string') return
    const msg = JSON.parse(data) as Cmd & { access_token?: string }
    const latency = 25 + Math.random() * 90
    setTimeout(() => {
      if (!this.authed) {
        if (msg.type === 'auth') {
          if (!msg.access_token || msg.access_token === 'bad') this.push({ type: 'auth_invalid', message: 'Invalid access token' })
          else {
            this.authed = true
            this.push({ type: 'auth_ok', ha_version: DEMO_CONFIG.version })
          }
        }
        return
      }
      this.server.handle(this, msg)
    }, latency)
  }

  close() {
    if (this.readyState === 3) return
    this.readyState = 3
    this.server.detach(this)
    setTimeout(() => this.onclose?.({ code: 1000, reason: '' }), 0)
  }
}

export const mockSocketFactory = (url: string) => new MockSocket(url)

/** The demo house runs its plugins in separate plugin processes, locked down and capped. */
function mockPluginProcess() {
  const lockdown = {
    no_new_privs: true,
    not_dumpable: true,
    landlock_abi: 6,
    landlock_fs: true,
    landlock_net: true,
    landlock_scoped: true,
    landlock_error: null,
    seccomp: true,
    seccomp_log_only: false,
  }
  return {
    enabled: true,
    supported: true,
    workers: [{
      tier: 'trusted',
      running: true,
      plugins: 7,
      pid: 4242,
      uptime_secs: 3 * 3600 + 25 * 60,
      restarts: 0,
      last_exit: null,
      rss_bytes: 96 << 20,
      lockdown,
      memory_cap_bytes: 1 << 30,
      memory_used_bytes: 118 << 20,
      memory_cap_error: null,
      oom_kills: 0,
    }, {
      tier: 'community',
      running: true,
      plugins: 1,
      pid: 4251,
      uptime_secs: 3 * 3600 + 24 * 60,
      restarts: 0,
      last_exit: null,
      rss_bytes: 31 << 20,
      lockdown,
      memory_cap_bytes: 1 << 30,
      memory_used_bytes: 38 << 20,
      memory_cap_error: null,
      oom_kills: 0,
    }],
  }
}

/** A few lines of the server's own log, for Settings › Logs in the demo. */
function mockServerLog() {
  const now = Date.now()
  const lines: [number, 'info' | 'warning' | 'error', string, string][] = [
    [3600, 'info', 'runewatt_server', 'Runewatt 0.9.6 listening on 0.0.0.0:8123'],
    [3590, 'info', 'runewatt_server::plugins', 'started 12 plugins'],
    [2400, 'warning', 'runewatt_server::plugins::bridge', 'runewatt.hue: bridge did not answer, trying again in 30 s'],
    [1800, 'info', 'runewatt_server::backups', 'backup written: runewatt-2026-12-14.tar'],
    [600, 'error', 'runewatt_server::notify', 'push to Kitchen tablet failed: token=[redacted] was refused'],
    [60, 'info', 'runewatt_server::auth', 'signed in user=demo'],
  ]
  return lines.map(([ago, level, target, message], i) => ({ seq: i + 1, at: now - ago * 1000, level, target, message }))
}

/** Settings › Health in the demo: a healthy server with one plugin to set up. */
function mockHealth() {
  const now = Date.now()
  return {
    version: '0.9.6', started_at: new Date(now - 3 * 86_400_000).toISOString(), uptime_secs: 3 * 86_400 + 4 * 3600, now: new Date(now).toISOString(),
    time_zone: 'America/New_York', clock_synced: true,
    databases: [{ name: 'history.db', bytes: 182 * 1048576 }, { name: 'statistics.db', bytes: 24 * 1048576 }, { name: 'activity.db', bytes: 3 * 1048576 }],
    disk: { mount: '/config', available: 41 * 1024 ** 3, total: 64 * 1024 ** 3 },
    backups: { count: 7, last_good: { name: 'runewatt-20261214-030000.rwbackup', created: new Date(now - 9 * 3600_000).toISOString(), size: 38 * 1048576 }, last_run: null },
    plugins: { enabled: true, installed: 12, problems: [{ id: 'runewatt.hue', name: 'Philips Hue', status: 'crashed', needs_setup: true, last_error: null }] },
    not_answering: { count: 1, after_minutes: 10, devices: [{ device_id: null, name: 'Garden thermometer', entities: 1, since: new Date(now - 26 * 3600_000).toISOString(), entity_id: 'sensor.garden_temperature' }] },
    updates: { running: '0.9.6', newest: '0.9.6', newer: false, downloaded: null, download_failed: null, mode: 'download', problem: null },
    mqtt: { enabled: true, listening: '0.0.0.0:1883', clients: 3 },
    lan_agent: { configured: false },
    counts: { entities: 214, automations: 18, automations_on: 16 },
    recent_problems: mockServerLog().filter((r) => r.level !== 'info'),
  }
}

/** A zone as `zone/list` answers, from its entity's attributes. */
function zoneItem(e: { attributes: HassAttributes }) {
  const a = e.attributes
  return { id: a.id, name: a.friendly_name, icon: a.icon ?? null, latitude: a.latitude, longitude: a.longitude, radius: a.radius, passive: a.passive === true }
}
