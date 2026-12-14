// Types for the Home Assistant WebSocket protocol, which Runewatt preserves.
// Shapes follow home-assistant-js-websocket so this client also works against real HA.

export interface HassContext {
  id: string
  parent_id: string | null
  user_id: string | null
}

export type HassAttributes = Record<string, unknown>

export interface HassEntity {
  entity_id: string
  state: string
  attributes: HassAttributes
  last_changed: string
  last_updated: string
  last_reported?: string
  context: HassContext
}

export type HassEntities = Record<string, HassEntity>

// ---- Compressed `subscribe_entities` payloads ----
export interface CompressedState {
  s: string
  a?: HassAttributes
  c?: string | Partial<HassContext>
  /**
   * last_changed, unix seconds. Home Assistant always sends `lc` and omits `lu` when it
   * equals `lc` (homeassistant/core.py `_as_compressed_state`). Older/other servers may send
   * only `lu`, so both are optional here and each defaults to the other.
   */
  lc?: number
  /** last_updated, unix seconds. Absent ⇒ equals lc. */
  lu?: number
}

export interface CompressedDiff {
  '+'?: Partial<CompressedState>
  '-'?: { a?: string[] }
}

export interface EntitiesMessage {
  a?: Record<string, CompressedState>
  c?: Record<string, CompressedDiff>
  r?: string[]
}

// ---- Config / services / registries ----
export interface HassConfig {
  location_name: string
  latitude?: number
  longitude?: number
  elevation?: number
  unit_system: { temperature: string; length: string; mass: string; volume: string; [k: string]: string }
  time_zone: string
  version: string
  /** Actual Runewatt release; version above is the HA compatibility version on Runewatt. */
  runewatt_version?: string
  components: string[]
  state?: string
  currency?: string
  language?: string
}

export interface HassServiceField {
  name?: string
  description?: string
  required?: boolean
  example?: unknown
  selector?: Record<string, unknown>
}

export interface HassService {
  name?: string
  description?: string
  fields: Record<string, HassServiceField>
}

export type HassServices = Record<string, Record<string, HassService>>

export interface AreaRegistryEntry {
  area_id: string
  name: string
  icon?: string | null
  floor_id?: string | null
  picture?: string | null
  aliases?: string[]
  labels?: string[]
}

/** A floor from `config/floor_registry/list`: areas are on one. */
export interface FloorRegistryEntry {
  floor_id: string
  name: string
  icon?: string | null
  aliases?: string[]
  /** Its order, from the lowest floor up (0 is the ground floor). */
  level?: number | null
}

/** A label from `config/label_registry/list`: entities, devices and areas can have any. */
export interface LabelRegistryEntry {
  label_id: string
  name: string
  icon?: string | null
  color?: string | null
  description?: string | null
}

/** Entry from `config/entity_registry/list_for_display` (abbreviated keys). */
export interface EntityRegistryDisplayEntry {
  ei: string // entity_id
  ai?: string // area_id
  di?: string // device_id
  ic?: string // icon
  en?: string // name
  ec?: number // entity_category index
  hb?: boolean // hidden
  pl?: string // platform
  tk?: string // translation_key
  hn?: boolean // has_entity_name
}

export interface EntityRegistryDisplay {
  entity_categories: Record<number, string>
  entities: EntityRegistryDisplayEntry[]
}

export interface HassEvent<T = Record<string, unknown>> {
  event_type: string
  data: T
  origin: string
  time_fired: string
  context: HassContext
}

export interface StateChangedData {
  entity_id: string
  old_state: HassEntity | null
  new_state: HassEntity | null
}

export interface HassError {
  code: string
  message: string
  /** A key to translate `message` by, with the values for its `{placeholders}` (as HA sends them). */
  translation_key?: string
  translation_placeholders?: Record<string, string | number>
}

// ---- Wire messages ----
export type ServerMessage =
  | { type: 'auth_required'; ha_version: string }
  | { type: 'auth_ok'; ha_version: string }
  | { type: 'auth_invalid'; message: string }
  | { id: number; type: 'result'; success: true; result: unknown }
  | { id: number; type: 'result'; success: false; error: HassError }
  | { id: number; type: 'event'; event: unknown }
  | { id: number; type: 'pong' }

export type ClientCommand = { type: string; [key: string]: unknown }

/** Minimal WebSocket surface so the in-browser mock server can stand in for a real socket. */
export interface SocketLike {
  readonly readyState: number
  /** Text, or a binary frame (push-to-talk audio). */
  send(data: string | Uint8Array): void
  close(code?: number, reason?: string): void
  onopen: ((ev: unknown) => void) | null
  onmessage: ((ev: { data: string }) => void) | null
  onclose: ((ev: { code: number; reason: string }) => void) | null
  onerror: ((ev: unknown) => void) | null
}

export type SocketFactory = (url: string) => SocketLike

export const ERR_CONNECTION_LOST = 'connection_lost'
export const ERR_INVALID_AUTH = 'invalid_auth'
export const ERR_CANNOT_CONNECT = 'cannot_connect'
