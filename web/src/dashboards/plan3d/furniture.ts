// The furniture of the 3D floor plan. Every piece is a kind (a sofa) in a style (modern, large, a
// corner one), at any size and in any colors. Most are drawn from the models in decor.json, and the
// rest from the kit here: a few boxes, cylinders and balls. All are in meters, drawn round their own
// middle and facing down the plan (their back to the top). This says what each is and how it's sized
// and colored; scene.ts and sketch.ts draw it.
import type { PlanElement } from '../types'
import { kindOf, valuesOf } from './elements'

/** x, y (its bottom), z, then its size; `r` rounds a box's edges. */
export type Part =
  | { s: 'box'; at: [number, number, number]; size: [number, number, number]; r?: number; c: string }
  | { s: 'cyl'; at: [number, number, number]; r0: number; r1: number; h: number; c: string }
  | { s: 'ball'; at: [number, number, number]; r: number; c: string }

const OAK = '#96714c'
const WALNUT = '#6f543f'
const DARK = '#363a40'
const WHITE = '#f2f4f4'
const STEEL = '#cfd5d8'
const CABINET = '#647d77'
const TOP = '#ece8e0'

const box = (c: string, x: number, y: number, z: number, w: number, h: number, d: number, r = 0.02): Part => ({ s: 'box', at: [x, y, z], size: [w, h, d], r, c })
const cyl = (c: string, x: number, y: number, z: number, r0: number, r1: number, h: number): Part => ({ s: 'cyl', at: [x, y, z], r0, r1, h, c })
const ball = (c: string, x: number, y: number, z: number, r: number): Part => ({ s: 'ball', at: [x, y, z], r, c })
/** Something at each corner of a w by d rectangle. */
const four = (w: number, d: number, f: (x: number, z: number) => Part): Part[] => [f(-w / 2, -d / 2), f(w / 2, -d / 2), f(-w / 2, d / 2), f(w / 2, d / 2)]
const legs = (c: string, w: number, d: number, h: number, r = 0.025) => four(w, d, (x, z) => cyl(c, x, 0, z, r * 0.8, r, h))

const cabinet = (w: number): Part[] => [box(CABINET, 0, 0, 0, w, 0.86, 0.58, 0.01), box(TOP, 0, 0.86, 0.01, w, 0.04, 0.62, 0.012)]

