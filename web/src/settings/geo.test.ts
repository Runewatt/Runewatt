import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import LocationPicker from '@/components/settings/LocationPicker.vue'
import LocationPanel from '@/components/settings/LocationPanel.vue'
import { HassCommandError } from '@/ha/client'
import type { ClientCommand } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { useToasts } from '@/stores/toasts'
import { SEARCH_PAUSE_MS, lookupError, type Place } from './geo'
import { locate } from './location'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 4000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await wait(20)
  }
}

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

function mountWith(render: () => ReturnType<typeof h>) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)*', component: { render: () => null } }] })
  app = createApp({ render }).use(createPinia()).use(router)
  app.mount(el)
  return { el, hass: useHass() }
}

const TOWER: Place = {
  name: 'Tokyo Tower',
  detail: 'Tokyo Tower, 4-2-8 Shibakoen, Minato, Tokyo, 105-0011, Japan',
  lat: 35.65858,
  lon: 139.74543,
  kind: 'attraction',
}

/** The picker with online lookups on, answering through `answer` instead of a server. */
async function picker(answer: (cmd: ClientCommand) => Promise<unknown>) {
  const { el, hass } = mountWith(() => h(LocationPicker, { home: null, busy: false, online: true }))
  await hass.connectDemo()
  const sent: ClientCommand[] = []
  vi.spyOn(hass.conn!, 'sendMessagePromise').mockImplementation(((cmd: ClientCommand) => {
    sent.push(cmd)
    return answer(cmd)
  }) as never)
  await until(() => !!el.querySelector('.leaflet-control-zoom-in'))
  const input = el.querySelector<HTMLInputElement>('input[type="search"]')!
  const type = async (text: string) => {
    input.value = text
    input.dispatchEvent(new Event('input', { bubbles: true }))
    await nextTick()
  }
  const searches = () => sent.filter((c) => c.type === 'runewatt/geo/search')
  return { el, sent, searches, type }
}

