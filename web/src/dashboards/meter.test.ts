import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { entityColor, litCells, meterColor, meterFrac, meterStyle, severityEnd, severityOf, themeMeterStyle, tickAngles } from './meter'
import { validateDashboard } from './model'

const ink = (state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id: 'sensor.printer_cyan', state, attributes: { unit_of_measurement: '%', ...attributes }, last_changed: '', last_updated: '', context: { id: '' } }) as unknown as HassEntity

describe('meter style', () => {
  it('a pinned app theme, then a dashboard theme, then the app theme pick; arc otherwise', () => {
    expect(themeMeterStyle(undefined, null, undefined)).toBe('arc')
    expect(themeMeterStyle(undefined, null, { widgets: { meter: 'bar' } })).toBe('bar')
    expect(themeMeterStyle(undefined, { effects: { meter: 'ticks' } }, { widgets: { meter: 'bar' } })).toBe('ticks')
    // A dashboard theme that picks nothing draws the arc, whatever the app theme says.
    expect(themeMeterStyle(undefined, { effects: {} }, { widgets: { meter: 'bar' } })).toBe('arc')
    expect(themeMeterStyle({ widgets: { meter: 'segments' } }, { effects: { meter: 'ticks' } }, undefined)).toBe('segments')
    expect(themeMeterStyle({ widgets: { meter: 'dial' as never } }, null, undefined)).toBe('arc')
  })

  it("a card's own style wins over the theme's", () => {
    expect(meterStyle('bar', 'segments')).toBe('bar')
    expect(meterStyle(undefined, 'segments')).toBe('segments')
    // A chart or clock style left on a card that changed type is ignored.
    expect(meterStyle('analog', 'ticks')).toBe('ticks')
  })
})

describe('meter math', () => {
  it('places the reading on the scale', () => {
    expect(meterFrac(50, 0, 100)).toBe(0.5)
    expect(meterFrac(-5, 0, 100)).toBe(0)
    expect(meterFrac(250, 0, 200)).toBe(1)
    expect(meterFrac(1500, 0, 3000)).toBe(0.5)
    expect(meterFrac(Number.NaN, 0, 100)).toBe(0)
    expect(meterFrac(5, 10, 10)).toBe(0)
  })

  it('lights segments, at least one for any reading above the bottom', () => {
    expect(litCells(0)).toBe(0)
    expect(litCells(0.001)).toBe(1)
    expect(litCells(0.5)).toBe(10)
    expect(litCells(0.81)).toBe(16)
    expect(litCells(1)).toBe(20)
    expect(litCells(0.5, 41)).toBe(21)
    expect(litCells(Number.NaN)).toBe(0)
  })

  it('spreads ticks across the sweep, centered on the top', () => {
    const a = tickAngles(41)
    expect(a).toHaveLength(41)
    expect(a[0]).toBe(-120)
    expect(a[20]).toBe(0)
    expect(a[40]).toBe(120)
    expect(tickAngles(1)).toEqual([0])
  })
})

describe('severity', () => {
  it('warns at the levels the card sets', () => {
    const o = { severity: 'low' as const, warn: 25, danger: 10 }
    expect(severityOf(80, o)).toBe('ok')
    expect(severityOf(25, o)).toBe('warn')
    expect(severityOf(9, o)).toBe('danger')
    const hi = { severity: 'high' as const, min: 0, max: 3000, warn: 2000, danger: 2600 }
    expect(severityOf(1500, hi)).toBe('ok')
    expect(severityOf(2100, hi)).toBe('warn')
    expect(severityOf(2900, hi)).toBe('danger')
  })

  it("falls back to the entity's low level, then a fifth of the scale", () => {
    // The printer says 15% is low: warn there, danger halfway to empty.
    expect(severityEnd(undefined, ink('12', { low: 15 }))).toBe('low')
    expect(severityOf(12, undefined, ink('12', { low: 15 }))).toBe('warn')
    expect(severityOf(7, undefined, ink('7', { low: 15 }))).toBe('danger')
    expect(severityOf(40, undefined, ink('40', { low: 15 }))).toBe('ok')
    // No low level and no severity: never warns.
    expect(severityEnd(undefined, ink('3'))).toBeNull()
    expect(severityOf(3, undefined, ink('3'))).toBe('ok')
    // A card that says never, never warns.
    expect(severityOf(3, { severity: 'none' }, ink('3', { low: 15 }))).toBe('ok')
    // A low end without levels: a fifth of the scale, danger at a tenth.
    expect(severityOf(18, { severity: 'low' })).toBe('warn')
    expect(severityOf(9, { severity: 'low' })).toBe('danger')
    expect(severityOf(85, { severity: 'high' })).toBe('warn')
    expect(severityOf(95, { severity: 'high' })).toBe('danger')
  })
})

describe('meter color', () => {
  it("uses the theme's warn and danger colors over every other color", () => {
    const o = { severity: 'low' as const, warn: 20, color: '#ff00ff', bands: [{ from: 0, color: '#00ff00' }] }
    expect(meterColor(15, o)).toEqual({ color: 'var(--warn)', severity: 'warn', custom: false })
    expect(meterColor(5, o)).toEqual({ color: 'var(--danger)', severity: 'danger', custom: false })
    // Fine: the band beats the card's color.
    expect(meterColor(50, o)).toEqual({ color: '#00ff00', severity: 'ok', custom: true })
  })

  it("takes the card's color, the entity's or the accent", () => {
    expect(meterColor(50, { color: '#FF00FF' }).color).toBe('#ff00ff')
    expect(meterColor(50, { color: 'entity' }, ink('50', { color: '#00FFFF' }))).toEqual({ color: '#00ffff', severity: 'ok', custom: true })
    // An entity without a color, or with a list of colors, falls back to the accent.
    expect(meterColor(50, { color: 'entity' }, ink('50')).color).toBe('var(--gauge-fill)')
    expect(meterColor(50, { color: 'entity' }, ink('50', { color: '#00FFFF#FF00FF' })).color).toBe('var(--gauge-fill)')
    expect(meterColor(50, undefined)).toEqual({ color: 'var(--gauge-fill)', severity: 'ok', custom: false })
    expect(entityColor(ink('1', { color: '#000000' }))).toBe('#000000')
    expect(entityColor(undefined)).toBeNull()
  })
})

describe('gauge options', () => {
  const dash = (options: Record<string, unknown>) => ({ format: 1, id: 'p', title: 'Printer', sections: [{ id: 's', cards: [{ id: 'g', type: 'gauge', entity: 'sensor.ink', options }] }] })
  it('accepts styles, colors and levels', () => {
    expect(validateDashboard(dash({ style: 'segments', color: 'entity', severity: 'low', warn: 20, danger: 5 })).ok).toBe(true)
    expect(validateDashboard(dash({ style: 'ticks', color: '#000000', severity: 'none' })).ok).toBe(true)
  })
  it('rejects bad ones', () => {
    for (const bad of [{ style: 'dial' }, { color: 'magenta' }, { color: '#ff00ff80' }, { severity: 'middle' }, { warn: 'low' }, { glow: true }]) {
      expect(validateDashboard(dash(bad)).ok, JSON.stringify(bad)).toBe(false)
    }
  })
})
