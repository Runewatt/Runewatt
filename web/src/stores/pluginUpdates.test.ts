import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { useHass } from './hass'
import { useAttention } from './attention'
import { LATER_KEY, usePluginUpdates } from './pluginUpdates'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}

/** A localStorage that keeps what it's given. */
function fakeStorage(): Storage {
  const m = new Map<string, string>()
  return {
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
    clear: () => m.clear(),
    key: (i: number) => [...m.keys()][i] ?? null,
    get length() {
      return m.size
    },
  }
}

beforeEach(() => {
  vi.stubGlobal('localStorage', fakeStorage())
  setActivePinia(createPinia())
})
afterEach(() => {
  vi.unstubAllGlobals()
})

describe('updates put off with Not now', () => {
  it('are kept with the account, per version, and leave the count', async () => {
    const hass = useHass()
    await hass.connectDemo()
    const attention = useAttention()
    const later = usePluginUpdates()
    let kept: unknown = { later: { hue: '1.4.0' } }
    const sent: string[] = []
    hass.conn = {
      sendMessagePromise: async (m: { type: string; key?: string; value?: unknown }) => {
        sent.push(m.type)
        if (m.key !== LATER_KEY) return null
        if (m.type === 'frontend/get_user_data') return { value: kept }
        if (m.type === 'frontend/set_user_data') kept = m.value
        return null
      },
      subscribeMessage: async () => () => {},
    } as never
    hass.mode = 'live'
    await until(() => sent.includes('frontend/get_user_data'))
    await wait(20)
    expect(later.later).toEqual({ hue: '1.4.0' })
    attention.apply({ plugins: { setup: 1, broken: 0, updates: [{ id: 'hue', version: '1.5.0' }, { id: 'awair', version: '2.0.0' }] } })
    // An older version put off doesn't hide a newer release.
    expect(attention.counts['/plugins']).toBe(3)
    later.putOff('hue', '1.5.0')
    await until(() => sent.includes('frontend/set_user_data'))
    expect(kept).toEqual({ later: { hue: '1.5.0' } })
    expect(attention.updatesToReview).toEqual([{ id: 'awair', version: '2.0.0' }])
    expect(attention.counts['/plugins']).toBe(2)
  })

  it('stay in the browser in the demo', async () => {
    localStorage.setItem(LATER_KEY, JSON.stringify({ later: { hue: '1.5.0', bad: 3 } }))
    await useHass().connectDemo()
    const later = usePluginUpdates()
    expect(later.later).toEqual({ hue: '1.5.0' })
    expect(later.putOffNow('hue', '1.5.0')).toBe(true)
    later.putOff('awair', '2.0.0')
    expect(JSON.parse(localStorage.getItem(LATER_KEY)!)).toEqual({ later: { hue: '1.5.0', awair: '2.0.0' } })
  })
})
