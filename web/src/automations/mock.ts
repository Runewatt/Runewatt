// Demo-mode implementation of `runewatt/automations/*` (the in-browser mock server). It follows the
// real server's rules where the editor can see them: a version with problems is kept as the
// pending version and the live one keeps running, an agent's proposal stays off until approved,
// earlier versions are kept, and dry runs and replays never touch the house. The checks and the
// engine are much simpler than the real ones.

import type {
  AutomationDetail,
  AutomationDoc,
  AutomationSummary,
  Block,
  Editor,
  Missing,
  Problem,
  ReplayResult,
  RunSearch,
  SaveResult,
  Step,
  Trace,
  TraceSummary,
  ValidateResult,
  Version,
} from './types'
import { blocks, describeTrigger, DEVICE_ACTION_TYPES, DEVICE_CONDITION_TYPES, DEVICE_TRIGGER_TYPES, VALID_ID } from './model'

export class AutomationsError extends Error {
  constructor(
    public code: string,
    message: string,
  ) {
    super(message)
  }
}

export interface AutomationsHost {
  /** The current state of an entity, or undefined when there is none. */
  state(entityId: string): string | undefined
  friendlyName(entityId: string): string
  /** Recorded states, oldest first (`lu` in seconds). */
  history(entityId: string): { s: string; lu: number }[]
  call(domain: string, service: string, data: Record<string, unknown>, target: Record<string, unknown>): void
}

interface Stored {
  id: string
  live: AutomationDoc | null
  pending: { config: AutomationDoc; edited: Editor; problems: Problem[] } | null
  enabled: boolean
  proposed: boolean
  created: Editor
  edited: Editor
  versions: Version[]
  traces: Trace[]
  last: string | null
}

const iso = (msAgo: number) => new Date(Date.now() - msAgo).toISOString()
const MIN = 60_000
const HOUR = 60 * MIN
const DAY = 24 * HOUR
// Edits come from the demo's signed-in account (mockAccounts.ts), named like a real user would be.
const you = (msAgo = 0): Editor => ({ user_id: 'u1', user_name: 'Sam Rivera', token_id: 'session', token_name: 'This browser', via: 'websocket', at: iso(msAgo) })
const agent = (msAgo: number): Editor => ({
  user_id: 'u1',
  user_name: 'Sam Rivera',
  token_id: 'tok_01JDKXB2C5V8B1N4M7Q0W3E6R9',
  token_name: 'Assistant on my laptop',
  via: 'mcp',
  at: iso(msAgo),
})
const clone = <T,>(v: T): T => structuredClone(v)
const ids = (v: unknown): string[] => (Array.isArray(v) ? v.map(String) : typeof v === 'string' && v ? [v] : [])
const hasTemplate = (v: unknown) => typeof v === 'string' && v.includes('{{')

const TRIGGERS = new Set(['state', 'numeric_state', 'time', 'time_pattern', 'sun', 'event', 'tag', 'conversation', 'persistent_notification', 'template', 'webhook', 'mode', 'zone', 'calendar', 'device', 'homeassistant'])
const CONDITIONS = new Set(['state', 'numeric_state', 'time', 'sun', 'template', 'and', 'or', 'not', 'trigger', 'mode', 'zone', 'device'])
const ACTIONS = new Set(['action', 'set_mode', 'delay', 'wait_template', 'wait_for_trigger', 'event', 'variables', 'condition', 'choose', 'if', 'repeat', 'parallel', 'sequence', 'stop', 'scene', 'set_conversation_response'])
/** Runs kept per automation (the real server keeps them on disk, by age and size). */
const MAX_RUNS = 1000

const OPEN_DOMAINS = new Set(['cover', 'valve'])
/** A device trigger or condition type → the state it stands for (undefined: any change). */
function deviceState(type: string, domain: string): string | undefined {
  const open = OPEN_DOMAINS.has(domain)
  const m: Record<string, string> = {
    turned_on: open ? 'open' : 'on', turned_off: open ? 'closed' : 'off', opened: 'open', closed: 'closed', locked: 'locked', unlocked: 'unlocked',
    is_on: open ? 'open' : 'on', is_off: open ? 'closed' : 'off', is_open: 'open', is_closed: 'closed', is_locked: 'locked', is_unlocked: 'unlocked',
  }
  return m[type]
}
/** A device action type → the service it calls on the entity. */
function deviceService(type: string, domain: string): [string, string] | undefined {
  if (type === 'open' || type === 'close') return domain === 'cover' || domain === 'valve' ? [domain, `${type}_${domain}`] : undefined
  if (type === 'lock' || type === 'unlock') return domain === 'lock' ? ['lock', type] : undefined
  if (['turn_on', 'turn_off', 'toggle'].includes(type)) return [domain === 'lock' ? 'homeassistant' : domain, type]
  return undefined
}

function triggerKind(b: Block): string {
  return String(b.trigger ?? b.platform ?? '')
}
function conditionKind(b: Block): string {
  return String(b.condition ?? '')
}
function actionKind(b: Block): string {
  for (const k of ACTIONS) if (k in b) return k
  return 'device_id' in b ? 'device' : ''
}

