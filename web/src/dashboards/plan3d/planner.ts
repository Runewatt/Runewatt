// The floor planner's pure parts (FloorPlanner.vue): snapping corners and walls into line, bending
// walls, sliding doors and windows along them, and measuring. Everything works in meters on the plan,
// with 0, 0 at the picture's top left, and is kept as fractions of the picture on the card.
import { MAX_CURVE, frac, outline } from '../floorplan'
import type { PlanElement, PlanRoom } from '../types'
import { kindOf, valuesOf } from './elements'
import { chordAt } from './geometry'
import { lookOf } from './furniture'

export type XY = [number, number]
/** The plan's size in meters. */
export interface Size {
  w: number
  d: number
}
export const toM = (s: Size, [x, y]: XY): XY => [x * s.w, y * s.d]
export const toF = (s: Size, [x, y]: XY): XY => [frac(x / s.w), frac(y / s.d)]

const dist = (a: XY, b: XY) => Math.hypot(a[0] - b[0], a[1] - b[1])

export interface Snapped {
  at: XY
  /** The lines it fell into step with, to draw: across at y, down at x. */
  x?: number
  y?: number
}
/** A dragged corner, moved onto another corner within `reach`, else into line with others. */
export function snap(p: XY, corners: XY[], reach: number): Snapped {
  let best: XY | null = null
  for (const c of corners) if (dist(p, c) < reach && (!best || dist(p, c) < dist(p, best))) best = c
  if (best) return { at: [best[0], best[1]], x: best[0], y: best[1] }
  const out: Snapped = { at: [p[0], p[1]] }
  for (const axis of [0, 1] as const) {
    let near: number | null = null
    for (const c of corners) if (Math.abs(c[axis] - p[axis]) < reach * 0.7 && (near === null || Math.abs(c[axis] - p[axis]) < Math.abs(near - p[axis]))) near = c[axis]
    if (near === null) continue
    out.at[axis] = near
    if (axis === 0) out.x = near
    else out.y = near
  }
  return out
}

/** Every room's corner at the same spot as one: neighbors share their corners, and move together. */
export function sharedCorners(rooms: PlanRoom[], room: number, corner: number): [room: number, corner: number][] {
  const p = rooms[room]?.points[corner]
  if (!p) return []
  return rooms.flatMap((r, i) => r.points.flatMap((q, j) => (Math.abs(q[0] - p[0]) < 0.003 && Math.abs(q[1] - p[1]) < 0.003 ? [[i, j] as [number, number]] : [])))
}
/** The other rooms' walls between the same two corners as one. */
export function sharedWalls(rooms: PlanRoom[], room: number, wall: number): [room: number, wall: number][] {
  const r = rooms[room]
  if (!r) return []
  const near = (a: XY, b: XY) => Math.abs(a[0] - b[0]) < 0.003 && Math.abs(a[1] - b[1]) < 0.003
  const [a, b] = [r.points[wall]!, r.points[(wall + 1) % r.points.length]!]
  return rooms.flatMap((o, i) =>
    i === room
      ? []
      : o.points.flatMap((p, j) => {
          const q = o.points[(j + 1) % o.points.length]!
          return (near(p, a) && near(q, b)) || (near(p, b) && near(q, a)) ? [[i, j] as [number, number]] : []
        }),
  )
}

/** Sets how a wall bulges, and its neighbor's side of it the other way. */
export function bend(rooms: PlanRoom[], room: number, wall: number, curve: number) {
  const c = Math.round(Math.min(MAX_CURVE, Math.max(-MAX_CURVE, curve)) * 100) / 100
  const set = (r: PlanRoom, i: number, v: number) => {
    const list = r.points.map((_, k) => r.curves?.[k] ?? 0)
    list[i] = v === 0 ? 0 : v
    if (list.some((n) => n !== 0)) r.curves = list
    else delete r.curves
  }
  if (!rooms[room]) return
  set(rooms[room], wall, c)
  for (const [i, j] of sharedWalls(rooms, room, wall)) set(rooms[i]!, j, -c)
}

const turnOf = (pts: XY[]) => pts.reduce((a, [x, y], i) => a + x * pts[(i + 1) % pts.length]![1] - pts[(i + 1) % pts.length]![0] * y, 0)

