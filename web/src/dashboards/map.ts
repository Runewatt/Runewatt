// The map card's geometry (docs/dashboards.md, "Map"). No map service: zones are drawn to scale
// around home, people and phones as markers on them, so where everyone is never leaves the
// home. Pure functions, so the card only measures and draws.
import type { HassEntities, HassEntity } from '@/ha/types'
import { domainOf, entityName, stateLabel } from '@/utils/entity'
import { locale, t, type Key } from '@/i18n'
import { LIST_DOMAINS } from '@/generated/dashboards'

export const MAP_DOMAINS: string[] = [...LIST_DOMAINS.map]

/** Farther than this from home, someone is shown at the edge with how far, not to scale. */
export const FAR_M = 25_000
/** The smallest stretch of ground the map shows, so one person at home isn't a blur. */
const MIN_SPAN_M = 400
/** Room around the edges, in pixels, for markers and labels. */
export const PAD_PX = 28

const M_PER_DEG_LAT = 110_574
const M_PER_DEG_LON = 111_320

export interface Zone {
  id: string
  name: string
  lat: number
  lon: number
  radius: number
  passive: boolean
  home: boolean
}
export interface Marker {
  id: string
  name: string
  kind: 'person' | 'tracker'
  lat: number
  lon: number
  /** GPS accuracy in meters, when the tracker says. */
  accuracy?: number
  /** Placed in its zone because it has no coordinates of its own. */
  inZone: boolean
  where: string
  picture?: string
}
export interface Unplaced {
  id: string
  name: string
  where: string
}

const num = (x: unknown): number | null => (typeof x === 'number' && Number.isFinite(x) ? x : typeof x === 'string' && x.trim() && Number.isFinite(Number(x)) ? Number(x) : null)
const coords = (e: HassEntity): { lat: number; lon: number } | null => {
  const lat = num(e.attributes.latitude)
  const lon = num(e.attributes.longitude)
  return lat !== null && lon !== null && Math.abs(lat) <= 90 && Math.abs(lon) <= 180 ? { lat, lon } : null
}

/** The zone a state names: `home`, or a zone by its name (person states are zone names). */
function zoneFor(state: string, entities: HassEntities): HassEntity | undefined {
  if (state === 'home') return entities['zone.home']
  const s = state.toLowerCase()
  return Object.values(entities).find((e) => e.entity_id.startsWith('zone.') && (entityName(e).toLowerCase() === s || e.entity_id === `zone.${s}`))
}

/** What the card's entities put on the map. */
export function placesOf(ids: string[], entities: HassEntities): { zones: Zone[]; markers: Marker[]; unplaced: Unplaced[] } {
  const zones: Zone[] = []
  const markers: Marker[] = []
  const unplaced: Unplaced[] = []
  for (const id of ids) {
    const e = entities[id]
    if (!e) continue
    const d = domainOf(id)
    const c = coords(e)
    if (d === 'zone') {
      if (c) zones.push({ id, name: entityName(e), ...c, radius: Math.max(1, num(e.attributes.radius) ?? 100), passive: e.attributes.passive === true, home: id === 'zone.home' })
      continue
    }
    if (d !== 'person' && d !== 'device_tracker') continue
    const where = stateLabel(e)
    const base = { id, name: entityName(e), kind: d === 'person' ? ('person' as const) : ('tracker' as const), where }
    const picture = homePath(e.attributes.entity_picture)
    if (c) {
      const acc = num(e.attributes.gps_accuracy)
      markers.push({ ...base, ...c, ...(acc !== null && acc > 0 ? { accuracy: acc } : {}), inZone: false, ...(picture ? { picture } : {}) })
      continue
    }
    const z = zoneFor(e.state, entities)
    const zc = z && coords(z)
    if (zc) markers.push({ ...base, ...zc, inZone: true, ...(picture ? { picture } : {}) })
    else unplaced.push({ id, name: base.name, where })
  }
  return { zones, markers, unplaced }
}

