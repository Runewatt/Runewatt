import { describe, expect, it } from 'vitest'
import en from '@/i18n/locales/en.json'
import shared from '../../../../crates/runewatt-pkg/src/plan_elements.json'
import spec from './elements.json'
import { kindOf, kindsOf, leavesOf, problemsOf, setStyle, setValue, valuesOf, type Group } from './elements'
import { KIT, PIECES, lookOf, stretched, stylesOf } from './furniture'
import { models, shapesOf } from './decor'
import { draw } from './sketch'
import { appLook } from './apps'
import type { PlanElement } from '../types'

const GROUPS: Group[] = ['opening', 'body', 'furniture']
const words = en as unknown as Record<string, string>
const piece = (over: { kind: string } & Record<string, unknown>) => ({ x: 0, y: 0, ...over }) as PlanElement
const key = (s: string) => s.replace(/-/g, '_')

describe('what a plan is furnished with', () => {
  it('is the same list the server checks against', () => {
    expect(spec).toEqual(shared)
  })

  it('has a name for every kind, style, setting and choice', () => {
    const missing: string[] = []
    const want = (k: string) => words[k] || missing.push(k)
    for (const g of GROUPS)
      for (const kind of kindsOf(g)) {
        const k = kindOf(g, kind)
        want(`fpk.${key(kind)}`)
        for (const s of Object.keys(k.styles)) want(`fps.${key(s)}`)
        for (const [p, v] of Object.entries(k.params)) {
          want(`fpp.${key(p)}`)
          for (const o of v.of ?? []) want(`fpc.${key(o)}`)
        }
      }
    expect(missing).toEqual([])
  })

  it('has only styles that pass its own checks', () => {
    for (const g of GROUPS)
      for (const kind of kindsOf(g))
        for (const [style, own] of Object.entries(kindOf(g, kind).styles)) {
          expect(problemsOf(g, { kind, style } as PlanElement), `${kind} ${style}`).toEqual([])
          expect(problemsOf(g, { kind, ...own } as PlanElement), `${kind} ${style}`).toEqual([])
        }
  })

  it('draws every piece of furniture, from above too', () => {
    expect(Object.keys(PIECES)).toEqual(kindsOf('furniture'))
    const used = new Set<string>()
    for (const [kind, all] of Object.entries(PIECES)) {
      if (stylesOf(kind).length) expect(Object.keys(all), kind).toEqual(stylesOf(kind))
      else expect(Object.keys(all), kind).toHaveLength(1)
      for (const [style, one] of Object.entries(all)) {
        const look = lookOf({ kind, style })
        expect(look.piece).toBe(one)
        if (one.model) {
          used.add(one.model)
          const shapes = shapesOf(look)
          expect(shapes, one.model).toHaveLength(one.colors.length)
          for (const s of shapes) expect(s.length % 9).toBe(0)
        } else expect(KIT[kind]!.length, kind).toBeGreaterThan(0)
        for (const view of ['above', 'corner'] as const) expect(draw(look, view, 24, 24).dots.some((n) => n > 0), `${kind} ${style} ${view}`).toBe(true)
      }
    }
    // Nothing is sent that no piece uses.
    expect(models().sort()).toEqual([...used].sort())
  })

  it('makes a piece any size without squashing its ends', () => {
    const at = { kind: 'sofa', style: 'modern', x: 0, y: 0, width: 3.4, height: 1, lift: 0.2 }
    const look = lookOf(at)
    expect(look.size).toEqual([3.4, 1, 1])
    const all = shapesOf(look).flatMap((s) => [...s])
    const side = (k: number) => all.filter((_, i) => i % 3 === k)
    expect(Math.min(...side(0))).toBeCloseTo(-1.7)
    expect(Math.max(...side(0))).toBeCloseTo(1.7)
    expect(Math.min(...side(1))).toBeCloseTo(0)
    expect(Math.max(...side(1))).toBeCloseTo(1)
    // An arm 10 cm wide is still 10 cm, and nothing changes places however small it gets.
    expect(stretched(0.05, 2, 4)).toBeCloseTo(0.1)
    expect(stretched(0.95, 2, 4)).toBeCloseTo(3.9)
    expect(stretched(0.3, 2, 2)).toBeCloseTo(0.6)
    for (const now of [0.1, 1, 2, 6]) {
      const row = Array.from({ length: 21 }, (_, i) => stretched(i / 20, 2, now))
      expect(row[0]).toBe(0)
      expect(row[20]).toBeCloseTo(now)
      expect([...row].sort((a, b) => a - b)).toEqual(row)
    }
  })

  it('paints a piece, its shades along with it', () => {
    const red = lookOf(piece({ kind: 'sofa', style: 'large', color: '#224466' }))
    expect(red.colors[0]).toBe('#224466')
    // The seats stay a lighter shade of whatever the sofa is.
    expect(red.colors[1]).not.toBe(red.piece.colors[1])
    expect(parseInt(red.colors[1]!.slice(5), 16)).toBeGreaterThan(0x66)
    expect(lookOf(piece({ kind: 'sofa', style: 'large', color: '#224466', color2: '#ffffff' })).colors[1]).toBe('#ffffff')
    expect(lookOf(piece({ kind: 'sofa', style: 'modern', color: '#224466' })).colors[1]).toBe('#33363b')
    // Hung on a wall until it's said otherwise.
    expect(lookOf({ kind: 'wall-shelf' }).lift).toBeGreaterThan(0.5)
    expect(lookOf(piece({ kind: 'wall-shelf', lift: 0 })).lift).toBe(0)
  })

  it('takes a setting from itself, then its style, then the usual', () => {
    const el: PlanElement = { kind: 'door', style: 'sliding-glass', x: 0, y: 0 }
    expect(valuesOf('opening', el)).toMatchObject({ way: 'sliding', look: 'glass' })
    setValue('opening', el, 'panels', 5)
    expect(el.panels).toBe(5)
    // Back to what the style says, and nothing is kept.
    setValue('opening', el, 'panels', valuesOf('opening', { ...el, panels: undefined }).panels)
    expect(el).not.toHaveProperty('panels')
    setValue('opening', el, 'width', 4)
    setStyle('opening', el, 'garage')
    expect(el).toEqual({ kind: 'door', style: 'garage', x: 0, y: 0 })
    setStyle('opening', el, Object.keys(kindOf('opening', 'door').styles)[0]!)
    expect(el).toEqual({ kind: 'door', x: 0, y: 0 })
  })
})

