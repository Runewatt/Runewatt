// The floor plan card's pure parts: its limits (written from the server's,
// dashboard_floorplan.rs), where things go on the picture, how a device looks on
// it and how a room is tinted. Positions are fractions of the picture (0 to 1 from its left and
// top edge), so a plan scales to any card size.
import type { HassEntity } from '@/ha/types'
import type { IconName } from '@/components/icons'
import { brightnessPct, domainOf, iconFor, isActive, lightColor } from '@/utils/entity'
import type { Card, PlanItem, PlanRoom } from './types'
import * as rules from '@/generated/dashboards'

export const MAX_PLAN_ITEMS = rules.MAX_PLAN_ITEMS
export const MAX_PLAN_ROOMS = rules.MAX_PLAN_ROOMS
export const MAX_ROOM_POINTS = rules.MAX_ROOM_POINTS
export const MAX_ITEM_LABEL_LEN = rules.MAX_ITEM_LABEL_LEN
export const ITEM_SHOWS = rules.ITEM_SHOWS
export const ROOM_TINTS = rules.ROOM_TINTS
export const IMAGE_KINDS = rules.IMAGE_KINDS
/** How wide the whole plan is in the real home, in meters: the limits, and what's drawn until it's set. */
export const PLAN_WIDTH_M = rules.PLAN_WIDTH_M
export const DEFAULT_WIDTH_M = 12
/** Doors, windows and furniture on one plan (what kinds there are: plan3d/elements.json). */
export const MAX_OPENINGS = rules.MAX_OPENINGS
export const MAX_FURNITURE = rules.MAX_FURNITURE
export const ROOM_FLOORS = rules.ROOM_FLOORS
/** How far the arrow keys move a device or a corner: a step, and a big step with Shift. */
export const NUDGE = 0.01
export const BIG_NUDGE = 0.05
/** The zoom steps a plan offers (pinching is the browser's own page zoom). */
export const ZOOMS = [1, 1.5, 2, 3] as const

/** A fraction kept to four places, inside the picture. */
export function frac(n: number): number {
  if (!Number.isFinite(n)) return 0
  return Math.round(Math.min(1, Math.max(0, n)) * 10000) / 10000
}

/** Where a pointer is on the picture, as fractions of it. */
export function pointAt(rect: { left: number; top: number; width: number; height: number }, clientX: number, clientY: number): [number, number] {
  if (rect.width <= 0 || rect.height <= 0) return [0.5, 0.5]
  return [frac((clientX - rect.left) / rect.width), frac((clientY - rect.top) / rect.height)]
}

/** The arrow keys' move: `[dx, dy]`, or null for any other key. */
export function arrowStep(key: string, shift: boolean): [number, number] | null {
  const s = shift ? BIG_NUDGE : NUDGE
  switch (key) {
    case 'ArrowLeft':
      return [-s, 0]
    case 'ArrowRight':
      return [s, 0]
    case 'ArrowUp':
      return [0, -s]
    case 'ArrowDown':
      return [0, s]
    default:
      return null
  }
}

/** A polygon's corners for an SVG drawn over the picture in a 0–100 box. */
export function svgPoints(points: [number, number][]): string {
  return points.map(([x, y]) => `${frac(x) * 100},${frac(y) * 100}`).join(' ')
}

/** The middle of a room's outline (the mean of its corners), for its name. */
export function centroid(points: [number, number][]): [number, number] {
  if (!points.length) return [0.5, 0.5]
  const sx = points.reduce((a, p) => a + p[0], 0)
  const sy = points.reduce((a, p) => a + p[1], 0)
  return [frac(sx / points.length), frac(sy / points.length)]
}

/** A new room: a square of a fifth of the picture around a point, kept inside it. */
export function squareAround(x: number, y: number, size = 0.2): [number, number][] {
  const h = size / 2
  const cx = Math.min(1 - h, Math.max(h, x))
  const cy = Math.min(1 - h, Math.max(h, y))
  return [
    [frac(cx - h), frac(cy - h)],
    [frac(cx + h), frac(cy - h)],
    [frac(cx + h), frac(cy + h)],
    [frac(cx - h), frac(cy + h)],
  ]
}

