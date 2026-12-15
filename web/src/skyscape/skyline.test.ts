import { beforeEach, describe, expect, it } from 'vitest'
import { forgetSkyline, loadSkyline, packSkyline, SKYLINE_FLOATS } from './skyline'

const whole = { lat: 39.7, lon: -105, step: 0.5, layers: [Array(720).fill(1.5), Array(720).fill(0.5), Array(720).fill(-0.2)] }

describe('the land around the home', () => {
  beforeEach(() => forgetSkyline())

  it('packs far, middle and near land for the GPU, and refuses anything not whole', () => {
    const p = packSkyline(whole)!
    expect(p.length).toBe(SKYLINE_FLOATS)
    expect([p[0], p[720], p[1440]]).toEqual([1.5, 0.5, Math.fround(-0.2)])
    expect(packSkyline(null)).toBeNull()
    expect(packSkyline({ ...whole, layers: whole.layers.slice(0, 2) })).toBeNull()
    expect(packSkyline({ ...whole, layers: [whole.layers[0]!, [1, 2], whole.layers[2]!] })).toBeNull()
    expect(packSkyline({ ...whole, layers: [whole.layers[0]!, whole.layers[1]!.map(() => NaN), whole.layers[2]!] })).toBeNull()
  })

  it('asks the server once per place', async () => {
    let asked = 0
    const conn = { sendMessagePromise: async <T,>() => { asked++; return whole as T } }
    expect((await loadSkyline(conn, 39.7, -105)).source).toBe('real')
    await loadSkyline(conn, 39.7001, -105)
    expect(asked).toBe(1)
    await loadSkyline(conn, 40.2, -105)
    expect(asked).toBe(2)
  })

  it('says when online maps are off, and tries again after other failures', async () => {
    const fail = (code: string) => ({ sendMessagePromise: async () => { throw Object.assign(new Error(code), { code }) } })
    expect(await loadSkyline(fail('not_allowed'), 1, 2)).toMatchObject({ heights: null, source: 'off' })
    forgetSkyline()
    expect((await loadSkyline(fail('unknown_error'), 1, 2)).source).toBe('made')
    expect((await loadSkyline({ sendMessagePromise: async <T,>() => whole as T }, 1, 2)).source).toBe('real')
  })
})
