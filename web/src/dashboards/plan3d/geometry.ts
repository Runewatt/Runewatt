// The 3D floor plan's pure parts: from a plan's room outlines (fractions of the picture) to walls in
// meters with doors and windows cut out of them, which room a spot is in, and where a wall is. No
// drawing library here, so the tests and the editor use it without loading one (scene.ts draws).
import { DEFAULT_WIDTH_M, outline } from '../floorplan'
import type { PlanElement, PlanRoom } from '../types'
import { valuesOf, type Values } from './elements'

/** A point on the ground in meters: x to the right of the plan, z down it. */
export type P2 = [number, number]

/** How high walls are drawn: cut below a real ceiling, so the rooms can be looked into. */
export const WALL_H = 1.5
/** A room's half of a wall, and the outer half of one with no room behind it. */
export const WALL_IN = 0.07
export const WALL_OUT = 0.11
/** A wall further than this from a door or window isn't the one it's in. */
const REACH = 0.6
/** Another room this close behind a wall makes it an inside wall. */
const BEHIND = 0.3

/** The plan's scale: fractions of the picture to meters, with the plan's middle at 0, 0. */
export interface Scale {
  w: number
  d: number
}
export function scaleOf(widthM: number | undefined, ratio: number): Scale {
  const w = widthM ?? DEFAULT_WIDTH_M
  return { w, d: w / (ratio > 0 && Number.isFinite(ratio) ? ratio : 4 / 3) }
}
export const toMeters = (s: Scale, x: number, y: number): P2 => [(x - 0.5) * s.w, (y - 0.5) * s.d]

export function area2(pts: P2[]): number {
  let a = 0
  pts.forEach(([x, z], i) => {
    const [nx, nz] = pts[(i + 1) % pts.length]!
    a += x * nz - nx * z
  })
  return a
}

/** The outline without repeated corners, always turning the same way: indoors is on the right of
 *  each edge as x runs right and z down (so the normal of an edge (dx, dz) into the room is (-dz, dx)). */
export function tidy(pts: P2[]): P2[] {
  const out = pts.filter((p, i) => {
    const q = pts[(i + pts.length - 1) % pts.length]!
    return Math.hypot(p[0] - q[0], p[1] - q[1]) > 0.02
  })
  return area2(out) < 0 ? out.reverse() : out
}

export function inside(pts: P2[], [x, z]: P2): boolean {
  let hit = false
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
    const [xi, zi] = pts[i]!
    const [xj, zj] = pts[j]!
    if (zi > z !== zj > z && x < ((xj - xi) * (z - zi)) / (zj - zi) + xi) hit = !hit
  }
  return hit
}

/** How far along a segment (0 to 1) the nearest point to `p` is, and how far away it is. */
export function onEdge(a: P2, b: P2, p: P2): { t: number; dist: number } {
  const [dx, dz] = [b[0] - a[0], b[1] - a[1]]
  const l2 = dx * dx + dz * dz
  const t = l2 ? Math.min(1, Math.max(0, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2)) : 0
  return { t, dist: Math.hypot(a[0] + dx * t - p[0], a[1] + dz * t - p[1]) }
}

export interface Room3 {
  id: string
  pts: P2[]
  open: boolean
}
export function roomsOf(rooms: PlanRoom[], s: Scale): Room3[] {
  return rooms
    .map((r, i) => ({ id: `${i}`, pts: tidy(outline(r, s.w / s.d).points.map(([x, y]) => toMeters(s, x, y))), open: !!r.open }))
    .filter((r) => r.pts.length >= 3 && Math.abs(area2(r.pts)) > 0.02)
}

/** The room a spot is in, or null out of doors. A room inside another (a closet drawn over a
 *  bedroom) wins, being the smaller. */
export function roomAt(rooms: Room3[], p: P2): Room3 | null {
  let best: Room3 | null = null
  for (const r of rooms) if (inside(r.pts, p) && (!best || Math.abs(area2(r.pts)) < Math.abs(area2(best.pts)))) best = r
  return best
}

export interface WallSpot {
  /** The nearest point on the wall, and the way into the room from it. */
  at: P2
  normal: P2
  dist: number
}
/** The nearest wall to a spot, of the room it's in (or of any room, from outside). */
export function nearestWall(rooms: Room3[], p: P2, room: Room3 | null = roomAt(rooms, p)): WallSpot | null {
  let best: WallSpot | null = null
  for (const r of room ? [room] : rooms) {
    if (r.open) continue
    r.pts.forEach((a, i) => {
      const b = r.pts[(i + 1) % r.pts.length]!
      const { t, dist } = onEdge(a, b, p)
      if (best && best.dist <= dist) return
      const len = Math.hypot(b[0] - a[0], b[1] - a[1])
      const out = room ? 1 : -1
      best = { at: [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], normal: [(-(b[1] - a[1]) / len) * out, ((b[0] - a[0]) / len) * out], dist }
    })
  }
  return best
}

