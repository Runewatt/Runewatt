import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import type { HassEntities, HassEntity } from '@/ha/types'

type Listener = (ev: { forecast: unknown[] | null }) => void
interface Sub {
  msg: Record<string, unknown>
  send: Listener
  stopped: boolean
}
// The card reads the store's entities and subscribes through its connection: stand-ins here.
const subs: Sub[] = []
let refuse = false
const conn = {
  subscribeMessage: (send: Listener, msg: Record<string, unknown>) => {
    if (refuse) return Promise.reject({ code: 'unknown_command' })
    const s: Sub = { msg, send, stopped: false }
    subs.push(s)
    return Promise.resolve(async () => {
      s.stopped = true
    })
  },
}
const fakeHass = reactive({ entities: {} as HassEntities, conn: conn as unknown })
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))
import WeatherCard from './cards/WeatherCard.vue'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity
const day = (d: number, temperature: number) => ({ datetime: `2026-12-0${d}T12:00:00Z`, condition: 'sunny', temperature })
const flush = async () => {
  await Promise.resolve()
  await nextTick()
}

describe('the weather card', () => {
  let mounted: App | null = null
  afterEach(() => {
    mounted?.unmount()
    mounted = null
    subs.length = 0
    refuse = false
    document.body.innerHTML = ''
  })

  async function mount(attributes: Record<string, unknown>, options: Record<string, unknown> = {}) {
    const el = document.createElement('div')
    document.body.appendChild(el)
    fakeHass.entities = { 'weather.home': ent('weather.home', 'sunny', { temperature: 3, ...attributes }) }
    mounted = createApp(WeatherCard, { card: { id: 'w', type: 'weather', entity: 'weather.home', options } }).use(createPinia())
    mounted.mount(el)
    await flush()
    return el
  }
  const highs = (el: HTMLElement) => [...el.querySelectorAll('.fc .hi')].map((n) => n.textContent)

  it('shows the forecasts the server sends, and follows them', async () => {
    const el = await mount({ forecast: [day(7, 1)] })
    expect(subs.map((s) => s.msg)).toEqual([{ type: 'weather/subscribe_forecast', entity_id: 'weather.home', forecast_type: 'daily' }])
    subs[0]!.send({ forecast: [day(7, 4), day(8, 6)] })
    await nextTick()
    expect(highs(el)).toEqual(['4°', '6°'])
    subs[0]!.send({ forecast: null })
    await nextTick()
    expect(el.querySelector('.fc')).toBeNull()
  })

  it('asks for hourly ones when set to hourly, and stops asking when gone', async () => {
    await mount({}, { forecast: 'hourly' })
    expect(subs[0]!.msg.forecast_type).toBe('hourly')
    mounted!.unmount()
    mounted = null
    await flush()
    expect(subs[0]!.stopped).toBe(true)
  })

  it('falls back to the attributes on a server without the command', async () => {
    refuse = true
    const el = await mount({ forecast: [day(7, 1), day(8, 2)] })
    expect(highs(el)).toEqual(['1°', '2°'])
  })

  it('shows provider credit and refresh failures while refusing unsafe links', async () => {
    const el = await mount({ attribution: 'Weather data by Open-Meteo.com', attribution_url: 'https://open-meteo.com/', data_license: 'CC BY 4.0', data_license_url: 'https://creativecommons.org/licenses/by/4.0/', refresh_error: 'Timeout' })
    expect(el.querySelector('.source a')?.getAttribute('href')).toBe('https://open-meteo.com/')
    expect(el.querySelector('.source')?.textContent).toContain('Refresh failed')
    expect(el.querySelectorAll('.source a')).toHaveLength(2)
    fakeHass.entities['weather.home']!.attributes.attribution_url = 'javascript:alert(1)'
    fakeHass.entities['weather.home']!.attributes.data_license_url = 'https://user:secret@example.com/'
    await nextTick()
    expect(el.querySelectorAll('.source a')).toHaveLength(0)
    expect(el.querySelector('.source')?.textContent).toContain('Open-Meteo')
  })

  it('does not turn stale, missing, null or invalid current temperatures into readings', async () => {
    const el = await mount({ stale: true, temperature: null })
    fakeHass.entities['weather.home']!.state = 'unavailable'
    await nextTick()
    expect(el.querySelector('.t')?.textContent).toContain('—')
    expect(el.querySelector('.source')?.textContent).toContain('out of date')
    fakeHass.entities['weather.home']!.state = 'sunny'
    fakeHass.entities['weather.home']!.attributes.temperature = 'bad'
    await nextTick()
    expect(el.querySelector('.t')?.textContent).not.toContain('NaN')
    fakeHass.entities['weather.home']!.attributes.temperature = 0
    await nextTick()
    expect(el.querySelector('.t')?.textContent).toContain('0°')
  })

  it('keeps a forecast calendar date independent of the browser time zone', async () => {
    const format = vi.spyOn(Date.prototype, 'toLocaleDateString')
    try {
      const el = await mount({ forecast: [{ datetime: '2026-01-01', temperature: 5 }] })
      expect(el.querySelector('.fc .d')?.textContent).toBe('Thu')
      expect(format).toHaveBeenCalledWith(expect.any(String), expect.objectContaining({ timeZone: 'UTC' }))
    } finally { format.mockRestore() }
  })
})
