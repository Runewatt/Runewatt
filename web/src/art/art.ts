// Runewatt's built-in device illustrations: one matched set, drawn with the isometric kit
// (iso.ts) in the card's theme. A card picks the drawing for its device (artFor) and the
// drawing shows what the device is doing: a lamp glows, a speaker's ring lights up while it
// plays, a battery fills to its charge.
import type { HassEntity } from '@/ha/types'
import { domainOf } from '@/utils/entity'
import { box, circle, cone, cylinder, line, onLeft, onRight, onTop, poly, rect, shadow, type Shape } from './iso'

export const ART_KINDS = [
  'vacuum', 'mower', 'speaker', 'tv', 'thermostat', 'camera', 'lock', 'garage', 'blinds', 'fan', 'lamp', 'washer', 'car', 'bin', 'battery', 'charger', 'plug', 'sensor',
] as const
export type ArtKind = (typeof ART_KINDS)[number]

/** Every drawing shares this frame, so a set of cards lines up. */
export const ART_VIEWBOX = '-64 -74 128 96'

/** What the drawing shows of the device's state. */
export interface ArtState {
  /** On, playing, cleaning, open: its lit parts glow. */
  on?: boolean
  /** A battery's charge or a cover's position, 0 to 1. */
  level?: number
}

const has = (e: HassEntity, re: RegExp) => re.test(`${e.entity_id} ${e.attributes.friendly_name ?? ''}`)

/** The drawing for a device, or null when the set has none that fits. */
export function artFor(e: HassEntity | undefined): ArtKind | null {
  if (!e) return null
  const d = domainOf(e.entity_id)
  const dc = String(e.attributes.device_class ?? '')
  switch (d) {
    case 'vacuum':
      return 'vacuum'
    case 'lawn_mower':
      return 'mower'
    case 'media_player':
      return dc === 'tv' || has(e, /\b(tv|television)\b/i) ? 'tv' : 'speaker'
    case 'climate':
    case 'water_heater':
      return 'thermostat'
    case 'camera':
      return 'camera'
    case 'lock':
      return 'lock'
    case 'cover':
      return dc === 'garage' || dc === 'gate' || has(e, /garage|gate/i) ? 'garage' : 'blinds'
    case 'fan':
    case 'humidifier':
      return 'fan'
    case 'light':
      return 'lamp'
    case 'device_tracker':
      return has(e, /\b(car|tesla|ev|van|truck)\b/i) ? 'car' : null
  }
  if (has(e, /wash|dryer|dish/i)) return 'washer'
  if (has(e, /\b(bin|bins|waste|trash|garbage|recycl\w*)\b/i)) return 'bin'
  if (has(e, /charger|wallbox|easee|zappi/i)) return 'charger'
  if (has(e, /powerwall|home battery|battery storage/i) || (d === 'sensor' && dc === 'battery' && has(e, /powerwall|storage|home/i))) return 'battery'
  if (d === 'switch') return dc === 'outlet' || has(e, /plug|outlet|socket/i) ? 'plug' : 'plug'
  if (d === 'sensor' || d === 'binary_sensor') return 'sensor'
  return null
}

const lit = (on?: boolean) => (on ? 'glow' : 'dk')

function vacuum(s: ArtState): Shape[] {
  return [
    shadow(2, 2, 34, 26),
    // The dock behind, then the robot in front of it.
    box(-30, -24, 0, 18, 30, 44, { top: 'dk', left: 'dk', right: 'dk' }, 'dock'),
    onLeft(-30, 6, 0, [rect('lo', 3, 30, 12, 6, 2), circle(lit(s.on), 9, 38.5, 1.4)]),
    box(-12, -22, 0, 6, 26, 3, { top: 'lo' }),
    cylinder(10, 10, 0, 20, 8, { side: 'mid', top: 'hi' }),
    cylinder(10, 10, 8, 6, 3.5, { side: 'dk', top: 'dk' }),
    onTop(10, 10, 8, [{ el: 'path', a: { class: 'line', d: 'M14,-10 A17,17 0 0 1 14,10' } }]),
    onTop(10, 10, 11.6, [circle(lit(s.on), 0, 0, 1.8)]),
  ]
}

