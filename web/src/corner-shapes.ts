// The build step that gives corners their theme's shape (vite.config.ts runs it as a PostCSS
// plugin; docs/ui.md, "Corners, pills and dots"). Kept apart from the config, with nothing from
// Node, so the tests can run it.
//
// Every `border-radius` drawn with a theme variable gets two things:
// * a `corner-shape` from the theme: `--corner-shape` for the theme's radii (`--radius-s|m|l`),
//   `--pill-shape` for pills (`--radius-pill`) and `--dot-shape` for dots (`--radius-dot`), so a
//   beveled theme bevels its cards and buttons and, if it asks, its pills and dots;
// * a fallback for browsers that can't draw corner shapes: they round every corner, which is the
//   opposite of what a cut or stepped corner wants, so there the radius shrinks by the theme's
//   `--corner-cut` (or `--pill-cut`) and a leaf's square corners stay square (`--corner-odd-cut`).
//   base.css sets `--no-corner-shape: 1` in those browsers; elsewhere the radius is untouched.
//
// Focus rings keep the shape of what they surround, so `:focus` rules get no corner shape of their
// own (their radius still shrinks with the element's).

type Kind = 's' | 'm' | 'l' | 'pill' | 'dot'

const TERM = /var\(--radius-(s|m|l|pill|dot)(\s*,\s*[^()]*)?\)/g

/** The shape variable and fallback cut variables for each kind of radius. */
function vars(kind: Kind): { shape: string; cut: string | null; odd: string | null } {
  if (kind === 'pill') return { shape: '--pill-shape', cut: '--pill-cut', odd: '--pill-odd-cut' }
  // Dots are small: a cut corner and a small round one look the same there, so they aren't scaled.
  if (kind === 'dot') return { shape: '--dot-shape', cut: null, odd: null }
  return { shape: '--corner-shape', cut: '--corner-cut', odd: '--corner-odd-cut' }
}

const scaled = (term: string, cut: string) => `calc(${term} * (1 - var(${cut}, 0) * var(--no-corner-shape, 0)))`

/**
 * A `border-radius` value with theme radii in it, rewritten with the fallback; and the
 * `corner-shape` value to go with it. Null when the value has no theme radius in it.
 */
export function shapeRadius(value: string): { radius: string; shape: string } | null {
  const kinds = [...value.matchAll(TERM)].map((m) => m[1] as Kind)
  if (!kinds.length) return null
  // One shape per element: theme radii win over pills and dots in a mixed value.
  const main: Kind = kinds.find((k) => k !== 'pill' && k !== 'dot') ?? kinds[0]!
  const v = vars(main)
  const single = value.trim().match(/^var\(--radius-(s|m|l|pill|dot)(\s*,\s*[^()]*)?\)$/)
  let radius: string
  if (single && v.cut && v.odd) {
    // A single radius is all four corners: written as two, top-left and bottom-right first, so a
    // leaf can keep its other two square where the shape can't be drawn.
    const term = value.trim()
    radius = `${scaled(term, v.cut)} ${scaled(term, v.odd)}`
  } else {
    radius = value.replace(TERM, (term, kind: Kind) => {
      const cut = vars(kind).cut
      return cut ? scaled(term, cut) : term
    })
  }
  return { radius, shape: `var(${v.shape}, round)` }
}

interface Decl {
  value: string
  parent?: { selector?: string; some: (fn: (n: { type: string; prop?: string }) => boolean) => boolean }
  cloneAfter: (o: object) => unknown
}

/** The PostCSS plugin (vite.config.ts). */
export function cornerShapes() {
  return {
    postcssPlugin: 'runewatt-corner-shapes',
    Declaration: {
      'border-radius': (decl: Decl) => {
        const rule = decl.parent
        if (!rule || decl.value.includes('--no-corner-shape')) return
        const out = shapeRadius(decl.value)
        if (!out) return
        decl.value = out.radius
        if (/:focus/.test(rule.selector ?? '')) return
        if (rule.some((n) => n.type === 'decl' && n.prop === 'corner-shape')) return
        decl.cloneAfter({ prop: 'corner-shape', value: out.shape })
      },
    },
  }
}