export const KIT: Record<string, Part[]> = {
  'coffee-table': [box(OAK, 0, 0.32, 0, 1.1, 0.055, 0.6), ...legs(WALNUT, 0.95, 0.45, 0.32)],
  rug: [box('#d8cdbc', 0, 0, 0, 2.6, 0.02, 1.8, 0.008)],
  'dining-table': [box(OAK, 0, 0.7, 0, 1.8, 0.05, 0.9), ...four(1.66, 0.76, (x, z) => box(WALNUT, x, 0, z, 0.06, 0.7, 0.06, 0.01))],
  counter: cabinet(1.2),
  island: [box(CABINET, 0, 0, -0.08, 1.8, 0.88, 0.68, 0.012), box(TOP, 0, 0.88, 0, 1.9, 0.045, 0.95, 0.015)],
  wardrobe: [box('#d8cfbf', 0, 0, 0, 1.4, 1.48, 0.58), box('#a79f90', 0, 0.05, 0.291, 0.01, 1.4, 0.004, 0), box(DARK, -0.06, 0.65, 0.3, 0.015, 0.2, 0.02, 0), box(DARK, 0.06, 0.65, 0.3, 0.015, 0.2, 0.02, 0)],
  bookcase: [
    box(WALNUT, 0, 0, -0.14, 1.0, 1.42, 0.03, 0.005),
    ...[-0.485, 0.485].map((x) => box(WALNUT, x, 0, 0, 0.03, 1.42, 0.3, 0.005)),
    ...[0, 0.46, 0.92, 1.4].map((y) => box(WALNUT, 0, y, 0, 0.96, 0.025, 0.3, 0.004)),
    ...[0.025, 0.485, 0.945].flatMap((y, k) => Array.from({ length: 11 }, (_, i) => box(['#b9583f', '#d39c50', '#4f7183', '#5f8a55', '#dcd6ca'][(i * 2 + k) % 5]!, -0.42 + i * 0.075, y, 0, 0.055, 0.24 + ((i * 7 + k) % 4) * 0.035, 0.2, 0.004))),
  ],
  desk: [
    box(OAK, 0, 0.7, 0, 1.5, 0.045, 0.7),
    ...[-0.68, 0.68].map((x) => box(DARK, x, 0, 0, 0.05, 0.7, 0.6, 0.01)),
    box('#1f242a', 0, 0.86, -0.2, 0.72, 0.42, 0.035, 0.012),
    cyl('#1f242a', 0, 0.745, -0.22, 0.1, 0.03, 0.13),
    box('#dfe3e5', 0, 0.746, 0.1, 0.42, 0.015, 0.14, 0.005),
  ],
  'office-chair': [cyl(DARK, 0, 0, 0, 0.28, 0.2, 0.05), cyl(DARK, 0, 0.05, 0, 0.03, 0.03, 0.36), box('#46607a', 0, 0.41, 0, 0.5, 0.09, 0.48, 0.04), box('#46607a', 0, 0.53, -0.23, 0.46, 0.5, 0.07, 0.03)],
  shower: [box(WHITE, 0, 0, 0, 0.95, 0.06, 0.95), cyl(STEEL, -0.4, 0.06, -0.4, 0.014, 0.014, 1.4), cyl(STEEL, -0.28, 1.42, -0.28, 0.1, 0.1, 0.02), box('#bcd9df', 0, 0.06, 0.46, 0.95, 0.04, 0.02, 0), box('#bcd9df', 0.46, 0.06, 0, 0.02, 0.04, 0.95, 0)],
  basin: [box(OAK, 0, 0.3, 0, 0.9, 0.44, 0.44), box(WHITE, 0, 0.74, 0, 0.92, 0.075, 0.46, 0.03), box('#d5dcde', 0, 0.812, 0.03, 0.44, 0.008, 0.28, 0.003), cyl(STEEL, 0, 0.81, -0.16, 0.014, 0.014, 0.16)],
  stairs: Array.from({ length: 10 }, (_, i) => box(i % 2 ? '#b58d62' : '#bd956a', 0, 0, 1.17 - i * 0.26, 1.0, 0.145 * (i + 1), 0.26, 0.006)),
  tree: [cyl('#6d5442', 0, 0, 0, 0.09, 0.06, 0.9), ball('#4f7a4c', 0, 1.35, 0, 0.62), ball('#4f7a4c', 0.3, 1, 0.15, 0.42), ball('#4f7a4c', -0.28, 1.05, -0.1, 0.45)],
  car: [
    box('#8b98a5', 0, 0.22, 0, 1.8, 0.5, 4.35, 0.16),
    box('#2b3138', 0, 0.66, -0.15, 1.58, 0.42, 2.3, 0.18),
    box('#8b98a5', 0, 1.02, -0.15, 1.4, 0.08, 1.7, 0.03),
    ...four(1.62, 2.7, (x, z) => box('#22262b', x, 0, z, 0.22, 0.62, 0.62, 0.1)),
    ...[-0.62, 0.62].map((x) => box('#fff3d6', x, 0.46, 2.165, 0.34, 0.12, 0.03, 0.01)),
  ],
}

const reach = (p: Part) => (p.s === 'box' ? p.at[1] + p.size[1] : p.s === 'cyl' ? p.at[1] + p.h : p.at[1] + p.r)
const bulk = (p: Part) => (p.s === 'box' ? p.size[0] * p.size[1] * p.size[2] : p.s === 'cyl' ? 3.1 * Math.max(p.r0, p.r1) ** 2 * p.h : 4.2 * p.r ** 3)

