// Demo-mode implementation of `runewatt/scripts/*` and the `script.*` services (the in-browser
// mock server). Scripts are checked and run by the automations mock's engine, so a run finishes
// at once: delays and waits aren't waited for.

import type { AutomationDoc, Editor, Trace, TraceSummary } from '@/automations/types'
import type { AutomationsMock } from '@/automations/mock'
import { VALID_ID } from '@/automations/model'
import { RESERVED_IDS } from './model'
import type { ScriptDoc, ScriptSummary } from './types'

export class ScriptsError extends Error {
  constructor(
    public code: string,
    message: string,
  ) {
    super(message)
  }
}

export interface ScriptsHost {
  engine: AutomationsMock
  addEntity(entityId: string, state: string, attributes: Record<string, unknown>): void
  removeEntity(entityId: string): void
  setState(entityId: string, state: string, attributes: Record<string, unknown>): void
  hasEntity(entityId: string): boolean
}

interface Stored {
  config: ScriptDoc
  scopes: string[]
  created: Editor
  edited: Editor
  traces: Trace[]
  last: string | null
}

const you = (msAgo = 0): Editor => ({ user_id: 'u1', user_name: 'Sam Rivera', token_id: 'session', token_name: 'This browser', via: 'websocket', at: new Date(Date.now() - msAgo).toISOString() })
const clone = <T,>(v: T): T => structuredClone(v)
const DAY = 86_400_000
/** Runs kept per script. */
const MAX_RUNS = 50

function samples(): [string, ScriptDoc][] {
  return [
    [
      'movie_time',
      {
        alias: 'Movie time',
        description: 'Dims the living room and closes the blinds.',
        icon: 'mdi:movie-open',
        mode: 'single',
        sequence: [
          { action: 'light.turn_on', target: { entity_id: 'light.living_room_lamp' }, data: { brightness_pct: 15 } },
          { action: 'light.turn_off', target: { entity_id: 'light.kitchen_pendants' } },
        ],
      },
    ],
    [
      'dim_the_lamp',
      {
        alias: 'Dim the lamp',
        description: 'Turns the living room lamp to the brightness you pick.',
        icon: 'mdi:lamp',
        mode: 'restart',
        fields: { level: { name: 'Brightness', description: 'From 1 to 255', required: true, default: 80, example: 80, selector: { number: { min: 1, max: 255 } } } },
        sequence: [{ action: 'light.turn_on', target: { entity_id: 'light.living_room_lamp' }, data: { brightness: '{{ level }}' } }],
      },
    ],
  ]
}

export class ScriptsMock {
  private items = new Map<string, Stored>()
  /** Deleted ones, kept for Recently deleted (the server keeps them 30 days). */
  private trash = new Map<string, { s: Stored; deleted: Editor }>()

  constructor(private host: ScriptsHost) {
    for (const [id, config] of samples()) {
      this.items.set(id, { config, scopes: this.host.engine.scriptScopes(config as AutomationDoc), created: you(3 * DAY), edited: you(DAY), traces: [], last: null })
    }
  }

  /** Puts the sample scripts' entities in the house (once its entities exist). */
  start() {
    for (const id of this.items.keys()) this.publish(id, true)
  }

  private attrs(id: string): Record<string, unknown> {
    const s = this.items.get(id)!
    return {
      friendly_name: s.config.alias || id,
      ...(s.config.icon ? { icon: s.config.icon } : {}),
      mode: s.config.mode ?? 'single',
      current: 0,
      last_triggered: s.last,
    }
  }

  private publish(id: string, fresh: boolean) {
    if (fresh) this.host.addEntity(`script.${id}`, 'off', this.attrs(id))
    else this.host.setState(`script.${id}`, 'off', this.attrs(id))
  }

  private find(id: string): Stored {
    const s = this.items.get(id)
    if (!s) throw new ScriptsError('not_found', `There's no script called ${id}.`)
    return s
  }

  private view(id: string, s: Stored): ScriptSummary {
    return { id, entity_id: `script.${id}`, config: { ...clone(s.config), id }, running: false, last_triggered: s.last, scopes: [...s.scopes], created: s.created, edited: s.edited }
  }

  private doc(v: unknown): ScriptDoc {
    if (!v || typeof v !== 'object' || Array.isArray(v)) throw new ScriptsError('invalid_format', 'script must be an object')
    return v as ScriptDoc
  }

