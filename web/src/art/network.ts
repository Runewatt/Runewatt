// Drawings for the network map: the machines and boxes a home's network is made of, from the
// same isometric kit as the device cards' set (art.ts), so the two mix on one map.
import { deviceIdentity } from '@/plugins/deviceIdentity'
import type { NetworkHost } from '@/plugins/types'
import { drawArt, isArtKind, type ArtKind, type ArtState } from './art'
import { box, circle, cone, cylinder, line, onLeft, onRight, onTop, poly, rect, shadow, type Shape } from './iso'

export const NET_ART_KINDS = ['router', 'switch', 'ap', 'server', 'nas', 'laptop', 'desktop', 'phone', 'tablet', 'console', 'handheld', 'printer', 'hub', 'display', 'container', 'air', 'unknown'] as const
export type NetArtKind = (typeof NET_ART_KINDS)[number]
export type MapArtKind = NetArtKind | ArtKind

const lit = (on?: boolean) => (on === false ? 'dk' : 'glow')

function router(s: ArtState): Shape[] {
  return [
    shadow(0, 2, 36, 24),
    // Antennas behind the body.
    ...[-24, 0, 24].map((x) => box(x - 1.5, -15, 10, 3, 3, 38, { top: 'hi', left: 'mid', right: 'lo' })),
    box(-32, -14, 0, 64, 28, 12, { top: 'hi', left: 'mid', right: 'lo' }),
    onTop(-32, -14, 12, [rect('lo', 8, 5, 48, 3, 1.5), rect('lo', 8, 11, 48, 3, 1.5)]),
    onLeft(-32, 14, 0, [...[8, 14, 20, 26].map((x) => circle(lit(s.on), x, 6, 1.5)), rect('dk', 40, 4, 16, 4, 1)]),
  ]
}

function netSwitch(s: ArtState): Shape[] {
  const port = (i: number) => [rect('dk', 5 + i * 8.5, 3, 6.4, 5.4, 0.8), circle(i % 3 === 2 ? 'dk' : lit(s.on), 8.2 + i * 8.5, 10.6, 0.8)]
  return [
    shadow(0, 2, 44, 20),
    box(-38, -14, 0, 76, 28, 13, { top: 'hi', left: 'mid', right: 'lo' }),
    onLeft(-38, 14, 0, Array.from({ length: 8 }, (_, i) => port(i)).flat()),
    onTop(-38, -14, 13, [line(10, 6, 66, 6, 'soft'), line(10, 11, 66, 11, 'soft')]),
  ]
}

function ap(s: ArtState): Shape[] {
  const wave = (r: number, o: number): Shape => ({ el: 'ellipse', a: { class: 'wave', cx: 0, cy: -20, rx: r, ry: r / 2, opacity: o } })
  return [
    shadow(0, 4, 26, 26),
    ...(s.on === false ? [] : [wave(56, 0.25), wave(45, 0.5)]),
    cylinder(0, 0, 8, 24, 7, { top: 'hi', side: 'mid' }),
    onTop(0, 0, 15, [{ el: 'circle', a: { class: `ring ${s.on === false ? 'lo' : 'glow'}`, cx: 0, cy: 0, r: 11 } }]),
  ]
}

function server(s: ArtState): Shape[] {
  const unit = (y: number) => [rect('dk', 4, y, 32, 11, 1.2), circle(lit(s.on), 8, y + 5.5, 1.4), line(14, y + 4, 32, y + 4, 'soft'), line(14, y + 7, 32, y + 7, 'soft')]
  return [
    shadow(2, 2, 30, 26),
    box(-20, -20, 0, 40, 40, 52, { top: 'hi', left: 'mid', right: 'lo' }),
    onLeft(-20, 20, 0, [...unit(4), ...unit(19), ...unit(34)]),
    onRight(20, 20, 0, [10, 18, 26, 34, 42].map((y) => line(8, y, 32, y, 'soft'))),
  ]
}

function nas(s: ArtState): Shape[] {
  return [
    shadow(2, 2, 28, 24),
    box(-22, -16, 0, 44, 34, 42, { top: 'hi', left: 'dk', right: 'lo' }),
    onLeft(-22, 18, 0, [...[0, 1, 2, 3].flatMap((i) => [rect('mid', 3.5 + i * 9.6, 5, 8.2, 28, 1), rect('dk', 5.3 + i * 9.6, 8, 4.6, 2, 0.8), circle(lit(s.on), 7.6 + i * 9.6, 37, 1.1)])]),
  ]
}

function laptop(s: ArtState): Shape[] {
  return [
    shadow(0, 4, 32, 24),
    box(-28, -10, 0, 56, 34, 3, { top: 'mid', left: 'hi', right: 'lo' }),
    onTop(-28, -10, 3, [rect('dk', 5, 5, 46, 15, 1.5), rect('lo', 20, 23, 16, 8, 1)]),
    box(-28, -13, 3, 56, 3, 37, { top: 'hi', left: 'dk', right: 'lo' }),
    onLeft(-28, -10, 3, [rect(s.on === false ? 'dk' : 'gl', 2.5, 2.5, 51, 32, 1), rect('ac', 7, 24, 18, 5, 1), rect('lo', 7, 17, 30, 2.4, 1), rect('lo', 7, 12, 24, 2.4, 1)]),
  ]
}

