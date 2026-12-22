// What the 3D floor plan draws, worked out from the card and the devices on it: `housePlan` is what
// stays put (walls, furniture, where each device is and what it looks like), `houseState` what
// changes as the home does (which lamps shine, what's on the TV, which doors and shades are open).
// Kept apart from the drawing (scene.ts), so the tests check it without one.
import type { HassEntity } from '@/ha/types'
import { brightnessPct, domainOf, isActive } from '@/utils/entity'
import { colorMode, lightHex } from '@/utils/light'
import type { CardOptions, PlanItem } from '../types'
import { appLook, appOf, type AppLook } from './apps'
import { valuesOf, type Values } from './elements'
import { lookOf, type Look } from './furniture'
import {
  WALL_H,
  WALL_IN,
  bounds,
  nearestWall,
  roomAt,
  roomsOf,
  scaleOf,
  setOpenings,
  toMeters,
  wallsOf,
  type Opening3,
  type P2,
  type Room3,
  type Scale,
  type WallPiece,
} from './geometry'

export type V3 = [number, number, number]

/** A device with a body in the house (anything else is an icon over its spot, as on the flat plan). */
export type Body =
  | { kind: 'lamp'; v: Values; at: V3; normal: P2; room: string | null }
  | { kind: 'tv'; v: Values; at: V3; normal: P2; room: string | null }
  | { kind: 'speaker'; v: Values; at: V3; normal: P2; room: string | null }
  | { kind: 'robot'; v: Values; at: V3; room: string | null }
  /** Moves the door, window or shade at an opening (its place in `openings`). */
  | { kind: 'opening' | 'shade'; at: V3; opening: number }

export interface Device3 {
  entity: string
  body: Body | null
  /** Where its button sits. */
  at: V3
}

export interface RoomLook extends Room3 {
  area: string
  material: string
  floor?: string
  wall?: string
}
export interface Piece3 extends Look {
  at: P2
  room: string | null
}
export interface HousePlan {
  scale: Scale
  rooms: RoomLook[]
  walls: WallPiece[]
  /** `outside`: to the garden, not another room. `room`: the one whose light falls on it. */
  openings: (Opening3 & { outside: boolean; room: string | null })[]
  furniture: Piece3[]
  devices: Device3[]
  mid: P2
  w: number
  d: number
}

/** How near a door or window a sensor or shade has to be to be the one on it, in meters. */
const ATTACH = 1.3
const COVER_DOORS = ['door', 'garage', 'gate']
const CONTACTS = ['door', 'window', 'opening', 'garage_door']

/** The top of the furniture at a spot (a lamp stands on the nightstand, not in it). */
function topAt(furniture: Piece3[], [x, z]: P2): number {
  let top = 0
  for (const f of furniture) {
    if (!f.top) continue
    const a = (f.turn * Math.PI) / 180
    const [dx, dz] = [x - f.at[0], z - f.at[1]]
    const [lx, lz] = [dx * Math.cos(a) + dz * Math.sin(a), -dx * Math.sin(a) + dz * Math.cos(a)]
    if (Math.abs(lx) <= f.size[0] / 2 + 0.05 && Math.abs(lz) <= f.size[2] / 2 + 0.05) top = Math.max(top, f.top)
  }
  return top
}

/** The usual body for a device: what it's drawn as until its settings say otherwise. */
export function usualBody(entity: string, cls: string): string | null {
  switch (domainOf(entity)) {
    case 'light':
      return 'lamp'
    case 'media_player':
      return cls === 'tv' || cls === 'projector' ? 'tv' : 'speaker'
    case 'vacuum':
    case 'lawn_mower':
      return 'robot'
    default:
      return null
  }
}
/** The way something turned by `deg` faces: 0 is down the plan, and it turns clockwise. */
export const facing = (deg: number): P2 => [-Math.sin((deg * Math.PI) / 180), Math.cos((deg * Math.PI) / 180)]

