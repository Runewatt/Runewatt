// Demo mode's registries and helpers: areas, entity settings (name, icon, area, hidden,
// disabled, a new id) and helpers, answering the same commands as a real server.

import { DEMO_AREAS, DEMO_SEEDS } from './mockData'
import type { AreaRegistryEntry, HassAttributes, HassEntity } from './types'
import { HELPER_DOMAINS, isHelperDomain, type EntityRegistryEntry, type HelperDomain, type HelperItem } from './registry'

export class RegistryError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

/** What the registries need from the demo server. */
export interface RegistryHost {
  entities: Map<string, HassEntity>
  setState(id: string, state: string, attrs?: HassAttributes, ctx?: undefined, replaceAttrs?: boolean): void
  addEntity(id: string, state: string, attrs: HassAttributes): void
  removeEntity(id: string): void
  fireEvent(type: string, data: Record<string, unknown>): void
}

const slug = (s: string) =>
  s
    .toLowerCase()
    .normalize('NFKD')
    .replace(/[^\w\s]/g, '')
    .trim()
    .replace(/[\s_]+/g, '_') || 'unnamed'

const text = (v: unknown): string | null | undefined => (v === undefined ? undefined : typeof v === 'string' && v.trim() ? v.trim() : null)
const fail = (m: string): never => {
  throw new RegistryError('invalid_format', m)
}

export class RegistriesMock {
  areas: AreaRegistryEntry[] = structuredClone(DEMO_AREAS)
  entries = new Map<string, EntityRegistryEntry>()
  helpers: Record<HelperDomain, HelperItem[]> = Object.fromEntries(HELPER_DOMAINS.map((d) => [d, []])) as unknown as Record<HelperDomain, HelperItem[]>
  /** The last state of disabled entities, put back when they're enabled. */
  private parked = new Map<string, HassEntity>()

  constructor(private host: RegistryHost) {
    for (const s of DEMO_SEEDS) {
      this.entries.set(s.entity_id, {
        entity_id: s.entity_id,
        platform: 'demo',
        unique_id: s.entity_id,
        name: null,
        icon: null,
        area_id: s.area ?? null,
        device_id: null,
        disabled_by: null,
        hidden_by: null,
        original_name: (s.attributes.friendly_name as string | undefined) ?? null,
        original_icon: (s.attributes.icon as string | undefined) ?? null,
      })
    }
  }

  listForDisplay() {
    return {
      entity_categories: { 0: 'config', 1: 'diagnostic' },
      entities: [...this.entries.values()]
        .filter((e) => !e.disabled_by)
        .map((e) => ({
          ei: e.entity_id,
          pl: e.platform,
          ...(e.area_id ? { ai: e.area_id } : {}),
          ...(e.name ? { en: e.name } : {}),
          ...(e.icon ? { ic: e.icon } : {}),
          ...(e.hidden_by ? { hb: true } : {}),
        })),
    }
  }

  /** Every command this handles, or undefined for one it doesn't. */
  handle(msg: Record<string, unknown>): unknown {
    const type = String(msg.type)
    switch (type) {
      case 'config/area_registry/list': return this.areas
      case 'config/area_registry/create': return this.areaCreate(msg)
      case 'config/area_registry/update': return this.areaUpdate(String(msg.area_id), msg)
      case 'config/area_registry/delete': return this.areaDelete(String(msg.area_id))
      case 'config/entity_registry/list': return [...this.entries.values()]
      case 'config/entity_registry/list_for_display': return this.listForDisplay()
      case 'config/entity_registry/get': return this.entry(String(msg.entity_id))
      case 'config/entity_registry/update': return { entity_entry: this.entityUpdate(msg) }
      case 'config/entity_registry/remove': return this.entityRemove(String(msg.entity_id))
    }
    const [domain, op] = type.split('/')
    if (domain && isHelperDomain(domain) && op) return this.helperCommand(domain, op, msg)
    return undefined
  }

  private entry(id: string): EntityRegistryEntry {
    const e = this.entries.get(id)
    if (!e) throw new RegistryError('not_found', `${id} isn't in the registry`)
    return e
  }

  // ---- areas ----
  private nameFree(name: string, except?: string) {
    if (this.areas.some((a) => a.area_id !== except && a.name.toLowerCase() === name.toLowerCase())) fail(`area "${name}" already exists`)
  }

