import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { CALM, PREVIEW_WEATHER, PREVIEW_WEATHERS, pickWeather, previewWeather, readWeather } from './weather'

const entity = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as unknown as HassEntity

describe('reading the weather', () => {
  it('reads a calm, mostly clear day when there is none', () => {
    expect(readWeather(undefined)).toEqual(CALM)
    expect(readWeather(entity('weather.home', 'unavailable'))).toEqual(CALM)
  })

  it('takes the look of the condition', () => {
    const w = readWeather(entity('weather.home', 'lightning-rainy'))
    expect(w.rain).toBeGreaterThan(0.5)
    expect(w.thunder).toBeGreaterThan(0.5)
    expect(w.cloud).toBe(1)
    expect(readWeather(entity('weather.home', 'snowy')).snow).toBeGreaterThan(0.3)
    expect(readWeather(entity('weather.home', 'fog')).fog).toBeGreaterThan(0.5)
  })

  it('refines it with the measured numbers', () => {
    const w = readWeather(entity('weather.home', 'partlycloudy', {
      cloud_coverage: 72, wind_speed: 36, wind_speed_unit: 'km/h', wind_bearing: 225, temperature: 23, temperature_unit: '°F', visibility: 1, visibility_unit: 'km',
    }))
    expect(w.cloud).toBeCloseTo(0.72)
    expect(w.wind).toBeCloseTo(10)
    expect(w.windFrom).toBe(225)
    expect(w.temperature).toBeCloseTo(-5)
    expect(w.fog).toBeGreaterThan(0.8)
  })

  it('keeps the measured cover close to what the condition says', () => {
    expect(readWeather(entity('weather.home', 'cloudy', { cloud_coverage: 20 })).cloud).toBeCloseTo(0.6)
    expect(readWeather(entity('weather.home', 'sunny', { cloud_coverage: 90 })).cloud).toBeCloseTo(0.35)
    expect(readWeather(entity('weather.home', 'cloudy', { cloud_coverage: 100 })).cloud).toBe(1)
  })

  it('keeps clouds over rain even when the cover reads low', () => {
    expect(readWeather(entity('weather.home', 'rainy', { cloud_coverage: 10 })).cloud).toBeGreaterThanOrEqual(0.6)
  })

  it('scales rain by how much is falling', () => {
    const light = readWeather(entity('weather.home', 'rainy', { precipitation: 0.2 }))
    const heavy = readWeather(entity('weather.home', 'rainy', { precipitation: 12 }))
    expect(light.rain).toBeLessThan(heavy.rain)
    expect(heavy.rain).toBeCloseTo(1, 1)
  })
})

describe('picking the weather entity', () => {
  it('prefers the home forecast, then the first usable one', () => {
    const all = {
      'weather.attic': entity('weather.attic', 'unavailable'),
      'weather.cabin': entity('weather.cabin', 'sunny'),
      'weather.forecast_home': entity('weather.forecast_home', 'rainy'),
    }
    expect(pickWeather(all)?.entity_id).toBe('weather.forecast_home')
    const { 'weather.forecast_home': _, ...rest } = all
    expect(pickWeather(rest)?.entity_id).toBe('weather.cabin')
    expect(pickWeather({})).toBeUndefined()
  })
})

describe('previews', () => {
  it('replace every live number but the wind direction', () => {
    const live = { ...CALM, rain: 0.8, cloud: 1, thunder: 1, windFrom: 30, temperature: 20 }
    for (const p of PREVIEW_WEATHERS) {
      const w = previewWeather(live, p)
      expect(w.windFrom).toBe(30)
      expect(w.rain).toBe(PREVIEW_WEATHER[p].rain)
      expect(w.thunder).toBe(PREVIEW_WEATHER[p].thunder)
    }
    expect(previewWeather(live, 'snow').temperature).toBeLessThan(0)
    expect(previewWeather(live, null)).toBe(live)
  })
})