function samples(): Stored[] {
  const porch: AutomationDoc = {
    alias: 'Porch light at sunset',
    description: 'Turns the porch light on when the sun goes down, and off at midnight.',
    mode: 'single',
    triggers: [
      { trigger: 'sun', event: 'sunset', offset: -900, id: 'dusk' },
      { trigger: 'time', at: '00:00:00', id: 'midnight' },
    ],
    actions: [
      {
        choose: [{ conditions: [{ condition: 'trigger', id: 'dusk' }], sequence: [{ action: 'light.turn_on', target: { entity_id: 'light.porch' }, data: { brightness_pct: 70 } }] }],
        default: [{ action: 'light.turn_off', target: { entity_id: 'light.porch' } }],
      },
    ],
  }
  const hallway: AutomationDoc = {
    alias: 'Hallway light on motion',
    description: 'Lights the hallway when someone walks by after dark, off two minutes after the motion stops.',
    mode: 'restart',
    triggers: [{ trigger: 'state', entity_id: 'binary_sensor.hallway_motion', to: 'on' }],
    conditions: [{ condition: 'sun', after: 'sunset', before: 'sunrise' }],
    actions: [
      { action: 'light.turn_on', target: { entity_id: 'light.hallway' }, data: { brightness_pct: 40 } },
      { wait_for_trigger: [{ trigger: 'state', entity_id: 'binary_sensor.hallway_motion', to: 'off', for: 120 }] },
      { action: 'light.turn_off', target: { entity_id: 'light.hallway' } },
    ],
  }
  const coffee: AutomationDoc = {
    alias: 'Coffee machine off after an hour',
    mode: 'single',
    triggers: [{ trigger: 'state', entity_id: 'switch.coffee_machine', to: 'on', for: 3600 }],
    actions: [{ action: 'switch.turn_off', target: { entity_id: 'switch.coffee_machine' } }],
  }
  const night: AutomationDoc = {
    alias: 'Good night',
    description: 'At night mode: lock the front door, close the blinds and turn off downstairs.',
    mode: 'single',
    triggers: [{ trigger: 'mode', to: 'night' }],
    actions: [
      { action: 'lock.lock', target: { entity_id: 'lock.front_door' } },
      { action: 'cover.close_cover', target: { entity_id: 'cover.bedroom_blinds' } },
      { action: 'light.turn_off', target: { entity_id: ['light.living_room_ceiling', 'light.living_room_lamp', 'light.kitchen_counter', 'light.kitchen_pendants'] } },
    ],
  }
  const nightOld: AutomationDoc = { ...clone(night), actions: night.actions!.slice(0, 2) }
  const windowWarn: AutomationDoc = {
    alias: 'Heating off while the kitchen window is open',
    description: 'Proposed by your assistant: turns the thermostat off if the kitchen window stays open for 5 minutes, and back to heat when it closes.',
    mode: 'restart',
    triggers: [
      { trigger: 'state', entity_id: 'binary_sensor.kitchen_window', to: 'on', for: 300, id: 'opened' },
      { trigger: 'state', entity_id: 'binary_sensor.kitchen_window', to: 'off', id: 'closed' },
    ],
    actions: [
      {
        if: [{ condition: 'trigger', id: 'opened' }],
        then: [{ action: 'climate.set_hvac_mode', target: { entity_id: 'climate.living_room' }, data: { hvac_mode: 'off' } }],
        else: [{ action: 'climate.set_hvac_mode', target: { entity_id: 'climate.living_room' }, data: { hvac_mode: 'heat' } }],
      },
    ],
  }
  const welcome: AutomationDoc = {
    alias: 'Welcome home',
    description: 'When Alex gets home after dark: hallway light on, and the movie-night scene if it’s the weekend.',
    mode: 'single',
    triggers: [{ trigger: 'zone', entity_id: 'person.alex', zone: 'zone.home', event: 'enter' }],
    conditions: [{ condition: 'sun', after: 'sunset', before: 'sunrise' }],
    actions: [
      {
        parallel: [
          { action: 'light.turn_on', target: { entity_id: 'light.hallway' } },
          { if: [{ condition: 'time', weekday: ['fri', 'sat'] }], then: [{ scene: 'scene.movie_night' }] },
        ],
      },
    ],
  }
  const garden: AutomationDoc = {
    alias: 'Garden lights at dusk',
    description: 'The old garden lights were removed, so this one needs attention.',
    mode: 'single',
    triggers: [{ trigger: 'sun', event: 'sunset' }],
    actions: [{ action: 'light.turn_on', target: { entity_id: 'light.garden_path' } }],
  }
  const base = (id: string, live: AutomationDoc, edited: Editor, extra: Partial<Stored> = {}): Stored => ({
    id,
    live,
    pending: null,
    enabled: true,
    proposed: false,
    created: edited,
    edited,
    versions: [],
    traces: [],
    last: null,
    ...extra,
  })
  return [
    base('porch_light_at_sunset', porch, you(9 * DAY), { last: iso(7 * HOUR) }),
    base('hallway_light_on_motion', hallway, you(20 * DAY), { last: iso(38 * MIN) }),
    base('coffee_machine_off', coffee, you(3 * DAY), { last: iso(11 * HOUR) }),
    base('good_night', night, you(2 * DAY), { versions: [{ config: { ...nightOld, id: 'good_night' }, edited: you(6 * DAY) }], last: iso(15 * HOUR) }),
    base('welcome_home', welcome, you(5 * DAY), { last: iso(26 * HOUR) }),
    base('garden_lights_at_dusk', garden, you(40 * DAY), { last: iso(30 * HOUR) }),
    base('heating_off_window_open', windowWarn, agent(25 * MIN), { enabled: false, proposed: true }),
  ]
}