/** How far a wall may bulge, against half its length: 1 is a half circle. */
export const MAX_CURVE = rules.MAX_CURVE

/** A room's outline with its curved walls drawn as short straight ones. `ratio` is the picture's
 *  shape (width over height): a curve is round in the home, not on a stretched picture. `from` says
 *  which wall each point starts. */
export function outline(room: Pick<PlanRoom, 'points' | 'curves'>, ratio = 1): { points: [number, number][]; from: number[] } {
  const points: [number, number][] = []
  const from: number[] = []
  const r = ratio > 0 && Number.isFinite(ratio) ? ratio : 1
  // Which way round the corners were drawn: a wall bulges out of the room either way.
  const turn = room.points.reduce((a, [x, y], i) => {
    const [nx, ny] = room.points[(i + 1) % room.points.length]!
    return a + x * ny - nx * y
  }, 0)
  room.points.forEach((a, i) => {
    points.push(a)
    from.push(i)
    const c = room.curves?.[i] ?? 0
    if (Math.abs(c) < 0.01) return
    const b = room.points[(i + 1) % room.points.length]!
    const [ax, ay, bx, by] = [a[0] * r, a[1], b[0] * r, b[1]]
    const half = Math.hypot(bx - ax, by - ay) / 2
    if (!half) return
    // The circle through both ends that stands off the straight line by `c` times half of it.
    const h = Math.abs(c) * half
    const R = (half * half + h * h) / (2 * h)
    const sweep = 2 * Math.asin(Math.min(1, half / R))
    const [ux, uy] = [(bx - ax) / (2 * half), (by - ay) / (2 * half)]
    const out = (turn > 0 ? 1 : -1) * Math.sign(c)
    const [nx, ny] = [uy * out, -ux * out]
    const steps = Math.max(2, Math.ceil(sweep / 0.16))
    for (let k = 1; k < steps; k++) {
      const t = -sweep / 2 + (sweep * k) / steps
      const along = R * Math.sin(t)
      const off = R * Math.cos(t) - (R - h)
      const [mx, my] = [(ax + bx) / 2 + ux * along + nx * off, (ay + by) / 2 + uy * along + ny * off]
      points.push([mx / r, my])
      from.push(i)
    }
  })
  return { points, from }
}

/** A corner added halfway along the edge after corner `i`. */
export function splitEdge(points: [number, number][], i: number): [number, number][] {
  if (points.length >= MAX_ROOM_POINTS || !points.length) return points
  const a = points[i]!
  const b = points[(i + 1) % points.length]!
  const mid: [number, number] = [frac((a[0] + b[0]) / 2), frac((a[1] + b[1]) / 2)]
  return [...points.slice(0, i + 1), mid, ...points.slice(i + 1)]
}

/** What an item does on a plan, as the card a TapSurface takes: its entity stands in for a
 *  button card's, so a light toggles and anything else opens its details unless it says. */
export function itemCard(cardId: string, index: number, item: PlanItem, name: string): Card {
  const c: Card = { id: `${cardId}-${index}`, type: 'button', entity: item.entity, title: name }
  if (item.tap_action) c.tap_action = item.tap_action
  if (item.hold_action) c.hold_action = item.hold_action
  return c
}

export interface ItemLook {
  icon: IconName
  /** On, open, detecting: drawn in the accent (a light in its own color). */
  on: boolean
  /** A light that's on: the color it shines in, and how bright, 0 to 1. */
  glow: string | null
  level: number
  /** A reading worth showing on the plan without asking (a sensor's value). */
  reading: boolean
}

/** How a device looks on the plan. */
export function itemLook(e: HassEntity | undefined, icon?: string): ItemLook {
  if (!e) return { icon: (icon as IconName) || 'alert', on: false, glow: null, level: 0, reading: false }
  const d = domainOf(e.entity_id)
  const glow = lightColor(e)
  return {
    icon: (icon as IconName) || iconFor(e),
    on: isActive(e),
    glow,
    level: glow ? Math.max(0.15, brightnessPct(e) / 100) : 0,
    reading: d === 'sensor' || d === 'number' || d === 'input_number' || d === 'weather' || d === 'climate',
  }
}

