// Settings › Zones: the zone editor's geometry and checks (docs/people.md, "Zones"). The
// schematic is drawn here with no map service: the page may only load images from the home's
// own server, so there are no street tiles. Pure functions, so the page only measures and draws.
import type { HassEntities } from '@/ha/types'
import { entityName } from '@/utils/entity'

/** A zone as `zone/list` gives it. */
export interface ZoneItem {
  id: string
  name: string
  icon?: string | null
  latitude: number
  longitude: number
  radius: number
  passive: boolean
}

/** The editor's fields, as typed: strings until saved. */
export interface ZoneDraft {
  name: string
  icon: string
  latitude: string
  longitude: string
  radius: number
  passive: boolean
}

/** The server's bounds (zone.rs). */
export const MIN_RADIUS = 1
export const MAX_RADIUS = 100_000
export const MAX_NAME = 64
export const DEFAULT_RADIUS = 100
/** Names the home zone and trackers' own states already mean. */
const RESERVED = ['home', 'not_home', 'unknown', 'unavailable']

const M_PER_DEG_LAT = 110_574
const M_PER_DEG_LON = 111_320

export const clampRadius = (m: number) => Math.round(Math.min(MAX_RADIUS, Math.max(MIN_RADIUS, Number.isFinite(m) ? m : DEFAULT_RADIUS)))

const coord = (s: string, max: number): number | null => {
  const t = s.trim()
  if (!t) return null
  const n = Number(t)
  return Number.isFinite(n) && Math.abs(n) <= max ? n : null
}
export const latOf = (d: ZoneDraft) => coord(d.latitude, 90)
export const lonOf = (d: ZoneDraft) => coord(d.longitude, 180)

export type DraftProblem = 'name' | 'name_reserved' | 'name_taken' | 'latitude' | 'longitude' | 'radius'

/** What stops the draft from saving, if anything. `others` are the other zones' names. */
export function problem(d: ZoneDraft, others: string[]): DraftProblem | null {
  const name = d.name.trim()
  if (!name || [...name].length > MAX_NAME || /[\u0000-\u001f\u007f]/.test(name)) return 'name'
  if (RESERVED.includes(name.toLowerCase())) return 'name_reserved'
  if (others.some((o) => o.toLowerCase() === name.toLowerCase())) return 'name_taken'
  if (latOf(d) === null) return 'latitude'
  if (lonOf(d) === null) return 'longitude'
  if (!(d.radius >= MIN_RADIUS && d.radius <= MAX_RADIUS)) return 'radius'
  return null
}

/** The message `zone/create` or `zone/update` sends for a draft that has no problem. */
export function fields(d: ZoneDraft): Record<string, unknown> {
  return {
    name: d.name.trim(),
    icon: d.icon.trim() || null,
    latitude: latOf(d),
    longitude: lonOf(d),
    radius: clampRadius(d.radius),
    passive: d.passive,
  }
}

export const draftOf = (z: ZoneItem): ZoneDraft => ({
  name: z.name,
  icon: z.icon ?? '',
  latitude: String(z.latitude),
  longitude: String(z.longitude),
  radius: z.radius,
  passive: z.passive,
})

/** A coordinate as typed into the editor: six places is about 10 cm. */
export const coordText = (n: number) => String(Math.round(n * 1e6) / 1e6)

export interface Located {
  id: string
  name: string
  lat: number
  lon: number
}

const num = (x: unknown): number | null => (typeof x === 'number' && Number.isFinite(x) ? x : typeof x === 'string' && x.trim() && Number.isFinite(Number(x)) ? Number(x) : null)
const located = (entities: HassEntities, domain: string): Located[] =>
  Object.values(entities)
    .filter((e) => e.entity_id.startsWith(`${domain}.`))
    .flatMap((e) => {
      const lat = num(e.attributes.latitude)
      const lon = num(e.attributes.longitude)
      return lat !== null && lon !== null && Math.abs(lat) <= 90 && Math.abs(lon) <= 180 ? [{ id: e.entity_id, name: entityName(e), lat, lon }] : []
    })
    .sort((a, b) => a.name.localeCompare(b.name))

/** People with coordinates of their own, for "Use where someone is". */
export const peopleWithLocation = (entities: HassEntities) => located(entities, 'person')

export interface NearZone extends Located {
  radius: number
}
/** Every `zone.*` with coordinates (the home zone and plugins' too), to draw faintly. */
export const zonesOnMap = (entities: HassEntities): NearZone[] =>
  located(entities, 'zone').map((z) => ({ ...z, radius: Math.max(1, num(entities[z.id]?.attributes.radius) ?? DEFAULT_RADIUS) }))

/** The schematic's scale, in meters per pixel: the zone's circle fills `share` of the half-width. */
export const fitScale = (radius: number, halfPx: number, share = 0.55) => clampRadius(radius) / (halfPx * share)

/** Where `p` lands, in pixels from the center, at `mPerPx` (flat-earth, fine at a town's size). */
export function project(center: { lat: number; lon: number }, p: { lat: number; lon: number }, mPerPx: number): { x: number; y: number } {
  const x = ((p.lon - center.lon) * M_PER_DEG_LON * Math.cos((center.lat * Math.PI) / 180)) / mPerPx
  const y = (-(p.lat - center.lat) * M_PER_DEG_LAT) / mPerPx
  return { x, y }
}

/** The radius a drag handle `dx`, `dy` pixels from the center means. */
export const radiusAt = (dx: number, dy: number, mPerPx: number) => clampRadius(Math.hypot(dx, dy) * mPerPx)

/** The next radius for an arrow or page key on the radius handle, or null for other keys. */
export function radiusKey(key: string, radius: number): number | null {
  const step = Math.max(1, Math.round(radius * 0.1))
  switch (key) {
    case 'ArrowRight':
    case 'ArrowUp':
      return clampRadius(radius + step)
    case 'ArrowLeft':
    case 'ArrowDown':
      return clampRadius(radius - step)
    case 'PageUp':
      return clampRadius(radius * 2)
    case 'PageDown':
      return clampRadius(radius / 2)
    case 'Home':
      return MIN_RADIUS
    case 'End':
      return MAX_RADIUS
    default:
      return null
  }
}