/** `p` when it is a path on the home's own server; a browser drops tabs and newlines and reads a backslash as /, so `//`-like paths lead elsewhere. */
export function homePath(p: unknown): string | undefined {
  return typeof p === 'string' && /^\/(?![/\\])/.test(p) && !/[\\\u0000-\u001f\u007f]/.test(p) ? p : undefined
}

/** Meters between two points (haversine). */
export function distanceM(a: { lat: number; lon: number }, b: { lat: number; lon: number }): number {
  const rad = Math.PI / 180
  const dLat = (b.lat - a.lat) * rad
  const dLon = (b.lon - a.lon) * rad
  const h = Math.sin(dLat / 2) ** 2 + Math.cos(a.lat * rad) * Math.cos(b.lat * rad) * Math.sin(dLon / 2) ** 2
  return 2 * 6_371_000 * Math.asin(Math.min(1, Math.sqrt(h)))
}

const COMPASS: Key[] = ['mp.n', 'mp.ne', 'mp.e', 'mp.se', 'mp.s', 'mp.sw', 'mp.w', 'mp.nw']
/** Degrees clockwise from north, from a to b. */
export function bearing(a: { lat: number; lon: number }, b: { lat: number; lon: number }): number {
  const rad = Math.PI / 180
  const y = Math.sin((b.lon - a.lon) * rad) * Math.cos(b.lat * rad)
  const x = Math.cos(a.lat * rad) * Math.sin(b.lat * rad) - Math.sin(a.lat * rad) * Math.cos(b.lat * rad) * Math.cos((b.lon - a.lon) * rad)
  return ((Math.atan2(y, x) / rad) + 360) % 360
}
export const compass = (deg: number) => t(COMPASS[Math.round(deg / 45) % 8]!)

/** A distance in the home's units: meters and kilometers, or feet and miles. */
export function formatDistance(m: number, imperial: boolean): string {
  const r = (x: number) => x.toLocaleString(locale.value, { maximumFractionDigits: x < 10 ? 1 : 0 })
  if (imperial) {
    const ft = m / 0.3048
    return ft < 1000 ? `${Math.round(ft / 10) * 10 || Math.round(ft)} ft` : `${r(m / 1609.344)} mi`
  }
  return m < 1000 ? `${Math.round(m / 10) * 10 || Math.round(m)} m` : `${r(m / 1000)} km`
}

/** A round length for the scale bar, at most `maxM` meters, in the home's units. */
export function scaleBar(maxM: number, imperial: boolean): { m: number; label: string } {
  const unit = imperial ? (maxM >= 1609.344 ? 1609.344 : 0.3048) : maxM >= 1000 ? 1000 : 1
  const inUnits = maxM / unit
  const p = 10 ** Math.floor(Math.log10(inUnits))
  const step = [5, 2, 1].map((k) => k * p).find((x) => x <= inUnits) ?? p
  const m = step * unit
  return { m, label: imperial ? (unit === 0.3048 ? `${step} ft` : `${step} mi`) : unit === 1 ? `${step} m` : `${step} km` }
}

export interface Placed<T> {
  item: T
  x: number
  y: number
}
export interface Far {
  marker: Marker
  x: number
  y: number
  /** How far from the center, in words, with the direction. */
  away: string
}
export interface MapView {
  center: { lat: number; lon: number }
  /** Meters per pixel. */
  scale: number
  zones: (Placed<Zone> & { r: number })[]
  markers: (Placed<Marker> & { r: number })[]
  far: Far[]
}

/**
 * Lay the places out in a w×h box: centered on home (or the first place), at a scale that fits
 * every zone and everyone nearby, with anyone farther than FAR_M at the edge toward them.
 */
