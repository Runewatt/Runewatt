import { describe, expect, it } from 'vitest'
import type { PlanElement, PlanRoom } from '../types'
import { outline } from '../floorplan'
import { History, addCorner, againstWall, bend, curveTo, dropCorner, frontView, meters, onWall, rescaled, settingsOf, sharedCorners, sharedWalls, shown, snap, toM, turnTo, wallLength, wallMiddle } from './planner'

// Two rooms side by side on a 10 by 10 m plan, sharing the wall at x 5.
const two = (): PlanRoom[] => [
  { area: 'a', points: [[0.1, 0.1], [0.5, 0.1], [0.5, 0.9], [0.1, 0.9]] },
  { area: 'b', points: [[0.5, 0.1], [0.9, 0.1], [0.9, 0.9], [0.5, 0.9]] },
]
const S = { w: 10, d: 10 }

describe('snapping', () => {
  it('lands on a corner near by, else in line with others', () => {
    expect(snap([5.1, 1.05], [[5, 1], [9, 1]], 0.2).at).toEqual([5, 1])
    expect(snap([5.1, 4], [[5, 1], [9, 1]], 0.2)).toEqual({ at: [5, 4], x: 5 })
    expect(snap([7, 4], [[5, 1], [9, 1]], 0.2)).toEqual({ at: [7, 4] })
  })
  it('finds the corners and walls neighbors share', () => {
    expect(sharedCorners(two(), 0, 1)).toEqual([[0, 1], [1, 0]])
    expect(sharedWalls(two(), 0, 1)).toEqual([[1, 3]])
    expect(sharedWalls(two(), 0, 3)).toEqual([])
  })
})

describe('bending a wall', () => {
  it('bends the neighbor’s side the other way, so the two still meet', () => {
    const rooms = two()
    bend(rooms, 0, 1, 0.4)
    expect(rooms[0]!.curves).toEqual([0, 0.4, 0, 0])
    expect(rooms[1]!.curves).toEqual([0, 0, 0, -0.4])
    const near = (p: number[], q: number[]) => Math.hypot(p[0]! - q[0]!, p[1]! - q[1]!) < 1e-3
    const [a, b] = rooms.map((r) => outline(r, 1).points)
    const bulge = a!.filter((p) => p[0]! > 0.51)
    expect(bulge.length).toBeGreaterThan(2)
    for (const p of bulge) expect(b!.some((q) => near(p, q))).toBe(true)
    bend(rooms, 0, 1, 0)
    expect(rooms[0]).not.toHaveProperty('curves')
    expect(rooms[1]).not.toHaveProperty('curves')
  })
  it('puts the wall’s middle where the handle is let go', () => {
    const rooms = two()
    const c = curveTo(rooms[1]!, 1, S, [9.8, 5])
    expect(c).toBeGreaterThan(0)
    bend(rooms, 1, 1, c)
    expect(wallMiddle(rooms[1]!, 1, S)[0]).toBeCloseTo(9.8, 1)
    // Nearly straight is straight.
    expect(curveTo(rooms[1]!, 1, S, [9.05, 5])).toBe(0)
  })
  it('keeps the other walls’ curves as corners come and go', () => {
    const [r] = two() as [PlanRoom]
    bend([r], 0, 2, 0.5)
    addCorner(r, 0)
    expect(r.points).toHaveLength(5)
    expect(r.curves).toEqual([0, 0, 0, 0.5, 0])
    dropCorner(r, 1)
    expect(r.curves).toEqual([0, 0, 0.5, 0])
    dropCorner(r, 0)
    dropCorner(r, 0)
    expect(r.points).toHaveLength(3)
  })
})

describe('setting things on the plan', () => {
  it('slides a door along the walls, inside its own', () => {
    const spot = onWall(two(), S, [3, 1.4])!
    expect(spot.at[0]).toBeCloseTo(3)
    expect(spot.at[1]).toBeCloseTo(1)
    // Too near the corner for its width, it moves along to fit.
    const wide = onWall(two(), S, [1.2, 1.1], 2)!
    expect(wide.at[0]).toBeCloseTo(2)
    expect(onWall([{ ...two()[0]!, open: true }], S, [3, 1])).toBeNull()
  })
  it('sets one across a curve, its ends on the wall', () => {
    const rooms = two()
    bend(rooms, 1, 1, 0.5)
    const spot = onWall(rooms, S, toM(S, [1, 0.5]), 3)!
    expect(Math.abs(spot.angle)).toBeCloseTo(90, -1)
    expect(spot.bow).toBeGreaterThan(0.1)
    expect(spot.at[0]).toBeLessThan(wallMiddle(rooms[1]!, 1, S)[0])
  })
  it('stands furniture against a wall, facing the room', () => {
    const shelf: PlanElement = { kind: 'bookcase', x: 0, y: 0 }
    const top = againstWall(two(), S, shelf, [3, 1.3])!
    expect(top.turn).toBe(0)
    expect(top.at[1]).toBeCloseTo(1.24)
    expect(againstWall(two(), S, shelf, [1.3, 5])!.turn).toBe(270)
    expect(againstWall(two(), S, shelf, [3, 4])).toBeNull()
    expect(againstWall(two(), S, { ...shelf, kind: 'rug' }, [3, 1.3])).toBeNull()
  })
  it('turns in steps of 15 degrees, or freely', () => {
    expect(turnTo([0, 0], [0, 1], false)).toBe(0)
    expect(turnTo([0, 0], [-1, 0], false)).toBe(90)
    expect(turnTo([0, 0], [-0.1, 1], false)).toBe(0)
    expect(turnTo([0, 0], [-0.1, 1], true)).toBe(6)
  })
})

describe('real sizes', () => {
  it('sets the plan’s scale from one measured wall', () => {
    const [r] = two() as [PlanRoom]
    expect(wallLength(r, 0, S)).toBeCloseTo(4)
    expect(rescaled(10, 4, 5)).toBe(12.5)
    expect(rescaled(10, 4, 0)).toBe(10)
    expect(rescaled(10, 4, 900)).toBe(100)
  })
  it('reads feet as well as meters', () => {
    expect(meters(10, 'ft')).toBe(3.048)
    expect(shown(3.048, 'ft')).toBe(10)
  })
})

describe('the settings offered', () => {
  it('are the ones that matter for what it is now', () => {
    expect(settingsOf('opening', { kind: 'door' })).not.toContain('panels')
    expect(settingsOf('opening', { kind: 'door', style: 'sliding-glass' })).toContain('panels')
    expect(settingsOf('body', { kind: 'lamp', style: 'pendant-row' })).toContain('length')
    expect(settingsOf('body', { kind: 'lamp' })).not.toContain('length')
  })
  it('come with a picture of each door', () => {
    expect(frontView('door', 'folding-glass').parts.length).toBeGreaterThan(frontView('door').parts.length)
    expect(frontView('gap').parts).toHaveLength(1)
  })
})

describe('undo', () => {
  it('goes back and forward, and forgets the future after a change', () => {
    const h = new History('a')
    h.push('a')
    expect(h.canUndo).toBe(false)
    h.push('b')
    h.push('c')
    expect(h.undo()).toBe('b')
    expect(h.redo()).toBe('c')
    expect(h.undo()).toBe('b')
    h.push('d')
    expect(h.canRedo).toBe(false)
    expect(h.undo()).toBe('b')
    expect(h.undo()).toBe('a')
    expect(h.undo()).toBeNull()
  })
})