function bodyOf(item: PlanItem, e: HassEntity | undefined, p: P2, rooms: Room3[], openings: Opening3[], furniture: Piece3[]): Body | null {
  const domain = domainOf(item.entity)
  const cls = String(e?.attributes.device_class ?? '')
  const room = roomAt(rooms, p)?.id ?? null
  const attach = (kinds: string[]) => {
    let best = -1
    let dist = ATTACH
    openings.forEach((o, i) => {
      const d = Math.hypot(o.at[0] - p[0], o.at[1] - p[1])
      if (kinds.includes(o.kind) && d < dist) [best, dist] = [i, d]
    })
    return best
  }
  const usual = usualBody(item.entity, cls)
  const body = item.body ?? (usual ? { kind: usual } : null)
  if (body) {
    const v = valuesOf('body', body)
    const wall = nearestWall(rooms, p)
    /** On the wall behind it, `out` from it, when there's one within `reach`. */
    const hung = (y: number, out: number, reach: number): { at: V3; normal: P2 } | null =>
      wall && wall.dist < reach ? { at: [wall.at[0] + wall.normal[0] * (WALL_IN + out), y, wall.at[1] + wall.normal[1] * (WALL_IN + out)], normal: wall.normal } : null
    if (body.kind === 'lamp') {
      const at = (y: number) => ({ at: [p[0], y, p[1]] as V3, normal: facing(v.turn as number) })
      const size = v.size as number
      switch (v.fixture) {
        case 'wall':
        case 'strip': {
          const on = hung(1.2, 0.04, 2)
          if (on) return { kind: 'lamp', v, room, ...on }
          break
        }
        case 'table':
          return { kind: 'lamp', v, room, ...at(topAt(furniture, p) + 0.24 * size) }
        case 'floor':
          return { kind: 'lamp', v, room, ...at(1.35 * Math.min(1.2, size)) }
        case 'pendant':
          return { kind: 'lamp', v, room, ...at(1.45) }
      }
      return { kind: 'lamp', v, room, ...at(WALL_H + 0.2) }
    }
    if (body.kind === 'tv') {
      const tall = (v.inches as number) * 0.0254 * 0.49
      const turned = v.turn !== undefined ? facing(v.turn as number) : null
      if (v.mount === 'wall' && !turned) {
        const on = hung(Math.max(0.95, tall / 2 + 0.15), 0.05, 1)
        if (on) return { kind: 'tv', v, room, ...on }
      }
      const y = v.mount === 'wall' ? Math.max(0.95, tall / 2 + 0.15) : v.mount === 'legs' ? 0.45 + tall / 2 : topAt(furniture, p) + 0.07 + tall / 2
      return { kind: 'tv', v, room, at: [p[0], y, p[1]], normal: turned ?? wall?.normal ?? [0, 1] }
    }
    if (body.kind === 'speaker') return { kind: 'speaker', v, room, at: [p[0], topAt(furniture, p), p[1]], normal: facing(v.turn as number) }
    if (body.kind === 'robot') return { kind: 'robot', v, room, at: [p[0], 0, p[1]] }
  }
  if (domain === 'cover') {
    const door = COVER_DOORS.includes(cls)
    const i = attach(door ? ['door', 'gap'] : ['window'])
    if (i >= 0) return { kind: door ? 'opening' : 'shade', at: [openings[i]!.at[0], 1, openings[i]!.at[1]], opening: i }
  }
  if (domain === 'binary_sensor' && CONTACTS.includes(cls)) {
    const i = attach(cls === 'window' ? ['window'] : cls === 'opening' ? ['door', 'window'] : ['door'])
    if (i >= 0) return { kind: 'opening', at: [openings[i]!.at[0], 1, openings[i]!.at[1]], opening: i }
  }
  return null
}

/** The house itself. `ratio` is the picture's shape (width over height). */
export function housePlan(opt: CardOptions, ratio: number, entities: Record<string, HassEntity | undefined>): HousePlan {
  const scale = scaleOf(opt.width_m, ratio)
  const planRooms = opt.rooms ?? []
  const rooms: RoomLook[] = roomsOf(planRooms, scale).map((r) => {
    const from = planRooms[Number(r.id)]!
    return { ...r, area: from.area, material: from.material ?? 'wood', floor: from.floor_color, wall: from.wall_color }
  })
  const openings = setOpenings(opt.openings ?? [], rooms, scale).map((o) => {
    const side = (k: number) => roomAt(rooms, [o.at[0] - o.dir[1] * k, o.at[1] + o.dir[0] * k])
    const [a, b] = [side(0.35), side(-0.35)]
    return { ...o, outside: !a || !b || a.open || b.open, room: (a && !a.open ? a : b)?.id ?? null }
  })
  const furniture: Piece3[] = (opt.furniture ?? []).map((f) => {
    const at = toMeters(scale, f.x, f.y)
    return { ...lookOf(f), at, room: roomAt(rooms, at)?.id ?? null }
  })
  const devices: Device3[] = (opt.items ?? []).map((item) => {
    const p = toMeters(scale, item.x, item.y)
    const body = bodyOf(item, entities[item.entity], p, rooms, openings, furniture)
    return { entity: item.entity, body, at: body ? [body.at[0], body.kind === 'robot' ? 0.12 : body.at[1], body.at[2]] : [p[0], 0.7, p[1]] }
  })
  return { scale, rooms, walls: wallsOf(rooms, openings), openings, furniture, devices, ...bounds(rooms, scale) }
}

export type RGB = [number, number, number]
export interface HouseState {
  /** By place in the plan's devices: a lamp's color and how bright (0 to 1). */
  lamps: Record<number, { color: RGB; level: number }>
  /** A TV that's on, the address of the picture of what's playing, and the app or input it's in. */
  screens: Record<number, { on: boolean; art: string | null; app: AppLook | null }>
  /** By place in the plan's openings: how far open its door is, and how far down its shade (0 to 1). */
  open: Record<number, number>
  shade: Record<number, number>
  /** Robots at work. */
  busy: Record<number, boolean>
  /** Where the sun is, in degrees: over the horizon, and clockwise from north (the top of the plan). */
  sun: { elevation: number; azimuth: number }
}

