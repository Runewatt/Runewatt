// The weather at the home as the sky needs it: how cloudy, how hard it rains or snows, fog,
// thunder and the wind, from a `weather.*` entity's condition and whatever attributes it has.
import type { HassEntity } from '@/ha/types'

export interface SkyWeather {
  /** Cloud cover, 0 (clear) to 1 (overcast). */
  cloud: number
  /** Rain, 0 to 1 (a downpour). */
  rain: number
  /** Snow, 0 to 1 (a blizzard). */
  snow: number
  /** Fog, 0 to 1 (you can't see the hills). */
  fog: number
  /** Thunderstorm activity, 0 to 1 (how often lightning flashes). */
  thunder: number
  /** Wind speed, in m/s. */
  wind: number
  /** Where the wind blows from, in degrees from north. */
  windFrom: number
  /** Air temperature in °C, when known. */
  temperature: number | null
}

export const CALM: SkyWeather = { cloud: 0.1, rain: 0, snow: 0, fog: 0, thunder: 0, wind: 2, windFrom: 270, temperature: null }

/** What each condition looks like, before the entity's own numbers refine it. */
const CONDITIONS: Record<string, Partial<SkyWeather>> = {
  'sunny': { cloud: 0.05 },
  'clear-night': { cloud: 0.05 },
  'partlycloudy': { cloud: 0.45 },
  'cloudy': { cloud: 0.9 },
  'fog': { cloud: 0.7, fog: 0.85 },
  'rainy': { cloud: 0.9, rain: 0.45 },
  'pouring': { cloud: 1, rain: 0.95 },
  'snowy': { cloud: 0.9, snow: 0.55 },
  'snowy-rainy': { cloud: 0.95, rain: 0.35, snow: 0.35 },
  'hail': { cloud: 1, rain: 0.7, snow: 0.15, thunder: 0.3 },
  'lightning': { cloud: 0.95, rain: 0.1, thunder: 0.8 },
  'lightning-rainy': { cloud: 1, rain: 0.75, thunder: 0.8 },
  'windy': { cloud: 0.3, wind: 11 },
  'windy-variant': { cloud: 0.65, wind: 11 },
  'exceptional': { cloud: 0.75 },
}
export const SKY_CONDITIONS = Object.keys(CONDITIONS)

/** Speeds in a weather entity's `wind_speed_unit`, to m/s. */
const WIND_UNITS: Record<string, number> = { 'm/s': 1, 'km/h': 1 / 3.6, 'mph': 0.44704, 'kn': 0.514444, 'ft/s': 0.3048 }
/** Visibility in `visibility_unit`, to km. */
const DISTANCE_UNITS: Record<string, number> = { km: 1, m: 0.001, mi: 1.609344, ft: 0.0003048 }

const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
const clamp01 = (x: number) => Math.max(0, Math.min(1, x))

/** The weather as `condition` alone says it, with nothing measured. */
export function conditionWeather(condition: string): SkyWeather {
  return { ...CALM, ...(CONDITIONS[condition] ?? {}) }
}

/** A weather entity, read for the sky. Unavailable or missing: a calm, mostly clear day. */
export function readWeather(e: HassEntity | undefined): SkyWeather {
  if (!e || !CONDITIONS[e.state]) return { ...CALM }
  const w = conditionWeather(e.state)
  const a = e.attributes
  // Measured cloud cover refines the condition but can't contradict it (a "cloudy" sky with 20%
  // cover reads as cloudy), and rain or snow needs clouds to fall from.
  const cover = num(a.cloud_coverage)
  if (cover !== null) {
    const said = w.cloud
    w.cloud = Math.max(Math.min(clamp01(cover / 100), said + 0.3), said - 0.3, w.rain > 0 || w.snow > 0 ? 0.6 : 0)
  }
  const speed = num(a.wind_speed)
  if (speed !== null) {
    const ms = speed * (WIND_UNITS[String(a.wind_speed_unit ?? 'km/h')] ?? 1 / 3.6)
    w.wind = Math.max(ms, e.state.startsWith('windy') ? 8 : 0)
  }
  const gust = num(a.wind_gust_speed)
  if (gust !== null) w.wind = Math.max(w.wind, gust * (WIND_UNITS[String(a.wind_speed_unit ?? 'km/h')] ?? 1 / 3.6) * 0.6)
  const bearing = num(a.wind_bearing)
  if (bearing !== null) w.windFrom = ((bearing % 360) + 360) % 360
  // Rain or snow measured right now (mm/h), when the entity says: light under 1, heavy over 8.
  const rate = num(a.precipitation)
  if (rate !== null && (w.rain > 0 || w.snow > 0)) {
    const k = clamp01(Math.log1p(rate) / Math.log1p(10))
    const both = w.rain + w.snow
    if (both > 0) {
      w.rain = (w.rain / both) * Math.max(0.15, k)
      w.snow = (w.snow / both) * Math.max(0.15, k)
    }
  }
  const visibility = num(a.visibility)
  if (visibility !== null) {
    const km = visibility * (DISTANCE_UNITS[String(a.visibility_unit ?? 'km')] ?? 1)
    w.fog = Math.max(w.fog, clamp01((4 - km) / 3.5))
  }
  const temp = num(a.temperature)
  if (temp !== null) {
    const unit = String(a.temperature_unit ?? '°C')
    w.temperature = unit.includes('F') ? ((temp - 32) * 5) / 9 : temp
  }
  return w
}

/** The `weather.*` entity the sky follows: the home's forecast first, else the first there is. */
export function pickWeather(entities: Record<string, HassEntity>): HassEntity | undefined {
  const ids = Object.keys(entities).filter((id) => id.startsWith('weather.')).sort()
  const usable = ids.filter((id) => CONDITIONS[entities[id]!.state])
  const pick = ['weather.home', 'weather.forecast_home'].find((id) => usable.includes(id)) ?? usable[0] ?? ids[0]
  return pick ? entities[pick] : undefined
}

/** Preview weathers, from the Appearance page: each sets every number, so nothing live leaks in. */
export const PREVIEW_WEATHER = {
  clear: { cloud: 0.04, rain: 0, snow: 0, fog: 0, thunder: 0, wind: 3 },
  partly: { cloud: 0.45, rain: 0, snow: 0, fog: 0, thunder: 0, wind: 5 },
  cloudy: { cloud: 0.92, rain: 0, snow: 0, fog: 0, thunder: 0, wind: 6 },
  showers: { cloud: 0.42, rain: 0.4, snow: 0, fog: 0, thunder: 0, wind: 5 },
  rain: { cloud: 0.95, rain: 0.6, snow: 0, fog: 0.1, thunder: 0, wind: 7 },
  storm: { cloud: 1, rain: 0.95, snow: 0, fog: 0.05, thunder: 0.9, wind: 14 },
  snow: { cloud: 0.9, rain: 0, snow: 0.6, fog: 0.15, thunder: 0, wind: 3 },
  fog: { cloud: 0.6, rain: 0, snow: 0, fog: 0.9, thunder: 0, wind: 1 },
} as const satisfies Record<string, Omit<SkyWeather, 'windFrom' | 'temperature'>>
export type PreviewWeather = keyof typeof PREVIEW_WEATHER
export const PREVIEW_WEATHERS = Object.keys(PREVIEW_WEATHER) as PreviewWeather[]

/** `live` with a preview's numbers over it (the wind keeps its live direction). */
export function previewWeather(live: SkyWeather, preview: PreviewWeather | null): SkyWeather {
  if (!preview) return live
  return { ...live, ...PREVIEW_WEATHER[preview], temperature: preview === 'snow' ? -2 : live.temperature }
}
