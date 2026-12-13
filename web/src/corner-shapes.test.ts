import { describe, expect, it } from 'vitest'
import { cornerShapes, shapeRadius } from './corner-shapes'

const FALLBACK = (term: string, cut: string) => `calc(${term} * (1 - var(${cut}, 0) * var(--no-corner-shape, 0)))`

/** Run the plugin over one rule's declarations, the way PostCSS would. */
function run(selector: string, decls: Record<string, string>) {
  const nodes: { type: string; prop: string; value: string }[] = Object.entries(decls).map(([prop, value]) => ({ type: 'decl', prop, value }))
  const rule = { selector, some: (fn: (n: { type: string; prop?: string }) => boolean) => nodes.some(fn) }
  const plugin = cornerShapes()
  for (const n of [...nodes]) {
    if (n.prop !== 'border-radius') continue
    const decl = {
      get value() { return n.value },
      set value(v: string) { n.value = v },
      parent: rule,
      cloneAfter: (o: object) => nodes.splice(nodes.indexOf(n) + 1, 0, { type: 'decl', prop: '', value: '', ...o }),
    }
    plugin.Declaration['border-radius'](decl)
    // PostCSS visits a changed declaration again: the second visit must change nothing.
    plugin.Declaration['border-radius'](decl)
  }
  return Object.fromEntries(nodes.map((n) => [n.prop, n.value]))
}

describe('corner shapes at build time', () => {
  it('gives theme radii the theme corner shape, and a leaf-ready fallback for single radii', () => {
    const out = shapeRadius('var(--radius-m)')!
    expect(out.shape).toBe('var(--corner-shape, round)')
    expect(out.radius).toBe(`${FALLBACK('var(--radius-m)', '--corner-cut')} ${FALLBACK('var(--radius-m)', '--corner-odd-cut')}`)
  })

  it('scales every theme radius in longer values, keeping their fallbacks and math', () => {
    expect(shapeRadius('calc(var(--radius-m) - 6px)')!.radius).toBe(`calc(${FALLBACK('var(--radius-m)', '--corner-cut')} - 6px)`)
    expect(shapeRadius('var(--radius-l) var(--radius-l) 0 0')!.radius).toBe(`${FALLBACK('var(--radius-l)', '--corner-cut')} ${FALLBACK('var(--radius-l)', '--corner-cut')} 0 0`)
    expect(shapeRadius('var(--radius-s, 8px)')!.radius).toContain(FALLBACK('var(--radius-s, 8px)', '--corner-cut'))
  })

  it('shapes pills and dots with their own variables, and never scales a dot', () => {
    const pill = shapeRadius('var(--radius-pill)')!
    expect(pill.shape).toBe('var(--pill-shape, round)')
    expect(pill.radius).toBe(`${FALLBACK('var(--radius-pill)', '--pill-cut')} ${FALLBACK('var(--radius-pill)', '--pill-odd-cut')}`)
    expect(shapeRadius('var(--radius-dot)')).toEqual({ radius: 'var(--radius-dot)', shape: 'var(--dot-shape, round)' })
  })

  it('leaves other radii alone', () => {
    expect(shapeRadius('50%')).toBeNull()
    expect(shapeRadius('12px')).toBeNull()
    expect(run('.spinner', { 'border-radius': '50%' })).toEqual({ 'border-radius': '50%' })
  })

  it('adds a corner shape after the radius, but not to focus rings or rules that set their own', () => {
    expect(run('.btn', { 'border-radius': 'var(--radius-pill)' })['corner-shape']).toBe('var(--pill-shape, round)')
    const focus = run('.btn:focus-visible', { 'border-radius': 'var(--radius-m)' })
    expect(focus['corner-shape']).toBeUndefined()
    expect(focus['border-radius']).toContain('--corner-cut')
    expect(run('.x', { 'border-radius': 'var(--radius-m)', 'corner-shape': 'round' })['corner-shape']).toBe('round')
  })
})
