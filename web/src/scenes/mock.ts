// Demo-mode implementation of `runewatt/scenes/*` and the `scene.*` services (the in-browser
// mock server), with the server's rules: each entity is brought to its state with the calls
// reproduce.rs would make, and entities already so are left alone.

import type { Editor } from '@/automations/types'
import { VALID_ID } from '@/automations/model'
import { RESERVED_IDS, calls, canSet, capture, domainOf, entitiesOf, matches, parseTarget, type Call, type Target } from './model'
import type { SceneDoc, SceneSummary } from './types'
import type { Problem } from '@/automations/types'

export class ScenesError extends Error {
  constructor(
    public code: string,
    message: string,
  ) {
    super(message)
  }
}

export interface ScenesHost {
  addEntity(entityId: string, state: string, attributes: Record<string, unknown>): void
  removeEntity(entityId: string): void
  setState(entityId: string, state: string, attributes: Record<string, unknown>): void
  entity(entityId: string): { state: string; attributes: Record<string, unknown> } | undefined
  /** A service call to another domain; throws when it fails. */
  call(domain: string, service: string, data: Record<string, unknown>, entityId: string): void
  fire(eventType: string, data: Record<string, unknown>): void
}

interface Stored {
  config: SceneDoc
  scopes: string[]
  created: Editor
  edited: Editor
  last: string | null
  /** Made by `scene.create`: gone on restart, not listed with the saved ones. */
  dynamic?: boolean
}

const you = (msAgo = 0): Editor => ({ user_id: 'u1', user_name: 'Sam Rivera', token_id: 'session', token_name: 'This browser', via: 'websocket', at: new Date(Date.now() - msAgo).toISOString() })
const clone = <T,>(v: T): T => structuredClone(v)
const DAY = 86_400_000
const MAX_ENTITIES = 500
const OFF = { state: 'off' }
const LIGHTS = ['light.living_room_ceiling', 'light.kitchen_pendants', 'light.kitchen_counter', 'light.bedroom_bedside', 'light.bedroom_ceiling', 'light.office_desk', 'light.hallway', 'light.porch']

function samples(): [string, SceneDoc][] {
  const allOff = Object.fromEntries(LIGHTS.map((l) => [l, 'off']))
  return [
    [
      'movie_night',
      {
        name: 'Movie night',
        icon: 'mdi:movie-open',
        entities: { ...allOff, 'light.living_room_lamp': { state: 'on', brightness: 46, color_mode: 'hs', hs_color: [265, 70] }, 'cover.bedroom_blinds': 'closed' },
      },
    ],
    [
      'good_night',
      {
        name: 'Good night',
        icon: 'mdi:weather-night',
        entities: { ...allOff, 'light.living_room_lamp': OFF, 'lock.front_door': 'locked', 'media_player.living_room_speaker': 'paused' },
      },
    ],
    [
      'morning',
      {
        name: 'Morning',
        icon: 'mdi:weather-sunny',
        entities: {
          'light.kitchen_counter': { state: 'on', brightness: 255, color_mode: 'color_temp', color_temp_kelvin: 4500 },
          'light.kitchen_pendants': { state: 'on', brightness: 179, color_mode: 'color_temp', color_temp_kelvin: 3500 },
          'cover.bedroom_blinds': 'open',
          'switch.coffee_machine': 'on',
        },
      },
    ],
  ]
}

/** What applying these entities needs, as the server works it out. */
export function sceneScopes(doc: SceneDoc): string[] {
  const out = new Set<string>()
  for (const [eid, v] of entitiesOf(doc)) {
    try {
      for (const [svc] of calls(eid, parseTarget(v))) out.add(`services:call:${domainOf(eid)}.${svc}`)
    } catch {
      /* a problem, reported by sceneProblems */
    }
    out.add(`states:read:${eid}`)
  }
  return [...out].sort()
}

export class ScenesMock {
  private items = new Map<string, Stored>()
  /** Deleted ones, kept for Recently deleted (the server keeps them 30 days). */
  private trash = new Map<string, { s: Stored; deleted: Editor }>()

  constructor(private host: ScenesHost) {
    for (const [id, config] of samples()) this.items.set(id, { config, scopes: sceneScopes(config), created: you(9 * DAY), edited: you(4 * DAY), last: null })
  }

