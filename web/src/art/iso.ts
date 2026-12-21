// A small isometric drawing kit for Runewatt's built-in illustrations (art.ts, house.ts). Every
// picture is built from the same few solids in the same projection, lit from the same side and
// filled from the same handful of tones, so a vacuum, a speaker and the house in the power flow
// card look like one set. Tones are class names, not colors: the card's theme fills them
// (art.css), so the set turns dark with a dark theme and takes its accent.
//
// World units: x runs to the right and toward the viewer, y to the left and toward the viewer,
// z up. Seen from above the front corner, three faces of a box show: its top (lit), its left face
// (the y side, half lit) and its right face (the x side, in shade).

/** A tone the theme fills: top, left and right faces, dark parts, accent, glass, a lit part,
 *  shadow on the ground, grass and the earth under it, a roof, a solar panel, a fine line, or
 *  nothing. */
export type Tone = 'hi' | 'mid' | 'lo' | 'dk' | 'ac' | 'gl' | 'glow' | 'sh' | 'grass' | 'earth' | 'roof' | 'panel' | 'line' | 'none'

/** An SVG element: its tag, attributes and children. */
export interface Shape {
  el: 'g' | 'path' | 'polygon' | 'polyline' | 'ellipse' | 'circle' | 'rect' | 'line'
  a: Record<string, string | number>
  c?: Shape[]
}

const C = Math.cos(Math.PI / 6)
const S = 0.5
const r2 = (n: number) => Math.round(n * 100) / 100

/** Where a point in the world lands on the picture. */
export function P(x: number, y: number, z: number): [number, number] {
  return [r2((x - y) * C), r2((x + y) * S - z)]
}

/** Points for a polygon or polyline. */
export function pts(list: [number, number, number][]): string {
  return list.map(([x, y, z]) => P(x, y, z).join(',')).join(' ')
}

const cls = (tone: Tone, extra?: string) => (extra ? `${tone} ${extra}` : tone)

/** A flat shape through world points. */
export function poly(tone: Tone, list: [number, number, number][], extra?: string): Shape {
  return { el: 'polygon', a: { class: cls(tone, extra), points: pts(list) } }
}

export interface BoxTones {
  top?: Tone
  left?: Tone
  right?: Tone
}

/** A box from its back corner (x, y, z), w along x, d along y, h up. */
export function box(x: number, y: number, z: number, w: number, d: number, h: number, t: BoxTones = {}, extra?: string): Shape {
  const [x1, y1, z1] = [x + w, y + d, z + h]
  return {
    el: 'g',
    a: extra ? { class: extra } : {},
    c: [
      poly(t.left ?? 'mid', [[x, y1, z], [x1, y1, z], [x1, y1, z1], [x, y1, z1]]),
      poly(t.right ?? 'lo', [[x1, y, z], [x1, y1, z], [x1, y1, z1], [x1, y, z1]]),
      poly(t.top ?? 'hi', [[x, y, z1], [x1, y, z1], [x1, y1, z1], [x, y1, z1]]),
    ],
  }
}

/** A standing cylinder on (cx, cy, z), r across, h tall: its body shaded on the right, its top
 *  lit. */
export function cylinder(cx: number, cy: number, z: number, r: number, h: number, t: { top?: Tone; side?: Tone } = {}, extra?: string): Shape {
  const [x, top] = P(cx, cy, z + h)
  const bot = P(cx, cy, z)[1]
  const rx = r2(Math.SQRT2 * r * C)
  const ry = r2(Math.SQRT2 * r * S)
  const side = t.side ?? 'mid'
  return {
    el: 'g',
    a: extra ? { class: extra } : {},
    c: [
      { el: 'path', a: { class: side, d: `M${r2(x - rx)},${top} L${r2(x - rx)},${bot} A${rx},${ry} 0 0 0 ${r2(x + rx)},${bot} L${r2(x + rx)},${top} Z` } },
      // The right half of the body, in shade.
      { el: 'path', a: { class: 'shade', d: `M${x},${r2(top + ry)} L${x},${r2(bot + ry)} A${rx},${ry} 0 0 0 ${r2(x + rx)},${bot} L${r2(x + rx)},${top} A${rx},${ry} 0 0 1 ${x},${r2(top + ry)} Z` } },
      { el: 'ellipse', a: { class: t.top ?? 'hi', cx: x, cy: top, rx, ry } },
    ],
  }
}

