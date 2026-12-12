import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { useHass } from './hass'
import { useToasts } from './toasts'
import { useDashboards } from '@/dashboards/store'
import { MockSocket } from '@/ha/mock'
import type { HassEntity } from '@/ha/types'
import { loadLastState, MAX_CHARS, serialize, type LastState } from '@/utils/lastState'

// IndexedDB, as a map: jsdom has none.
const db = vi.hoisted(() => new Map<string, unknown>())
vi.mock('@/utils/idb', () => ({
  idbGet: async (k: string) => db.get(k),
  idbSet: async (k: string, v: unknown) => void db.set(k, v),
  idbDelete: async (k: string) => void db.delete(k),
}))

const SESSION = 'runewatt.session.v1'
const KEPT = 'last-state.v1'

/** Whether the server answers: the demo server when it does, a socket that closes at once when not. */
let reachable = true
function unreachableSocket() {
  const s = {
    readyState: 0,
    onopen: null,
    onmessage: null,
    onclose: null as null | ((e: { code: number; reason: string }) => void),
    onerror: null,
    send() {
      throw new Error('socket not open')
    },
    close() {},
  }
  setTimeout(() => s.onclose?.({ code: 1006, reason: '' }), 5)
  return s
}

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

/** A session in this browser with a pasted token ('bad' is one the server refuses). */
function session(url = 'http://h', token = 't') {
  localStorage.setItem(SESSION, JSON.stringify({ mode: 'live', url, token }))
}

function entity(entity_id: string, state: string): HassEntity {
  const t = new Date(0).toISOString()
  return { entity_id, state, attributes: { friendly_name: entity_id }, last_changed: t, last_updated: t, context: { id: 'x', parent_id: null, user_id: null } }
}

const AT = Date.parse('2026-11-28T21:42:00Z')
/** A last-known state, as an earlier session would have left it. */
function snapshot(url = 'http://h', extras: Record<string, unknown> = {}): LastState {
  return {
    v: 1,
    url,
    at: AT,
    config: { location_name: 'Elm Street', unit_system: { temperature: '°C' } } as LastState['config'],
    states: { 'light.porch': entity('light.porch', 'on'), 'sensor.only_then': entity('sensor.only_then', '7') },
    areas: [],
    entityArea: {},
    hidden: [],
    extras,
  }
}
function keep(s: LastState) {
  db.set(KEPT, JSON.stringify(s))
}
const kept = () => (db.has(KEPT) ? (JSON.parse(db.get(KEPT) as string) as LastState) : null)

const wait = (fn: () => unknown) => vi.waitFor(() => expect(fn()).toBeTruthy(), { timeout: 8000, interval: 20 })

beforeEach(() => {
  setActivePinia(createPinia())
  vi.stubGlobal('localStorage', fakeStorage())
  vi.stubGlobal('WebSocket', function (url: string) {
    return reachable ? new MockSocket(url) : unreachableSocket()
  })
  db.clear()
  reachable = true
})
afterEach(async () => {
  await useHass().disconnect()
  vi.unstubAllGlobals()
})

