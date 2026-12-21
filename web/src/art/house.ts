// The house in the power flow card: an isometric home on its lawn, solar panels on the roof, a
// battery on the side wall and the grid's pole at the back, drawn with the same kit as the device
// set (iso.ts). Power flows along lines from each to the meter box on the wall and on into the
// home; `FLOWS` are those lines and `ANCHORS` where each live reading sits, both in the
// drawing's own units so the card lays its labels over the right spot at any size.
import { P, box, circle, cone, cylinder, onLeft, onRight, poly, pts, rect, shadow, type Shape } from './iso'

export const HOUSE_VIEWBOX = { x: -100, y: -88, w: 200, h: 152 }

/** The parts of the system the card shows. */
export type FlowPart = 'solar' | 'grid' | 'battery' | 'home'

/** The meter box on the wall where every flow meets. */
const HUB: [number, number, number] = [20.5, -6, 14]

/** Each flow's line, from its source to the hub (the home's runs from the hub in). */
const FLOW_LINES: Record<FlowPart, [number, number, number][]> = {
  // Down the roof from the panels to the gable end, down the wall to the hub.
  solar: [[-2, 0, 50], [21, 0, 50], [20.5, 0, 33], [20.5, 0, 22], [20.5, -6, 18], HUB],
  // Along the wire from the pole to the eave, down the wall.
  grid: [[52, -44, 60], [36, -36, 45], [20.5, -28, 32], [20.5, -28, 20], [20.5, -14, 14], HUB],
  // From the battery's front, along the wall.
  battery: [[22, 12, 14], [20.5, 4, 14], HUB],
  // From the hub along the front wall to the door.
  home: [HUB, [20.5, 14.5, 14], [-2, 14.5, 14], [-2, 14.5, 8]],
}

/** The flow lines as SVG points. */
export const FLOWS: Record<FlowPart, string> = {
  solar: pts(FLOW_LINES.solar),
  grid: pts(FLOW_LINES.grid),
  battery: pts(FLOW_LINES.battery),
  home: pts(FLOW_LINES.home),
}

/** Where each reading's label goes, as fractions of the drawing (0 to 1 from left and top): in
 *  the open sky and lawn beside what it reads, clear of the lines. */
export const ANCHORS: Record<FlowPart, [number, number]> = {
  solar: [0.25, 0.14],
  grid: [0.84, 0.1],
  battery: [0.7, 0.84],
  home: [0.13, 0.6],
}

/** The house, back to front. `parts` leaves out what the home doesn't have. */
export function drawHouse(parts: { solar: boolean; battery: boolean; level?: number }): Shape[] {
  // The roof's front slope: from the ridge (y = -8, z = 58) down to the eave (y = 18, z = 32).
  const onRoof = (x: number, t: number): [number, number, number] => [x, -8 + t * 26, 58 - t * 26]
  const panels: Shape[] = []
  if (parts.solar) {
    for (let i = 0; i < 4; i++)
      for (let j = 0; j < 2; j++) {
        const [x0, x1, t0, t1] = [-24 + i * 11, -24 + i * 11 + 10, 0.12 + j * 0.4, 0.12 + j * 0.4 + 0.36]
        panels.push(poly('panel', [onRoof(x0, t0), onRoof(x1, t0), onRoof(x1, t1), onRoof(x0, t1)]))
      }
  }
  const level = Math.max(0, Math.min(1, parts.level ?? 0.5))
  const windows = (n: number[], z: number) => n.map((u) => rect('gl', u, z, 8, 9, 1))
  return [
    // The lawn and the earth under it, a path to the door.
    box(-62, -52, -6, 124, 104, 6, { top: 'grass', left: 'earth', right: 'earth' }),
    poly('lo', [[-8, 14, 0.1], [4, 14, 0.1], [4, 52, 0.1], [-8, 52, 0.1]]),
    shadow(-5, -8, 30, 26),
    // The grid's pole at the back right, behind the house.
    cylinder(52, -44, 0, 1.6, 62, { side: 'dk', top: 'dk' }),
    box(46, -45, 58, 12, 2, 1.6, { top: 'dk', left: 'dk', right: 'dk' }),
    { el: 'path', a: { class: 'wire', d: `M${P(52, -44, 60).join(',')} Q${P(36, -36, 42).join(',')} ${P(20.5, -28, 32).join(',')}` } },
    // The house: walls, then the roof's back and front slopes and its gable end.
    box(-30, -30, 0, 50, 44, 32, { top: 'hi', left: 'hi', right: 'mid' }),
    poly('roof', [[-33, -34, 30], [23, -34, 30], [23, -8, 58], [-33, -8, 58]], 'back'),
    poly('mid', [[20, -30, 32], [20, 14, 32], [20, -8, 54]]),
    poly('roof', [[-33, -8, 58], [23, -8, 58], [23, 18, 30], [-33, 18, 30]]),
    poly('lo', [[23, -8, 58], [23, 18, 30], [23, 18, 28.5], [23, -8, 56.5]]),
    ...panels,
    // Windows and the door on the front, windows on the side.
    onLeft(-30, 14, 0, [...windows([6, 34], 18), rect('dk', 23, 0, 9, 18, 1), circle('glow', 30, 9, 0.8)]),
    onRight(20, 14, 0, [...windows([30], 18)]),
    // The meter box where the flows meet.
    box(20, -9, 10, 1.4, 6, 8, { top: 'lo', left: 'lo', right: 'dk' }),
    // The battery against the side wall, its charge on its front.
    ...(parts.battery
      ? [box(20, 6, 0, 7, 10, 24, { top: 'hi', left: 'hi', right: 'mid' }), onRight(27, 16, 0, [rect('lo', 3, 4, 3, 16, 1.5), rect('glow', 3, 4, 3, 16 * level, 1.5)])]
      : []),
    // A tree and a few shrubs to make it a home.
    cylinder(-48, 30, 0, 1.5, 12, { side: 'earth', top: 'earth' }),
    cone(-48, 30, 10, 11, 0.5, 28, { side: 'grass', top: 'grass' }),
    ...[[-26, 20], [-16, 22], [10, 20]].map(([x, y]) => cylinder(x!, y!, 0, 3.5, 4, { side: 'grass', top: 'grass' })),
  ]
}
