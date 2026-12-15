// Demo mode's registries and helpers: areas, floors, labels, entity settings (name, icon, area, hidden,
// disabled, a new id) and helpers, answering the same commands as a real server.

import { DEMO_AREAS, DEMO_SEEDS } from './mockData'
import type { AreaRegistryEntry, FloorRegistryEntry, HassAttributes, HassEntity, LabelRegistryEntry } from './types'
import { HELPER_DOMAINS, WEEK, findDevice, helperEntityDomain, isHelperDomain, type DeviceRegistryEntry, type EntityRegistryEntry, type HelperDomain, type HelperItem, type ScheduleBlock } from './registry'

export class RegistryError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

/** What the registries need from the demo server. */
export interface TodoItem { uid: string; summary: string; status: 'needs_action' | 'completed'; revision: string }
const rid32 = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, '0')).join('')

export interface RegistryHost {
  entities: Map<string, HassEntity>
  setState(id: string, state: string, attrs?: HassAttributes, ctx?: undefined, replaceAttrs?: boolean): void
  addEntity(id: string, state: string, attrs: HassAttributes): void
  removeEntity(id: string): void
  fireEvent(type: string, data: Record<string, unknown>): void
}

/** The demo's area photos (drawn by web/scripts/demo-area-photos.py), by area. */
const DEMO_PHOTO_URLS: Record<string, string> = Object.fromEntries(
  Object.entries(import.meta.glob<string>('./demo-photos/*.jpg', { query: '?url', import: 'default', eager: true })).map(([k, v]) => [
    k.slice('./demo-photos/'.length, -'.jpg'.length),
    v,
  ]),
)

const photoIdOf = (picture: string | null | undefined) => /^photo:([0-9a-f]{64})$/.exec(picture ?? '')?.[1] ?? null

/** A made-up photo id (the server's are SHA-256s of the kept JPEG). */
export function demoPhotoId(seed: string): string {
  let out = ''
  for (let round = 0; out.length < 64; round++) {
    let h = 0x811c9dc5 ^ round
    for (let i = 0; i < seed.length; i++) h = Math.imul(h ^ seed.charCodeAt(i), 0x01000193)
    out += (h >>> 0).toString(16).padStart(8, '0')
  }
  return out.slice(0, 64)
}

const slug = (s: string) =>
  s
    .toLowerCase()
    .normalize('NFKD')
    .replace(/[^\w\s]/g, '')
    .trim()
    .replace(/[\s_]+/g, '_') || 'unnamed'

/** Seconds in `H:MM:SS`, `MM:SS` or a plain number, or null. */
export function seconds(s: string): number | null {
  const t = s.trim()
  if (/^\d+(\.\d+)?$/.test(t)) return Number(t)
  const m = /^(?:(\d+):)?(\d{1,2}):(\d{2})$/.exec(t)
  return m ? Number(m[1] ?? 0) * 3600 + Number(m[2]) * 60 + Number(m[3]) : null
}

/** Seconds as HA shows a duration: `0:05:00`. */
export function hms(total: number): string {
  const s = Math.round(total)
  return `${Math.floor(s / 3600)}:${String(Math.floor((s % 3600) / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`
}

/**
 * A TV that two plugins found: its own plugin and the remote hub that also controls it. Runewatt
 * joined them by the MAC at its address; the owner shows only the TV plugin's entities. The
 * remote hub's device had its own id before; it still names the TV until they're separated.
 */
const DEMO_DEVICES: DeviceRegistryEntry[] = [
  {
    id: 'living_room_tv', name: 'Living room TV', manufacturer: 'Samsung', model: 'QN90B', area_id: 'living_room',
    identifiers: [['samsung_tv', 'uuid-4f2a'], ['sofabaton', 'device-7']], preferred_source: 'samsung_tv',
    former_ids: ['living_room_remote'],
  },
]
/** The id each plugin's part of a joined demo device had before, given back when separated. */
const DEMO_JOINED: Record<string, string> = { 'living_room_tv sofabaton': 'living_room_remote' }
const DEMO_DEVICE_ENTITIES: Record<string, { platform: string; device_id: string; hidden_by?: string }> = {
  'media_player.living_room_tv': { platform: 'samsung_tv', device_id: 'living_room_tv' },
  'remote.living_room_tv': { platform: 'sofabaton', device_id: 'living_room_tv', hidden_by: 'source' },
}