export function layout(zones: Zone[], markers: Marker[], w: number, h: number, imperial = false): MapView | null {
  const all = [...zones, ...markers]
  if (!all.length || w <= 0 || h <= 0) return null
  const anchor = zones.find((z) => z.home) ?? all[0]!
  const near = markers.filter((m) => distanceM(anchor, m) <= FAR_M)
  const farOnes = markers.filter((m) => distanceM(anchor, m) > FAR_M)
  const nearZones = zones.filter((z) => distanceM(anchor, z) <= FAR_M)
  const cos = Math.cos((anchor.lat * Math.PI) / 180)
  const toM = (p: { lat: number; lon: number }) => ({ x: (p.lon - anchor.lon) * cos * M_PER_DEG_LON, y: (p.lat - anchor.lat) * M_PER_DEG_LAT })

  // The bounds, in meters east and north of the anchor.
  let [minX, maxX, minY, maxY] = [0, 0, 0, 0]
  const grow = (x: number, y: number, r: number) => {
    minX = Math.min(minX, x - r)
    maxX = Math.max(maxX, x + r)
    minY = Math.min(minY, y - r)
    maxY = Math.max(maxY, y + r)
  }
  for (const z of nearZones) {
    const p = toM(z)
    grow(p.x, p.y, z.radius)
  }
  for (const m of near) {
    const p = toM(m)
    grow(p.x, p.y, 0)
  }
  const cx = (minX + maxX) / 2
  const cy = (minY + maxY) / 2
  const spanX = Math.max(maxX - minX, MIN_SPAN_M)
  const spanY = Math.max(maxY - minY, MIN_SPAN_M)
  const innerW = Math.max(w - 2 * PAD_PX, 1)
  const innerH = Math.max(h - 2 * PAD_PX, 1)
  const scale = Math.max(spanX / innerW, spanY / innerH)
  const px = (p: { lat: number; lon: number }) => {
    const m = toM(p)
    return { x: w / 2 + (m.x - cx) / scale, y: h / 2 - (m.y - cy) / scale }
  }
  const center = { lat: anchor.lat + cy / M_PER_DEG_LAT, lon: anchor.lon + cx / (cos * M_PER_DEG_LON) }

  const placedMarkers = spread(near.map((m) => ({ item: m, ...px(m), r: m.accuracy ? m.accuracy / scale : 0 })))
  const far = farOnes.map((m) => {
    const deg = bearing(center, m)
    const e = edge(w, h, deg)
    return { marker: m, ...e, away: t('mp.away', { distance: formatDistance(distanceM(center, m), imperial), dir: compass(deg) }) }
  })
  return {
    center,
    scale,
    zones: nearZones.map((z) => ({ item: z, ...px(z), r: z.radius / scale })),
    markers: placedMarkers,
    far,
  }
}

/** Where a line from the box's center at `deg` (clockwise from north) meets its padded edge. */
function edge(w: number, h: number, deg: number): { x: number; y: number } {
  const rad = (deg * Math.PI) / 180
  const dx = Math.sin(rad)
  const dy = -Math.cos(rad)
  const hw = w / 2 - PAD_PX
  const hh = h / 2 - PAD_PX
  const t = Math.min(dx ? hw / Math.abs(dx) : Infinity, dy ? hh / Math.abs(dy) : Infinity)
  return { x: w / 2 + dx * t, y: h / 2 + dy * t }
}

/** Markers within a marker's width of each other fan out around their middle, so each can be tapped. */
function spread<T extends { x: number; y: number }>(items: T[]): T[] {
  const CLOSE = 26
  const groups: T[][] = []
  for (const it of items) {
    const g = groups.find((g) => Math.hypot(g[0]!.x - it.x, g[0]!.y - it.y) < CLOSE)
    if (g) g.push(it)
    else groups.push([it])
  }
  return groups.flatMap((g) => {
    if (g.length === 1) return g
    const mx = g.reduce((s, i) => s + i.x, 0) / g.length
    const my = g.reduce((s, i) => s + i.y, 0) / g.length
    const r = CLOSE / (2 * Math.sin(Math.PI / g.length))
    return g.map((it, i) => ({ ...it, x: mx + r * Math.sin((2 * Math.PI * i) / g.length), y: my - r * Math.cos((2 * Math.PI * i) / g.length) }))
  })
}

/** A person's initials, for a marker without a picture. */
export function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean)
  return ((words[0]?.[0] ?? '?') + (words.length > 1 ? words.at(-1)![0]! : '')).toUpperCase()
}
