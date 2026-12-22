// What a plan is furnished with. Each kind of thing (a door, a window, a lamp, a TV) is one model
// shaped by its settings, and its ready-made styles are just named sets of settings: a patio door is
// a door that slides, with glass and two panels, and five panels is that with one number changed.
// elements.json lists every kind, its settings with their limits, and its styles; the server checks
// dashboards against the same file (crates/runewatt-pkg/src/plan_elements.json).
import type { PlanElement } from '../types'
import { normalizeHex } from '../theme'
import spec from './elements.json'

export interface Param {
  min?: number
  max?: number
  whole?: boolean
  of?: string[]
  color?: boolean
  default?: number | string
}
export interface Kind {
  params: Record<string, Param>
  styles: Record<string, Record<string, number | string>>
}
export type Group = 'opening' | 'body' | 'furniture'
export type Values = Record<string, number | string | undefined>

const NONE: Kind = { params: {}, styles: {} }
const FURNITURE = spec.furniture.kinds as Record<string, Kind['styles']>

export const kindsOf = (group: Group): string[] => Object.keys(group === 'furniture' ? FURNITURE : spec[group])
export function kindOf(group: Group, kind: string): Kind {
  // Furniture shares one set of settings, and its styles are models of their own (furniture.ts).
  if (group === 'furniture') return { params: spec.furniture.params, styles: (Object.hasOwn(FURNITURE, kind) && FURNITURE[kind]) || {} }
  const all = spec[group] as Record<string, Kind>
  return Object.hasOwn(all, kind) ? all[kind]! : NONE
}

/** Every setting of an element: its own, else its style's, else the usual one. */
export function valuesOf(group: Group, el: Pick<PlanElement, 'kind' | 'style'> & Record<string, unknown>): Values {
  const k = kindOf(group, el.kind)
  const style = (el.style && Object.hasOwn(k.styles, el.style) ? k.styles[el.style] : Object.values(k.styles)[0]) ?? {}
  const out: Values = {}
  for (const [key, p] of Object.entries(k.params)) out[key] = (el[key] as number | string | undefined) ?? style[key] ?? p.default
  return out
}

/** Sets one setting, or lets go of it when it's what the style already says. */
export function setValue(group: Group, el: PlanElement, key: string, value: number | string | undefined) {
  delete el[key]
  if (value !== undefined && value !== '' && valuesOf(group, el)[key] !== value) el[key] = value
}

/** Changes the style, dropping the settings made over the old one. */
export function setStyle(group: Group, el: PlanElement, style: string) {
  for (const key of Object.keys(kindOf(group, el.kind).params)) if (key !== 'turn') delete el[key]
  delete el.style
  const first = Object.keys(kindOf(group, el.kind).styles)[0]
  if (style && style !== first) el.style = style
}

export type Problem =
  | { key: string; why: 'unknown' | 'required' | 'color' }
  | { key: string; why: 'of'; list: string[] }
  | { key: string; why: 'whole' | 'number'; min: number; max: number }

/** What's wrong with an element's kind, style and settings (its spot is checked by the caller). */
export function problemsOf(group: Group, el: Record<string, unknown>, skip: string[] = []): Problem[] {
  if (el.kind === undefined) return [{ key: 'kind', why: 'required' }]
  const kinds = kindsOf(group)
  if (!kinds.includes(el.kind as string)) return [{ key: 'kind', why: 'of', list: kinds }]
  const k = kindOf(group, el.kind as string)
  const out: Problem[] = []
  for (const [key, x] of Object.entries(el)) {
    if (key === 'kind' || skip.includes(key)) continue
    if (key === 'style') {
      const list = Object.keys(k.styles)
      if (!list.includes(x as string)) out.push({ key, why: 'of', list })
      continue
    }
    const p = Object.hasOwn(k.params, key) ? k.params[key]! : undefined
    if (!p) out.push({ key, why: 'unknown' })
    else if (p.of) {
      if (!p.of.includes(x as string)) out.push({ key, why: 'of', list: p.of })
    } else if (p.color) {
      if (!normalizeHex(x, false)) out.push({ key, why: 'color' })
    } else if (typeof x !== 'number' || !Number.isFinite(x) || x < p.min! || x > p.max! || (p.whole && !Number.isInteger(x))) out.push({ key, why: p.whole ? 'whole' : 'number', min: p.min!, max: p.max! })
  }
  return out
}

// ---- how doors move ----

/** One panel of a door or window: where its middle is along the opening (0 is the opening's own
 *  middle) and out from the wall, how it's turned, its width, and how much of its height is left. */
export interface Leaf {
  x: number
  z: number
  turn: number
  width: number
  rise: number
}

const lerp = (a: number, b: number, k: number) => a + (b - a) * k

/** Where a door's panels are when it's `open` (0 shut, 1 wide open). */
export function leavesOf(v: Values, open: number): Leaf[] {
  const w = v.width as number
  const n = Math.max(1, v.panels as number)
  const out: Leaf[] = []
  const dir = v.swing === 'out' ? -1 : 1
  /** A panel hung on a hinge at `x`, reaching toward `to` (1 or -1). */
  const hung = (x: number, to: number, width: number, a: number): Leaf => ({ x: x + (to * width * Math.cos(a)) / 2, z: (dir * width * Math.sin(a)) / 2, turn: -to * dir * a, width, rise: 1 })
  const swing = open * 1.65
  switch (v.way) {
    case 'double':
      return [hung(-w / 2, 1, w / 2, swing), hung(w / 2, -1, w / 2, swing)]
    case 'garage':
      return [{ x: 0, z: 0, turn: 0, width: w, rise: Math.max(0.06, 1 - open) }]
    case 'sliding': {
      const pw = w / n
      // One panel alone has nowhere to go inside the opening: it slides along the wall beside it.
      if (n === 1) return [{ x: (v.side === 'right' ? 1 : -1) * open * w, z: dir * 0.13, turn: 0, width: w, rise: 1 }]
      for (let i = 0; i < n; i++) {
        // Each on its own track, they end up behind the one at the end that stays put.
        const right = v.side === 'right' || (v.side === 'both' && i >= n / 2)
        const last = right ? n - 1 : 0
        const track = Math.abs(i - last)
        out.push({ x: lerp(i, last, open) * pw - w / 2 + pw / 2, z: (track % 6) * 0.035 - 0.03, turn: 0, width: pw + 0.02, rise: 1 })
      }
      return out
    }
    case 'folding': {
      const pw = w / n
      const right = v.side === 'right'
      const a = open * 1.45
      // Zigzag, gathered toward the side it folds to.
      for (let i = 0; i < n; i++) {
        const along = -w / 2 + pw * Math.cos(a) * (i + 0.5)
        const turn = (i % 2 ? 1 : -1) * dir * a
        out.push({ x: right ? -along : along, z: (dir * pw * Math.sin(a)) / 2, turn: right ? -turn : turn, width: pw, rise: 1 })
      }
      return out
    }
    default:
      return [v.side === 'right' ? hung(w / 2, -1, w, swing) : hung(-w / 2, 1, w, swing)]
  }
}