/** One piece in one style, as it usually is. */
export interface Piece {
  /** Its name in decor.json; without one, KIT has it. */
  model?: string
  /** Its usual size in meters. */
  w: number
  d: number
  h: number
  /** How high something on it stands; 0 when nothing does. */
  top: number
  /** Round or fine all over, so it grows as a whole. The rest keep their ends (arms, legs, posts) as
   *  they are and get longer in between. */
  whole?: boolean
  /** The one there's most of first: what `color`, `color2` and `color3` change. */
  colors: string[]
  /** Colors that are a shade of another, by place: they go with it until they're set themselves. */
  shades?: Record<number, number>
}

function kit(kind: string, w: number, d: number, top: number): Piece {
  const parts = KIT[kind]!
  const sum = new Map<string, number>()
  for (const p of parts) sum.set(p.c, (sum.get(p.c) ?? 0) + bulk(p))
  return { w, d, h: Math.max(0.02, ...parts.map(reach)), top, whole: true, colors: [...sum].sort((a, b) => b[1] - a[1]).map(([c]) => c) }
}

/** Every kind in each of its styles, the usual one first. A kind with one look has it as `plain`. */
export const PIECES: Record<string, Record<string, Piece>> = {
  sofa: {
    classic: { model: 'couch-medium', w: 2.2, d: 0.97, h: 0.86, top: 0, colors: ['#b8913f', '#8a6a4a'] },
    modern: { model: 'couch-medium-mwgq94zhdz', w: 2.2, d: 1.0, h: 0.86, top: 0, colors: ['#47637c', '#33363b'] },
    large: { model: 'couch-large', w: 2.6, d: 1.0, h: 0.92, top: 0, colors: ['#7d3b35', '#a8554a'], shades: { 1: 0 } },
    corner: { model: 'l-couch', w: 2.8, d: 2.1, h: 0.95, top: 0, colors: ['#8b8179', '#a79c92'], shades: { 1: 0 } },
  },
  armchair: {
    modern: { model: 'couch-small', w: 1.15, d: 0.95, h: 0.84, top: 0, colors: ['#47637c', '#33363b'] },
    cube: { model: 'couch-small-x9msj0gtb5', w: 0.95, d: 0.9, h: 0.62, top: 0, colors: ['#8b8179', '#a79c92'], shades: { 1: 0 } },
  },
  'coffee-table': {
    rectangle: kit('coffee-table', 1.1, 0.6, 0.38),
    round: { model: 'table-round-small-57w671wvs2', w: 0.85, d: 0.85, h: 0.42, top: 0.42, whole: true, colors: ['#8a6a4a'] },
  },
  'tv-stand': {
    long: { model: 'drawer-g1h0wnchqf', w: 1.9, d: 0.45, h: 0.48, top: 0.48, colors: ['#8a6a4a', '#a98660', '#5f4733'], shades: { 1: 0, 2: 0 } },
    short: { model: 'drawer', w: 1.3, d: 0.45, h: 0.5, top: 0.5, colors: ['#8a6a4a', '#a98660', '#5f4733'], shades: { 1: 0, 2: 0 } },
    open: { model: 'shelf-small', w: 1.6, d: 0.42, h: 0.42, top: 0.42, colors: ['#eceae4'] },
  },
  rug: {
    bordered: { model: 'rug', w: 2.6, d: 1.8, h: 0.02, top: 0, colors: ['#7d3b35', '#dca95a'] },
    round: { model: 'round-rug', w: 2.0, d: 2.0, h: 0.02, top: 0, whole: true, colors: ['#7d3b35', '#dca95a'] },
    plain: kit('rug', 2.6, 1.8, 0),
  },
  'dining-table': {
    rectangle: kit('dining-table', 1.8, 0.9, 0.75),
    oval: { model: 'table-round-large', w: 2.0, d: 1.0, h: 0.75, top: 0.75, colors: ['#8a6a4a'] },
    round: { model: 'table-round-small', w: 1.15, d: 1.15, h: 0.75, top: 0.75, whole: true, colors: ['#8a6a4a'] },
  },
  chair: {
    slats: { model: 'chair-rlyhe93nne', w: 0.45, d: 0.48, h: 0.92, top: 0, whole: true, colors: ['#8a6a4a'] },
    ladder: { model: 'chair', w: 0.45, d: 0.48, h: 0.92, top: 0, whole: true, colors: ['#8a6a4a'] },
  },
  stool: {
    round: { model: 'stool', w: 0.38, d: 0.38, h: 0.7, top: 0, whole: true, colors: ['#8a6a4a', '#b8aea4'] },
  },
  counter: {
    plain: kit('counter', 1.2, 0.62, 0.9),
  },
  sink: {
    plain: { model: 'kitchen-sink', w: 0.7, d: 0.62, h: 1.07, top: 0.92, colors: ['#647d77', '#eceae4', '#ece8e0', '#aab1b6'] },
  },
  stove: {
    plain: { model: 'oven', w: 0.6, d: 0.6, h: 0.94, top: 0, whole: true, colors: ['#aab1b6', '#5a6066', '#33363b', '#9fb4bf', '#eceae4'] },
  },
  fridge: {
    plain: { model: 'kitchen-fridge', w: 0.8, d: 0.7, h: 1.48, top: 0, colors: ['#eceae4', '#33363b'] },
  },
  island: {
    plain: kit('island', 1.9, 0.95, 0.92),
  },
  bed: {
    double: { model: 'bed-king', w: 1.75, d: 2.1, h: 0.9, top: 0, colors: ['#8a6a4a', '#a8554a', '#eceae4', '#7d3b35', '#c9ccce'], shades: { 3: 1 } },
  },
  'single-bed': {
    single: { model: 'bed-single', w: 1.0, d: 2.05, h: 0.85, top: 0, colors: ['#8a6a4a', '#a8554a', '#eceae4', '#7d3b35', '#c9ccce'], shades: { 3: 1 } },
    bunk: { model: 'bunk-bed', w: 1.1, d: 2.05, h: 1.48, top: 0, colors: ['#8a6a4a', '#a8554a', '#eceae4', '#c9ccce'] },
  },
  nightstand: {
    drawer: { model: 'night-stand-08s1j15jcx', w: 0.46, d: 0.42, h: 0.5, top: 0.5, colors: ['#8a6a4a', '#8d8074'] },
    'two-drawers': { model: 'night-stand-7cobkfclnv', w: 0.46, d: 0.42, h: 0.5, top: 0.5, colors: ['#8a6a4a', '#8d8074'] },
    shelf: { model: 'night-stand', w: 0.46, d: 0.42, h: 0.5, top: 0.5, colors: ['#8a6a4a', '#8d8074'] },
  },
  wardrobe: {
    doors: kit('wardrobe', 1.4, 0.58, 0),
    open: { model: 'shelf-large', w: 1.6, d: 0.5, h: 1.48, top: 0, colors: ['#eceae4'] },
  },
  dresser: {
    four: { model: 'drawer-8xzqezl2w3', w: 1.2, d: 0.48, h: 0.82, top: 0.82, colors: ['#8a6a4a', '#a98660', '#5f4733'], shades: { 1: 0, 2: 0 } },
    three: { model: 'drawer-n3eri89oeo', w: 1.2, d: 0.48, h: 0.7, top: 0.7, colors: ['#8a6a4a', '#a98660', '#5f4733'], shades: { 1: 0, 2: 0 } },
    wide: { model: 'drawer-t4udbyp90c', w: 1.7, d: 0.5, h: 0.75, top: 0.75, colors: ['#8a6a4a', '#a98660', '#5f4733'], shades: { 1: 0, 2: 0 } },
  },
  bookcase: {
    plain: kit('bookcase', 1.0, 0.32, 0),
  },
  'wall-shelf': {
    wide: { model: 'shelf-small', w: 0.95, d: 0.24, h: 0.28, top: 0.28, colors: ['#eceae4'] },
    small: { model: 'shelf-small-tfdguv2rye', w: 0.55, d: 0.26, h: 0.22, top: 0.22, colors: ['#eceae4'] },
  },
  desk: {
    plain: kit('desk', 1.5, 0.7, 0.75),
  },
  'office-chair': {
    plain: kit('office-chair', 0.6, 0.6, 0),
  },
  bath: {
    plain: { model: 'bathtub', w: 1.7, d: 0.78, h: 0.58, top: 0, colors: ['#eceae4', '#c9ccce'] },
  },
  shower: {
    plain: kit('shower', 0.95, 0.95, 0),
  },
  toilet: {
    plain: { model: 'toilet', w: 0.42, d: 0.66, h: 0.76, top: 0, whole: true, colors: ['#eceae4'] },
  },
  basin: {
    cabinet: kit('basin', 0.9, 0.46, 0.82),
    wall: { model: 'bathroom-sink', w: 0.6, d: 0.42, h: 0.62, top: 0, whole: true, colors: ['#eceae4', '#c9ccce'] },
  },
  washer: {
    plain: { model: 'washing-machine', w: 0.62, d: 0.62, h: 0.87, top: 0.87, whole: true, colors: ['#eceae4', '#c9ccce', '#33363b'] },
  },
  fireplace: {
    plain: { model: 'fireplace', w: 1.5, d: 0.5, h: 1.15, top: 1.15, colors: ['#d9d3c6'] },
  },
  stairs: {
    plain: kit('stairs', 1.0, 2.6, 0),
  },
  column: {
    plain: { model: 'column-round', w: 0.5, d: 0.5, h: 1.5, top: 0, colors: ['#d9d3c6'] },
  },
  plant: {
    palm: { model: 'houseplant-dveij0xnpx', w: 0.75, d: 0.75, h: 0.85, top: 0, whole: true, colors: ['#6f9a45', '#c9ccce', '#5c4636'] },
    monstera: { model: 'houseplant-bfloqiv5up', w: 0.8, d: 0.8, h: 0.75, top: 0, whole: true, colors: ['#6f9a45', '#33363b', '#5c4636'] },
    'tall-monstera': { model: 'houseplant-f6gpjbegg0', w: 0.6, d: 0.55, h: 0.9, top: 0, whole: true, colors: ['#6f9a45', '#33363b', '#5c4636'] },
    snake: { model: 'houseplant-vtjh4irl4w', w: 0.32, d: 0.32, h: 0.8, top: 0, whole: true, colors: ['#6f9a45', '#33363b', '#5c4636'] },
    fern: { model: 'houseplant-iblx2jz90o', w: 0.45, d: 0.45, h: 0.38, top: 0, whole: true, colors: ['#6f9a45', '#33363b', '#5c4636'] },
    cactus: { model: 'cactus', w: 0.32, d: 0.32, h: 0.75, top: 0, whole: true, colors: ['#4f7a4c', '#33363b', '#5c4636', '#dca95a'] },
    'small-cactus': { model: 'houseplant', w: 0.2, d: 0.2, h: 0.28, top: 0, whole: true, colors: ['#33363b', '#4f7a4c', '#5c4636', '#dca95a'] },
    dry: { model: 'dead-houseplant', w: 0.38, d: 0.38, h: 1.0, top: 0, whole: true, colors: ['#33363b', '#5c4636', '#8a6a4a'] },
  },
  'trash-can': {
    open: { model: 'trashcan', w: 0.3, d: 0.3, h: 0.42, top: 0, whole: true, colors: ['#aab1b6'] },
    lid: { model: 'trashcan-large', w: 0.42, d: 0.42, h: 0.62, top: 0, whole: true, colors: ['#aab1b6'] },
    small: { model: 'trashcan-small-zwytk2smba', w: 0.24, d: 0.24, h: 0.28, top: 0, whole: true, colors: ['#aab1b6'] },
    square: { model: 'trashcan-small', w: 0.32, d: 0.22, h: 0.45, top: 0, whole: true, colors: ['#aab1b6', '#33363b'] },
    wheels: { model: 'trashcan-xswahu252t', w: 0.58, d: 0.72, h: 1.05, top: 0, whole: true, colors: ['#4f7a4c', '#33363b'] },
  },
  'towel-rack': {
    plain: { model: 'towel-rack', w: 0.65, d: 0.1, h: 0.36, top: 0, colors: ['#eceae4', '#aab1b6', '#a8554a'] },
  },
  'toilet-roll': {
    holder: { model: 'bathroom-toilet-paper', w: 0.15, d: 0.12, h: 0.17, top: 0, whole: true, colors: ['#eceae4', '#aab1b6', '#5c4636'] },
    stack: { model: 'toilet-paper-stack', w: 0.24, d: 0.24, h: 0.27, top: 0, whole: true, colors: ['#eceae4', '#5c4636'] },
  },
  plate: {
    plain: { model: 'square-plate', w: 0.25, d: 0.25, h: 0.02, top: 0, whole: true, colors: ['#eceae4'] },
  },
  tree: {
    plain: kit('tree', 1.4, 1.4, 0),
  },
  car: {
    plain: kit('car', 1.85, 4.4, 0),
  },
}