/** The demo's floors, and which areas are on each. */
const DEMO_FLOORS: FloorRegistryEntry[] = [
  { floor_id: 'ground_floor', name: 'Ground floor', icon: 'mdi:home-floor-0', aliases: [], level: 0 },
  { floor_id: 'upstairs', name: 'Upstairs', icon: 'mdi:home-floor-1', aliases: [], level: 1 },
]
const DEMO_AREA_FLOORS: Record<string, string> = { living_room: 'ground_floor', kitchen: 'ground_floor', hallway: 'ground_floor', bedroom: 'upstairs', office: 'upstairs' }

const text = (v: unknown): string | null | undefined => (v === undefined ? undefined : typeof v === 'string' && v.trim() ? v.trim() : null)
const fail = (m: string): never => {
  throw new RegistryError('invalid_format', m)
}

export class RegistriesMock {
  areas: AreaRegistryEntry[] = structuredClone(DEMO_AREAS).map((a) => ({
    ...a,
    floor_id: DEMO_AREA_FLOORS[a.area_id] ?? null,
    labels: [],
    ...(DEMO_PHOTO_URLS[a.area_id] ? { picture: `photo:${demoPhotoId(a.area_id)}` } : {}),
  }))
  floors: FloorRegistryEntry[] = structuredClone(DEMO_FLOORS)
  labels: LabelRegistryEntry[] = []
  /** Photos uploaded in the demo, by photo id: base64 JPEGs. */
  private photos = new Map<string, string>()
  entries = new Map<string, EntityRegistryEntry>()
  devices: DeviceRegistryEntry[] = structuredClone(DEMO_DEVICES)
  helpers: Record<HelperDomain, HelperItem[]> = Object.fromEntries(HELPER_DOMAINS.map((d) => [d, []])) as unknown as Record<HelperDomain, HelperItem[]>
  /** Shared lists' items, by entity id (the server keeps them in .storage/todo_list.<id>). */
  private lists = new Map<string, TodoItem[]>()
  private listRevision = 0
  /** The last state of disabled entities, put back when they're enabled. */
  private parked = new Map<string, HassEntity>()
  private timers = new Map<string, ReturnType<typeof setTimeout>>()

  private stopTimer(id: string) {
    const t = this.timers.get(id)
    if (t) clearTimeout(t)
    this.timers.delete(id)
  }

