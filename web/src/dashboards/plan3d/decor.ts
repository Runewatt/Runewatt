// The models furniture is drawn from: decor.json, made from Quaternius' Ultimate House Interior Pack
// (CC0, https://quaternius.com) by scripts/decor.py. Only their shapes come from there. Sizes and
// colors are furniture.ts's, so a model is stretched and painted, and one can stand for many pieces.
import data from './decor.json'
import { stretched, type Look } from './furniture'

interface Model {
  /** Corners, three numbers each: 0 to STEPS across the model, from its left, bottom and back. */
  p: string
  /** For each color, the corners its triangles go between. */
  parts: string[]
}
const STEPS = 4095
const MODELS = data as Record<string, Model>
export const models = (): string[] => Object.keys(MODELS)

function numbers(text: string): Uint16Array {
  const raw = atob(text)
  const out = new Uint16Array(raw.length / 2)
  for (let i = 0; i < out.length; i++) out[i] = raw.charCodeAt(i * 2) | (raw.charCodeAt(i * 2 + 1) << 8)
  return out
}
const read = new Map<string, { p: Uint16Array; parts: Uint16Array[] }>()
function modelOf(name: string) {
  let m = read.get(name)
  if (!m) {
    const raw = Object.hasOwn(MODELS, name) ? MODELS[name]! : { p: '', parts: [] }
    read.set(name, (m = { p: numbers(raw.p), parts: raw.parts.map(numbers) }))
  }
  return m
}

/** The triangles of a piece at its size, for each of its colors: nine numbers each, in meters, round its
 *  middle and up from 0. */
export function shapesOf({ piece, size }: Pick<Look, 'piece' | 'size'>): Float32Array[] {
  const m = modelOf(piece.model!)
  const usual = [piece.w, piece.h, piece.d]
  const at = new Float32Array(m.p.length)
  for (let i = 0; i < at.length; i++) {
    const k = i % 3
    const x = m.p[i]! / STEPS
    // Taller is taller all the way up; only wider and deeper leave the ends alone.
    at[i] = (piece.whole || k === 1 ? x * size[k]! : stretched(x, usual[k]!, size[k]!)) - (k === 1 ? 0 : size[k]! / 2)
  }
  return m.parts.map((part) => {
    const out = new Float32Array(part.length * 3)
    part.forEach((c, i) => out.set(at.subarray(c * 3, c * 3 + 3), i * 3))
    return out
  })
}
