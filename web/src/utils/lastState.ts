import type { DeviceRegistryEntry, EntityRegistryEntry } from '@/ha/registry'
// The last-known state: what a signed-in session last showed, kept on this device so the app can
// open on it when the server can't be reached (away from home, the server restarting). It's kept
// in IndexedDB (a 1000-entity home is about a megabyte, too much for localStorage), as one JSON
// string, and it belongs to one server: it's never shown for another.
import type { AreaRegistryEntry, HassConfig, HassEntities, HassEntity } from '@/ha/types'
import { idbDelete, idbGet, idbSet } from './idb'

export interface LastState {
  v: 1
  /** The session's server, as the session keeps it. */
  url: string
  /** When it was taken (ms since the epoch). */
  at: number
  config: HassConfig
  states: HassEntities
  areas: AreaRegistryEntry[]
  entityArea: Record<string, string>
  hidden: string[]
  devices?: DeviceRegistryEntry[]
  registry?: EntityRegistryEntry[]
  /** What other parts of the app keep to show offline, by key (the dashboards that were opened). */
  extras: Record<string, unknown>
}

const KEY = 'last-state.v1'
/** Above this many characters it isn't kept: the previous one (with its own time) stays. */
export const MAX_CHARS = 5_000_000
/** An entity bigger than this keeps only the attributes cards show. */
const BIG_ENTITY_CHARS = 8_000
const KEPT_ATTRIBUTES = [
  'friendly_name', 'icon', 'unit_of_measurement', 'device_class', 'state_class', 'entity_picture', 'supported_features',
  'brightness', 'color_mode', 'hvac_modes', 'hvac_action', 'temperature', 'current_temperature', 'current_position',
  'volume_level', 'is_volume_muted', 'media_title', 'media_artist', 'restored',
]

/** Two addresses of the same server: case and trailing slashes don't matter. */
export function sameServer(a: string, b: string): boolean {
  const norm = (u: string) => u.trim().replace(/\/+$/, '').toLowerCase()
  return norm(a) === norm(b)
}

function trimEntity(e: HassEntity): HassEntity {
  if (JSON.stringify(e).length <= BIG_ENTITY_CHARS) return e
  const attributes: HassEntity['attributes'] = {}
  for (const k of KEPT_ATTRIBUTES) if (k in e.attributes) attributes[k] = e.attributes[k]
  return { ...e, attributes }
}

/** The snapshot as it's kept, with oversized entities trimmed; null when it's too big all the same. */
export function serialize(s: LastState): string | null {
  let text = JSON.stringify(s)
  if (text.length <= MAX_CHARS) return text
  const states: HassEntities = {}
  for (const [id, e] of Object.entries(s.states)) states[id] = trimEntity(e)
  text = JSON.stringify({ ...s, states })
  return text.length <= MAX_CHARS ? text : null
}

/**
 * Keep it, replacing the last one. False when it was too big to keep. Nothing is awaited before
 * the write is queued, so a clearLastState called after this one always lands after it.
 */
export async function saveLastState(s: LastState): Promise<boolean> {
  const text = serialize(s)
  if (text === null) return false
  await idbSet(KEY, text)
  return true
}

/** The one kept for this server, if there is one. */
export async function loadLastState(url: string): Promise<LastState | null> {
  const text = await idbGet<string>(KEY)
  if (typeof text !== 'string') return null
  try {
    const s = JSON.parse(text) as LastState
    return s?.v === 1 && typeof s.url === 'string' && sameServer(s.url, url) && s.states && s.config ? s : null
  } catch {
    return null
  }
}

export async function clearLastState(): Promise<void> {
  await idbDelete(KEY)
}