const NOTHING: Piece = { w: 1, d: 1, h: 1, top: 0, colors: [] }
export function pieceOf(kind: string, style?: string): Piece {
  const all = Object.hasOwn(PIECES, kind) ? PIECES[kind]! : {}
  return (style && Object.hasOwn(all, style) ? all[style] : Object.values(all)[0]) ?? NOTHING
}
/** The styles to choose from (none when a kind has one look). */
export const stylesOf = (kind: string): string[] => Object.keys(kindOf('furniture', kind).styles)

const rgb = (c: string) => [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16))
/** `own` made as much lighter or darker as `shade` is than `base`. */
function shaded(own: string, base: string, shade: string): string {
  const [o, b, s] = [rgb(own), rgb(base), rgb(shade)]
  const light = (c: number[]) => 0.3 * c[0]! + 0.59 * c[1]! + 0.11 * c[2]!
  const k = light(s) / Math.max(1, light(b))
  const to = k > 1 ? 255 : 0
  const by = k > 1 ? Math.min(1, (light(s) - light(b)) / Math.max(1, 255 - light(b))) : 1 - k
  return `#${o.map((x) => Math.round(x + (to - x) * by).toString(16).padStart(2, '0')).join('')}`
}

/** A piece as its settings have it. */
export interface Look {
  kind: string
  piece: Piece
  /** Wide, tall and deep, in meters. */
  size: [number, number, number]
  colors: string[]
  turn: number
  /** Off the floor. */
  lift: number
  /** How high something on it stands; 0 when nothing does. */
  top: number
}
export function lookOf(el: Pick<PlanElement, 'kind' | 'style'>): Look {
  const v = valuesOf('furniture', el)
  const piece = pieceOf(el.kind, el.style)
  const size: Look['size'] = [(v.width as number) ?? piece.w, (v.height as number) ?? piece.h, (v.depth as number) ?? piece.d]
  const own = [v.color, v.color2, v.color3] as (string | undefined)[]
  const colors = piece.colors.map((c, i) => {
    const of = piece.shades?.[i]
    return own[i] ?? (of !== undefined && own[of] ? shaded(own[of]!, piece.colors[of]!, c) : c)
  })
  const lift = v.lift as number
  return { kind: el.kind, piece, size, colors, turn: v.turn as number, lift, top: piece.top ? lift + (piece.top * size[1]) / piece.h : 0 }
}

/** Where a spot from 0 to 1 along a side usually `usual` long goes when that side is `now` long: the
 *  quarter at each end keeps its length, and the middle takes the rest. A side too short for that
 *  shrinks its ends as well. */
export function stretched(at: number, usual: number, now: number): number {
  const end = Math.min(usual * 0.25, now * 0.4)
  if (at <= 0.25) return (at / 0.25) * end
  if (at >= 0.75) return now - ((1 - at) / 0.25) * end
  return end + ((at - 0.25) / 0.5) * (now - 2 * end)
}