describe('a door’s panels', () => {
  const door = (over: Record<string, unknown>) => valuesOf('opening', { kind: 'door', x: 0, y: 0, ...over } as PlanElement)
  it('fill the opening when it’s shut, however many slide', () => {
    for (const panels of [2, 3, 5, 12]) {
      const l = leavesOf(door({ style: 'sliding-glass', panels, width: 6 }), 0)
      expect(l).toHaveLength(panels)
      const [first, last] = [l[0]!, l[panels - 1]!]
      expect(first.x - first.width / 2).toBeLessThanOrEqual(-2.97)
      expect(last.x + last.width / 2).toBeGreaterThanOrEqual(2.97)
    }
  })
  it('all stack at the side they slide to', () => {
    const left = leavesOf(door({ style: 'sliding-glass', panels: 4, width: 4, side: 'left' }), 1)
    for (const l of left) expect(l.x).toBeCloseTo(-1.5)
    const both = leavesOf(door({ style: 'sliding-glass', panels: 4, width: 4, side: 'both' }), 1)
    expect(both.map((l) => Math.sign(l.x))).toEqual([-1, -1, 1, 1])
  })
  it('swing on their hinges, and roll up', () => {
    const [shut] = leavesOf(door({ way: 'hinged', width: 1 }), 0)
    const [open] = leavesOf(door({ way: 'hinged', width: 1 }), 1)
    expect(shut).toMatchObject({ z: 0 })
    expect(Math.abs(open!.z)).toBeGreaterThan(0.4)
    expect(leavesOf(door({ way: 'garage' }), 1)[0]!.rise).toBeLessThan(0.1)
  })
})

describe('the app a TV is in', () => {
  it('has its logo when there is one, and a look of its own when not', () => {
    expect(appLook('Netflix').icon).toMatch(/^(si|mdi):/)
    expect(appLook('Some Local Channel')).toMatchObject({ name: 'Some Local Channel' })
  })
})