/** The middle of a wall as it's bent: where the handle that bends it sits. */
export function wallMiddle(r: PlanRoom, wall: number, s: Size): XY {
  const pts = r.points.map((p) => toM(s, p))
  const [a, b] = [pts[wall]!, pts[(wall + 1) % pts.length]!]
  const len = dist(a, b) || 1
  const out = turnOf(pts) > 0 ? 1 : -1
  const off = ((r.curves?.[wall] ?? 0) * len) / 2
  return [(a[0] + b[0]) / 2 + ((b[1] - a[1]) / len) * out * off, (a[1] + b[1]) / 2 - ((b[0] - a[0]) / len) * out * off]
}
/** The curve that puts a wall's middle at `p`; straight again when it's nearly so. */
export function curveTo(r: PlanRoom, wall: number, s: Size, p: XY): number {
  const pts = r.points.map((q) => toM(s, q))
  const [a, b] = [pts[wall]!, pts[(wall + 1) % pts.length]!]
  const len = dist(a, b) || 1
  const out = turnOf(pts) > 0 ? 1 : -1
  const off = ((p[0] - (a[0] + b[0]) / 2) * (b[1] - a[1]) - (p[1] - (a[1] + b[1]) / 2) * (b[0] - a[0])) / len
  const c = (off * out * 2) / len
  return Math.abs(c) < 0.05 ? 0 : Math.min(MAX_CURVE, Math.max(-MAX_CURVE, c))
}

/** A corner more or less keeps the other walls' curves. */
export function addCorner(r: PlanRoom, wall: number) {
  const [a, b] = [r.points[wall]!, r.points[(wall + 1) % r.points.length]!]
  r.points.splice(wall + 1, 0, [frac((a[0] + b[0]) / 2), frac((a[1] + b[1]) / 2)])
  if (r.curves) {
    r.curves[wall] = 0
    r.curves.splice(wall + 1, 0, 0)
    if (!r.curves.some(Boolean)) delete r.curves
  }
}
export function dropCorner(r: PlanRoom, corner: number) {
  if (r.points.length <= 3) return
  r.points.splice(corner, 1)
  if (!r.curves) return
  r.curves.splice(corner, 1)
  if (!r.curves.some(Boolean)) delete r.curves
}

export interface Spot {
  at: XY
  /** The wall's direction there, in degrees clockwise on the plan. */
  angle: number
  dist: number
  /** How far the wall bends out behind something set across it. */
  bow: number
}
/** The nearest point to `p` on any room's walls, curved ones too. Something `width` wide sits straight
 *  across a curve, as it will in 3D. */
export function onWall(rooms: PlanRoom[], s: Size, p: XY, width = 0): Spot | null {
  let best: Spot | null = null
  for (const r of rooms) {
    if (r.open) continue
    const pts = outline(r, s.w / s.d).points.map((q) => toM(s, q))
    pts.forEach((a, i) => {
      const b = pts[(i + 1) % pts.length]!
      const [dx, dy] = [b[0] - a[0], b[1] - a[1]]
      const l2 = dx * dx + dy * dy
      if (!l2) return
      const t = Math.min(1, Math.max(0, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2))
      const at: XY = [a[0] + dx * t, a[1] + dy * t]
      const d = dist(at, p)
      if (best && d >= best.dist) return
      const set = width ? chordAt(pts, i, at, width) : { at, dir: [dx, dy], bow: 0 }
      best = { at: set.at, angle: (Math.atan2(set.dir[1]!, set.dir[0]!) * 180) / Math.PI, dist: d, bow: set.bow }
    })
  }
  return best
}

/** How long a wall is, in meters: along the curve when it's bent. */
export function wallLength(r: PlanRoom, wall: number, s: Size): number {
  const { points, from } = outline(r, s.w / s.d)
  let sum = 0
  points.forEach((p, i) => {
    if (from[i] === wall) sum += dist(toM(s, p), toM(s, points[(i + 1) % points.length]!))
  })
  return sum
}

/** A piece of furniture's size on the floor, in meters. */
export function footprintOf(e: PlanElement): Size {
  const [w, , d] = lookOf(e).size
  return { w, d }
}

/** Furniture dragged near a wall stands against it, its back to it. */
export function againstWall(rooms: PlanRoom[], s: Size, e: PlanElement, p: XY, reach = 0.25): { at: XY; turn: number } | null {
  if (e.kind === 'rug') return null
  const spot = onWall(rooms, s, p)
  if (!spot) return null
  const { d } = footprintOf(e)
  const gap = d / 2 + 0.08
  if (Math.abs(spot.dist - gap) > reach || spot.dist < 0.02) return null
  const [nx, ny] = [(p[0] - spot.at[0]) / spot.dist, (p[1] - spot.at[1]) / spot.dist]
  // Facing away from the wall: 0 is down the plan, turning clockwise.
  const turn = Math.round((Math.atan2(-nx, ny) * 180) / Math.PI + 360) % 360
  return { at: [spot.at[0] + nx * gap, spot.at[1] + ny * gap], turn }
}

/** How far down the turn handle points a piece: degrees from its middle to `p`, in steps of 15 unless `free`. */
export function turnTo(mid: XY, p: XY, free: boolean): number {
  const deg = (Math.atan2(-(p[0] - mid[0]), p[1] - mid[1]) * 180) / Math.PI
  const step = free ? 1 : 15
  return ((Math.round(deg / step) * step) % 360 + 360) % 360
}

