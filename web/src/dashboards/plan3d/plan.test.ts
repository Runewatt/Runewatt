import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import type { CardOptions } from '../types'
import { housePlan, houseState, pretended } from './plan'
import { wallsOf } from './geometry'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity => ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity
const all = (...list: HassEntity[]) => Object.fromEntries(list.map((e) => [e.entity_id, e]))
// One room, 8 by 6 m on a 10 by 10 m plan.
const opt = (over: Partial<CardOptions> = {}): CardOptions => ({ width_m: 10, rooms: [{ area: 'living', points: [[0.1, 0.1], [0.9, 0.1], [0.9, 0.7], [0.1, 0.7]] }], ...over })

describe('the house a plan makes', () => {
  it('cuts its doors and windows out of the walls, on curves too', () => {
    const solid = housePlan(opt(), 1, {})
    const cut = housePlan(opt({ openings: [{ kind: 'gap', width: 2, x: 0.5, y: 0.1 }] }), 1, {})
    const area = (p: typeof solid) => p.walls.reduce((a, w) => a + Math.hypot(w.base[1][0] - w.base[0][0], w.base[1][1] - w.base[0][1]) * (w.y1 - w.y0), 0)
    expect(area(cut)).toBeLessThan(area(solid))
    const curved = opt({ openings: [{ kind: 'door', style: 'sliding-glass', width: 3, x: 1, y: 0.4 }] })
    curved.rooms![0]!.curves = [0, 0.3, 0, 0]
    const p = housePlan(curved, 1, {})
    expect(p.openings).toHaveLength(1)
    expect(p.openings[0]!.outside).toBe(true)
    // No wall is left standing across the doorway.
    const mid = p.openings[0]!.at
    const left = wallsOf(p.rooms, p.openings).filter((w) => w.y1 > 0.5 && w.base[0][0] > 9 && Math.abs((w.base[0][1] + w.base[1][1]) / 2 - mid[1]) < 1.2)
    expect(left).toEqual([])
  })

  it('stands lamps on furniture and hangs TVs on the wall behind them', () => {
    const e = all(ent('light.a', 'on', { brightness: 255 }), ent('media_player.tv', 'on', { device_class: 'tv' }), ent('sensor.t', '20'))
    const p = housePlan(
      opt({
        furniture: [{ kind: 'nightstand', x: 0.3, y: 0.3 }],
        items: [
          { entity: 'light.a', x: 0.3, y: 0.3, body: { kind: 'lamp', style: 'table' } },
          { entity: 'media_player.tv', x: 0.5, y: 0.13 },
          { entity: 'sensor.t', x: 0.5, y: 0.5 },
        ],
      }),
      1,
      e,
    )
    expect(p.devices[0]!.body).toMatchObject({ kind: 'lamp' })
    expect(p.devices[0]!.at[1]).toBeGreaterThan(0.48)
    const tv = p.devices[1]!.body
    expect(tv).toMatchObject({ kind: 'tv' })
    expect(tv && 'normal' in tv ? tv.normal[1] : 0).toBeCloseTo(1)
    expect(p.devices[2]!.body).toBeNull()
  })

  it('shows the home as it is: lamps, the app a TV is in, doors and shades', () => {
    const e = all(
      ent('light.a', 'on', { brightness: 128, rgb_color: [10, 20, 30] }),
      ent('switch.plug', 'off'),
      ent('media_player.tv', 'playing', { device_class: 'tv', app_name: 'Netflix' }),
      ent('binary_sensor.door', 'on', { device_class: 'door' }),
      ent('cover.shade', 'open', { device_class: 'shade', current_position: 25 }),
      ent('sun.sun', 'above_horizon', { elevation: 30, azimuth: 120 }),
    )
    const p = housePlan(
      opt({
        openings: [
          { kind: 'door', x: 0.5, y: 0.7 },
          { kind: 'window', shade: 'roller', x: 0.1, y: 0.4 },
        ],
        items: [
          { entity: 'light.a', x: 0.5, y: 0.4 },
          { entity: 'switch.plug', x: 0.6, y: 0.4, body: { kind: 'lamp' } },
          { entity: 'media_player.tv', x: 0.5, y: 0.13 },
          { entity: 'binary_sensor.door', x: 0.5, y: 0.68 },
          { entity: 'cover.shade', x: 0.12, y: 0.4 },
        ],
      }),
      1,
      e,
    )
    const s = houseState(p, e, { 'media_player.tv': 'blob:x' })
    expect(s.lamps[0]!.color).toEqual([10, 20, 30])
    expect(s.lamps[0]!.level).toBeCloseTo(0.5, 1)
    expect(s.lamps[1]!.level).toBe(0)
    expect(s.screens[2]).toMatchObject({ on: true, art: 'blob:x', app: { name: 'Netflix' } })
    expect(s.open).toEqual({ 0: 1 })
    expect(s.shade).toEqual({ 1: 0.75 })
    expect(s.sun).toEqual({ elevation: 30, azimuth: 120 })
    // The planner's preview, with everything off and by night.
    const off = pretended(p, s, { on: false, sun: 'night' })
    expect(off.lamps[0]!.level).toBe(0)
    expect(off.screens[2]!.on).toBe(false)
    expect(off.open).toEqual({ 0: 0 })
    expect(off.sun.elevation).toBeLessThan(0)
    expect(pretended(p, s, {})).toEqual(s)
  })
})