const WARM: RGB = [255, 196, 134]
/** The color a light shines in: its own, or a warm white. */
export function lampColor(e: HassEntity): RGB {
  const rgb = e.attributes.rgb_color
  if (Array.isArray(rgb) && rgb.length === 3 && rgb.every((n) => typeof n === 'number')) return rgb as RGB
  const hex = colorMode(e) ? /^#([0-9a-f]{6})$/i.exec(lightHex(e)) : null
  if (!hex) return WARM
  const n = parseInt(hex[1]!, 16)
  return [n >> 16, (n >> 8) & 255, n & 255]
}

/** How far open a cover is, 0 to 1. */
function openness(e: HassEntity): number {
  const p = e.attributes.current_position
  if (typeof p === 'number') return Math.min(1, Math.max(0, p / 100))
  return e.state === 'closed' ? 0 : 1
}

/** The sun, from the home's own; without one, from the clock. */
export function sunOf(e: HassEntity | undefined, now = new Date()): HouseState['sun'] {
  const [el, az] = [Number(e?.attributes.elevation), Number(e?.attributes.azimuth)]
  if (e && Number.isFinite(el) && Number.isFinite(az)) return { elevation: el, azimuth: az }
  const h = now.getHours() + now.getMinutes() / 60
  return { elevation: 50 * Math.sin(((h - 6.5) / 12) * Math.PI), azimuth: h * 15 }
}

const PLAYING = new Set(['on', 'playing', 'paused', 'idle', 'buffering'])

/** The house as it is now. `art` is what each TV shows, by entity (useMediaArt). */
export function houseState(plan: HousePlan, entities: Record<string, HassEntity | undefined>, art: Record<string, string | null> = {}, now?: Date): HouseState {
  const s: HouseState = { lamps: {}, screens: {}, open: {}, shade: {}, busy: {}, sun: sunOf(entities['sun.sun'], now) }
  plan.devices.forEach((d, i) => {
    const e = entities[d.entity]
    if (!d.body) return
    switch (d.body.kind) {
      case 'lamp':
        // A lamp on a plug or a switch has no brightness or color to say.
        if (!e || !isActive(e)) s.lamps[i] = { color: WARM, level: 0 }
        else s.lamps[i] = domainOf(d.entity) === 'light' ? { color: lampColor(e), level: Math.max(0.12, brightnessPct(e) / 100) } : { color: WARM, level: 1 }
        break
      case 'tv': {
        const on = !!e && PLAYING.has(e.state)
        const want = d.body.v.screen
        const app = on && want !== 'art' ? appOf(e) : null
        s.screens[i] = { on, art: on && want !== 'app' ? (art[d.entity] ?? null) : null, app: app ? appLook(app) : null }
        break
      }
      case 'robot':
        s.busy[i] = e?.state === 'cleaning' || e?.state === 'mowing'
        break
      case 'shade':
        if (e) s.shade[d.body.opening] = Math.max(s.shade[d.body.opening] ?? 0, 1 - openness(e))
        break
      case 'opening':
        // Several on one door (a sensor and a motor): open when any says so.
        if (e) s.open[d.body.opening] = Math.max(s.open[d.body.opening] ?? 0, domainOf(d.entity) === 'cover' ? openness(e) : e.state === 'on' ? 1 : 0)
        break
    }
  })
  return s
}

/** What the planner's preview shows instead of the home as it is: another time of day, or everything on or off. */
export interface Pretend {
  sun?: 'day' | 'night'
  on?: boolean
}
export function pretended(plan: HousePlan, s: HouseState, p: Pretend): HouseState {
  const out: HouseState = { ...s }
  if (p.sun) out.sun = p.sun === 'day' ? { elevation: 42, azimuth: 150 } : { elevation: -20, azimuth: 200 }
  if (p.on === undefined) return out
  const on = p.on
  const all = <T>(o: Record<number, T>, f: (v: T) => T) => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, f(v)])) as Record<number, T>
  out.lamps = all(s.lamps, (l) => ({ color: l.color, level: on ? Math.max(l.level, 0.8) : 0 }))
  out.screens = all(s.screens, (x) => ({ ...x, on }))
  // Every door that has a way to open does, whether or not a sensor says so.
  out.open = Object.fromEntries(plan.openings.flatMap((o, i) => (o.kind === 'door' ? [[i, on ? 1 : 0]] : [])))
  out.shade = Object.fromEntries(plan.openings.flatMap((o, i) => (o.kind === 'window' && o.v.shade !== 'none' ? [[i, on ? 0 : 1]] : [])))
  out.busy = all(s.busy, () => on)
  return out
}