function desktop(s: ArtState): Shape[] {
  return [
    shadow(0, 4, 40, 22),
    box(18, -14, 0, 14, 30, 38, { top: 'hi', left: 'dk', right: 'mid' }),
    onLeft(18, 16, 0, [circle(lit(s.on), 7, 32, 1.4), rect('lo', 3, 6, 8, 16, 1)]),
    box(-24, 2, 0, 18, 12, 2, { top: 'lo' }),
    box(-17, 6, 2, 4, 3, 10, { top: 'lo' }),
    box(-38, 6, 11, 48, 3, 31, { top: 'hi', left: 'dk', right: 'lo' }),
    onLeft(-38, 9, 11, [rect('gl', 2, 2, 44, 27, 0.8), rect('ac', 6, 20, 14, 4, 1), rect('lo', 6, 14, 28, 2, 1), rect('lo', 6, 9.5, 20, 2, 1)]),
  ]
}

const slab = (w: number, h: number, s: ArtState): Shape[] => [
  shadow(0, 2, w * 0.8, 10),
  box(-w / 2, -2, 2, w, 4, h, { top: 'hi', left: 'dk', right: 'lo' }),
  onLeft(-w / 2, 2, 2, [
    rect(s.on === false ? 'dk' : 'gl', 1.8, 2.6, w - 3.6, h - 5.2, 1.5),
    ...[0, 1, 2].flatMap((r) => [0, 1, 2].map((c) => rect(r === 0 && c === 0 ? 'ac' : 'lo', w * 0.16 + c * w * 0.25, h * 0.62 - r * w * 0.27, w * 0.18, w * 0.18, 1.4))),
  ]),
]
const phone = (s: ArtState) => slab(28, 54, s)
const tablet = (s: ArtState) => slab(48, 50, s)

function gameConsole(s: ArtState): Shape[] {
  return [
    shadow(4, 6, 34, 24),
    box(-26, -14, 0, 14, 28, 50, { top: 'hi', left: 'hi', right: 'mid' }),
    box(-12, -11, 0, 5, 22, 47, { top: 'dk', left: 'dk', right: 'dk' }),
    onLeft(-12, 11, 0, [rect(lit(s.on), 2, 8, 1.2, 32, 0.6)]),
    // The controller in front.
    onTop(-2, 6, 3, [rect('hi', 0, 0, 30, 14, 7), circle('dk', 9, 9.5, 2.6), circle('dk', 21, 9.5, 2.6), circle('ac', 24, 4.5, 1.4), circle('lo', 6, 4.5, 1.8)]),
  ]
}

function handheld(s: ArtState): Shape[] {
  return [
    shadow(0, 2, 38, 10),
    box(-38, -3, 4, 76, 6, 34, { top: 'mid', left: 'dk', right: 'lo' }),
    onLeft(-38, 3, 4, [rect(s.on === false ? 'dk' : 'glow', 16, 5, 44, 24, 1), circle('mid', 8, 23, 4), circle('mid', 68, 14, 4), circle('ac', 68, 26, 1.8), circle('lo', 72, 22, 1.8), rect('mid', 5, 10, 6, 2, 0.6), rect('mid', 7, 8, 2, 6, 0.6)]),
  ]
}

function printer(s: ArtState): Shape[] {
  return [
    shadow(0, 4, 36, 28),
    poly('hi', [[-16, -14, 34], [16, -14, 34], [16, -20, 54], [-16, -20, 54]]),
    box(-28, -18, 0, 56, 36, 28, { top: 'hi', left: 'mid', right: 'lo' }),
    box(-20, -14, 28, 40, 22, 6, { top: 'mid', left: 'hi', right: 'lo' }),
    onLeft(-28, 18, 0, [rect('dk', 8, 6, 40, 8, 1), circle(lit(s.on), 48, 22, 1.4), rect('dk', 6, 19, 14, 5, 1)]),
    poly('hi', [[-16, 18, 7], [16, 18, 7], [16, 34, 4], [-16, 34, 4]]),
  ]
}

function hub(s: ArtState): Shape[] {
  return [
    shadow(0, 2, 30, 26),
    box(-22, -22, 0, 44, 44, 11, { top: 'hi', left: 'mid', right: 'lo' }),
    onTop(0, 0, 11, [{ el: 'circle', a: { class: `ring ${s.on === false ? 'lo' : 'glow'}`, cx: 0, cy: 0, r: 9 } }, circle('mid', 0, 0, 5), ...[-14, 0, 14].map((x) => circle(lit(s.on), x, 17, 1.3))]),
  ]
}

function display(s: ArtState): Shape[] {
  return [
    shadow(0, 4, 32, 16),
    cone(0, -4, 0, 16, 11, 12, { side: 'mid', top: 'lo' }),
    box(-30, -2, 10, 60, 4, 36, { top: 'hi', left: 'hi', right: 'mid' }),
    onLeft(-30, 2, 10, [rect(s.on === false ? 'dk' : 'gl', 3, 3, 54, 30, 1), circle('glow', 44, 23, 4), rect('lo', 8, 20, 22, 6, 1), rect('lo', 8, 13, 30, 2.4, 1)]),
  ]
}