function mower(s: ArtState): Shape[] {
  const wheel = (u: number) => [circle('dk', u, 7, 8), circle('lo', u, 7, 3.5)]
  return [
    shadow(0, 0, 36, 24),
    box(-24, -14, 4, 48, 28, 10, { top: 'mid', left: 'mid', right: 'lo' }),
    box(-16, -10, 14, 30, 20, 6, { top: 'hi', left: 'hi', right: 'mid' }),
    onTop(-16, -10, 20, [rect('ac', 4, 8, 22, 4, 2)]),
    onTop(-16, -10, 20, [circle(lit(s.on), 24, 4, 1.6)]),
    onLeft(-24, 14, 0, [...wheel(8), ...wheel(40)]),
    onRight(24, 14, 0, [circle('dk', 6, 7, 8), circle('lo', 6, 7, 3.5)]),
  ]
}

function speaker(s: ArtState): Shape[] {
  // The grille: fine rings around the front of the body (half ellipses, as a band shows).
  const [rx, ry] = [22.05, 12.73]
  const ring = (z: number): Shape => ({ el: 'path', a: { class: 'grille', d: `M${-rx},${-z} A${rx},${ry} 0 0 0 ${rx},${-z}` } })
  return [
    shadow(0, 0, 22),
    cylinder(0, 0, 0, 18, 44, { side: 'mid', top: 'dk' }),
    ...[6, 12, 18, 24, 30, 36].map(ring),
    onTop(0, 0, 44, [{ el: 'circle', a: { class: s.on ? 'glow ring' : 'lo ring', cx: 0, cy: 0, r: 12 } }]),
  ]
}

function tv(s: ArtState): Shape[] {
  return [
    shadow(0, 2, 34, 14),
    box(-8, -8, 0, 16, 16, 2, { top: 'lo' }),
    box(-2, -2, 2, 4, 4, 10, { top: 'lo' }),
    box(-36, -2, 12, 72, 4, 44, { top: 'dk', left: 'dk', right: 'dk' }),
    onLeft(-36, 2, 12, [rect(s.on ? 'glow' : 'gl', 2.5, 2.5, 67, 39, 1)]),
    onLeft(-36, 2, 12, [{ el: 'path', a: { class: 'sheen', d: 'M6,38 L26,38 L12,6 L2.5,6 Z' } }]),
  ]
}

function thermostat(s: ArtState): Shape[] {
  return [
    shadow(0, 4, 20, 10),
    box(-22, -4, 0, 44, 6, 48, { top: 'hi', left: 'hi', right: 'mid' }),
    onLeft(-22, 2, 0, [circle('lo', 22, 24, 17), circle('mid', 22, 24, 15), circle('dk', 22, 24, 11)]),
    onLeft(-22, 2.3, 0, [{ el: 'path', a: { class: s.on ? 'arc on' : 'arc', d: 'M10.5,15 A13.5,13.5 0 1 1 33.5,15' } }]),
  ]
}

function camera(s: ArtState): Shape[] {
  return [
    box(-26, -18, 6, 6, 22, 40, { top: 'hi', left: 'mid', right: 'lo' }),
    box(-20, -8, 32, 10, 6, 4, { top: 'lo' }),
    box(-12, -12, 22, 36, 14, 14, { top: 'hi', left: 'mid', right: 'lo' }),
    box(-12, -14, 35, 38, 18, 2, { top: 'mid' }),
    onRight(24, 2, 22, [circle('dk', 7, 7, 6), circle('gl', 7, 7, 4), circle(lit(s.on), 11.5, 11.5, 0.9)]),
  ]
}

function lock(s: ArtState): Shape[] {
  return [
    shadow(4, 4, 26, 12),
    box(-30, -2, 0, 60, 4, 60, { top: 'mid', left: 'hi', right: 'mid' }),
    box(-6, 2, 18, 12, 4, 24, { top: 'lo', left: 'dk', right: 'dk' }),
    onLeft(-6, 6, 18, [circle(s.on ? 'ac' : 'lo', 6, 6, 2.2), circle('lo', 6, 15, 1.6), circle('lo', 6, 19.5, 1.6)]),
    box(6, 6, 30, 14, 2, 3, { top: 'hi', left: 'lo', right: 'lo' }),
  ]
}