  private areaCreate(msg: Record<string, unknown>) {
    const name = text(msg.name)
    if (!name) return fail('name is required')
    this.nameFree(name)
    let id = slug(name)
    for (let n = 2; this.areas.some((a) => a.area_id === id); n++) id = `${slug(name)}_${n}`
    const a: AreaRegistryEntry = { area_id: id, name, icon: text(msg.icon) ?? null, aliases: (msg.aliases as string[]) ?? [], picture: null, floor_id: null }
    this.areas.push(a)
    this.host.fireEvent('area_registry_updated', { action: 'create', area_id: id })
    return a
  }

  private areaUpdate(id: string, msg: Record<string, unknown>) {
    const a = this.areas.find((x) => x.area_id === id)
    if (!a) throw new RegistryError('not_found', `area ${id} not found`)
    if (msg.name !== undefined) {
      const name = text(msg.name)
      if (!name) return fail('area name must not be empty')
      this.nameFree(name, id)
      a.name = name
    }
    if (msg.icon !== undefined) a.icon = text(msg.icon) ?? null
    if (Array.isArray(msg.aliases)) a.aliases = msg.aliases as string[]
    this.host.fireEvent('area_registry_updated', { action: 'update', area_id: id })
    return a
  }

  private areaDelete(id: string) {
    const i = this.areas.findIndex((x) => x.area_id === id)
    if (i < 0) throw new RegistryError('not_found', `area ${id} not found`)
    this.areas.splice(i, 1)
    for (const e of this.entries.values()) if (e.area_id === id) e.area_id = null
    this.host.fireEvent('area_registry_updated', { action: 'remove', area_id: id })
    return 'success'
  }

  // ---- entities ----
  /** Show an entry's name and icon in its state, or the entity's own when they're cleared. */
  private applyLook(e: EntityRegistryEntry) {
    const s = this.host.entities.get(e.entity_id)
    if (!s) return
    const attrs: HassAttributes = { ...s.attributes }
    const name = e.name ?? e.original_name
    const icon = e.icon ?? e.original_icon
    if (name) attrs.friendly_name = name
    else delete attrs.friendly_name
    if (icon) attrs.icon = icon
    else delete attrs.icon
    this.host.setState(e.entity_id, s.state, attrs, undefined, true)
  }

  private restored(id: string) {
    return this.host.entities.get(id)?.attributes.restored === true
  }

  private entityUpdate(msg: Record<string, unknown>) {
    const e = this.entry(String(msg.entity_id))
    const by = (k: string) => {
      const v = msg[k]
      if (v === undefined) return undefined
      if (v === null || v === 'user') return v
      return fail(`${k} must be "user" or null`)
    }
    const area = text(msg.area_id)
    if (area && !this.areas.some((a) => a.area_id === area)) throw new RegistryError('not_found', `there's no area "${area}"`)
    const newId = typeof msg.new_entity_id === 'string' && msg.new_entity_id !== e.entity_id ? msg.new_entity_id : undefined
    if (newId) {
      const domain = e.entity_id.split('.')[0]!
      if (!/^[a-z0-9_]+\.[a-z0-9]+(?:_[a-z0-9]+)*$/.test(newId)) fail(`"${newId}" isn't an entity id`)
      if (newId.split('.')[0] !== domain) fail(`${newId} must stay in the ${domain} domain`)
      if (this.entries.has(newId) || this.host.entities.has(newId)) fail(`${newId} is already taken`)
      if (!(isHelperDomain(e.platform) || this.restored(e.entity_id)))
        throw new RegistryError('not_supported', `${e.platform} provides ${e.entity_id} under that id, so it can't change yet; give it a name instead`)
    }
    const disabled = by('disabled_by')
    const hidden = by('hidden_by')
    if (msg.name !== undefined) e.name = text(msg.name) ?? null
    if (msg.icon !== undefined) e.icon = text(msg.icon) ?? null
    if (area !== undefined) e.area_id = area
    if (hidden !== undefined) e.hidden_by = hidden as string | null
    if (newId) {
      const old = e.entity_id
      const s = this.host.entities.get(old)
      this.entries.delete(old)
      e.entity_id = newId
      this.entries.set(newId, e)
      if (s) {
        this.host.removeEntity(old)
        this.host.addEntity(newId, s.state, s.attributes)
      }
    }
    if (disabled !== undefined && (disabled ?? null) !== e.disabled_by) {
      e.disabled_by = disabled as string | null
      if (disabled) {
        const s = this.host.entities.get(e.entity_id)
        if (s) this.parked.set(e.entity_id, s)
        this.host.removeEntity(e.entity_id)
      } else {
        const s = this.parked.get(e.entity_id)
        this.parked.delete(e.entity_id)
        if (s) this.host.addEntity(e.entity_id, s.state, s.attributes)
      }
    }
    this.applyLook(e)
    this.host.fireEvent('entity_registry_updated', { action: 'update', entity_id: e.entity_id })
    return e
  }