  /** Puts the sample scenes in the house (their entities exist by now; a seeded one keeps its state). */
  start() {
    for (const [id, s] of this.items) {
      const prev = this.host.entity(`scene.${id}`)?.state
      s.last = prev && !Number.isNaN(Date.parse(prev)) ? prev : null
      this.publish(id)
    }
  }

  private attrs(id: string, s: Stored): Record<string, unknown> {
    return { friendly_name: s.config.name || id, ...(s.config.icon ? { icon: s.config.icon } : {}), entity_id: entitiesOf(s.config).map(([e]) => e), id }
  }

  private publish(id: string) {
    const s = this.items.get(id)!
    const eid = `scene.${id}`
    if (this.host.entity(eid)) this.host.setState(eid, s.last ?? 'unknown', this.attrs(id, s))
    else this.host.addEntity(eid, s.last ?? 'unknown', this.attrs(id, s))
  }

  private find(id: string, dynamicToo = false): Stored {
    const s = this.items.get(id)
    if (!s || (s.dynamic && !dynamicToo)) throw new ScenesError('not_found', `There's no scene called ${id}.`)
    return s
  }

  private view(id: string, s: Stored): SceneSummary {
    return { id, entity_id: `scene.${id}`, config: { ...clone(s.config), id }, last_activated: s.last, scopes: [...s.scopes], created: s.created, edited: s.edited }
  }

  /** Problems, at the same paths the server uses. */
  problems(doc: unknown): Problem[] {
    const out: Problem[] = []
    const err = (path: string, message: string) => out.push({ path, message, severity: 'error' })
    if (!doc || typeof doc !== 'object' || Array.isArray(doc)) return [{ path: '', message: 'a scene is a JSON object', severity: 'error' }]
    const d = doc as SceneDoc
    for (const k of Object.keys(d)) if (!['id', 'name', 'icon', 'entities', 'metadata'].includes(k)) err(`/${k}`, `unknown key "${k}"; a scene has name, icon and entities`)
    if (!String(d.name ?? '').trim()) err('/name', 'Give it a name.')
    if (d.icon !== undefined && d.icon !== null && typeof d.icon !== 'string') err('/icon', 'icon is a string, like mdi:sofa')
    const ents = d.entities
    if (!ents || typeof ents !== 'object' || Array.isArray(ents)) err('/entities', 'entities is an object of entity ids and the state each should be in')
    else if (!Object.keys(ents).length) err('/entities', 'Add at least one entity.')
    else if (Object.keys(ents).length > MAX_ENTITIES) err('/entities', `at most ${MAX_ENTITIES} entities`)
    else
      for (const [eid, v] of Object.entries(ents)) {
        const path = `/entities/${eid.replace(/~/g, '~0').replace(/\//g, '~1')}`
        if (!/^[a-z0-9_]+\.[a-z0-9_]+$/.test(eid)) {
          err(path, `${eid} isn't an entity id`)
          continue
        }
        if (!canSet(eid)) {
          err(path, `a scene can't set ${domainOf(eid)} entities`)
          continue
        }
        try {
          calls(eid, parseTarget(v))
        } catch (e) {
          err(path, e instanceof Error ? e.message : String(e))
          continue
        }
        if (!this.host.entity(eid)) out.push({ path, message: `${eid} doesn't exist (yet).`, severity: 'warning' })
      }
    return out
  }

