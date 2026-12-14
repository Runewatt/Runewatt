import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App, type Component } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import LocationPanel from '@/components/settings/LocationPanel.vue'
import LocationNudge from '@/components/LocationNudge.vue'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { DEFAULT_HOME, currentPosition, homeTime, isDefaultHome } from './location'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await wait(20)
  }
}

/** A Geolocation that answers with `pos`, or fails with `code`. */
function fakeGeo(pos: { latitude: number; longitude: number; altitude: number | null } | { code: number }): Geolocation {
  return {
    getCurrentPosition: (ok: PositionCallback, fail?: PositionErrorCallback | null) => {
      if ('code' in pos) fail?.({ code: pos.code, message: '', PERMISSION_DENIED: 1, POSITION_UNAVAILABLE: 2, TIMEOUT: 3 } as GeolocationPositionError)
      else ok({ coords: { ...pos, accuracy: 30, altitudeAccuracy: null, heading: null, speed: null }, timestamp: Date.now() } as unknown as GeolocationPosition)
    },
    watchPosition: () => 0,
    clearWatch: () => {},
  } as unknown as Geolocation
}

describe('location helpers', () => {
  it('knows the default home', () => {
    expect(isDefaultHome(DEFAULT_HOME)).toBe(true)
    expect(isDefaultHome({ latitude: 41.88, longitude: -87.63 })).toBe(false)
    expect(isDefaultHome(null)).toBe(false)
  })

  it('rounds where the device is, and explains a refusal', async () => {
    await expect(currentPosition(fakeGeo({ latitude: 41.878113, longitude: -87.629799, altitude: 181.6 }))).resolves.toEqual({
      latitude: 41.8781,
      longitude: -87.6298,
      elevation: 182,
    })
    await expect(currentPosition(fakeGeo({ latitude: 1, longitude: 2, altitude: null }))).resolves.toMatchObject({ elevation: null })
    await expect(currentPosition(fakeGeo({ code: 1 }))).rejects.toThrow(/not allowed/)
    await expect(currentPosition(fakeGeo({ code: 3 }))).rejects.toThrow(/couldn't find/)
    await expect(currentPosition(undefined)).rejects.toThrow(/can't tell/)
  })

  it("shows the sun's times on the home's clock", () => {
    expect(homeTime('2026-06-21T20:06:00+00:00', 'Europe/Amsterdam', 'en-GB')).toBe('22:06')
    expect(homeTime('2026-06-21T20:06:00+00:00', 'America/Chicago', 'en-GB')).toBe('15:06')
    expect(homeTime(null, 'UTC')).toBeNull()
    expect(homeTime('not a time', 'UTC')).toBeNull()
  })
})

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function mount(c: Component) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { render: () => null } }] })
  app = createApp(c).use(createPinia()).use(router)
  app.mount(el)
  const hass = useHass()
  return { el, hass }
}