function garage(s: ArtState): Shape[] {
  const open = Math.max(0, Math.min(1, s.level ?? 0))
  const slats = [6, 12, 18, 24, 30].filter((y) => y > open * 36).map((y) => line(6, y, 54, y))
  return [
    shadow(0, 0, 44, 30),
    box(-30, -18, 0, 60, 26, 40, { top: 'hi', left: 'hi', right: 'mid' }),
    poly('lo', [[-30, -18, 40], [30, -18, 40], [30, -5, 54], [-30, -5, 54]]),
    poly('mid', [[-30, -5, 54], [30, -5, 54], [30, 8, 40], [-30, 8, 40]]),
    poly('lo', [[30, -18, 40], [30, 8, 40], [30, -5, 54]]),
    onLeft(-30, 8, 0, [rect('dk', 6, 0, 48, 36), rect('mid', 6, open * 36, 48, 36 - open * 36), ...slats]),
  ]
}

function blinds(s: ArtState): Shape[] {
  const open = Math.max(0, Math.min(1, s.level ?? 0.5))
  const n = Math.round((1 - open) * 8)
  const slat = (i: number) => rect('hi', 4, 46 - 5 * i - 4, 52, 3.4, 0.6)
  return [
    shadow(0, 6, 34, 10),
    box(-30, -4, 0, 60, 6, 56, { top: 'hi', left: 'mid', right: 'lo' }),
    onLeft(-30, 2, 0, [rect('gl', 4, 4, 52, 46), rect('lo', 4, 50, 52, 3), ...Array.from({ length: n }, (_, i) => slat(i))]),
  ]
}

function fan(s: ArtState): Shape[] {
  const blade = (deg: number) => ({ el: 'ellipse', a: { class: 'hi', cx: 0, cy: 9, rx: 4.5, ry: 9, transform: `rotate(${deg})` } }) as Shape
  return [
    shadow(0, 0, 18, 12),
    cylinder(0, 0, 0, 12, 4, { top: 'hi' }),
    box(-2, -2, 4, 4, 4, 30, { top: 'lo' }),
    onLeft(0, 2, 0, [
      circle('lo', 0, 48, 20),
      circle('gl', 0, 48, 18),
      { el: 'g', a: { class: s.on ? 'spin' : '', transform: 'translate(0 48)' }, c: [blade(0), blade(120), blade(240), circle('mid', 0, 0, 3.5)] },
    ]),
  ]
}

function lamp(s: ArtState): Shape[] {
  return [
    ...(s.on ? [{ el: 'ellipse', a: { class: 'halo', cx: 0, cy: -44, rx: 44, ry: 34 } } as Shape] : []),
    shadow(0, 0, 18, 14),
    cylinder(0, 0, 0, 12, 4, { top: 'hi', side: 'mid' }),
    cylinder(0, 0, 4, 1.6, 28, { side: 'lo', top: 'lo' }),
    cone(0, 0, 30, 18, 11, 22, { side: s.on ? 'glow' : 'hi', top: 'mid' }),
  ]
}

function washer(s: ArtState): Shape[] {
  return [
    shadow(4, 4, 30, 24),
    box(-20, -20, 0, 40, 40, 48, { top: 'hi', left: 'hi', right: 'mid' }),
    onLeft(-20, 20, 0, [rect('mid', 0, 40, 40, 8), rect('dk', 4, 42, 12, 4, 1), circle(lit(s.on), 32, 44, 1.6), circle('lo', 20, 20, 15), circle('gl', 20, 20, 11.5)]),
    onLeft(-20, 20, 0, [{ el: 'path', a: { class: 'sheen', d: 'M13,27 A10,10 0 0 1 16,11 L19,13 A7,7 0 0 0 16,25 Z' } }]),
  ]
}