  async handle(msg: Record<string, unknown>): Promise<unknown> {
    const type = String(msg.type).replace('runewatt/scripts/', '')
    const id = String(msg.script_id ?? '')
    switch (type) {
      case 'list':
        return [...this.items].map(([k, s]) => this.view(k, s))
      case 'get':
        return this.view(id, this.find(id))
      case 'validate': {
        const doc = this.doc(msg.script)
        const problems = this.host.engine.scriptProblems(doc as AutomationDoc)
        const valid = !problems.some((p) => p.severity === 'error')
        return { valid, problems, scopes: valid ? this.host.engine.scriptScopes(doc as AutomationDoc) : null }
      }
      case 'save':
        return this.save(id, this.doc(msg.script))
      case 'delete':
        this.trash.set(id, { s: this.find(id), deleted: you() })
        this.items.delete(id)
        this.host.removeEntity(`script.${id}`)
        return { id, deleted: true, restorable: true }
      case 'trash':
        return [...this.trash]
          .sort(([, a], [, b]) => b.deleted.at.localeCompare(a.deleted.at))
          .map(([k, { s, deleted }]) => ({ id: k, name: s.config.alias || k, deleted, expires: new Date(Date.parse(deleted.at) + 30 * DAY).toISOString() }))
      case 'restore': {
        const t = this.trash.get(id)
        if (!t) throw new ScriptsError('not_found', `Nothing called ${id} was deleted in the last 30 days.`)
        if (this.items.has(id) || this.host.hasEntity(`script.${id}`)) throw new ScriptsError('conflict', `script.${id} already exists`)
        this.trash.delete(id)
        this.items.set(id, t.s)
        this.publish(id, true)
        return { id, restored: true }
      }
      case 'purge':
        if (!this.trash.delete(id)) throw new ScriptsError('not_found', `Nothing called ${id} was deleted in the last 30 days.`)
        return { id, purged: true }
      case 'traces':
        return this.find(id).traces.map((t): TraceSummary => ({ ...t, finished: t.finished ?? null, message: t.message ?? null, steps: t.steps.length }))
      case 'trace': {
        const t = this.find(id).traces.find((x) => x.run_id === msg.run_id)
        if (!t) throw new ScriptsError('not_found', 'That run is no longer kept.')
        return t
      }
      default:
        throw new ScriptsError('unknown_command', `Unknown command: ${String(msg.type)}`)
    }
  }

  private save(id: string, doc: ScriptDoc) {
    if (!VALID_ID.test(id)) throw new ScriptsError('invalid_format', 'a script id is lowercase letters, digits and _ (up to 64), e.g. movie_time')
    if (RESERVED_IDS.includes(id)) throw new ScriptsError('invalid_format', `${id} is one of the script.* services; pick another id`)
    if (doc.id !== undefined && doc.id !== id) throw new ScriptsError('invalid_format', "the id in the body doesn't match the id in the path")
    const problems = this.host.engine.scriptProblems(doc as AutomationDoc)
    const errors = problems.filter((p) => p.severity === 'error')
    if (errors.length) {
      throw new ScriptsError('invalid_format', `the script has ${errors.length} problem${errors.length === 1 ? '' : 's'} to fix; ${errors.map((p) => `${p.path || '/'}: ${p.message}`).join('; ')}`)
    }
    const existing = this.items.get(id)
    if (!existing && this.host.hasEntity(`script.${id}`)) throw new ScriptsError('conflict', `script.${id} already exists`)
    const { id: _id, ...config } = clone(doc)
    void _id
    // A new one under a deleted one's id replaces it for good.
    if (!existing) this.trash.delete(id)
    const scopes = this.host.engine.scriptScopes(config as AutomationDoc)
    this.items.set(id, { config, scopes, created: existing?.created ?? you(), edited: you(), traces: existing?.traces ?? [], last: existing?.last ?? null })
    this.publish(id, !existing)
    return { id, saved: true, scopes, problems }
  }

  private run(id: string, vars: Record<string, unknown>, how: string): Trace {
    const s = this.find(id)
    // Fields become variables: the demo engine doesn't render templates, so fill `{{ name }}`.
    const filled = JSON.parse(
      JSON.stringify(s.config.sequence ?? []).replace(/"\{\{\s*([a-z_][a-z0-9_]*)\s*\}\}"/gi, (m, k: string) => (k in vars ? JSON.stringify(vars[k]) : m)),
    ) as unknown
    const t = this.host.engine.runScript(id, { ...s.config, sequence: filled } as AutomationDoc, how)
    s.traces = [t, ...s.traces].slice(0, MAX_RUNS)
    s.last = t.started
    this.publish(id, false)
    return t
  }

  /** The `script` domain's services, as `get_services` lists them. */
  services(): Record<string, { name: string; description?: string; fields: Record<string, unknown>; target?: unknown }> {
    const target = { entity: [{ domain: ['script'] }] }
    const out: ReturnType<ScriptsMock['services']> = {
      turn_on: { name: 'Turn on', description: 'Start scripts without waiting for them.', fields: { variables: { selector: { object: {} } } }, target },
      turn_off: { name: 'Turn off', description: 'Stop running scripts.', fields: {}, target },
      toggle: { name: 'Toggle', description: 'Stop scripts that are running; start the others.', fields: {}, target },
      reload: { name: 'Reload', description: 'Load the scripts from storage again.', fields: {} },
    }
    for (const [id, s] of this.items) out[id] = { name: s.config.alias || id, description: s.config.description, fields: clone(s.config.fields ?? {}) }
    return out
  }

  /** A `script.*` service call. */
  call(service: string, data: Record<string, unknown>, ids: string[]) {
    const own = (e: string) => e.replace(/^script\./, '')
    switch (service) {
      case 'turn_on':
        for (const e of ids) this.run(own(e), (data.variables as Record<string, unknown>) ?? {}, 'Started by script.turn_on')
        return
      case 'toggle':
        for (const e of ids) this.run(own(e), {}, 'Started by script.toggle')
        return
      case 'turn_off':
      case 'reload':
        return
      default: {
        const { entity_id: _e, ...fields } = data
        void _e
        const t = this.run(service, fields, `Called as script.${service}`)
        if (t.outcome === 'error') throw new ScriptsError('home_assistant_error', t.message ?? 'The script failed.')
      }
    }
  }
}