describe('setting where the home is', () => {
  it('keeps map choices as a draft until saved, and cancel leaves the home unchanged', async () => {
    const { el, hass } = await mount(LocationPanel)
    await hass.connectDemo()
    const store = useServerSettings()
    await store.refresh()
    const value = () => store.view?.settings.find((s) => s.key === 'coordinates')?.value
    const before = value()
    expect(el.querySelector('.leaflet-container')).toBeNull()
    el.querySelector<HTMLButtonElement>('[data-testid="pick-on-map"]')!.click()
    await until(() => !!el.querySelector('.leaflet-control-zoom-in'))
    expect(el.querySelector('.leaflet-tile')).toBeNull()
    expect(el.querySelectorAll('.offline-land').length).toBeGreaterThan(100)
    el.querySelector('.leaflet-container')!.dispatchEvent(new MouseEvent('click', { clientX: 120, clientY: 80, bubbles: true }))
    await nextTick()
    const draft = el.querySelector('output')!.textContent!
    expect(draft).not.toBe(before)
    expect(value()).toBe(before)
    el.querySelector<HTMLButtonElement>('[data-testid="save-map-location"]')!.click()
    await until(() => value() === draft && !el.querySelector('[data-testid="location-picker"]'))
    expect(el.querySelector('[data-testid="location-picker"]')).toBeNull()
    el.querySelector<HTMLButtonElement>('[data-testid="pick-on-map"]')!.click()
    await until(() => !!el.querySelector('.leaflet-control-zoom-in'))
    el.querySelector('.leaflet-container')!.dispatchEvent(new MouseEvent('click', { clientX: 40, clientY: 20, bubbles: true }))
    await nextTick()
    const cancel = [...el.querySelectorAll<HTMLButtonElement>('.picker button')].find((b) => b.textContent === 'Cancel')!
    cancel.click()
    await nextTick()
    expect(value()).toBe(draft)
    expect(el.querySelector('[data-testid="location-picker"]')).toBeNull()
  })

  it('searches bundled cities locally and keeps the selection as a draft', async () => {
    const { el, hass } = await mount(LocationPanel)
    await hass.connectDemo()
    const store = useServerSettings()
    await store.refresh()
    const before = store.view?.settings.find((s) => s.key === 'coordinates')?.value
    el.querySelector<HTMLButtonElement>('[data-testid="pick-on-map"]')!.click()
    await until(() => !!el.querySelector('.leaflet-control-zoom-in'))
    const input = el.querySelector<HTMLInputElement>('input[type="search"]')!
    input.value = 'Tokyo'
    input.dispatchEvent(new Event('input', { bubbles: true }))
    await nextTick()
    const choice = el.querySelector<HTMLButtonElement>('.city-results button')!
    expect(choice.textContent).toContain('Tokyo')
    choice.click()
    await nextTick()
    expect(el.querySelector('.coordinates')?.textContent).toMatch(/35\./)
    expect(store.view?.settings.find((s) => s.key === 'coordinates')?.value).toBe(before)
    expect(el.querySelector('.leaflet-tile')).toBeNull()
  })

  it('a new home takes where this device is and its time zone in one go', async () => {
    vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockReturnValue({ timeZone: 'America/Chicago' } as Intl.ResolvedDateTimeFormatOptions)
    vi.stubGlobal('navigator', { ...navigator, geolocation: fakeGeo({ latitude: 41.878113, longitude: -87.629799, altitude: 181.6 }) })
    const { el, hass } = await mount(LocationPanel)
    await hass.connectDemo()
    const store = useServerSettings()
    await store.refresh()
    // As a new server starts.
    expect(await store.update({ coordinates: `${DEFAULT_HOME.latitude}, ${DEFAULT_HOME.longitude}`, time_zone: 'UTC' })).toBeNull()
    await nextTick()
    expect(el.textContent).toContain('worked out for Amsterdam')
    expect(el.querySelector('[data-testid="use-browser-tz"]')?.textContent).toContain('America/Chicago')

    ;(el.querySelector('[data-testid="use-here"]') as HTMLButtonElement).click()
    const value = (k: string) => store.view?.settings.find((s) => s.key === k)?.value
    await until(() => value('coordinates') === '41.8781, -87.6298')
    expect([value('elevation'), value('time_zone')]).toEqual([182, 'America/Chicago'])
    await until(() => hass.config?.latitude === 41.8781)
    await nextTick()
    expect(el.textContent).not.toContain('worked out for Amsterdam')
    expect(el.querySelector('[data-testid="use-browser-tz"]')).toBeNull()
  })

  it('a set home keeps its time zone unless asked', async () => {
    vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockReturnValue({ timeZone: 'Asia/Tokyo' } as Intl.ResolvedDateTimeFormatOptions)
    vi.stubGlobal('navigator', { ...navigator, geolocation: fakeGeo({ latitude: 35.6762, longitude: 139.6503, altitude: null }) })
    const { el, hass } = await mount(LocationPanel)
    await hass.connectDemo()
    const store = useServerSettings()
    await store.refresh()
    expect(await store.update({ coordinates: '45.5, -73.57', time_zone: 'America/Toronto' })).toBeNull()
    await nextTick()
    ;(el.querySelector('[data-testid="use-here"]') as HTMLButtonElement).click()
    const value = (k: string) => store.view?.settings.find((s) => s.key === k)?.value
    await until(() => value('coordinates') === '35.6762, 139.6503' && !!el.querySelector('.done'))
    expect(value('time_zone')).toBe('America/Toronto')
    ;(el.querySelector('[data-testid="use-browser-tz"]') as HTMLButtonElement).click()
    await until(() => value('time_zone') === 'Asia/Tokyo')
  })

  it('everyone is told while the home is still the default, until they dismiss it', async () => {
    globalThis.localStorage?.clear()
    const { el, hass } = await mount(LocationNudge)
    const nudge = () => el.querySelector('[data-testid="location-nudge"]')
    hass.mode = 'live'
    hass.config = { latitude: DEFAULT_HOME.latitude, longitude: DEFAULT_HOME.longitude } as typeof hass.config
    await nextTick()
    expect(nudge()).not.toBeNull()
    hass.mode = 'demo'
    await nextTick()
    expect(nudge(), 'not in the demo').toBeNull()
    hass.mode = 'live'
    hass.config = { latitude: 41.8781, longitude: -87.6298 } as typeof hass.config
    await nextTick()
    expect(nudge(), 'set').toBeNull()
    hass.config = { latitude: DEFAULT_HOME.latitude, longitude: DEFAULT_HOME.longitude } as typeof hass.config
    await nextTick()
    ;(el.querySelector('button[aria-label="Not now"]') as HTMLButtonElement).click()
    await nextTick()
    expect(nudge(), 'dismissed').toBeNull()
  })
})