/** A tapered standing shape (a lamp shade, a bin): r0 at the bottom, r1 at the top. */
export function cone(cx: number, cy: number, z: number, r0: number, r1: number, h: number, t: { top?: Tone; side?: Tone } = {}): Shape {
  const [x, top] = P(cx, cy, z + h)
  const bot = P(cx, cy, z)[1]
  const k = Math.SQRT2
  const [a0, b0, a1, b1] = [r2(k * r0 * C), r2(k * r0 * S), r2(k * r1 * C), r2(k * r1 * S)]
  return {
    el: 'g',
    a: {},
    c: [
      { el: 'path', a: { class: t.side ?? 'mid', d: `M${r2(x - a1)},${top} L${r2(x - a0)},${bot} A${a0},${b0} 0 0 0 ${r2(x + a0)},${bot} L${r2(x + a1)},${top} Z` } },
      { el: 'path', a: { class: 'shade', d: `M${x},${r2(top + b1)} L${x},${r2(bot + b0)} A${a0},${b0} 0 0 0 ${r2(x + a0)},${bot} L${r2(x + a1)},${top} A${a1},${b1} 0 0 1 ${x},${r2(top + b1)} Z` } },
      { el: 'ellipse', a: { class: t.top ?? 'hi', cx: x, cy: top, rx: a1, ry: b1 } },
    ],
  }
}

const m = (a: number, b: number, c: number, d: number, [e, f]: [number, number]) => `matrix(${r2(a)} ${r2(b)} ${c === 0 ? 0 : r2(c)} ${r2(d)} ${e} ${f})`

/** Shapes drawn flat on a box's left face (the plane y = `y`), from the point (x, y, z): their
 *  own x runs along the world's x, their own y up. A circle drawn here is the right ellipse. */
export function onLeft(x: number, y: number, z: number, c: Shape[]): Shape {
  return { el: 'g', a: { transform: m(C, S, 0, -1, P(x, y, z)) }, c }
}

/** Shapes drawn flat on a box's right face (the plane x = `x`), from the point (x, y, z): their
 *  own x runs away from the viewer (toward smaller y), their own y up. */
export function onRight(x: number, y: number, z: number, c: Shape[]): Shape {
  return { el: 'g', a: { transform: m(C, -S, 0, -1, P(x, y, z)) }, c }
}

/** Shapes drawn flat on the ground or a top (the plane z = `z`), from (x, y, z): their own x
 *  along the world's x, their own y along its y. */
export function onTop(x: number, y: number, z: number, c: Shape[]): Shape {
  return { el: 'g', a: { transform: m(C, S, -C, S, P(x, y, z)) }, c }
}

/** A soft shadow on the ground under a thing. */
export function shadow(cx: number, cy: number, rx: number, ry = rx): Shape {
  return onTop(cx, cy, 0, [{ el: 'ellipse', a: { class: 'sh', cx: 0, cy: 0, rx, ry } }])
}

/** Flat shapes in a face's own units. */
export const rect = (tone: Tone, x: number, y: number, w: number, h: number, rx = 0, extra?: string): Shape => ({
  el: 'rect',
  a: { class: cls(tone, extra), x, y, width: w, height: h, ...(rx ? { rx } : {}) },
})
export const circle = (tone: Tone, cx: number, cy: number, r: number, extra?: string): Shape => ({ el: 'circle', a: { class: cls(tone, extra), cx, cy, r } })
export const line = (x1: number, y1: number, x2: number, y2: number, extra?: string): Shape => ({
  el: 'line',
  a: { class: cls('line', extra), x1, y1, x2, y2 },
})
/** A line through world points, for flows and cables. */
export function path3(list: [number, number, number][], cls2: string): Shape {
  return { el: 'polyline', a: { class: cls2, points: pts(list) } }
}
