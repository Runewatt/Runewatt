import { describe, expect, it } from 'vitest'
import { load, HISTORY_BATCH } from './load'
import { demoMeans } from './mockStats'

const H = 3_600_000

describe('loading history', () => {
  it('asks in batches, and for statistics once, only for lines raw history does not cover', async () => {
    const sent: Record<string, unknown>[] = []
    const r = { start: 0, end: 48 * H }
    const conn = {
      async sendMessagePromise<T>(msg: Record<string, unknown>): Promise<T> {
        sent.push(msg)
        if (msg.type === 'history/history_during_period') {
          const out: Record<string, { s: string; lu: number }[]> = {}
          for (const id of msg.entity_ids as string[]) {
            // sensor.short's history starts a day in; the rest reach back.
            out[id] = id === 'sensor.short' ? [{ s: '5', lu: (24 * H) / 1000 }] : [{ s: '1', lu: 0 }]
          }
          return out as T
        }
        return { 'sensor.short': [{ start: 0, end: H, mean: 4, min: 3, max: 5 }] } as T
      },
    }
    const ids = ['sensor.short', 'light.a', ...Array.from({ length: HISTORY_BATCH }, (_, i) => `sensor.n${i}`)]
    const got = await load(conn, ids, (id) => id.startsWith('sensor.'), r)
    const history = sent.filter((m) => m.type === 'history/history_during_period')
    expect(history).toHaveLength(2)
    expect((history[0]!.entity_ids as string[]).length).toBe(HISTORY_BATCH)
    const stats = sent.filter((m) => m.type === 'recorder/statistics_during_period')
    expect(stats).toHaveLength(1)
    expect(stats[0]).toMatchObject({ statistic_ids: ['sensor.short'], period: 'hour', types: ['mean', 'min', 'max'] })
    expect(got.raw.get('sensor.short')).toEqual([{ t: 24 * H, v: '5' }])
    expect(got.stats.get('sensor.short')).toHaveLength(1)
  })

  it('asks nothing for nothing, and survives a failed batch', async () => {
    let asked = 0
    const conn = {
      async sendMessagePromise<T>(): Promise<T> {
        asked++
        throw new Error('nope')
      },
    }
    expect((await load(conn, [], () => true, { start: 0, end: 1 })).raw.size).toBe(0)
    expect(asked).toBe(0)
    const got = await load(conn, ['sensor.a'], () => true, { start: 0, end: H })
    expect(got.raw.size).toBe(0)
  })
})

describe('the demo statistics', () => {
  it('gives measuring sensors steady hourly means, lows and highs', () => {
    const e = { entity_id: 'sensor.office_temperature', state: '21.9', attributes: { device_class: 'temperature', state_class: 'measurement' } }
    const rows = demoMeans(e, 0, 24 * H)
    expect(rows).toHaveLength(24)
    for (const r of rows) expect(r.min <= r.mean && r.mean <= r.max).toBe(true)
    expect(demoMeans(e, 0, 24 * H)).toEqual(rows)
    expect(demoMeans({ ...e, state: 'unavailable' }, 0, H)).toEqual([])
    expect(demoMeans({ ...e, attributes: { state_class: 'total' } }, 0, H)).toEqual([])
  })
})