  constructor(private host: RegistryHost) {
    for (const s of DEMO_SEEDS) {
      const onDevice = DEMO_DEVICE_ENTITIES[s.entity_id]
      this.entries.set(s.entity_id, {
        entity_id: s.entity_id,
        platform: onDevice?.platform ?? (s.entity_id.startsWith('light.') ? 'hue' : s.entity_id.startsWith('weather.') ? 'open_meteo' : 'demo'),
        unique_id: s.entity_id,
        name: null,
        icon: null,
        area_id: s.area ?? null,
        device_id: onDevice?.device_id ?? null,
        disabled_by: null,
        hidden_by: onDevice?.hidden_by ?? null,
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
          ...(e.device_id ? { di: e.device_id } : {}),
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
      case 'config/floor_registry/list': return this.floors
      case 'config/floor_registry/create': return this.floorCreate(msg)
      case 'config/floor_registry/update': return this.floorUpdate(String(msg.floor_id), msg)
      case 'config/floor_registry/delete': return this.floorDelete(String(msg.floor_id))
      case 'config/label_registry/list': return this.labels
      case 'config/label_registry/create': return this.labelCreate(msg)
      case 'config/label_registry/update': return this.labelUpdate(String(msg.label_id), msg)
      case 'config/label_registry/delete': return this.labelDelete(String(msg.label_id))
      case 'config/device_registry/update': return this.deviceUpdate(String(msg.device_id), msg)
      case 'config/entity_registry/list': return [...this.entries.values()]
      case 'config/entity_registry/list_for_display': return this.listForDisplay()
      case 'config/entity_registry/get': return this.entry(String(msg.entity_id))
      case 'config/entity_registry/update': return { entity_entry: this.entityUpdate(msg) }
      case 'config/entity_registry/remove': return this.entityRemove(String(msg.entity_id))
      case 'config/device_registry/list': return this.devices
      case 'runewatt/device/prefer_source': return this.preferSource(String(msg.device_id), msg.platform === null ? null : String(msg.platform))
      case 'runewatt/device/separate': return this.separateSource(String(msg.device_id), String(msg.platform))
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
    const a: AreaRegistryEntry = { area_id: id, name, icon: text(msg.icon) ?? null, aliases: (msg.aliases as string[]) ?? [], picture: null, floor_id: null, labels: [] }
    this.areas.push(a)
    if (msg.floor_id !== undefined) a.floor_id = this.floorOf(msg.floor_id)
    if (msg.labels !== undefined) a.labels = this.labelsOf(msg.labels)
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
    if (msg.picture !== undefined) a.picture = text(msg.picture) ?? null
    if (msg.floor_id !== undefined) a.floor_id = this.floorOf(msg.floor_id)
    if (msg.labels !== undefined) a.labels = this.labelsOf(msg.labels)
    this.host.fireEvent('area_registry_updated', { action: 'update', area_id: id })
    return a
  }

  /** `runewatt/areas/photo`, `set_photo` and `clear_photo`, as the server answers them. */
  async areaPhoto(msg: Record<string, unknown>): Promise<unknown> {
    const id = String(msg.area_id ?? '')
    const a = this.areas.find((x) => x.area_id === id)
    if (!a) throw new RegistryError('not_found', 'area not found')
    switch (msg.type) {
      case 'runewatt/areas/photo': {
        const photo = photoIdOf(a.picture)
        if (!photo) throw new RegistryError('not_found', 'this area has no photo')
        let data = this.photos.get(photo)
        const url = DEMO_PHOTO_URLS[id]
        if (!data && url && photo === demoPhotoId(id)) {
          const buf = new Uint8Array(await (await fetch(url)).arrayBuffer())
          let bin = ''
          for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
          data = btoa(bin)
        }
        if (!data) throw new RegistryError('not_found', 'this area has no photo')
        return { area_id: id, photo_id: photo, content_type: 'image/jpeg', data }
      }
      case 'runewatt/areas/set_photo': {
        const data = typeof msg.data === 'string' ? msg.data : ''
        if (!data.startsWith('/9j/')) throw new RegistryError('invalid_format', 'an area photo must be a JPEG, PNG or WebP picture')
        if (data.length > 4_200_000) throw new RegistryError('invalid_format', 'area photos are limited to 3 MiB')
        const photo = demoPhotoId(data)
        this.photos.set(photo, data)
        return this.areaUpdate(id, { picture: `photo:${photo}` })
      }
      case 'runewatt/areas/clear_photo':
        return this.areaUpdate(id, { picture: null })
    }
    throw new RegistryError('unknown_command', `Unknown command: ${String(msg.type)}`)
  }

  private areaDelete(id: string) {
    const i = this.areas.findIndex((x) => x.area_id === id)
    if (i < 0) throw new RegistryError('not_found', `area ${id} not found`)
    this.areas.splice(i, 1)
    for (const e of this.entries.values()) if (e.area_id === id) e.area_id = null
    this.host.fireEvent('area_registry_updated', { action: 'remove', area_id: id })
    return 'success'
  }

  // ---- floors and labels ----
  /** An area's `floor_id`: null, or a floor that exists. */
  private floorOf(v: unknown): string | null {
    if (v === null) return null
    if (typeof v !== 'string' || !this.floors.some((f) => f.floor_id === v)) throw new RegistryError('not_found', `there's no floor "${String(v)}"`)
    return v
  }

  /** A `labels` list: labels that exist, without repeats. */
  private labelsOf(v: unknown): string[] {
    if (!Array.isArray(v) || v.length > 100) return fail('labels must be a list of at most 100 label ids')
    for (const l of v) if (typeof l !== 'string' || !this.labels.some((x) => x.label_id === l)) throw new RegistryError('not_found', `there's no label "${String(l)}"`)
    return [...new Set(v as string[])]
  }

  private newId(name: string, taken: (id: string) => boolean) {
    let id = slug(name)
    for (let n = 2; taken(id); n++) id = `${slug(name)}_${n}`
    return id
  }

  private level(v: unknown): number | null {
    if (v === null) return null
    if (typeof v !== 'number' || !Number.isInteger(v) || Math.abs(v) > 1000) return fail('level must be a whole number from -1000 to 1000')
    return v
  }

  private floorCreate(msg: Record<string, unknown>) {
    const name = text(msg.name)
    if (!name) return fail('name is required')
    if (this.floors.some((f) => f.name.toLowerCase() === name.toLowerCase())) fail(`floor "${name}" already exists`)
    const f: FloorRegistryEntry = { floor_id: this.newId(name, (id) => this.floors.some((x) => x.floor_id === id)), name, icon: text(msg.icon) ?? null, aliases: [], level: null }
    if (msg.level !== undefined) f.level = this.level(msg.level)
    this.floors.push(f)
    this.host.fireEvent('floor_registry_updated', { action: 'create', floor_id: f.floor_id })
    return f
  }

  private floorUpdate(id: string, msg: Record<string, unknown>) {
    const f = this.floors.find((x) => x.floor_id === id)
    if (!f) throw new RegistryError('not_found', `floor ${id} not found`)
    const level = msg.level === undefined ? undefined : this.level(msg.level)
    if (msg.name !== undefined) {
      const name = text(msg.name)
      if (!name) return fail('name must not be empty')
      if (this.floors.some((x) => x.floor_id !== id && x.name.toLowerCase() === name.toLowerCase())) fail(`floor "${name}" already exists`)
      f.name = name
    }
    if (msg.icon !== undefined) f.icon = text(msg.icon) ?? null
    if (Array.isArray(msg.aliases)) f.aliases = msg.aliases.map(String).map((a) => a.trim()).filter(Boolean)
    if (level !== undefined) f.level = level
    this.host.fireEvent('floor_registry_updated', { action: 'update', floor_id: id })
    return f
  }

  private floorDelete(id: string) {
    const i = this.floors.findIndex((x) => x.floor_id === id)
    if (i < 0) throw new RegistryError('not_found', `floor ${id} not found`)
    this.floors.splice(i, 1)
    for (const a of this.areas) if (a.floor_id === id) a.floor_id = null
    this.host.fireEvent('floor_registry_updated', { action: 'remove', floor_id: id })
    this.host.fireEvent('area_registry_updated', { action: 'update' })
    return 'success'
  }

  private labelCreate(msg: Record<string, unknown>) {
    const name = text(msg.name)
    if (!name) return fail('name is required')
    if (this.labels.some((l) => l.name.toLowerCase() === name.toLowerCase())) fail(`label "${name}" already exists`)
    const l: LabelRegistryEntry = {
      label_id: this.newId(name, (id) => this.labels.some((x) => x.label_id === id)),
      name,
      icon: text(msg.icon) ?? null,
      color: text(msg.color) ?? null,
      description: text(msg.description) ?? null,
    }
    this.labels.push(l)
    this.host.fireEvent('label_registry_updated', { action: 'create', label_id: l.label_id })
    return l
  }

  private labelUpdate(id: string, msg: Record<string, unknown>) {
    const l = this.labels.find((x) => x.label_id === id)
    if (!l) throw new RegistryError('not_found', `label ${id} not found`)
    if (msg.name !== undefined) {
      const name = text(msg.name)
      if (!name) return fail('name must not be empty')
      if (this.labels.some((x) => x.label_id !== id && x.name.toLowerCase() === name.toLowerCase())) fail(`label "${name}" already exists`)
      l.name = name
    }
    for (const k of ['icon', 'color', 'description'] as const) if (msg[k] !== undefined) l[k] = text(msg[k]) ?? null
    this.host.fireEvent('label_registry_updated', { action: 'update', label_id: id })
    return l
  }

  private labelDelete(id: string) {
    const i = this.labels.findIndex((x) => x.label_id === id)
    if (i < 0) throw new RegistryError('not_found', `label ${id} not found`)
    this.labels.splice(i, 1)
    const off = (ls: string[] | undefined) => ls?.filter((l) => l !== id)
    for (const e of this.entries.values()) e.labels = off(e.labels)
    for (const d of this.devices) d.labels = off(d.labels)
    for (const a of this.areas) a.labels = off(a.labels)
    this.host.fireEvent('label_registry_updated', { action: 'remove', label_id: id })
    this.host.fireEvent('entity_registry_updated', { action: 'update' })
    return 'success'
  }

  /**
   * The entities an `area_id`, `floor_id` or `label_id` target reaches, as the server resolves
   * them: what's in the areas (its own area, else its device's), and what has a label itself,
   * on its device or on its area. Hidden and disabled entities aren't reached.
   */
  indirect(areas: string[], floors: string[], labels: string[]): string[] {
    const inAreas = new Set([...areas, ...this.areas.filter((a) => a.floor_id && floors.includes(a.floor_id)).map((a) => a.area_id)])
    const has = (ls: string[] | undefined) => !!ls?.some((l) => labels.includes(l))
    const labeledAreas = new Set(this.areas.filter((a) => has(a.labels)).map((a) => a.area_id))
    const out: string[] = []
    for (const e of this.entries.values()) {
      if (e.disabled_by || e.hidden_by) continue
      const device = e.device_id ? findDevice(this.devices, e.device_id) : undefined
      const area = e.area_id ?? device?.area_id ?? null
      if ((area && (inAreas.has(area) || labeledAreas.has(area))) || has(e.labels) || has(device?.labels)) out.push(e.entity_id)
    }
    return out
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
    if (msg.labels !== undefined) e.labels = this.labelsOf(msg.labels)
    if (msg.name !== undefined) e.name = text(msg.name) ?? null
    if (msg.icon !== undefined) e.icon = text(msg.icon) ?? null
    if (area !== undefined) e.area_id = area
    if (hidden !== undefined) e.hidden_by = hidden as string | null
    if (Array.isArray(msg.aliases)) e.aliases = msg.aliases.map(String).map((a) => a.trim()).filter(Boolean)
    if (msg.options_domain !== undefined) {
      const o = msg.options as Record<string, unknown> | undefined
      if (msg.options_domain !== 'conversation' || typeof o?.should_expose !== 'boolean') fail('options_domain must be "conversation", with should_expose')
      e.options = { ...e.options, conversation: { should_expose: o!.should_expose } }
    }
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

  // ---- devices several plugins found ----
  private device(id: string): DeviceRegistryEntry {
    const d = findDevice(this.devices, id)
    if (!d) throw new RegistryError('not_found', `there's no device "${id}"`)
    return d
  }

  /** A device's room and the name its owner gave it; entities without a room of their own follow its room. */
  private deviceUpdate(id: string, msg: Record<string, unknown>) {
    const d = this.device(id)
    if (msg.labels !== undefined) d.labels = this.labelsOf(msg.labels)
    if (msg.name_by_user !== undefined) {
      const n = text(msg.name_by_user)
      if (n && n.length > 255) fail('name_by_user must be text of at most 255 characters')
      d.name_by_user = n ?? null
    }
    if (msg.area_id !== undefined) {
      const a = text(msg.area_id) ?? null
      if (a && !this.areas.some((x) => x.area_id === a)) fail(`there's no area "${a}"`)
      d.area_id = a
    }
    this.host.fireEvent('device_registry_updated', { action: 'update', device_id: d.id })
    return d
  }

  /** Hide the entities of every plugin but the preferred one (`hidden_by: "source"`), or show them all. */
  private applySource(d: DeviceRegistryEntry) {
    for (const e of this.entries.values()) {
      if (e.device_id !== d.id || (e.hidden_by && e.hidden_by !== 'source')) continue
      e.hidden_by = d.preferred_source && e.platform !== d.preferred_source ? 'source' : null
    }
    this.host.fireEvent('entity_registry_updated', { action: 'update' })
  }

  private preferSource(deviceId: string, platform: string | null) {
    const d = this.device(deviceId)
    const id = d.id
    if (platform && ![...this.entries.values()].some((e) => e.device_id === id && e.platform === platform) && !d.identifiers?.some(([p]) => p === platform))
      fail(`${platform} doesn't provide device ${id}`)
    d.preferred_source = platform
    this.applySource(d)
    this.host.fireEvent('device_registry_updated', { action: 'update', device_id: id })
    return d
  }

  private separateSource(deviceId: string, platform: string) {
    const d = this.device(deviceId)
    const id = d.id
    const ids = (d.identifiers ?? []).filter(([p]) => p === platform)
    if (!ids.length) fail(`${platform} doesn't provide device ${id}`)
    if (ids.length === d.identifiers!.length) fail(`${platform} is the only integration providing ${id}`)
    const rest = [...new Set(d.identifiers!.filter(([p]) => p !== platform).map(([p]) => p))]
    d.identifiers = d.identifiers!.filter(([p]) => p !== platform)
    d.kept_apart = [...(d.kept_apart ?? []), platform]
    if (d.preferred_source === platform) d.preferred_source = null
    const old = DEMO_JOINED[`${id} ${platform}`]
    d.former_ids = (d.former_ids ?? []).filter((x) => x !== old)
    const separated: DeviceRegistryEntry = { ...d, id: old ?? `${id}_${platform}`, name_by_user: null, identifiers: ids, preferred_source: null, kept_apart: rest, former_ids: [] }
    this.devices.push(separated)
    for (const e of this.entries.values()) {
      if (e.device_id !== id || e.platform !== platform) continue
      e.device_id = separated.id
      if (e.hidden_by === 'source') e.hidden_by = null
    }
    this.applySource(d)
    this.host.fireEvent('device_registry_updated', { action: 'create', device_id: separated.id })
    return { device: d, separated }
  }

  // ---- helpers ----
  private helperEntity(domain: HelperDomain, id: string) {
    return [...this.entries.values()].find((e) => e.platform === domain && e.unique_id === id)
  }

  private helperState(domain: HelperDomain, item: HelperItem): [string, HassAttributes] {
    const attrs: HassAttributes = { friendly_name: item.name, editable: true }
    if (item.icon) attrs.icon = item.icon
    switch (domain) {
      case 'todo': {
        const items = this.lists.get(`todo.${item.id}`) ?? []
        Object.assign(attrs, { supported_features: 127, supports_revision: true, items_revision: String(this.listRevision) })
        return [String(items.filter((i) => i.status === 'needs_action').length), attrs]
      }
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
      case 'input_datetime': {
        Object.assign(attrs, { has_date: item.has_date, has_time: item.has_time })
        const d = item.has_date ? '1970-01-01' : ''
        const t = item.has_time ? '00:00:00' : ''
        return [[d, t].filter(Boolean).join(' '), attrs]
      }
      case 'timer':
        Object.assign(attrs, { duration: item.duration, restore: item.restore })
        return ['idle', attrs]
      case 'template': {
        // The demo doesn't run templates, except one that only reads another entity's state.
        for (const k of ['unit_of_measurement', 'device_class', 'state_class']) if (item[k]) attrs[k] = item[k]
        delete attrs.editable
        const only = /^\{\{\s*states\(\s*['"]([a-z0-9_]+\.[a-z0-9_]+)['"]\s*\)\s*\}\}$/.exec(String(item.state ?? '').trim())
        const read = only ? this.host.entities.get(only[1]!)?.state : undefined
        return [item.template_type === 'binary_sensor' ? 'off' : (read ?? 'unknown'), attrs]
      }
      case 'group': {
        // On if any member is (or all, with `all`); a sensor group shows its members' average.
        const members = (item.entities as string[] | undefined) ?? []
        attrs.entity_id = members
        delete attrs.editable
        const states = members.map((m) => this.host.entities.get(m)?.state).filter((s): s is string => !!s && s !== 'unavailable' && s !== 'unknown')
        if (!states.length) return ['unknown', attrs]
        if (item.group_type === 'sensor') {
          const nums = states.map(Number).filter(Number.isFinite)
          return [nums.length ? String(Math.round((nums.reduce((a, b) => a + b, 0) / nums.length) * 100) / 100) : 'unknown', attrs]
        }
        const on = item.all ? states.length === members.length && states.every((s) => s === 'on') : states.includes('on')
        return [on ? 'on' : 'off', attrs]
      }
      case 'schedule': {
        // On in one of today's blocks, in this browser's time (the server uses the home's).
        const now = new Date()
        const day = WEEK[(now.getDay() + 6) % 7]![0]
        const t = [now.getHours(), now.getMinutes(), now.getSeconds()].map((n) => String(n).padStart(2, '0')).join(':')
        const block = ((item[day] as ScheduleBlock[] | undefined) ?? []).find((b) => b.from <= t && t < b.to)
        if (block?.data) Object.assign(attrs, block.data)
        attrs.next_event = null
        return [block ? 'on' : 'off', attrs]
      }
      case 'counter':
        Object.assign(attrs, { initial: item.initial, step: item.step, minimum: item.minimum ?? null, maximum: item.maximum ?? null })
        return [String(item.initial), attrs]
      case 'alarm': {
        // The panel's modes as feature bits (trigger is 8), and whether it has a code.
        const bits: Record<string, number> = { home: 1, away: 2, night: 4, custom_bypass: 16, vacation: 32 }
        const modes = Object.keys((item.modes ?? {}) as Record<string, unknown>)
        const code = item.code_format ?? null
        Object.assign(attrs, { code_format: code, code_arm_required: !!code && item.code_arm_required !== false, changed_by: null })
        attrs.supported_features = modes.reduce((f, m) => f | (bits[m] ?? 0), 8)
        return ['disarmed', attrs]
      }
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
        const inDomain = helperEntityDomain(domain, item)
        let id = slug(name)
        for (let n = 2; items.some((x) => x.id === id) || this.host.entities.has(`${inDomain}.${id}`); n++) id = `${slug(name)}_${n}`
        item.id = id
        items.push(item)
        const eid = `${inDomain}.${id}`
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
          if (s) this.host.setState(e.entity_id, refit(domain, item, s.state), attrs, undefined, true)
          this.applyLook(e)
        }
        return item
      }
      case 'delete': {
        const i = items.findIndex((x) => x.id === hid)
        if (i < 0) throw new RegistryError('not_found', `there's no ${domain} "${String(hid)}"`)
        items.splice(i, 1)
        const e = this.helperEntity(domain, String(hid))
        if (domain === 'todo' && e) this.lists.delete(e.entity_id)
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
      case 'input_datetime':
        n.has_date = n.has_date === true
        n.has_time = n.has_time === true
        if (!n.has_date && !n.has_time) fail('has_date or has_time must be true')
        break
      case 'timer': {
        const d = n.duration ?? 0
        const secs = typeof d === 'number' ? d : seconds(String(d))
        if (secs === null || secs < 0) fail('duration must be like 0:05:00, or a number of seconds')
        n.duration = hms(secs!)
        n.restore ??= false
        break
      }
      case 'schedule':
        for (const [day] of WEEK) n[day] ??= []
        break
      case 'group': {
        const t = String(n.group_type ?? '')
        if (!['light', 'switch', 'fan', 'binary_sensor', 'sensor'].includes(t)) fail('group_type must be one of binary_sensor, sensor, light, switch, fan')
        const list = n.entities as string[] | undefined
        if (!Array.isArray(list) || !list.length) fail('a group has 1 to 500 members')
        const bad = list!.find((e) => e.split('.')[0] !== t)
        if (bad) fail(`${bad} isn't a ${t}: a group's members are all ${t} entities`)
        if (t === 'sensor') n.aggregate ??= 'mean'
        else n.all ??= false
        break
      }
      case 'template':
        n.template_type ??= 'sensor'
        if (n.template_type !== 'sensor' && n.template_type !== 'binary_sensor') fail('template_type must be sensor or binary_sensor')
        if (!String(n.state ?? '').trim()) fail('state is required: a template')
        break
      case 'alarm': {
        // The demo keeps no code at all, only whether there is one.
        if (typeof n.code === 'string' && n.code) n.code_format = /^\d+$/.test(n.code) ? 'number' : 'text'
        else if (n.remove_code === true) n.code_format = null
        delete n.code
        delete n.remove_code
        if (!n.modes || !Object.keys(n.modes as object).length) fail('modes is required: at least one of home, away, night, vacation and custom_bypass')
        break
      }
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
  /** A shared list's items, or undefined for an entity that isn't one. */
  todoItems(id: string): TodoItem[] | undefined {
    const items = this.lists.get(id)
    if (items) return items
    const helper = this.helpers.todo.find((h) => `todo.${h.id}` === id)
    return helper ? [] : undefined
  }

  /** Make the demo's Groceries list, with something on it. */
  seedList() {
    const made = this.helperCommand('todo', 'create', { name: 'Groceries', icon: 'mdi:cart' }) as HelperItem
    const id = `todo.${made.id}`
    for (const summary of ['Milk', 'Eggs', 'Coffee beans', 'Basil']) this.listCall(id, 'add_item', { item: summary })
    const eggs = this.lists.get(id)!.find((i) => i.summary === 'Eggs')!
    this.listCall(id, 'update_item', { item: eggs.uid, status: 'completed' })
  }

  /** As the server's lists (crates/runewatt-server/src/helpers/lists.rs), without due dates. */
  private listCall(id: string, service: string, data: Record<string, unknown>) {
    const items = [...(this.todoItems(id) ?? fail(`${id} isn't a list`))]
    const rev = String(++this.listRevision)
    const find = (key: unknown) => {
      const byUid = items.findIndex((i) => i.uid === key)
      if (byUid >= 0) return byUid
      const named = items.flatMap((i, n) => (i.summary === key ? [n] : []))
      if (named.length !== 1) fail(named.length ? `More than one item is called ${String(key)}: name it by its uid` : `There's no item ${String(key)}`)
      return named[0]!
    }
    const fresh = (n: number) => {
      if (data.expected_revision !== undefined && data.expected_revision !== items[n]!.revision) fail('The item changed since it was read: reload the list and try again')
    }
    switch (service) {
      case 'add_item': {
        const summary = text(data.item) ?? fail('item is required')
        if (items.length >= 1000) fail('The list is full: clear some items first')
        items.push({ uid: rid32(), summary, status: 'needs_action', revision: rev })
        break
      }
      case 'update_item': {
        const n = find(data.item)
        fresh(n)
        const item = { ...items[n]!, revision: rev }
        if (typeof data.rename === 'string' && data.rename.trim()) item.summary = data.rename.trim()
        if (data.status === 'completed' || data.status === 'needs_action') item.status = data.status
        items[n] = item
        break
      }
      case 'remove_item': {
        const keys = ([] as unknown[]).concat(data.item)
        const gone = new Set(keys.map((k) => { const n = find(k); fresh(n); return n }))
        items.splice(0, items.length, ...items.filter((_, n) => !gone.has(n)))
        break
      }
      case 'remove_completed_items':
        items.splice(0, items.length, ...items.filter((i) => i.status !== 'completed'))
        break
      case 'move_item': {
        const from = items.findIndex((i) => i.uid === data.item)
        if (from < 0) fail("That item isn't on the list any more: reload it and try again")
        const [item] = items.splice(from, 1)
        const after = data.previous_uid === undefined ? -1 : items.findIndex((i) => i.uid === data.previous_uid)
        if (data.previous_uid !== undefined && after < 0) fail("That item isn't on the list any more: reload it and try again")
        items.splice(after + 1, 0, item!)
        break
      }
      default:
        fail(`todo.${service} is not supported in demo mode`)
    }
    this.lists.set(id, items)
    const s = this.host.entities.get(id)
    if (s) this.host.setState(id, String(items.filter((i) => i.status === 'needs_action').length), { ...s.attributes, items_revision: rev }, undefined, true)
  }

  callHelper(domain: string, service: string, id: string, data: Record<string, unknown>): boolean {
    if (!isHelperDomain(domain)) return false
    const s = this.host.entities.get(id)
    if (!s) throw new RegistryError('not_found', `${id} doesn't exist`)
    const a = s.attributes
    const num = Number(s.state)
    const set = (v: string) => this.host.setState(id, v)
    if (domain === 'todo') {
      this.listCall(id, service, data)
      return true
    }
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
      case 'input_datetime.set_datetime': {
        const [d0, t0] = a.has_date ? s.state.split(' ') : ['', s.state]
        let d = d0 ?? '', t = t0 ?? ''
        if (typeof data.datetime === 'string') [d, t] = data.datetime.replace('T', ' ').slice(0, 19).split(' ') as [string, string]
        if (typeof data.date === 'string') d = data.date
        if (typeof data.time === 'string') t = data.time.length === 5 ? `${data.time}:00` : data.time
        set([a.has_date ? d : '', a.has_time ? t : ''].filter(Boolean).join(' '))
        break
      }
      case 'timer.start': {
        const secs = data.duration !== undefined ? seconds(String(data.duration)) : seconds(String(a.duration))
        if (!secs) fail('the timer has no duration; give one')
        this.stopTimer(id)
        const ends = Date.now() + secs! * 1000
        this.timers.set(id, setTimeout(() => {
          this.timers.delete(id)
          this.host.setState(id, 'idle', { finishes_at: undefined, remaining: undefined })
          this.host.fireEvent('timer.finished', { entity_id: id })
        }, secs! * 1000))
        this.host.setState(id, 'active', { finishes_at: new Date(ends).toISOString(), remaining: hms(secs!) })
        break
      }
      case 'timer.pause':
      case 'timer.cancel':
      case 'timer.finish': {
        this.stopTimer(id)
        if (service === 'pause' && s.state === 'active') {
          const left = Math.max(0, Math.round((Date.parse(String(a.finishes_at)) - Date.now()) / 1000))
          this.host.setState(id, 'paused', { finishes_at: undefined, remaining: hms(left) })
        } else if (service !== 'pause') this.host.setState(id, 'idle', { finishes_at: undefined, remaining: undefined })
        break
      }
      default: throw new RegistryError('not_supported', `${domain}.${service} is not supported in demo mode.`)
    }
    return true
  }
}

/** A helper's value after its settings change, as the server keeps it: a number clamped to its range, a removed option replaced. */
function refit(domain: HelperDomain, item: HelperItem, v: string): string {
  if (domain === 'input_number') {
    const x = Number(v)
    return Number.isFinite(x) ? String(Math.min(Math.max(x, Number(item.min ?? 0)), Number(item.max ?? 100))) : v
  }
  if (domain === 'input_select') {
    const options = (item.options as string[] | undefined) ?? []
    return options.includes(v) ? v : typeof item.initial === 'string' && options.includes(item.initial) ? item.initial : (options[0] ?? v)
  }
  return v
}