describe('the last-known state', () => {
  it('is kept for a live session', async () => {
    const hass = useHass()
    session()
    expect(await hass.resume()).toBe(true)
    expect(hass.ready).toBe(true)
    await wait(kept)
    const s = kept()!
    expect(s.url).toBe('http://h')
    expect(s.config.location_name).toBe('Maple House')
    expect(Object.keys(s.states).sort()).toEqual(Object.keys(hass.entities).sort())
    expect(s.at).toBeLessThanOrEqual(Date.now())
  }, 15_000)

  it('restores device names and entity membership offline and clears them on sign-out', async () => {
    const saved = snapshot()
    saved.devices = [{ id: 'porch', name: 'Porch light', manufacturer: 'Example' }]
    saved.registry = [{ entity_id: 'light.porch', device_id: 'porch', platform: 'runewatt.mqtt', unique_id: 'porch', name: null, icon: null, area_id: null, disabled_by: null, hidden_by: null }]
    keep(saved); session(); reachable = false
    const hass = useHass()
    await hass.resume()
    expect(hass.devices).toEqual(saved.devices)
    expect(hass.registry).toEqual(saved.registry)
    await hass.disconnect()
    expect(hass.devices).toEqual([])
    expect(hass.registry).toEqual([])
  }, 15_000)

  it('is never kept for the demo house', async () => {
    const hass = useHass()
    await hass.connectDemo()
    expect(hass.ready).toBe(true)
    await new Promise((r) => setTimeout(r, 200))
    expect(kept()).toBeNull()
  }, 15_000)

  it('opens the app on it when the server can’t be reached, and goes live once it can', async () => {
    keep(snapshot())
    session()
    reachable = false
    const hass = useHass()
    expect(await hass.resume()).toBe(true)
    expect(hass.mode).toBe('live')
    expect(hass.offline).toBe(true)
    expect(hass.stale).toBe(AT)
    expect(hass.ready).toBe(false)
    expect(hass.config?.location_name).toBe('Elm Street')
    expect(hass.entities['light.porch']?.state).toBe('on')

    // Controls say so, and show nothing that can't happen.
    const toasts = useToasts()
    await expect(
      hass.callService('light', 'turn_off', undefined, { entity_id: 'light.porch' }, { optimistic: { entity_id: 'light.porch', state: 'off' } }),
    ).rejects.toThrow()
    await expect(hass.callService('light', 'turn_off', undefined, { entity_id: 'light.porch' })).rejects.toThrow()
    expect(hass.entities['light.porch']?.state).toBe('on')
    expect(toasts.items.map((t) => t.message)).toEqual(['Can’t reach Elm Street right now. Try again when it’s back.'])
    // Never written over while offline: its time stays the time it was taken.
    expect(kept()!.at).toBe(AT)

    reachable = true
    window.dispatchEvent(new Event('online'))
    await wait(() => hass.ready)
    expect(hass.offline).toBe(false)
    expect(hass.stale).toBeNull()
    expect(hass.config?.location_name).toBe('Maple House')
    // The live states replaced it, not added to it.
    expect(hass.entities['sensor.only_then']).toBeUndefined()
    expect(toasts.items.some((t) => t.message === 'Reconnected')).toBe(true)
    await wait(() => kept()!.at > AT)
  }, 20_000)

  it('signs out as before when the server refuses the session, and is dropped', async () => {
    keep(snapshot())
    session('http://h', 'bad')
    const hass = useHass()
    expect(await hass.resume()).toBe(false)
    expect(hass.mode).toBeNull()
    expect(hass.signedOutWhy).toMatch(/signed out/)
    expect(localStorage.getItem(SESSION)).toBeNull()
    expect(kept()).toBeNull()
  }, 15_000)

  it('signs out when a try made while offline is refused', async () => {
    keep(snapshot())
    session()
    reachable = false
    const hass = useHass()
    expect(await hass.resume()).toBe(true)
    expect(hass.offline).toBe(true)
    session('http://h', 'bad')
    reachable = true
    window.dispatchEvent(new Event('online'))
    await wait(() => hass.mode === null)
    expect(hass.signedOutWhy).toMatch(/signed out/)
    expect(kept()).toBeNull()
  }, 15_000)

  it('is deleted when signing out', async () => {
    const hass = useHass()
    session()
    await hass.resume()
    await wait(kept)
    await hass.logout()
    expect(kept()).toBeNull()

    // And from the offline app too.
    keep(snapshot())
    session()
    reachable = false
    expect(await hass.resume()).toBe(true)
    expect(hass.offline).toBe(true)
    await hass.logout()
    expect(hass.mode).toBeNull()
    expect(hass.offline).toBe(false)
    expect(kept()).toBeNull()
  }, 15_000)

  it('is never shown for another server', async () => {
    keep(snapshot('http://other:9288'))
    expect(await loadLastState('http://h')).toBeNull()
    expect(await loadLastState('http://OTHER:9288/')).not.toBeNull()
    session('http://h')
    reachable = false
    const hass = useHass()
    expect(await hass.resume()).toBe(true)
    // Still trying, with nothing saved to show.
    expect(hass.offline).toBe(true)
    expect(hass.stale).toBe(0)
    expect(hass.entities).toEqual({})
    expect(hass.config).toBeNull()
  }, 15_000)

  it('keeps the dashboards that were opened, so they show offline', async () => {
    session()
    let hass = useHass()
    await hass.resume()
    let dashboards = useDashboards()
    await dashboards.open('home')
    const home = dashboards.stored
    expect(home).not.toBeNull()
    // Kept at most every 30 s, and whenever the app is put away.
    await wait(kept)
    expect(kept()!.extras.dashboards).toBeUndefined()
    Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' })
    try {
      document.dispatchEvent(new Event('visibilitychange'))
    } finally {
      delete (document as unknown as Record<string, unknown>).visibilityState
    }
    await wait(() => (kept()?.extras.dashboards as { byId?: Record<string, unknown> } | undefined)?.byId?.home)
    await hass.disconnect()

    // The app opened again, away from home. The new pinia is passed in: an action of the old
    // stores still finishing (a save) makes the old one active again.
    const pinia = createPinia()
    setActivePinia(pinia)
    reachable = false
    hass = useHass(pinia)
    expect(await hass.resume()).toBe(true)
    expect(hass.offline).toBe(true)
    dashboards = useDashboards(pinia)
    await dashboards.open('home')
    expect(dashboards.stored).toEqual(JSON.parse(JSON.stringify(home)))
    expect(dashboards.current).not.toBeNull()
    await dashboards.open('never-opened')
    expect(dashboards.stored).toBeNull()
  }, 20_000)

  it('trims an oversized entity, and isn’t kept when too big all the same', () => {
    const s = snapshot()
    const huge = entity('media_player.big', 'playing')
    huge.attributes = { friendly_name: 'Big', source_list: Array.from({ length: 600_000 }, (_, i) => `Source ${i}`) }
    s.states['media_player.big'] = huge
    const text = serialize(s)
    expect(text).not.toBeNull()
    const back = JSON.parse(text!) as LastState
    expect(Object.keys(back.states['media_player.big']?.attributes ?? {})).toEqual(['friendly_name'])
    expect(back.states['light.porch']).toEqual(s.states['light.porch'])

    const many = snapshot()
    for (let i = 0; i < 2_000; i++) many.states[`sensor.s${i}`] = { ...entity(`sensor.s${i}`, 'x'.repeat(Math.ceil(MAX_CHARS / 2_000))) }
    expect(serialize(many)).toBeNull()
  })
})