/** Where something `width` wide sits in the outline at `at` on its edge `i`: along the wall when that's
 *  straight, and from side to side across the bend when it's curved, the wall `bow` out behind its
 *  middle (minus: in). Near a corner it moves along to fit, if the wall is long enough. */
export function chordAt(pts: P2[], i: number, at: P2, width: number): { at: P2; dir: P2; bow: number } {
  const n = pts.length
  const way = (k: number): P2 => {
    const [a, b] = [pts[k]!, pts[(k + 1) % n]!]
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1
    return [(b[0] - a[0]) / len, (b[1] - a[1]) / len]
  }
  /** The spot `left` along the wall from `from` on edge `k`, and how much wall there was. */
  const walk = (from: { p: P2; k: number }, step: 1 | -1, left: number): { p: P2; k: number; short: number } => {
    let { k, p } = from
    for (let tries = 0; tries < n; tries++) {
      const end = pts[step > 0 ? (k + 1) % n : k]!
      const far = Math.hypot(end[0] - p[0], end[1] - p[1])
      const d = way(k)
      const next = (k + step + n) % n
      const e = way(next)
      // On round a bend, but not round a corner.
      if (far >= left || d[0] * e[0] + d[1] * e[1] < 0.9) return { p: [p[0] + d[0] * step * left, p[1] + d[1] * step * left], k, short: Math.max(0, left - far) }
      ;[k, p, left] = [next, end, left - far]
    }
    return { p, k, short: 0 }
  }
  let mid0 = { p: at, k: i }
  const [back, on] = [walk(mid0, -1, width / 2).short, walk(mid0, 1, width / 2).short]
  if (back > 0 !== on > 0) {
    const moved = walk(mid0, back > 0 ? 1 : -1, back || on)
    if (!moved.short && !walk(moved, back > 0 ? 1 : -1, width / 2).short) mid0 = moved
  }
  const [a, b] = [walk(mid0, -1, width / 2).p, walk(mid0, 1, width / 2).p]
  const len = Math.hypot(b[0] - a[0], b[1] - a[1])
  if (len < 1e-6) return { at: mid0.p, dir: way(mid0.k), bow: 0 }
  const mid: P2 = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]
  const dir: P2 = [(b[0] - a[0]) / len, (b[1] - a[1]) / len]
  return { at: mid, dir, bow: (mid0.p[0] - mid[0]) * dir[1] - (mid0.p[1] - mid[1]) * dir[0] }
}

/** An opening set in a wall: its middle, the wall's direction and how wide it is. */
export interface Opening3 {
  index: number
  kind: string
  at: P2
  dir: P2
  width: number
  /** How far a curved wall bends away behind its middle (chordAt). */
  bow: number
  /** All its settings (elements.json). */
  v: Values
}
/** Each door, window and gap moved onto the wall nearest it; one with no wall near is left out. */
export function setOpenings(openings: PlanElement[], rooms: Room3[], s: Scale): Opening3[] {
  const out: Opening3[] = []
  openings.forEach((o, index) => {
    const p = toMeters(s, o.x, o.y)
    let best: { dist: number; at: P2; pts: P2[]; i: number } | null = null
    for (const r of rooms) {
      if (r.open) continue
      r.pts.forEach((a, i) => {
        const b = r.pts[(i + 1) % r.pts.length]!
        const { t, dist } = onEdge(a, b, p)
        if (dist < REACH && (!best || dist < best.dist - 1e-6)) best = { dist, at: [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], pts: r.pts, i }
      })
    }
    if (best) {
      const w = best as { at: P2; pts: P2[]; i: number }
      const v = valuesOf('opening', o)
      out.push({ index, kind: o.kind, ...chordAt(w.pts, w.i, w.at, v.width as number), width: v.width as number, v })
    }
  })
  return out
}

/** A stretch of wall: a prism on four ground corners, from `y0` to `y1`, painted as `room`'s (null:
 *  the outside of the house). */
export interface WallPiece {
  room: string | null
  base: [P2, P2, P2, P2]
  y0: number
  y1: number
}

/** Where the outline moved in (or out) by `by` turns its corner after edge `i - 1`. */
function corner(pts: P2[], i: number, by: number): P2 {
  const n = pts.length
  const [p, q, r] = [pts[(i + n - 1) % n]!, pts[i]!, pts[(i + 1) % n]!]
  const l1 = Math.hypot(q[0] - p[0], q[1] - p[1])
  const l2 = Math.hypot(r[0] - q[0], r[1] - q[1])
  const n1: P2 = [-(q[1] - p[1]) / l1, (q[0] - p[0]) / l1]
  const n2: P2 = [-(r[1] - q[1]) / l2, (r[0] - q[0]) / l2]
  // A very sharp corner is cut short rather than running off across the room.
  const k = by / Math.max(0.35, 1 + n1[0] * n2[0] + n1[1] * n2[1])
  return [q[0] + (n1[0] + n2[0]) * k, q[1] + (n1[1] + n2[1]) * k]
}