function car(s: ArtState): Shape[] {
  const wheel = (u: number) => [circle('dk', u, 6, 7.5), circle('lo', u, 6, 3.2)]
  return [
    shadow(0, 0, 50, 24),
    box(-34, -14, 3, 68, 28, 14, { top: 'mid', left: 'ac', right: 'ac' }),
    poly('gl', [[-16, -12, 17], [14, -12, 17], [6, -10, 28], [-12, -10, 28]]),
    poly('gl', [[-16, 14, 17], [14, 14, 17], [6, 12, 28], [-12, 12, 28]]),
    poly('gl', [[14, -12, 17], [14, 14, 17], [6, 12, 28], [6, -10, 28]]),
    poly('hi', [[-12, -10, 28], [6, -10, 28], [6, 12, 28], [-12, 12, 28]]),
    onLeft(-34, 14, 0, [...wheel(14), ...wheel(54)]),
    onRight(34, 14, 0, [rect(lit(s.on), 4, 10, 5, 2.4, 1), rect(lit(s.on), 19, 10, 5, 2.4, 1)]),
  ]
}

function bin(s: ArtState): Shape[] {
  void s
  return [
    shadow(0, 0, 24, 18),
    box(-14, -14, 2, 28, 28, 44, { top: 'dk', left: 'dk', right: 'dk' }),
    onLeft(-14, 14, 2, [line(6, 34, 22, 34, 'soft'), line(6, 30, 22, 30, 'soft')]),
    box(-16, -16, 46, 32, 32, 4, { top: 'ac', left: 'ac', right: 'ac' }),
    onRight(14, 14, 0, [circle('dk', 6, 4, 4.5), circle('lo', 6, 4, 2)]),
  ]
}

function battery(s: ArtState): Shape[] {
  const level = Math.max(0, Math.min(1, s.level ?? 0.6))
  return [
    shadow(2, 4, 24, 12),
    box(-18, -4, 0, 36, 10, 60, { top: 'hi', left: 'hi', right: 'mid' }),
    onLeft(-18, 6, 0, [rect('lo', 14, 10, 8, 40, 4), rect('glow', 14, 10, 8, 40 * level, 4), circle(lit(s.on), 18, 54, 1.4)]),
  ]
}

function charger(s: ArtState): Shape[] {
  return [
    box(-20, -2, 0, 40, 4, 60, { top: 'mid', left: 'hi', right: 'mid' }),
    box(-10, 2, 22, 20, 6, 28, { top: 'hi', left: 'dk', right: 'dk' }),
    onLeft(-10, 8, 22, [rect(lit(s.on), 6, 20, 8, 2, 1)]),
    { el: 'path', a: { class: 'cable', d: 'M3,-14 C6,4 -16,8 -22,14' } },
  ]
}

function plug(s: ArtState): Shape[] {
  return [
    shadow(0, 2, 20, 10),
    box(-14, -2, 0, 28, 4, 40, { top: 'mid', left: 'hi', right: 'mid' }),
    box(-9, 2, 10, 18, 5, 20, { top: 'hi', left: 'hi', right: 'lo' }),
    onLeft(-9, 7, 10, [circle('lo', 9, 10, 5), circle('dk', 7, 10, 0.9), circle('dk', 11, 10, 0.9), circle(lit(s.on), 15, 17, 1)]),
  ]
}

function sensor(s: ArtState): Shape[] {
  return [
    shadow(0, 0, 18, 14),
    cylinder(0, 0, 0, 14, 10, { top: 'hi', side: 'mid' }),
    cylinder(0, 0, 10, 8, 3, { top: s.on ? 'glow' : 'lo', side: 'lo' }),
  ]
}

const DRAW: Record<ArtKind, (s: ArtState) => Shape[]> = {
  vacuum, mower, speaker, tv, thermostat, camera, lock, garage, blinds, fan, lamp, washer, car, bin, battery, charger, plug, sensor,
}

/** A drawing's shapes. */
export function drawArt(kind: ArtKind, s: ArtState = {}): Shape[] {
  return DRAW[kind](s)
}

/** Whether a name is one of the set's drawings (for a card's `art` option). */
export const isArtKind = (k: unknown): k is ArtKind => typeof k === 'string' && (ART_KINDS as readonly string[]).includes(k)
