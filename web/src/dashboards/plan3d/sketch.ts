// Small pictures of furniture for the planner: from above for the plan, and from the front corner for the
// shelf. Each is drawn once, with a depth buffer of its own, so the planner needs neither three.js nor
// hundreds of outlines on the page.
import { KIT, type Look, type Part } from './furniture'
import { shapesOf } from './decor'

type Tri = { c: string; at: Float32Array }

function partTris(p: Part): number[] {
  const out: number[] = []
  const [x, y, z] = p.at
  const quad = (a: number[], b: number[], c: number[], d: number[]) => out.push(...a, ...b, ...c, ...a, ...c, ...d)
  if (p.s === 'box') {
    const [w, h, d] = [p.size[0] / 2, p.size[1], p.size[2] / 2]
    const at = (i: number, j: number, k: number) => [x + i * w, y + j * h, z + k * d]
    quad(at(-1, 0, 1), at(1, 0, 1), at(1, 1, 1), at(-1, 1, 1))
    quad(at(1, 0, 1), at(1, 0, -1), at(1, 1, -1), at(1, 1, 1))
    quad(at(1, 0, -1), at(-1, 0, -1), at(-1, 1, -1), at(1, 1, -1))
    quad(at(-1, 0, -1), at(-1, 0, 1), at(-1, 1, 1), at(-1, 1, -1))
    quad(at(-1, 1, 1), at(1, 1, 1), at(1, 1, -1), at(-1, 1, -1))
    return out
  }
  const N = 14
  /** Rings of points from the bottom up, joined and closed at the top. */
  const rings: [number, number][] = p.s === 'cyl' ? [[p.r0, y], [p.r1, y + p.h], [0, y + p.h]] : [-90, -50, -15, 15, 50, 90].map((a) => [Math.cos((a * Math.PI) / 180) * p.r, y + Math.sin((a * Math.PI) / 180) * p.r])
  const on = ([r, h]: [number, number], i: number) => [x + Math.sin((i / N) * 2 * Math.PI) * r, h, z + Math.cos((i / N) * 2 * Math.PI) * r]
  for (let k = 1; k < rings.length; k++) for (let i = 0; i < N; i++) quad(on(rings[k - 1]!, i), on(rings[k - 1]!, i + 1), on(rings[k]!, i + 1), on(rings[k]!, i))
  return out
}

function trisOf(l: Look): Tri[] {
  if (l.piece.model) return shapesOf(l).map((at, i) => ({ c: l.colors[i]!, at }))
  const by = [l.size[0] / l.piece.w, l.size[1] / l.piece.h, l.size[2] / l.piece.d]
  return (KIT[l.kind] ?? []).map((p) => ({ c: l.colors[l.piece.colors.indexOf(p.c)] ?? p.c, at: new Float32Array(partTris(p).map((n, i) => n * by[i % 3]!)) }))
}

export interface Drawing {
  w: number
  h: number
  /** Four bytes a dot: red, green, blue and how solid. */
  dots: Uint8ClampedArray
}