/** Spans of 0 to `len` with `cuts` (from, to, and how high the wall still is there) taken out. */
export function spans(len: number, cuts: { from: number; to: number; h: number }[]): { from: number; to: number; h: number }[] {
  const out: { from: number; to: number; h: number }[] = []
  const at = [...new Set([0, len, ...cuts.flatMap((c) => [c.from, c.to]).map((x) => Math.min(len, Math.max(0, x)))])].sort((a, b) => a - b)
  for (let i = 0; i + 1 < at.length; i++) {
    const [from, to] = [at[i]!, at[i + 1]!]
    if (to - from < 0.005) continue
    const mid = (from + to) / 2
    // The lowest of the openings here wins: a door through a window is a door.
    const h = cuts.reduce((m, c) => (mid > c.from && mid < c.to ? Math.min(m, c.h) : m), WALL_H)
    const last = out[out.length - 1]
    if (last && last.h === h && Math.abs(last.to - from) < 1e-9) last.to = to
    else out.push({ from, to, h })
  }
  return out.filter((s) => s.h > 0)
}

/** Every wall of the house: each room's own half of its walls, and an outer half where no other
 *  room is behind. */
export function wallsOf(rooms: Room3[], openings: Opening3[]): WallPiece[] {
  const out: WallPiece[] = []
  for (const r of rooms) {
    if (r.open) continue
    const n = r.pts.length
    r.pts.forEach((a, i) => {
      const b = r.pts[(i + 1) % n]!
      const len = Math.hypot(b[0] - a[0], b[1] - a[1])
      const [dx, dz] = [(b[0] - a[0]) / len, (b[1] - a[1]) / len]
      const at = (t: number, off = 0): P2 => [a[0] + dx * t - dz * off, a[1] + dz * t + dx * off]
      const cuts = openings.flatMap((o) => {
        // In this wall: running the same way, close behind or in front, and overlapping it. A curved
        // wall is many short ones, each a little further round.
        if (Math.abs(o.dir[0] * dx + o.dir[1] * dz) < 0.8) return []
        const [rx, rz] = [o.at[0] - a[0], o.at[1] - a[1]]
        if (Math.abs(-rx * dz + rz * dx) > 0.35 + Math.abs(o.bow)) return []
        const c = rx * dx + rz * dz
        return [{ from: c - o.width / 2, to: c + o.width / 2, h: o.kind === 'window' ? (o.v.sill as number) : 0 }]
      })
      const piece = (room: string | null, from: number, to: number, h: number, by: number) => {
        const p0 = from <= 0 ? a : at(from)
        const p1 = to >= len ? b : at(to)
        const q0 = from <= 0 ? corner(r.pts, i, by) : at(from, by)
        const q1 = to >= len ? corner(r.pts, (i + 1) % n, by) : at(to, by)
        out.push({ room, base: [p0, p1, q1, q0], y0: 0, y1: h })
      }
      for (const s of spans(len, cuts)) piece(r.id, s.from, s.to, s.h, WALL_IN)
      // The outer half, wherever there's no other room just behind.
      const steps = Math.max(1, Math.round(len / 0.1))
      const covered: { from: number; to: number; h: number }[] = []
      for (let k = 0; k < steps; k++) {
        const mid = at(((k + 0.5) * len) / steps, -BEHIND)
        if (rooms.some((x) => x !== r && !x.open && inside(x.pts, mid))) covered.push({ from: (k * len) / steps, to: ((k + 1) * len) / steps, h: 0 })
      }
      for (const s of spans(len, [...cuts, ...covered])) piece(null, s.from, s.to, s.h, -WALL_OUT)
    })
  }
  return out
}

/** The box round everything: its middle and its size. */
export function bounds(rooms: Room3[], s: Scale): { mid: P2; w: number; d: number } {
  const all = rooms.flatMap((r) => r.pts)
  if (!all.length) return { mid: [0, 0], w: s.w, d: s.d }
  const xs = all.map((p) => p[0])
  const zs = all.map((p) => p[1])
  const [x0, x1, z0, z1] = [Math.min(...xs), Math.max(...xs), Math.min(...zs), Math.max(...zs)]
  return { mid: [(x0 + x1) / 2, (z0 + z1) / 2], w: x1 - x0, d: z1 - z0 }
}