// ---- lengths as people say them ----

const FOOT = 0.3048
export type Unit = 'm' | 'ft'
/** Settings that are lengths, shown in the home's own unit. */
export const LENGTHS = new Set(['width', 'depth', 'height', 'length', 'sill', 'lift'])
export const shown = (m: number, unit: Unit): number => Math.round((unit === 'ft' ? m / FOOT : m) * 100) / 100
export const meters = (n: number, unit: Unit): number => Math.round((unit === 'ft' ? n * FOOT : n) * 1000) / 1000

/** The plan's whole width when a stretch now `length` meters long is really `real`. */
export function rescaled(widthM: number, length: number, real: number): number {
  if (!(length > 0) || !(real > 0)) return widthM
  return Math.round(Math.min(100, Math.max(3, (widthM * real) / length)) * 100) / 100
}

/** The settings worth showing for what an element now is (a hinged door has no use for panels). */
export function settingsOf(group: 'opening' | 'body' | 'furniture', e: { kind: string; style?: string }): string[] {
  const v = valuesOf(group, e as PlanElement)
  const keys = Object.keys(kindOf(group, e.kind).params)
  const drop = new Set<string>()
  if (e.kind === 'door') {
    if (v.way !== 'sliding' && v.way !== 'folding') drop.add('panels')
    if (v.way === 'double' || v.way === 'garage') drop.add('side')
    if (v.way === 'garage') drop.add('swing')
  }
  if (e.kind === 'window' && v.shade === 'none') drop.add('color')
  if (e.kind === 'lamp') {
    const wall = v.fixture === 'wall' || v.fixture === 'strip'
    if (wall) for (const k of ['count', 'turn']) drop.add(k)
    if (v.fixture === 'strip') for (const k of ['shape', 'size']) drop.add(k)
    else if (!((v.count as number) > 1)) for (const k of ['length', 'turn']) drop.add(k)
  }
  return keys.filter((k) => !drop.has(k))
}

// ---- undo ----

/** The last versions of a plan, as text. */
export class History {
  private past: string[] = []
  private future: string[] = []
  constructor(private now: string) {}
  get canUndo() {
    return this.past.length > 0
  }
  get canRedo() {
    return this.future.length > 0
  }
  push(next: string) {
    if (next === this.now) return
    this.past.push(this.now)
    if (this.past.length > 100) this.past.shift()
    this.now = next
    this.future = []
  }
  undo(): string | null {
    const to = this.past.pop()
    if (to === undefined) return null
    this.future.push(this.now)
    return (this.now = to)
  }
  redo(): string | null {
    const to = this.future.pop()
    if (to === undefined) return null
    this.past.push(this.now)
    return (this.now = to)
  }
}

// ---- how a door or window looks from the front ----

export interface Pane {
  x: number
  y: number
  width: number
  height: number
  fill: string
}
/** A door, window or gap from the front, standing on y 0, for the shelf it's picked from. */
export function frontView(kind: string, style?: string): { w: number; h: number; parts: Pane[] } {
  const v = valuesOf('opening', { kind, style } as PlanElement)
  const w = v.width as number
  const h = 2.1
  const glass = '#bfe0ee'
  if (kind === 'gap') return { w, h, parts: [{ x: -w / 2, y: -h, width: w, height: h, fill: 'none' }] }
  const frame = v.frame as string
  const sill = kind === 'window' ? (v.sill as number) : 0
  const tall = h - sill
  const parts: Pane[] = [{ x: -w / 2, y: -h, width: w, height: tall, fill: frame }]
  const n = v.way === 'double' ? 2 : v.way === 'hinged' || v.way === 'garage' ? 1 : (v.panels as number)
  const pw = (w - 0.06) / n
  const see = v.look === 'glass' || v.look === 'grid'
  for (let i = 0; i < n; i++) {
    const x = -w / 2 + 0.03 + pw * i
    const b = see ? 0.06 : 0
    if (see && kind === 'door') parts.push({ x, y: -h + 0.05, width: pw, height: tall - 0.05, fill: v.color as string })
    const [ix, iy, iw, ih] = [x + b, -h + 0.05 + b, pw - b * 2, tall - 0.05 - b * 2]
    const cols = v.look === 'grid' ? 2 : 1
    const rows = v.look === 'grid' ? 3 : v.way === 'garage' ? 4 : 1
    for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) parts.push({ x: ix + (iw / cols) * c, y: iy + (ih / rows) * r, width: iw / cols, height: ih / rows, fill: see ? glass : (v.color as string) })
    if (v.look === 'panel') for (const [y, t] of [[0.12, 0.42], [0.62, 0.3]] as const) parts.push({ x: ix + iw * 0.2, y: iy + ih * y, width: iw * 0.6, height: ih * t, fill: 'none' })
  }
  return { w, h, parts }
}