export class AutomationsMock {
  private items: Stored[] = samples()
  /** Deleted ones, kept for Recently deleted (the server keeps them 30 days). */
  private trash = new Map<string, { s: Stored; deleted: Editor }>()

  constructor(private host: AutomationsHost) {}

  async handle(msg: Record<string, unknown>): Promise<unknown> {
    const type = String(msg.type).replace('runewatt/automations/', '')
    const id = String(msg.automation_id ?? '')
    switch (type) {
      case 'list':
        return this.items.map((s) => this.summary(s))
      case 'get':
        return this.detail(this.find(id))
      case 'validate':
        return this.validate(this.doc(msg.automation))
      case 'save':
        return this.save(this.doc(msg.automation), msg.pending === true, typeof msg.enabled === 'boolean' ? msg.enabled : undefined)
      case 'delete': {
        const s = this.find(id)
        this.items = this.items.filter((x) => x !== s)
        this.trash.set(id, { s, deleted: you() })
        return { id, deleted: true, restorable: true }
      }
      case 'trash':
        return [...this.trash.values()]
          .sort((a, b) => b.deleted.at.localeCompare(a.deleted.at))
          .map(({ s, deleted }) => ({ id: s.id, name: s.live?.alias ?? s.pending?.config.alias ?? s.id, deleted, expires: new Date(Date.parse(deleted.at) + 30 * DAY).toISOString(), enabled: s.enabled, versions: s.versions.length }))
      case 'restore': {
        const t = this.trash.get(id)
        if (!t) throw new AutomationsError('not_found', `Nothing called ${id} was deleted in the last 30 days.`)
        if (this.items.some((x) => x.id === id)) throw new AutomationsError('conflict', `There's already an automation called ${id}.`)
        this.trash.delete(id)
        this.items.push(t.s)
        return { id, restored: true, enabled: t.s.enabled && !!t.s.live }
      }
      case 'purge':
        if (!this.trash.delete(id)) throw new AutomationsError('not_found', `Nothing called ${id} was deleted in the last 30 days.`)
        return { id, purged: true }
      case 'discard_pending': {
        const s = this.find(id)
        if (!s.pending) throw new AutomationsError('not_found', 'There is no pending version.')
        s.pending = null
        if (!s.live) {
          this.items = this.items.filter((x) => x !== s)
          return { deleted: true }
        }
        return { deleted: false }
      }
      case 'enable': {
        const s = this.find(id)
        if (!s.live) throw new AutomationsError('invalid_format', 'It has no working version yet: fix its problems and save it first.')
        s.enabled = msg.enabled === true
        if (s.enabled) s.proposed = false
        return { enabled: s.enabled }
      }
      case 'trigger': {
        const s = this.find(id)
        if (!s.live) throw new AutomationsError('invalid_format', 'It has no working version yet.')
        const t = this.run(s.id, s.live, { kind: 'manual', description: 'Started by hand' }, false, true)
        s.traces = [t, ...s.traces].slice(0, MAX_RUNS)
        s.last = t.started
        return { run_id: t.run_id }
      }
      case 'traces': {
        // Newest first; `before` (a run id) pages back.
        const all = this.find(id).traces
        const from = msg.before ? all.findIndex((t) => t.run_id === msg.before) + 1 : 0
        const limit = Math.min(Math.max(Number(msg.limit) || 50, 1), 500)
        return (from > 0 || !msg.before ? all.slice(from, from + limit) : []).map((t): TraceSummary => ({ ...t, finished: t.finished ?? null, message: t.message ?? null, steps: t.steps.length }))
      }
      case 'trace': {
        const t = this.find(id).traces.find((x) => x.run_id === msg.run_id)
        if (!t) throw new AutomationsError('not_found', 'That run is no longer kept.')
        return t
      }
      case 'versions':
        return clone(this.find(id).versions)
      case 'dry_run':
        return this.dryRun(this.doc(msg.automation), (msg.trigger as Record<string, unknown>) ?? {})
      case 'replay':
        return this.replay(this.doc(msg.automation), String(msg.start ?? ''), String(msg.end ?? ''))
      case 'search_runs':
        return this.searchRuns(msg)
      default:
        throw new AutomationsError('unknown_command', `Unknown command: ${String(msg.type)}`)
    }
  }

  /** A script's problems: its sequence checked as an automation's actions, at `/sequence/...`. */
  scriptProblems(doc: AutomationDoc): Problem[] {
    const { sequence, ...rest } = doc
    return this.problems({ ...rest, triggers: [], conditions: [], actions: blocks({ actions: sequence as Block[] }, 'actions') }).map((p) => ({
      ...p,
      path: p.path.replace(/^\/actions/, '/sequence'),
      message: p.message === 'Add at least one thing for it to do.' ? 'Add at least one step.' : p.message,
    }))
  }

  /** What a script needs, as for an automation. */
  scriptScopes(doc: AutomationDoc): string[] {
    return this.scopes(doc)
  }

  /** Runs a script's sequence now (delays and waits aren't waited for in the demo). */
  runScript(id: string, doc: AutomationDoc, description: string): Trace {
    return this.run(id, { ...doc, triggers: [], conditions: [], actions: blocks({ actions: doc.sequence as Block[] }, 'actions') }, { kind: 'manual', description }, false, true)
  }