  async handle(msg: Record<string, unknown>): Promise<unknown> {
    const type = String(msg.type).replace('runewatt/scenes/', '')
    const id = String(msg.scene_id ?? '')
    switch (type) {
      case 'list':
        return [...this.items].filter(([, s]) => !s.dynamic).map(([k, s]) => this.view(k, s))
      case 'get':
        return this.view(id, this.find(id))
      case 'validate': {
        const problems = this.problems(msg.scene)
        const valid = !problems.some((p) => p.severity === 'error')
        return { valid, problems, scopes: valid ? sceneScopes(msg.scene as SceneDoc) : null }
      }
      case 'save':
        return this.save(id, msg.scene)
      case 'delete':
        this.trash.set(id, { s: this.find(id), deleted: you() })
        this.items.delete(id)
        this.host.removeEntity(`scene.${id}`)
        return { id, deleted: true, restorable: true }
      case 'trash':
        return [...this.trash]
          .sort(([, a], [, b]) => b.deleted.at.localeCompare(a.deleted.at))
          .map(([k, { s, deleted }]) => ({ id: k, name: s.config.name || k, deleted, expires: new Date(Date.parse(deleted.at) + 30 * DAY).toISOString() }))
      case 'restore': {
        const t = this.trash.get(id)
        if (!t) throw new ScenesError('not_found', `Nothing called ${id} was deleted in the last 30 days.`)
        if (this.items.has(id) || this.host.entity(`scene.${id}`)) throw new ScenesError('conflict', `scene.${id} already exists`)
        this.trash.delete(id)
        this.items.set(id, t.s)
        this.publish(id)
        return { id, restored: true }
      }
      case 'purge':
        if (!this.trash.delete(id)) throw new ScenesError('not_found', `Nothing called ${id} was deleted in the last 30 days.`)
        return { id, purged: true }
      case 'capture': {
        const ids = Array.isArray(msg.entity_ids) ? msg.entity_ids.map(String) : []
        if (ids.length > MAX_ENTITIES) throw new ScenesError('invalid_format', `at most ${MAX_ENTITIES} entities`)
        const entities: Record<string, unknown> = {}
        for (const e of ids) {
          const s = this.host.entity(e)
          if (s) entities[e] = capture(e, s.state, s.attributes)
        }
        return { entities }
      }
      default:
        throw new ScenesError('unknown_command', `Unknown command: ${String(msg.type)}`)
    }
  }

  private save(id: string, raw: unknown) {
    if (!VALID_ID.test(id)) throw new ScenesError('invalid_format', 'a scene id is lowercase letters, digits and _ (up to 64), e.g. movie_night')
    if (RESERVED_IDS.includes(id)) throw new ScenesError('invalid_format', `${id} is one of the scene.* services; pick another id`)
    const doc = raw as SceneDoc
    if (doc && doc.id !== undefined && doc.id !== id) throw new ScenesError('invalid_format', "the id in the body doesn't match the id in the path")
    const problems = this.problems(doc)
    const errors = problems.filter((p) => p.severity === 'error')
    if (errors.length) throw new ScenesError('invalid_format', `the scene has ${errors.length} problem${errors.length === 1 ? '' : 's'} to fix; ${errors.map((p) => `${p.path || '/'}: ${p.message}`).join('; ')}`)
    const existing = this.items.get(id)
    if (!existing && this.host.entity(`scene.${id}`)) throw new ScenesError('conflict', `scene.${id} already exists`)
    // A new one under a deleted one's id replaces it for good.
    if (!existing) this.trash.delete(id)
    const config: SceneDoc = { name: String(doc.name).trim(), ...(doc.icon ? { icon: doc.icon } : {}), entities: clone(doc.entities!) }
    const scopes = sceneScopes(config)
    this.items.set(id, { config, scopes, created: existing && !existing.dynamic ? existing.created : you(), edited: you(), last: existing?.last ?? null })
    this.publish(id)
    return { id, saved: true, scopes, problems }
  }

  /** Bring each entity to its state, skipping ones already so; throws after trying them all. */
  private apply(entities: [string, Target][], transition: unknown) {
    const failed: string[] = []
    for (const [eid, t] of entities) {
      const now = this.host.entity(eid)
      if (!now || matches(eid, now.state, now.attributes, t)) continue
      let list: Call[]
      try {
        list = calls(eid, t)
      } catch (e) {
        failed.push(`${eid}: ${e instanceof Error ? e.message : String(e)}`)
        continue
      }
      for (const [svc, data] of list) {
        const d = domainOf(eid)
        try {
          this.demoCall(d, svc, d === 'light' && svc === 'turn_on' && typeof transition === 'number' ? { ...data, transition } : data, eid, now.state)
        } catch (e) {
          failed.push(`${eid}: ${e instanceof Error ? e.message : String(e)}`)
          break
        }
      }
    }
    if (failed.length) throw new ScenesError('home_assistant_error', `Couldn't set ${failed.join('; ')}`)
  }

  /** The demo's devices know fewer services than real ones; play and pause are one toggle. */
  private demoCall(domain: string, service: string, data: Record<string, unknown>, eid: string, state: string) {
    if (domain === 'media_player') {
      if (service === 'turn_on') return
      if ((service === 'media_play' && state !== 'playing') || (service === 'media_pause' && state === 'playing')) return this.host.call(domain, 'media_play_pause', {}, eid)
      if (service === 'media_play' || service === 'media_pause') return
    }
    const { transition: _t, ...rest } = data
    void _t
    this.host.call(domain, service, rest, eid)
  }

