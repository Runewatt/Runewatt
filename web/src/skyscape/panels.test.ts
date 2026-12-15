import { describe, expect, it } from 'vitest'
import { MAX_PANELS, PANEL_FLOATS, packPanels, radiusPx, type PanelRect } from './panels'
import { guessPlace } from './inputs'
import { hourIn, previewTime } from './preview'

const rect = (x: number, y: number, w: number, h: number, radius = 12): PanelRect => ({ x, y, w, h, radius, seed: x + y })

describe('packing panels', () => {
  it('lays each panel out as x, y, width, height, radius and seed', () => {
    const out = new Float32Array(MAX_PANELS * PANEL_FLOATS)
    expect(packPanels([rect(10, 20, 300, 120, 16)], 1280, 800, out)).toBe(1)
    expect([...out.slice(0, PANEL_FLOATS)]).toEqual([10, 20, 300, 120, 16, 30, 0, 0])
  })

  it('leaves out chips, and panels far off screen, but keeps ones just above it (their drops fall into view)', () => {
    const out = new Float32Array(MAX_PANELS * PANEL_FLOATS)
    const n = packPanels([rect(0, 0, 30, 30), rect(0, 2000, 300, 100), rect(0, -150, 300, 100), rect(2000, 0, 300, 100), rect(50, 50, 200, 80)], 1280, 800, out)
    expect(n).toBe(2)
    expect(out[1]).toBe(-150)
    expect(out[PANEL_FLOATS + 1]).toBe(50)
  })

  it('keeps the largest when there are too many, and never writes past the buffer', () => {
    const many = Array.from({ length: MAX_PANELS + 20 }, (_, i) => rect(i % 10, i % 7, 60 + i, 40))
    const out = new Float32Array(MAX_PANELS * PANEL_FLOATS)
    expect(packPanels(many, 1280, 800, out)).toBe(MAX_PANELS)
    expect(out[2]).toBe(60 + MAX_PANELS + 19)
    const small = new Float32Array(3 * PANEL_FLOATS)
    expect(packPanels(many.slice(0, 10), 1280, 800, small)).toBe(3)
  })

  it('clamps corner radii to the panel', () => {
    const out = new Float32Array(PANEL_FLOATS)
    packPanels([rect(0, 0, 100, 40, 999)], 1280, 800, out)
    expect(out[4]).toBe(20)
  })

  it('reads CSS corner radii', () => {
    expect(radiusPx('12px', 200)).toBe(12)
    expect(radiusPx('8px 4px', 200)).toBe(8)
    expect(radiusPx('10%', 200)).toBe(20)
    expect(radiusPx('', 200)).toBe(0)
  })
})

describe('preview time', () => {
  it('reads the hour in the home’s time zone', () => {
    const t = Date.parse('2024-06-20T12:30:00Z')
    expect(hourIn(t, 'UTC')).toBeCloseTo(12.5)
    expect(hourIn(t, 'America/New_York')).toBeCloseTo(8.5)
  })

  it('moves to the nearest moment with the asked hour', () => {
    const t = Date.parse('2024-06-20T12:00:00Z')
    expect(previewTime(t, null, 'UTC')).toBe(t)
    expect(previewTime(t, 18, 'UTC')).toBe(Date.parse('2024-06-20T18:00:00Z'))
    expect(previewTime(t, 2, 'UTC')).toBe(Date.parse('2024-06-20T02:00:00Z'))
    expect(previewTime(t, 23, 'UTC')).toBe(Date.parse('2024-06-20T23:00:00Z'))
    expect(previewTime(Date.parse('2024-06-20T23:00:00Z'), 1, 'UTC')).toBe(Date.parse('2024-06-21T01:00:00Z'))
    expect(previewTime(t, 23, 'America/New_York')).toBe(Date.parse('2024-06-20T03:00:00Z'))
  })

  it('guesses a place from the time zone when the home has none', () => {
    expect(guessPlace('Europe/Berlin', -60)).toEqual({ lat: 42, lon: 15 })
    expect(guessPlace('Australia/Sydney', -600).lat).toBeLessThan(0)
    expect(guessPlace('America/Los_Angeles', 480).lon).toBe(-120)
  })
})