  /** Runs across automations by time, outcome and entity, like the server's (simpler matching). */
  private searchRuns(msg: Record<string, unknown>): RunSearch {
    const end = msg.end ? new Date(String(msg.end)) : new Date()
    const start = msg.start ? new Date(String(msg.start)) : new Date(end.getTime() - DAY)
    if (Number.isNaN(start.getTime()) || Number.isNaN(end.getTime())) throw new AutomationsError('invalid_format', 'start and end must be RFC 3339 date-times')
    if (start >= end) throw new AutomationsError('invalid_format', 'start must be before end')
    if (end.getTime() - start.getTime() > 31 * DAY) throw new AutomationsError('invalid_format', 'a search covers at most 31 days')
    const limit = Math.min(Math.max(Number(msg.limit) || 100, 1), 500)
    const entity = msg.entity_id ? String(msg.entity_id) : null
    const quoted = entity ? JSON.stringify(entity) : null
    const runs: RunSearch['runs'] = []
    const involved: { s: Stored; uses: boolean; ran: number }[] = []
    for (const s of this.items) {
      if (!s.live) continue
      const uses = quoted !== null && JSON.stringify(s.live).includes(quoted)
      let ran = 0
      for (const t of s.traces) {
        const at = new Date(t.started)
        if (at < start || at >= end || (msg.outcome && t.outcome !== msg.outcome)) continue
        if (quoted !== null && !uses && !JSON.stringify(t).includes(quoted)) continue
        ran++
        runs.push({ ...t, finished: t.finished ?? null, message: t.message ?? null, steps: t.steps.length, automation_id: s.id, alias: s.live.alias ?? '' })
      }
      if (uses || ran) involved.push({ s, uses, ran })
    }
    runs.sort((a, b) => b.started.localeCompare(a.started))
    const out: RunSearch = { start: start.toISOString(), end: end.toISOString(), runs: runs.slice(0, limit), truncated: runs.length > limit }
    if (entity) {
      out.entity_id = entity
      out.automations = involved.map(({ s, uses, ran }) => {
        const triggers = (s.live?.triggers ?? []) as Record<string, unknown>[]
        const watched = triggers.filter((t) => t.trigger === 'state' || t.trigger === 'numeric_state').flatMap((t) => ids(t.entity_id))
        const trigger_changes: Record<string, number> = {}
        for (const w of watched) {
          trigger_changes[w] = this.host.history(w).filter((h) => h.lu * 1000 >= start.getTime() && h.lu * 1000 < end.getTime()).length
        }
        return { id: s.id, alias: s.live?.alias ?? '', enabled: s.enabled, uses, runs: ran, triggers, trigger_changes }
      })
    }
    return out
  }

  // ------------------------------------------------------------------ views

  private find(id: string): Stored {
    const s = this.items.find((x) => x.id === id)
    if (!s) throw new AutomationsError('not_found', `No automation called ${id}.`)
    return s
  }

  private doc(v: unknown): AutomationDoc {
    if (!v || typeof v !== 'object' || Array.isArray(v)) throw new AutomationsError('invalid_format', 'automation must be an object')
    return clone(v as AutomationDoc)
  }

  private summary(s: Stored): AutomationSummary {
    const c = s.live ?? s.pending?.config ?? {}
    return {
      id: s.id,
      alias: String(c.alias ?? s.id),
      description: String(c.description ?? ''),
      enabled: s.enabled && !!s.live,
      proposed: s.proposed,
      live: !!s.live,
      pending: !!s.pending,
      mode: String(c.mode ?? 'single'),
      running: 0,
      last_triggered: s.last,
      edited: s.pending?.edited ?? s.edited,
      missing: s.live ? this.missing(s.live) : null,
    }
  }

  /** Entities and actions the live version names that the demo house doesn't have. */
  private missing(doc: AutomationDoc): Missing | null {
    const entities = new Set<string>()
    const walk = (v: unknown, key = '') => {
      if (Array.isArray(v)) return v.forEach((x) => walk(x, key))
      if (v && typeof v === 'object') return Object.entries(v as Record<string, unknown>).forEach(([k, x]) => walk(x, k))
      if (typeof v === 'string' && (key === 'entity_id' || key === 'scene' || key === 'zone') && !hasTemplate(v) && this.host.state(v) === undefined) entities.add(v)
    }
    walk(doc)
    return entities.size ? { entities: [...entities].sort() } : null
  }

  private detail(s: Stored): AutomationDetail {
    const sum = this.summary(s)
    return {
      id: s.id,
      config: s.live ? { ...clone(s.live), id: s.id } : null,
      live: !!s.live,
      pending: s.pending ? { config: { ...clone(s.pending.config), id: s.id }, edited: s.pending.edited, visible: true, problems: s.pending.problems } : null,
      enabled: sum.enabled,
      proposed: s.proposed,
      scopes: s.live ? this.scopes(s.live) : [],
      created: s.created,
      edited: s.edited,
      versions: s.versions.length,
      status: s.live ? { id: s.id, alias: sum.alias, enabled: sum.enabled, mode: sum.mode, running: 0, queued: 0, waiting: 0, last_triggered: s.last } : null,
      missing: sum.missing,
    }
  }

  // ------------------------------------------------------------------ checking

