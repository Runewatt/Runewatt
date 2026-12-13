// What a gallery device reports about its link to Runewatt, read from its entity's attributes.
// A plugin that reports nothing gets the old behavior: the gallery assumes the device can be used.
import type { Key } from '@/i18n'
import type { UiEntity } from '../../../sdk/ui'

export type Connection = 'paired' | 'not_paired' | 'waiting' | 'refused' | 'unreachable'
const CONNECTIONS: readonly string[] = ['paired', 'not_paired', 'waiting', 'refused', 'unreachable']

/** Another device of the same plugin, as its entities list them (`tvs`). */
export interface Sibling {
  entity_id: string
  name: string
  connection: Connection | null
  /** null: the device hasn't said whether it has a gallery. */
  art_supported: boolean | null
  /** Whether it has a gallery page to switch to. */
  gallery: boolean
}

const text = (v: unknown, max = 120) => (typeof v === 'string' ? v.slice(0, max) : '')
const asConnection = (v: unknown): Connection | null => (typeof v === 'string' && CONNECTIONS.includes(v) ? (v as Connection) : null)
const ENTITY_ID = /^[a-z_]+\.[a-z0-9_]+$/

export function connectionOf(e?: UiEntity): Connection | null {
  return asConnection(e?.attributes.connection)
}

/** The device's name, as it calls itself, else the entity's. */
export function deviceName(e?: UiEntity): string {
  return text(e?.attributes.tv_name) || text(e?.attributes.friendly_name) || e?.entity_id || ''
}

/** Why the device can't be used right now, from the plugin (at most a sentence or two). */
export function connectionError(e?: UiEntity): string {
  return text(e?.attributes.connection_error, 400)
}

/** Every device the plugin knows, this one included, in the plugin's order. */
export function siblings(e?: UiEntity): Sibling[] {
  const list = e?.attributes.tvs
  if (!Array.isArray(list)) return []
  const seen = new Set<string>()
  const out: Sibling[] = []
  for (const s of list.slice(0, 32)) {
    if (!s || typeof s !== 'object') continue
    const r = s as Record<string, unknown>
    const id = text(r.entity_id, 255)
    if (!ENTITY_ID.test(id) || seen.has(id)) continue
    seen.add(id)
    out.push({
      entity_id: id,
      name: text(r.name) || id,
      connection: asConnection(r.connection),
      art_supported: typeof r.art_supported === 'boolean' ? r.art_supported : null,
      gallery: r.frame_art === true,
    })
  }
  return out
}

/** Photos and controls work: paired, or a plugin that doesn't report pairing. Unreachable is worth a try. */
export const usable = (c: Connection | null) => c === null || c === 'paired' || c === 'unreachable'
/** The page can offer to pair. */
export const canPair = (c: Connection | null) => c === 'not_paired' || c === 'refused'

/** en.json key for a device's state in the device list. */
export function connectionKey(s: Pick<Sibling, 'connection' | 'art_supported'>): Key {
  if (s.art_supported === false) return 'fg.tv_not_frame'
  switch (s.connection) {
    case 'paired': return 'fg.tv_paired'
    case 'not_paired': return 'fg.tv_not_paired'
    case 'waiting': return 'fg.tv_waiting'
    case 'refused': return 'fg.tv_refused'
    case 'unreachable': return 'fg.tv_unreachable'
    default: return 'fg.tv_unknown'
  }
}

/** en.json key for the Art Mode line: what's known, or why it isn't. */
export function artModeKey(artMode: boolean | null, c: Connection | null, loaded: boolean): Key {
  if (artMode !== null) return artMode ? 'fg.on' : 'fg.off'
  if (c === 'not_paired' || c === 'refused') return 'fg.mode_unpaired'
  if (c === 'waiting') return 'fg.mode_waiting'
  if (c === 'unreachable') return 'fg.mode_unreachable'
  return loaded ? 'fg.mode_unavailable' : 'fg.mode_not_loaded'
}

/** en.json key for an empty photo list. */
export function emptyKey(c: Connection | null, loaded: boolean): Key {
  if (!usable(c)) return 'fg.empty_unpaired'
  return loaded ? 'fg.empty' : 'fg.empty_not_loaded'
}

/** en.json keys for the title and text of the note on a device that can't be used yet. */
export const CALLOUT: Record<Exclude<Connection, 'paired'>, [Key, Key]> = {
  not_paired: ['fg.not_paired_title', 'fg.not_paired_body'],
  waiting: ['fg.waiting_title', 'fg.waiting_body'],
  refused: ['fg.refused_title', 'fg.refused_body'],
  unreachable: ['fg.unreachable_title', 'fg.unreachable_body'],
}
