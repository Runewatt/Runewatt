import { describe, expect, it } from 'vitest'
import { sunPosition, sunState } from './sun'

const at = (iso: string) => Date.parse(iso)
const minutesApart = (a: unknown, b: string) => Math.abs(Date.parse(a as string) - Date.parse(b)) / 60_000

describe("the demo's sun", () => {
  it('rises and sets when it does in Amsterdam at midsummer', () => {
    const { state, attributes: a } = sunState(at('2026-06-21T00:00:00Z'), 52.3731339, 4.8903147)
    expect(state).toBe('below_horizon')
    // Published times: sunrise 05:18 and sunset 22:06, Amsterdam summer time.
    expect(minutesApart(a.next_rising, '2026-06-21T03:18:00Z')).toBeLessThan(3)
    expect(minutesApart(a.next_setting, '2026-06-21T20:06:00Z')).toBeLessThan(3)
    expect(Date.parse(a.next_dawn as string)).toBeLessThan(Date.parse(a.next_rising as string))
    expect(Date.parse(a.next_dusk as string)).toBeGreaterThan(Date.parse(a.next_setting as string))
    expect(a.rising).toBe(true)
  })

  it('is low in the south at a Montreal noon in late November', () => {
    const { state, attributes: a } = sunState(at('2026-11-28T17:00:00Z'), 45.5, -73.57)
    expect(state).toBe('above_horizon')
    // Sunrise about 07:10 and sunset about 16:15, Eastern time; both are next on the following day.
    expect(minutesApart(a.next_setting, '2026-11-28T21:15:00Z')).toBeLessThan(5)
    expect(minutesApart(a.next_rising, '2026-11-29T12:11:00Z')).toBeLessThan(5)
    const { elevation, azimuth } = sunPosition(at('2026-11-28T16:55:00Z'), 45.5, -73.57)
    // Noon elevation is 90 - latitude + declination (about -21.3).
    expect(elevation).toBeGreaterThan(22)
    expect(elevation).toBeLessThan(24)
    expect(azimuth).toBeGreaterThan(170)
    expect(azimuth).toBeLessThan(190)
  })

  it('stays down through the polar night', () => {
    const { state, attributes: a } = sunState(at('2026-12-21T12:00:00Z'), 78.22, 15.65)
    expect(state).toBe('below_horizon')
    expect(a.next_rising).toBeNull()
    expect(a.next_noon).not.toBeNull()
  })
})