  private problems(doc: AutomationDoc): Problem[] {
    const out: Problem[] = []
    const err = (path: string, message: string) => out.push({ path, message, severity: 'error' })
    const entity = (path: string, v: unknown) => {
      for (const e of ids(v)) if (!hasTemplate(e) && this.host.state(e) === undefined) err(path, `There's no entity called ${e}.`)
    }
    const device = (p: string, b: Block, types: readonly string[]) => {
      if (!b.device_id) err(`${p}/device_id`, 'Pick the device.')
      const e = String(b.entity_id ?? '')
      if (!e.includes('.')) return err(`${p}/entity_id`, 'Pick which of the device’s entities.')
      if (!types.includes(String(b.type))) err(`${p}/type`, `type is one of ${types.join(', ')}.`)
    }
    if (doc.id !== undefined && !VALID_ID.test(String(doc.id))) err('/id', 'The id is lowercase letters, digits and _ (up to 64 characters).')
    if (!String(doc.alias ?? '').trim()) err('/alias', 'Give it a name.')
    if (doc.mode && !['single', 'restart', 'queued', 'parallel'].includes(String(doc.mode))) err('/mode', 'mode is single, restart, queued or parallel.')
    blocks(doc, 'triggers').forEach((t, i) => {
      const p = `/triggers/${i}`
      const k = triggerKind(t)
      if (!TRIGGERS.has(k)) return err(`${p}/trigger`, k ? `Unknown trigger “${k}”.` : 'Pick what kind of trigger this is.')
      if ((k === 'state' || k === 'numeric_state') && !ids(t.entity_id).length) err(`${p}/entity_id`, 'Pick at least one entity.')
      entity(`${p}/entity_id`, t.entity_id)
      if (k === 'numeric_state' && t.above === undefined && t.below === undefined) err(p, 'Say above or below what value.')
      if (k === 'time' && !t.at) err(`${p}/at`, 'Say what time.')
      if (k === 'template' && !hasTemplate(t.value_template)) err(`${p}/value_template`, 'Write a template, like {{ states("sensor.x") | float > 20 }}.')
      if (k === 'webhook' && !t.webhook_id) err(`${p}/webhook_id`, 'A webhook needs an id.')
      if (k === 'zone') {
        if (!ids(t.entity_id).length) err(`${p}/entity_id`, 'Pick who.')
        if (!String(t.zone ?? '').startsWith('zone.')) err(`${p}/zone`, 'Pick a zone, like zone.home.')
        else entity(`${p}/zone`, t.zone)
        if (t.event !== undefined && t.event !== 'enter' && t.event !== 'leave') err(`${p}/event`, 'event is enter or leave.')
      }
      if (k === 'calendar') {
        if (!String(t.entity_id ?? '').startsWith('calendar.')) err(`${p}/entity_id`, 'Pick a calendar, like calendar.family.')
        if (t.event !== 'start' && t.event !== 'end') err(`${p}/event`, 'event is start or end.')
      }
      if (k === 'device') {
        if (t.domain === 'mqtt' || t.subtype !== undefined) {
          for (const key of ['device_id', 'domain', 'type', 'subtype']) {
            if (typeof t[key] !== 'string' || !String(t[key]).trim()) err(`${p}/${key}`, `Choose ${key.replaceAll('_', ' ')}.`)
          }
          if (t.for !== undefined) err(`${p}/for`, 'Button actions do not support a duration.')
        } else device(p, t, DEVICE_TRIGGER_TYPES)
      }
    })
    const conds = (list: Block[], prefix: string) =>
      list.forEach((c, i) => {
        const p = `${prefix}/${i}`
        const k = conditionKind(c)
        if (!CONDITIONS.has(k)) return err(`${p}/condition`, k ? `Unknown condition “${k}”.` : 'Pick what kind of condition this is.')
        if ((k === 'state' || k === 'numeric_state') && !ids(c.entity_id).length) err(`${p}/entity_id`, 'Pick at least one entity.')
        entity(`${p}/entity_id`, c.entity_id)
        if (k === 'state' && c.state === undefined) err(`${p}/state`, 'Say which state.')
        if (k === 'zone') {
          if (!ids(c.entity_id).length) err(`${p}/entity_id`, 'Pick who.')
          if (!ids(c.zone).length || ids(c.zone).some((z) => !z.startsWith('zone.'))) err(`${p}/zone`, 'Pick a zone, like zone.home.')
          else entity(`${p}/zone`, c.zone)
        }
        if (k === 'device') device(p, c, DEVICE_CONDITION_TYPES)
        if (['and', 'or', 'not'].includes(k)) conds(Array.isArray(c.conditions) ? (c.conditions as Block[]) : [], `${p}/conditions`)
      })
    conds(blocks(doc, 'conditions'), '/conditions')
    const acts = (list: Block[], prefix: string) =>
      list.forEach((a, i) => {
        const p = `${prefix}/${i}`
        const k = actionKind(a)
        if (!k) return err(p, 'Pick what this step does.')
        if (k === 'scene') {
          if (!String(a.scene ?? '').startsWith('scene.')) err(`${p}/scene`, 'Pick a scene, like scene.movie_night.')
          else entity(`${p}/scene`, a.scene)
        }
        if (k === 'device') {
          device(p, a, DEVICE_ACTION_TYPES)
          const e = String(a.entity_id ?? '')
          if (e.includes('.') && DEVICE_ACTION_TYPES.includes(String(a.type) as never) && !deviceService(String(a.type), e.split('.')[0]!)) err(`${p}/type`, `${a.type} doesn't work on ${e}.`)
        }
        if (k === 'action') {
          const [d, svc] = String(a.action).split('.')
          if (!d || !svc) err(`${p}/action`, 'An action is domain.service, like light.turn_on.')
          const target = (a.target as Record<string, unknown> | undefined)?.entity_id
          entity(`${p}/target/entity_id`, target)
          for (const e of ids(target)) if (d && d !== 'homeassistant' && !hasTemplate(e) && !e.startsWith(`${d}.`)) err(`${p}/target/entity_id`, `${e} isn't a ${d} entity.`)
        }
        if (k === 'choose') {
          ;(Array.isArray(a.choose) ? (a.choose as Block[]) : []).forEach((o, j) => {
            conds(Array.isArray(o.conditions) ? (o.conditions as Block[]) : [], `${p}/choose/${j}/conditions`)
            acts(Array.isArray(o.sequence) ? (o.sequence as Block[]) : [], `${p}/choose/${j}/sequence`)
          })
          if (Array.isArray(a.default)) acts(a.default as Block[], `${p}/default`)
        }
        if (k === 'if') {
          conds(Array.isArray(a.if) ? (a.if as Block[]) : [], `${p}/if`)
          if (Array.isArray(a.then)) acts(a.then as Block[], `${p}/then`)
          if (Array.isArray(a.else)) acts(a.else as Block[], `${p}/else`)
        }
        if ((k === 'sequence' || k === 'parallel') && Array.isArray(a[k])) acts(a[k] as Block[], `${p}/${k}`)
      })
    if (!blocks(doc, 'actions').length) err('/actions', 'Add at least one thing for it to do.')
    acts(blocks(doc, 'actions'), '/actions')
    return out
  }