function container(s: ArtState): Shape[] {
  return [
    shadow(0, 2, 40, 20),
    box(-34, -13, 0, 68, 26, 30, { top: 'hi', left: 'ac', right: 'mid' }),
    onLeft(-34, 13, 0, Array.from({ length: 10 }, (_, i) => rect('lo', 3 + i * 6.4, 3, 1.6, 24, 0.4))),
    onRight(34, 13, 0, [line(13, 2, 13, 28), line(9, 6, 9, 24), line(17, 6, 17, 24), circle(lit(s.on), 21, 26, 1)]),
  ]
}

function air(s: ArtState): Shape[] {
  return [
    shadow(0, 2, 28, 14),
    box(-24, -8, 0, 48, 16, 42, { top: 'hi', left: 'hi', right: 'mid' }),
    onLeft(-24, 8, 0, [rect('dk', 6, 6, 36, 30, 2), ...[0, 1, 2, 3, 4].map((i) => rect(i === 3 ? 'ac' : lit(s.on), 11 + i * 5.8, 11, 3, 6 + ((i * 7) % 15), 1))]),
  ]
}

function unknown(): Shape[] {
  return [
    shadow(0, 2, 26, 22),
    box(-19, -19, 0, 38, 38, 32, { top: 'hi', left: 'mid', right: 'lo' }),
    onLeft(-19, 19, 0, [{ el: 'path', a: { class: 'mark', d: 'M13.5,21 A5.5,5.5 0 1 0 21,16 L19,14.6 L19,12.6 M19,8 L19,7.8' } }]),
  ]
}

const DRAW: Record<NetArtKind, (s: ArtState) => Shape[]> = {
  router, switch: netSwitch, ap, server, nas, laptop, desktop, phone, tablet, console: gameConsole, handheld, printer, hub, display, container, air, unknown,
}

/** Shapes for either set's drawing. */
export function drawMapArt(kind: MapArtKind, s: ArtState = {}): Shape[] {
  return isArtKind(kind) ? drawArt(kind, { ...s, on: s.on !== false }) : DRAW[kind](s)
}

/** Words in what a smart device calls itself, to the drawing that fits. */
const WORDS: [RegExp, MapArtKind][] = [
  [/garage|ratgdo|gate\b/i, 'garage'],
  [/vacuum|roomba|roborock|deebot/i, 'vacuum'],
  [/mower|automower/i, 'mower'],
  [/thermostat|ecobee|\bnest (?:learning|e)\b|tado/i, 'thermostat'],
  [/\block\b|schlage|nuki|august/i, 'lock'],
  [/blind|shade|curtain|roller|powerview/i, 'blinds'],
  [/wash|dryer|dishwash/i, 'washer'],
  [/powerwall|\bbattery\b/i, 'battery'],
  [/wallbox|charger|wall connector/i, 'charger'],
  [/awair|air (?:quality|purifier)|purifier/i, 'air'],
  [/\bfan\b/i, 'fan'],
  [/lamp|bulb|light|wled|hue\b/i, 'lamp'],
  [/plug|outlet|socket|kp1|hs1|plus\s?1|switch|relay/i, 'plug'],
]

/** Which drawing fits a host: by what it is, then by what it calls itself. */
export function hostArt(h: NetworkHost): MapArtKind {
  const id = deviceIdentity(h)
  const words = [h.model, h.name, h.hostname, id.product].filter(Boolean).join(' ')
  if (h.network?.kind === 'container') return 'container'
  switch (id.kind) {
    case 'this': return 'server'
    case 'router': return /\busw\b|\bus-\d|switch/i.test(words) ? 'switch' : /\bu[67]\b|\buap\b|nanohd|flexhd|\bac (?:lite|pro|lr|mesh)\b|access point|\bap\b/i.test(words) ? 'ap' : 'router'
    case 'storage': return 'nas'
    case 'printer': return 'printer'
    case 'camera': return 'camera'
    case 'tv': return 'tv'
    case 'speaker': return 'speaker'
    case 'hub': return 'hub'
    case 'light': return 'lamp'
    case 'game': return /deck|switch|portal|ally/i.test(words) ? 'handheld' : 'console'
    case 'media': return /hub|display|show/i.test(words) ? 'display' : /tv|roku|chromecast|stick/i.test(words) ? 'tv' : 'speaker'
    case 'computer': return /book|laptop|air\b|thinkpad/i.test(words) ? 'laptop' : 'desktop'
    case 'personal': return /ipad|tab(?:let)?\b/i.test(words) ? 'tablet' : 'phone'
    case 'smart': return WORDS.find(([re]) => re.test(words))?.[1] ?? 'sensor'
    default: return 'unknown'
  }
}

/** The drawing for something behind a hub, from its name and model. */
export const childArt = (words: string): MapArtKind => WORDS.find(([re]) => re.test(words))?.[1] ?? 'sensor'