  private entityRemove(id: string) {
    const e = this.entry(id)
    if (!this.restored(id)) throw new RegistryError('not_supported', `${e.platform} provides ${id}, so it would come back; disable it instead`)
    this.entries.delete(id)
    this.parked.delete(id)
    this.host.removeEntity(id)
    this.host.fireEvent('entity_registry_updated', { action: 'remove', entity_id: id })
    return null
  }

  // ---- helpers ----
  private helperEntity(domain: HelperDomain, id: string) {
    return [...this.entries.values()].find((e) => e.platform === domain && e.unique_id === id)
  }

  private helperState(domain: HelperDomain, item: HelperItem): [string, HassAttributes] {
    const attrs: HassAttributes = { friendly_name: item.name, editable: true }
    if (item.icon) attrs.icon = item.icon
    switch (domain) {
      case 'input_boolean': return [item.initial ? 'on' : 'off', attrs]
      case 'input_number': {
        Object.assign(attrs, { min: item.min, max: item.max, step: item.step, mode: item.mode })
        if (item.unit_of_measurement) attrs.unit_of_measurement = item.unit_of_measurement
        return [String(Number(item.initial ?? item.min).toFixed(1)), attrs]
      }
      case 'input_select': {
        const opts = item.options as string[]
        attrs.options = opts
        return [String(item.initial ?? opts[0]), attrs]
      }
      case 'input_text':
        Object.assign(attrs, { min: item.min, max: item.max, pattern: item.pattern ?? null, mode: item.mode })
        return [String(item.initial ?? ''), attrs]
      case 'input_button': return ['unknown', attrs]
      case 'counter':
        Object.assign(attrs, { initial: item.initial, step: item.step, minimum: item.minimum ?? null, maximum: item.maximum ?? null })
        return [String(item.initial), attrs]
    }
  }

  private helperCommand(domain: HelperDomain, op: string, msg: Record<string, unknown>) {
    const items = this.helpers[domain]
    const { type: _t, id: _i, [`${domain}_id`]: hid, ...fields } = msg
    void _t
    void _i
    switch (op) {
      case 'list': return items
      case 'create': {
        const name = text(fields.name)
        if (!name) return fail('name is required')
        const item = this.normalize(domain, { ...fields, name } as HelperItem)
        let id = slug(name)
        for (let n = 2; items.some((x) => x.id === id) || this.host.entities.has(`${domain}.${id}`); n++) id = `${slug(name)}_${n}`
        item.id = id
        items.push(item)
        const eid = `${domain}.${id}`
        this.entries.set(eid, {
          entity_id: eid, platform: domain, unique_id: id, name: null, icon: null, area_id: null, device_id: null,
          disabled_by: null, hidden_by: null, original_name: name, original_icon: item.icon ?? null,
        })
        const [state, attrs] = this.helperState(domain, item)
        this.host.addEntity(eid, state, attrs)
        this.host.fireEvent('entity_registry_updated', { action: 'create', entity_id: eid })
        return item
      }
      case 'update': {
        const i = items.findIndex((x) => x.id === hid)
        if (i < 0) throw new RegistryError('not_found', `there's no ${domain} "${String(hid)}"`)
        const item = this.normalize(domain, { ...items[i]!, ...fields } as HelperItem)
        items[i] = item
        const e = this.helperEntity(domain, item.id)
        if (e) {
          e.original_name = item.name
          e.original_icon = item.icon ?? null
          const s = this.host.entities.get(e.entity_id)
          const [, attrs] = this.helperState(domain, item)
          if (s) this.host.setState(e.entity_id, s.state, attrs, undefined, true)
          this.applyLook(e)
        }
        return item
      }
      case 'delete': {
        const i = items.findIndex((x) => x.id === hid)
        if (i < 0) throw new RegistryError('not_found', `there's no ${domain} "${String(hid)}"`)
        items.splice(i, 1)
        const e = this.helperEntity(domain, String(hid))
        if (e) {
          this.entries.delete(e.entity_id)
          this.host.removeEntity(e.entity_id)
          this.host.fireEvent('entity_registry_updated', { action: 'remove', entity_id: e.entity_id })
        }
        return null
      }
    }
    throw new RegistryError('unknown_command', `Unknown command: ${domain}/${op}`)
  }