  /** The least it needs, from what it reads and does. */
  private scopes(doc: AutomationDoc): string[] {
    const out = new Set<string>()
    const walk = (v: unknown, key = '') => {
      if (Array.isArray(v)) return v.forEach((x) => walk(x, key))
      if (v && typeof v === 'object') return Object.entries(v as Record<string, unknown>).forEach(([k, x]) => walk(x, k))
      if (typeof v !== 'string') return
      if (key === 'entity_id' && !hasTemplate(v)) out.add(`states:read:${v}`)
      if (key === 'action' && v.includes('.')) out.add(`services:call:${v.split('.')[0]}`)
      if (key === 'trigger' && v === 'mode') out.add('states:read:select.home_mode')
      if (key === 'set_mode') out.add('services:call:select')
      if (key === 'scene') out.add('services:call:scene')
      if (key === 'zone' && !hasTemplate(v)) out.add(`states:read:${v}`)
      if (key === 'event_type' || (key === 'trigger' && v === 'event')) out.add('events:subscribe')
    }
    walk(doc)
    return [...out].sort()
  }

  private validate(doc: AutomationDoc): ValidateResult {
    const problems = this.problems(doc)
    const valid = !problems.some((p) => p.severity === 'error')
    return { valid, problems, scopes: valid ? this.scopes(doc) : [], missing_scopes: [] }
  }

  private save(doc: AutomationDoc, keepPending: boolean, enabled?: boolean): SaveResult {
    const id = String(doc.id ?? '')
    if (!VALID_ID.test(id)) throw new AutomationsError('invalid_format', 'The id is lowercase letters, digits and _ (up to 64 characters).')
    const { id: _id, ...config } = doc
    void _id
    const problems = this.problems(doc)
    const ok = !problems.some((p) => p.severity === 'error')
    let s = this.items.find((x) => x.id === id)
    if (!s) {
      s = { id, live: null, pending: null, enabled: enabled ?? true, proposed: false, created: you(), edited: you(), versions: [], traces: [], last: null }
      this.items.push(s)
      // A new one under a deleted one's id replaces it for good.
      this.trash.delete(id)
    } else if (enabled !== undefined) s.enabled = enabled
    const live = ok && !keepPending
    if (live) {
      if (s.live && JSON.stringify(s.live) !== JSON.stringify(config)) s.versions = [{ config: { ...s.live, id }, edited: s.edited }, ...s.versions].slice(0, 20)
      s.live = config
      s.pending = null
      s.edited = you()
    } else {
      s.pending = { config, edited: you(), problems }
    }
    const message = live
      ? 'Saved. It’s live.'
      : !ok
        ? s.live
          ? 'Saved as the pending version. The live version keeps running until the problems are fixed.'
          : 'Saved, but not live: it won’t run until the problems are fixed.'
        : 'Saved as the pending version.'
    return { id, saved: true, live, pending: !!s.pending, message, enabled: s.enabled && !!s.live, proposed: s.proposed, scopes: s.live ? this.scopes(s.live) : [], problems }
  }

  // ------------------------------------------------------------------ running (simplified)