/** Draws a piece `w` by `h` dots: filling them from above, or fitted into them from the front corner. */
export function draw(l: Look, view: 'above' | 'corner', w: number, h: number): Drawing {
  const dots = new Uint8ClampedArray(w * h * 4)
  const deep = new Float32Array(w * h).fill(-Infinity)
  const [yaw, tilt] = view === 'above' ? [0, Math.PI / 2] : [0.52, 0.56]
  const [cy, sy, ct, st] = [Math.cos(yaw), Math.sin(yaw), Math.cos(tilt), Math.sin(tilt)]
  /** Across, up and toward the eye. */
  const seen = (x: number, y: number, z: number): [number, number, number] => {
    const [a, b] = [x * cy + z * sy, z * cy - x * sy]
    return [a, y * ct - b * st, y * st + b * ct]
  }
  const tris = trisOf(l)
  const lo = [Infinity, Infinity]
  const hi = [-Infinity, -Infinity]
  if (view === 'above') {
    lo.splice(0, 2, -l.size[0] / 2, -l.size[2] / 2)
    hi.splice(0, 2, l.size[0] / 2, l.size[2] / 2)
  } else
    for (const t of tris)
      for (let i = 0; i < t.at.length; i += 3) {
        const p = seen(t.at[i]!, t.at[i + 1]!, t.at[i + 2]!)
        for (const k of [0, 1]) {
          lo[k] = Math.min(lo[k]!, p[k]!)
          hi[k] = Math.max(hi[k]!, p[k]!)
        }
      }
  const span = [Math.max(0.001, hi[0]! - lo[0]!), Math.max(0.001, hi[1]! - lo[1]!)]
  const fit = Math.min(w / span[0]!, h / span[1]!)
  const [kx, ky] = view === 'above' ? [w / span[0]!, h / span[1]!] : [fit, fit]
  const [mx, my] = [(lo[0]! + hi[0]!) / 2, (lo[1]! + hi[1]!) / 2]
  for (const t of tris) {
    const color = [1, 3, 5].map((i) => parseInt(t.c.slice(i, i + 2), 16))
    for (let i = 0; i < t.at.length; i += 9) {
      const [a, b, c] = [0, 3, 6].map((k) => seen(t.at[i + k]!, t.at[i + k + 1]!, t.at[i + k + 2]!)) as unknown as [number[], number[], number[]]
      const [ux, uy, uz, vx, vy, vz] = [b[0]! - a[0]!, b[1]! - a[1]!, b[2]! - a[2]!, c[0]! - a[0]!, c[1]! - a[1]!, c[2]! - a[2]!]
      const n = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx]
      const long = Math.hypot(n[0]!, n[1]!, n[2]!)
      // Facing away, or seen from its edge.
      if (!(n[2]! > long * 0.001)) continue
      const light = 0.56 + 0.44 * Math.max(0, (n[0]! * -0.25 + n[1]! * (view === 'above' ? 0.2 : 0.75) + n[2]! * (view === 'above' ? 0.95 : 0.6)) / long)
      const [ax, ay, bx, by, cx, cyy] = [a, b, c].flatMap((p) => [w / 2 + (p[0]! - mx) * kx, h / 2 - (p[1]! - my) * ky]) as [number, number, number, number, number, number]
      const area = (bx - ax) * (cyy - ay) - (by - ay) * (cx - ax)
      if (!area) continue
      const [x0, x1] = [Math.max(0, Math.floor(Math.min(ax, bx, cx))), Math.min(w - 1, Math.ceil(Math.max(ax, bx, cx)))]
      const [y0, y1] = [Math.max(0, Math.floor(Math.min(ay, by, cyy))), Math.min(h - 1, Math.ceil(Math.max(ay, by, cyy)))]
      for (let y = y0; y <= y1; y++)
        for (let x = x0; x <= x1; x++) {
          const [px, py] = [x + 0.5, y + 0.5]
          const k1 = ((px - ax) * (cyy - ay) - (py - ay) * (cx - ax)) / area
          const k2 = ((bx - ax) * (py - ay) - (by - ay) * (px - ax)) / area
          if (k1 < 0 || k2 < 0 || k1 + k2 > 1) continue
          const z = a[2]! + k1 * uz + k2 * vz
          const at = y * w + x
          if (z <= deep[at]!) continue
          deep[at] = z
          for (let k = 0; k < 3; k++) dots[at * 4 + k] = color[k]! * light
          dots[at * 4 + 3] = 255
        }
    }
  }
  return { w, h, dots }
}

const made = new Map<string, string>()
/** That drawing as a picture's address; empty where the browser can't draw one. */
export function sketch(l: Look, view: 'above' | 'corner'): string {
  const key = JSON.stringify([l.kind, l.piece.model, l.size, l.colors, view])
  const had = made.get(key)
  if (had !== undefined) return had
  // Twice the size it's shown at, then halved, for smooth edges.
  const long = Math.max(l.size[0], l.size[2])
  const [w, h] = view === 'corner' ? [120, 96] : [l.size[0], l.size[2]].map((n) => Math.max(8, Math.round((n / long) * Math.min(260, 70 + long * 60))))
  const big = document.createElement('canvas')
  const small = document.createElement('canvas')
  ;[big.width, big.height, small.width, small.height] = [w! * 2, h! * 2, w!, h!]
  const [from, to] = [big.getContext('2d'), small.getContext('2d')]
  let url = ''
  if (from && to) {
    const d = draw(l, view, w! * 2, h! * 2)
    from.putImageData(new ImageData(d.dots as Uint8ClampedArray<ArrayBuffer>, d.w, d.h), 0, 0)
    to.drawImage(big, 0, 0, w!, h!)
    url = small.toDataURL()
  }
  // Dragging a color about makes one for every step.
  if (made.size > 400) made.clear()
  made.set(key, url)
  return url
}