export interface RoomTint {
  kind: 'none' | 'lights' | 'motion' | 'heat' | 'cool'
  /** How strong the tint is, 0 to 1. */
  strength: number
  /** What the tint says, for the room's name: "2 lights on", "Motion", "22.5°". */
  temperature?: number
  unit?: string
}

const isTemp = (e: HassEntity) => domainOf(e.entity_id) === 'sensor' && e.attributes.device_class === 'temperature' && Number.isFinite(Number(e.state))
const isMotion = (e: HassEntity) => domainOf(e.entity_id) === 'binary_sensor' && ['motion', 'occupancy', 'presence'].includes(String(e.attributes.device_class ?? ''))

/** A room's tint from the devices in its area: its lights, motion in it, or its warmth (a
 *  comfortable room is clear; colder turns it cool, warmer turns it warm, more the further
 *  out). */
export function roomTint(room: PlanRoom, members: HassEntity[]): RoomTint {
  const tint = room.tint ?? 'lights'
  if (tint === 'none') return { kind: 'none', strength: 0 }
  if (tint === 'lights') {
    const lights = members.filter((e) => domainOf(e.entity_id) === 'light')
    const lit = lights.filter((e) => e.state === 'on')
    if (!lit.length) return { kind: 'none', strength: 0 }
    const bright = lit.reduce((a, e) => a + brightnessPct(e), 0) / lit.length / 100
    return { kind: 'lights', strength: Math.max(0.35, bright) }
  }
  if (tint === 'motion') {
    return members.some((e) => isMotion(e) && e.state === 'on') ? { kind: 'motion', strength: 1 } : { kind: 'none', strength: 0 }
  }
  const temps = members.filter(isTemp)
  if (!temps.length) return { kind: 'none', strength: 0 }
  const value = temps.reduce((a, e) => a + Number(e.state), 0) / temps.length
  const unit = String(temps[0]!.attributes.unit_of_measurement ?? '°C')
  const c = /F/i.test(unit) ? ((value - 32) * 5) / 9 : value
  const out = { temperature: Math.round(value * 10) / 10, unit }
  // 19–23 °C is comfortable; the tint reaches full strength 6 °C past either end.
  if (c > 23) return { kind: 'heat', strength: Math.min(1, (c - 23) / 6), ...out }
  if (c < 19) return { kind: 'cool', strength: Math.min(1, (19 - c) / 6), ...out }
  return { kind: 'none', strength: 0, ...out }
}

/** Entities worth placing on a plan, those in the floor's rooms first. */
export function placeable(list: HassEntity[], areaOf: (id: string) => string | undefined, floorAreas: Set<string> | null): HassEntity[] {
  const skip = new Set(['person', 'zone', 'sun', 'update', 'automation', 'tts', 'stt', 'conversation', 'event', 'todo', 'calendar', 'weather', 'image'])
  const ok = list.filter((e) => !skip.has(domainOf(e.entity_id)))
  if (!floorAreas) return ok
  const on = (e: HassEntity) => floorAreas.has(areaOf(e.entity_id) ?? '')
  return [...ok.filter(on), ...ok.filter((e) => !on(e))]
}

/** A starting plan: a room for each area, laid side by side in rows that fill the picture and
 *  share their walls, the way a plan is drawn. Each is a rectangle to drag into shape. */
export function layoutRooms(areas: string[]): PlanRoom[] {
  const list = areas.slice(0, MAX_PLAN_ROOMS)
  if (!list.length) return []
  const cols = Math.ceil(Math.sqrt(list.length * (4 / 3)))
  const rows = Math.ceil(list.length / cols)
  const [m, h] = [0.04, (1 - 0.08) / rows]
  const out: PlanRoom[] = []
  for (let r = 0; r < rows; r++) {
    const inRow = list.slice(r * cols, (r + 1) * cols)
    const w = (1 - 2 * m) / inRow.length
    inRow.forEach((area, i) => {
      const [x0, y0] = [m + i * w, m + r * h]
      out.push({ area, points: [[frac(x0), frac(y0)], [frac(x0 + w), frac(y0)], [frac(x0 + w), frac(y0 + h)], [frac(x0), frac(y0 + h)]] })
    })
  }
  return out
}