  private condition(c: Block, path: string, trigger: Record<string, unknown>, at: Date, steps: Step[], states: (e: string) => string | undefined): boolean {
    const k = conditionKind(c)
    let result = true
    let detail: Record<string, unknown> = { condition: k }
    if (k === 'state') {
      const want = ids(c.state)
      result = ids(c.entity_id).every((e) => want.includes(states(e) ?? ''))
      detail = { condition: `${ids(c.entity_id).join(', ')} is ${want.join(' or ')}` }
    } else if (k === 'numeric_state') {
      result = ids(c.entity_id).every((e) => {
        const v = Number(states(e))
        return !Number.isNaN(v) && (c.above === undefined || v > Number(c.above)) && (c.below === undefined || v < Number(c.below))
      })
    } else if (k === 'trigger') {
      result = ids(c.id).includes(String(trigger.id ?? ''))
    } else if (k === 'sun') {
      const h = at.getHours()
      result = h >= 17 || h < 7
      detail = { condition: 'sun', note: 'demo: dark from 17:00 to 07:00' }
    } else if (k === 'mode') {
      result = ids(c.mode ?? c.state).includes(states('select.home_mode') ?? '')
    } else if (k === 'zone') {
      // Demo: by state name only (the real server also uses coordinates).
      const zones = ids(c.zone)
      result = ids(c.entity_id).every((e) => zones.some((z) => (states(e) ?? '').toLowerCase() === (z === 'zone.home' ? 'home' : z.replace(/^zone\./, ''))))
    } else if (k === 'device') {
      const e = String(c.entity_id ?? '')
      result = states(e) === deviceState(String(c.type), e.split('.')[0] ?? '')
      detail = { condition: `${e} ${String(c.type).replace(/_/g, ' ')}` }
    } else if (k === 'and' || k === 'or' || k === 'not') {
      const inner = (Array.isArray(c.conditions) ? (c.conditions as Block[]) : []).map((x, i) => this.condition(x, `${path}/conditions/${i}`, trigger, at, [], states))
      result = k === 'and' ? inner.every(Boolean) : k === 'or' ? inner.some(Boolean) : !inner.some(Boolean)
    }
    steps.push({ path, time: at.toISOString(), kind: 'condition', result, detail })
    return result
  }

  private actions(list: Block[], prefix: string, trigger: Record<string, unknown>, at: Date, dry: boolean, steps: Step[], states: (e: string) => string | undefined) {
    list.forEach((a, i) => {
      const p = `${prefix}/${i}`
      const k = actionKind(a)
      const time = at.toISOString()
      if (k === 'action') {
        const [d, svc] = String(a.action).split('.')
        const target = (a.target as Record<string, unknown> | undefined) ?? {}
        const step: Step = { path: p, time, kind: 'call', detail: { action: a.action, resolved: ids(target.entity_id), data: a.data ?? {}, ...(dry ? { dry_run: 'not called' } : {}) } }
        if (!dry) {
          try {
            this.host.call(d!, svc!, (a.data as Record<string, unknown>) ?? {}, target)
          } catch (e) {
            step.error = e instanceof Error ? e.message : String(e)
          }
        }
        steps.push(step)
      } else if (k === 'set_mode' || k === 'scene' || k === 'device') {
        const e = String(a.entity_id ?? '')
        const dev = deviceService(String(a.type), e.split('.')[0] ?? '') ?? ['homeassistant', 'turn_on']
        const [d, svc, data, target] =
          k === 'set_mode'
            ? ['select', 'select_option', { option: a.set_mode }, { entity_id: 'select.home_mode' }]
            : k === 'scene'
              ? ['scene', 'turn_on', {}, { entity_id: a.scene }]
              : [dev[0], dev[1], {}, { entity_id: e }]
        const step: Step = { path: p, time, kind: 'call', detail: { action: `${d}.${svc}`, resolved: ids(target.entity_id), data, ...(dry ? { dry_run: 'not called' } : {}) } }
        if (!dry) {
          try {
            this.host.call(d, svc, data, target)
          } catch (e) {
            step.error = e instanceof Error ? e.message : String(e)
          }
        }
        steps.push(step)
      } else if (k === 'delay') {
        steps.push({ path: p, time, kind: 'delay', detail: { seconds: a.delay, dry_run: 'not waited (demo)' } })
      } else if (k === 'wait_for_trigger' || k === 'wait_template') {
        steps.push({ path: p, time, kind: 'wait', detail: { dry_run: 'not waited (demo)' } })
      } else if (k === 'choose') {
        const options = Array.isArray(a.choose) ? (a.choose as Block[]) : []
        const chose = options.findIndex((o, j) => (Array.isArray(o.conditions) ? (o.conditions as Block[]) : []).every((c, n) => this.condition(c, `${p}/choose/${j}/conditions/${n}`, trigger, at, [], states)))
        steps.push({ path: p, time, kind: 'choose', detail: { chose: chose >= 0 ? chose : 'default' } })
        if (chose >= 0) this.actions((options[chose]!.sequence as Block[]) ?? [], `${p}/choose/${chose}/sequence`, trigger, at, dry, steps, states)
        else if (Array.isArray(a.default)) this.actions(a.default as Block[], `${p}/default`, trigger, at, dry, steps, states)
      } else if (k === 'if') {
        const result = (Array.isArray(a.if) ? (a.if as Block[]) : []).every((c, n) => this.condition(c, `${p}/if/${n}`, trigger, at, [], states))
        steps.push({ path: p, time, kind: 'if', result, detail: { result } })
        const branch = result ? a.then : a.else
        if (Array.isArray(branch)) this.actions(branch as Block[], `${p}/${result ? 'then' : 'else'}`, trigger, at, dry, steps, states)
      } else if (k === 'parallel') {
        // Demo: the branches run one after another (the real server runs them at once).
        const branches = (a.parallel as Block[]) ?? []
        steps.push({ path: p, time, kind: 'parallel', detail: { branches: branches.length } })
        this.actions(branches, `${p}/parallel`, trigger, at, dry, steps, states)
      } else if (k === 'sequence') {
        this.actions((a[k] as Block[]) ?? [], `${p}/${k}`, trigger, at, dry, steps, states)
      } else {
        steps.push({ path: p, time, kind: k || 'skipped', detail: dry ? { dry_run: 'not run' } : {} })
      }
    })
  }