describe('finding a place for the home', () => {
  it('shows the bundled cities at once, then OpenStreetMap’s places after a pause in typing', async () => {
    const { el, sent, searches, type } = await picker(async (cmd) =>
      cmd.type === 'runewatt/geo/search' ? [TOWER] : cmd.type === 'runewatt/geo/reverse' ? TOWER : null)
    await type('To')
    expect(searches(), 'two letters stay offline').toHaveLength(0)
    await type('Tok')
    await type('Tokyo')
    // The offline list is there straight away, before anything is asked online.
    const offline = el.querySelector('[data-testid="offline-results"]')!
    expect(offline.textContent).toContain('Tokyo')
    expect(searches()).toHaveLength(0)
    await until(() => !!el.querySelector('[data-testid="online-results"]'))
    expect(searches(), 'one lookup for the whole word').toEqual([
      { type: 'runewatt/geo/search', query: 'Tokyo', limit: 6, language: 'en' },
    ])
    // Offline first, then online.
    const online = el.querySelector('[data-testid="online-results"]')!
    expect(offline.compareDocumentPosition(online) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(online.textContent).toContain('Tokyo Tower')
    expect(online.textContent).toContain('Shibakoen')

    online.querySelector<HTMLButtonElement>('button')!.click()
    await nextTick()
    expect(el.querySelector('.coordinates')?.textContent).toBe('35.65858, 139.74543')
    expect(el.querySelector('[data-testid="pin-address"]')?.textContent).toContain('Shibakoen')
    expect(el.querySelector('[data-testid="online-results"]'), 'the list closes').toBeNull()
    expect(sent.every((c) => c.type.startsWith('runewatt/geo/')), 'only Runewatt is asked').toBe(true)
  })

  it('keeps the offline list and says so when online search can’t be reached', async () => {
    const { el, type } = await picker(async () => {
      throw new HassCommandError({ code: 'unknown_error', message: 'OpenStreetMap couldn’t be reached: timed out', translation_key: 'lp.online_unreachable' })
    })
    await type('Paris')
    await until(() => !!el.querySelector('.lookup-failed'))
    expect(el.querySelector('.lookup-failed')!.textContent).toMatch(/isn’t reachable/)
    expect(el.querySelector('[data-testid="offline-results"]')!.textContent).toContain('Paris')
    expect(el.querySelector('[data-testid="online-results"]')).toBeNull()
  })

  it('Enter asks at once, and a turned-off setting is explained', async () => {
    const { el, searches, type } = await picker(async () => {
      throw new HassCommandError({ code: 'not_allowed', message: 'off', translation_key: 'lp.online_off' })
    })
    await type('Main Street 1')
    el.querySelector('form[role="search"]')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await until(() => !!el.querySelector('.lookup-failed'))
    expect(searches()).toHaveLength(1)
    expect(el.querySelector('.lookup-failed')!.textContent).toContain('turned off in Settings › Local network')
    await wait(SEARCH_PAUSE_MS + 100)
    expect(searches(), 'the pause doesn’t ask again').toHaveLength(1)
  })

  it('stays offline when online lookups are off', async () => {
    const { el, hass } = mountWith(() => h(LocationPicker, { home: null, busy: false, online: false }))
    await hass.connectDemo()
    const spy = vi.spyOn(hass.conn!, 'sendMessagePromise')
    await until(() => !!el.querySelector('.leaflet-control-zoom-in'))
    const input = el.querySelector<HTMLInputElement>('input[type="search"]')!
    input.value = 'Tokyo'
    input.dispatchEvent(new Event('input', { bubbles: true }))
    await wait(SEARCH_PAUSE_MS + 100)
    expect(spy).not.toHaveBeenCalled()
    expect(el.querySelector('[data-testid="online-results"]')).toBeNull()
    expect(el.querySelector('.city-results')!.textContent).toContain('Tokyo')
    expect(el.querySelector('.leaflet-tile'), 'no street tiles').toBeNull()
  })

  it('explains failures it doesn’t know as unreachable', () => {
    expect(lookupError(new Error('socket closed'))).toMatch(/isn’t reachable/)
    expect(lookupError(new HassCommandError({ code: 'unknown_error', message: 'x', translation_key: 'lp.online_busy' }))).toMatch(/Too many/)
  })
})

/** A Geolocation that refuses, and counts how often it was asked. */
function refusingGeo() {
  const geo = {
    asked: 0,
    getCurrentPosition: (_ok: PositionCallback, fail?: PositionErrorCallback | null) => {
      geo.asked++
      fail?.({ code: 1, message: '', PERMISSION_DENIED: 1, POSITION_UNAVAILABLE: 2, TIMEOUT: 3 } as GeolocationPositionError)
    },
    watchPosition: () => 0,
    clearWatch: () => {},
  }
  return geo
}
const permissions = (state: PermissionState) => ({ query: vi.fn(async () => ({ state }) as PermissionStatus) })

describe('using where this device is', () => {
  it('says a plain http page can’t be told, without asking the browser', async () => {
    const geo = refusingGeo()
    await expect(locate({ secure: false, geo: geo as unknown as Geolocation })).rejects.toThrow(/over HTTPS, or search or pin/)
    expect(geo.asked).toBe(0)
  })

  it('points to the site settings when the browser has it blocked, and still asks only on the press', async () => {
    const geo = refusingGeo()
    const perms = permissions('denied')
    await expect(locate({ secure: true, geo: geo as unknown as Geolocation, permissions: perms })).rejects.toThrow(/site settings/)
    expect(perms.query).toHaveBeenCalledWith({ name: 'geolocation' })
    expect(geo.asked).toBe(1)
    // Refused right at the prompt: no settings to fix.
    await expect(locate({ secure: true, geo: refusingGeo() as unknown as Geolocation, permissions: permissions('prompt') })).rejects.toThrow(/not allowed/)
    // A browser that can't say its permission state still asks.
    const broken = { query: vi.fn(async () => { throw new TypeError('unsupported') }) }
    await expect(locate({ secure: true, geo: refusingGeo() as unknown as Geolocation, permissions: broken })).rejects.toThrow(/not allowed/)
  })

  it('the panel shows why as a popup, not an error in the form', async () => {
    const geo = refusingGeo()
    vi.stubGlobal('navigator', { ...navigator, geolocation: geo, permissions: permissions('denied') })
    const { el, hass } = mountWith(() => h(LocationPanel))
    await hass.connectDemo()
    await useServerSettings().refresh()
    const toasts = useToasts()
    el.querySelector<HTMLButtonElement>('[data-testid="use-here"]')!.click()
    await until(() => toasts.items.length > 0)
    expect(toasts.items[0]).toMatchObject({ kind: 'error' })
    expect(toasts.items[0]!.message).toMatch(/site settings/)
    expect(el.querySelector('[role="alert"]')).toBeNull()
    expect(geo.asked).toBe(1)
  })

  it('the panel says to use HTTPS on a plain http page', async () => {
    const geo = refusingGeo()
    vi.stubGlobal('navigator', { ...navigator, geolocation: geo })
    vi.stubGlobal('isSecureContext', false)
    const { el, hass } = mountWith(() => h(LocationPanel))
    await hass.connectDemo()
    await useServerSettings().refresh()
    const toasts = useToasts()
    el.querySelector<HTMLButtonElement>('[data-testid="use-here"]')!.click()
    await until(() => toasts.items.length > 0)
    expect(toasts.items[0]!.message).toMatch(/HTTPS/)
    expect(toasts.items[0]!.message).not.toMatch(/not allowed/)
    expect(geo.asked).toBe(0)
  })
})