  /** Defaults and checks, as the server's. */
  private normalize(domain: HelperDomain, item: HelperItem): HelperItem {
    const n = { ...item }
    switch (domain) {
      case 'input_number':
        if (typeof n.min !== 'number' || typeof n.max !== 'number') fail('min and max are required')
        if ((n.min as number) >= (n.max as number)) fail('min must be below max')
        n.step ??= 1
        n.mode ??= 'slider'
        break
      case 'input_select': {
        const o = n.options as string[] | undefined
        if (!o?.length) fail('options must list at least one option')
        if (new Set(o).size !== o!.length) fail('options must not repeat')
        break
      }
      case 'input_text':
        n.min ??= 0
        n.max ??= 100
        n.mode ??= 'text'
        if ((n.max as number) > 255) fail('max must be at most 255')
        if (n.pattern) {
          try {
            new RegExp(String(n.pattern))
          } catch {
            fail(`pattern isn't a valid regular expression`)
          }
        }
        break
      case 'counter':
        n.initial ??= 0
        n.step ??= 1
        n.restore ??= true
        if ((n.step as number) <= 0) fail('step must be at least 1')
        if (typeof n.minimum === 'number' && typeof n.maximum === 'number' && n.minimum > n.maximum) fail('minimum must not be above maximum')
        break
    }
    return n
  }

  /** A helper's services, or false if the entity isn't one of ours. */
  callHelper(domain: string, service: string, id: string, data: Record<string, unknown>): boolean {
    if (!isHelperDomain(domain)) return false
    const s = this.host.entities.get(id)
    if (!s) throw new RegistryError('not_found', `${id} doesn't exist`)
    const a = s.attributes
    const num = Number(s.state)
    const set = (v: string) => this.host.setState(id, v)
    switch (`${domain}.${service}`) {
      case 'input_boolean.turn_on': set('on'); break
      case 'input_boolean.turn_off': set('off'); break
      case 'input_boolean.toggle': set(s.state === 'on' ? 'off' : 'on'); break
      case 'input_button.press': set(new Date().toISOString()); break
      case 'input_number.set_value': {
        const v = Number(data.value)
        if (!(v >= Number(a.min) && v <= Number(a.max))) fail(`${String(data.value)} is outside ${String(a.min)} to ${String(a.max)}`)
        set(v.toFixed(1))
        break
      }
      case 'input_number.increment':
      case 'input_number.decrement': {
        const v = num + (service === 'increment' ? 1 : -1) * Number(a.step)
        if (v < Number(a.min) || v > Number(a.max)) fail(`${v} is outside ${String(a.min)} to ${String(a.max)}`)
        set(v.toFixed(1))
        break
      }
      case 'input_select.select_option': {
        const o = a.options as string[]
        if (!o.includes(String(data.option))) fail(`${String(data.option)} isn't one of ${o.join(', ')}`)
        set(String(data.option))
        break
      }
      case 'input_text.set_value': set(String(data.value ?? '')); break
      case 'counter.increment':
      case 'counter.decrement': {
        let v = num + (service === 'increment' ? 1 : -1) * Number(a.step)
        if (typeof a.maximum === 'number') v = Math.min(v, a.maximum)
        if (typeof a.minimum === 'number') v = Math.max(v, a.minimum)
        set(String(v))
        break
      }
      case 'counter.reset': set(String(a.initial)); break
      default: throw new RegistryError('not_supported', `${domain}.${service} is not supported in demo mode.`)
    }
    return true
  }
}