  private run(
    id: string,
    doc: AutomationDoc,
    trigger: Record<string, unknown> & { description: string; kind: string },
    dry: boolean,
    skipConditions: boolean,
    at = new Date(),
    states: (e: string) => string | undefined = (e) => this.host.state(e),
  ): Trace {
    const conditions: Step[] = []
    let passed = true
    if (!skipConditions) blocks(doc, 'conditions').forEach((c, i) => (passed = this.condition(c, `/conditions/${i}`, trigger, at, conditions, states) && passed))
    const steps: Step[] = []
    if (passed) this.actions(blocks(doc, 'actions'), '/actions', trigger, at, dry, steps, states)
    const failed = steps.find((s) => s.error)
    return {
      run_id: `${dry ? 'dry' : 'run'}-${at.getTime().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
      automation_id: id,
      started: at.toISOString(),
      finished: at.toISOString(),
      outcome: !passed ? 'condition_failed' : failed ? 'error' : 'finished',
      dry_run: dry,
      trigger,
      context_id: Math.random().toString(36).slice(2),
      conditions,
      steps,
      truncated: false,
      message: !passed ? 'A condition was false, so nothing was done.' : failed?.error,
    }
  }

  private dryRun(doc: AutomationDoc, t: Record<string, unknown>) {
    const problems = this.problems(doc)
    if (problems.some((p) => p.severity === 'error')) throw new AutomationsError('invalid_format', `Fix its problems first: ${problems[0]!.message}`)
    const list = blocks(doc, 'triggers')
    const idx = typeof t.index === 'number' ? t.index : -1
    const b = list[idx]
    const trigger = b
      ? { kind: triggerKind(b), idx, id: b.id as string | undefined, description: describeTrigger(b, (e) => this.host.friendlyName(e)), entity_id: (t.entity_id as string) ?? ids(b.entity_id)[0], to: (t.to as string) ?? (b.to as string | undefined) }
      : { kind: 'manual', description: 'Started by hand' }
    return { trace: this.run(String(doc.id ?? 'draft'), doc, trigger, true, t.skip_conditions === true), problems, scopes: this.scopes(doc) }
  }

  /** Walks the demo house's recorded history for state triggers (other kinds are noted). */
  private replay(doc: AutomationDoc, start: string, end: string): ReplayResult {
    const s = Date.parse(start)
    const e = Date.parse(end)
    if (Number.isNaN(s) || Number.isNaN(e) || s >= e) throw new AutomationsError('invalid_format', 'start must be before end.')
    if (e - s > 7 * DAY + MIN) throw new AutomationsError('invalid_format', 'Replay at most 7 days at a time.')
    const problems = this.problems(doc)
    if (problems.some((p) => p.severity === 'error')) throw new AutomationsError('invalid_format', `Fix its problems first: ${problems[0]!.message}`)
    const notes: string[] = []
    const entities = new Set<string>()
    const fires: { at: number; trigger: Record<string, unknown> & { description: string; kind: string } }[] = []
    let changes = 0
    blocks(doc, 'triggers').forEach((t, idx) => {
      const k = triggerKind(t)
      if (k !== 'state') {
        notes.push(`Trigger ${idx + 1} (${k}) isn't replayed in the demo; the real server replays time, sun, template and numeric triggers too.`)
        return
      }
      for (const eid of ids(t.entity_id)) {
        entities.add(eid)
        const pts = this.host.history(eid)
        pts.forEach((p, i) => {
          const at = p.lu * 1000
          if (at < s || at > e || i === 0) return
          changes++
          const from = pts[i - 1]!.s
          if (from === p.s) return
          if (t.to !== undefined && !ids(t.to).includes(p.s)) return
          if (t.from !== undefined && !ids(t.from).includes(from)) return
          const forMs = typeof t.for === 'number' ? t.for * 1000 : 0
          const next = pts[i + 1]
          if (forMs && next && next.lu * 1000 - at < forMs) return
          fires.push({ at: at + forMs, trigger: { kind: 'state', idx, id: t.id as string | undefined, entity_id: eid, from, to: p.s, description: describeTrigger(t, (x) => this.host.friendlyName(x)) } })
        })
      }
    })
    fires.sort((a, b) => a.at - b.at)
    notes.push("The demo doesn't simulate what its runs would have switched; the real server plays those changes into the replay.")
    const stateAt = (at: number) => (eid: string) => {
      const pts = this.host.history(eid)
      if (!pts.length) return this.host.state(eid)
      let v: string | undefined = pts[0]!.s
      for (const p of pts) if (p.lu * 1000 <= at) v = p.s
      return v
    }
    const runs = fires.slice(0, 200).map((f) => this.run(String(doc.id ?? 'draft'), doc, f.trigger, true, false, new Date(f.at), stateAt(f.at)))
    return {
      report: { start, end, fired: fires.length, would_run: runs.filter((r) => r.outcome !== 'condition_failed').length, runs, truncated: fires.length > 200, changes, simulated: 0, notes },
      entities: [...entities],
      problems,
      scopes: this.scopes(doc),
    }
  }
}