  private targets(raw: unknown): [string, Target][] {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new ScenesError('invalid_format', 'entities is an object of entity ids and states')
    return Object.entries(raw as Record<string, unknown>).map(([eid, v]) => {
      if (!canSet(eid)) throw new ScenesError('invalid_format', `a scene can't set ${domainOf(eid)} entities`)
      try {
        return [eid, parseTarget(v as never)]
      } catch (e) {
        throw new ScenesError('invalid_format', `${eid}: ${e instanceof Error ? e.message : String(e)}`)
      }
    })
  }

  /** The `scene` domain's services, as `get_services` lists them. */
  services() {
    const target = { entity: [{ domain: ['scene'] }] }
    return {
      turn_on: { name: 'Activate', description: 'Set each entity in the scenes.', fields: { transition: { selector: { number: { min: 0, max: 300 } } } }, target },
      apply: { name: 'Apply', description: 'Set entities to the given states, without a scene.', fields: { entities: { required: true, selector: { object: {} } }, transition: { selector: { number: { min: 0, max: 300 } } } } },
      create: { name: 'Create', description: 'Make a scene until the next restart, from states or a snapshot.', fields: { scene_id: { required: true, selector: { text: {} } }, entities: { selector: { object: {} } }, snapshot_entities: { selector: { entity: { multiple: true } } } } },
      delete: { name: 'Delete', description: 'Remove a scene made by scene.create.', fields: {}, target },
      reload: { name: 'Reload', description: 'Load the scenes from storage again.', fields: {} },
    }
  }

  /** A `scene.*` service call. */
  call(service: string, data: Record<string, unknown>, ids: string[]) {
    const own = (e: string) => e.replace(/^scene\./, '')
    switch (service) {
      case 'turn_on': {
        const failures: string[] = []
        for (const e of ids) {
          const s = this.find(own(e), true)
          s.last = new Date().toISOString()
          this.publish(own(e))
          try {
            this.apply(this.targets(s.config.entities), data.transition)
          } catch (err) {
            failures.push(err instanceof Error ? err.message : String(err))
          }
        }
        this.host.fire('call_service', { domain: 'scene', service: 'turn_on', service_data: { entity_id: ids } })
        if (failures.length) throw new ScenesError('home_assistant_error', failures.join(' '))
        return
      }
      case 'apply':
        return this.apply(this.targets(data.entities), data.transition)
      case 'create': {
        const sid = String(data.scene_id ?? '')
        if (!VALID_ID.test(sid) || RESERVED_IDS.includes(sid)) throw new ScenesError('invalid_format', 'scene_id is lowercase letters, digits and _, and not a scene.* service')
        const existing = this.items.get(sid)
        if (existing && !existing.dynamic) throw new ScenesError('invalid_format', `scene.${sid} is a saved scene; edit it on the Scenes page`)
        const entities: Record<string, unknown> = {}
        for (const e of Array.isArray(data.snapshot_entities) ? data.snapshot_entities.map(String) : []) {
          const s = this.host.entity(e)
          if (s && canSet(e)) entities[e] = capture(e, s.state, s.attributes)
        }
        if (data.entities) for (const [e, t] of this.targets(data.entities)) entities[e] = { ...(t.state === null ? {} : { state: t.state }), ...t.attributes }
        if (!Object.keys(entities).length) throw new ScenesError('invalid_format', 'give entities or snapshot_entities')
        const config: SceneDoc = { name: sid, entities: entities as SceneDoc['entities'] }
        this.items.set(sid, { config, scopes: sceneScopes(config), created: you(), edited: you(), last: null, dynamic: true })
        this.publish(sid)
        return
      }
      case 'delete':
        for (const e of ids) {
          const s = this.items.get(own(e))
          if (!s?.dynamic) throw new ScenesError('invalid_format', `${e} wasn't made by scene.create; delete it on the Scenes page`)
          this.items.delete(own(e))
          this.host.removeEntity(e)
        }
        return
      case 'reload':
        return
      default:
        throw new ScenesError('not_found', `Action scene.${service} not found.`)
    }
  }
}
