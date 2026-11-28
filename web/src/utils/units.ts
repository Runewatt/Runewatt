// Temperatures in the home's units (Settings › Home › Units). The server does this for real
// (crates/runewatt-core/src/units.rs); this copy of the same rules is for the demo house, which
// keeps its states in °C the way a device would and shows them in the units the visitor picks.
import type { HassAttributes, HassEntity } from '@/ha/types'

export type TempUnit = '°C' | '°F'

const CLIMATE_KEYS = ['current_temperature', 'temperature', 'target_temp_high', 'target_temp_low', 'min_temp', 'max_temp']
const WEATHER_KEYS = ['temperature', 'apparent_temperature', 'dew_point', 'templow']

export function convertTemp(v: number, from: TempUnit, to: TempUnit): number {
  if (from === to) return v
  return to === '°F' ? (v * 9) / 5 + 32 : ((v - 32) * 5) / 9
}

const decimalsOf = (text: string) => text.split('.')[1]?.length ?? 0

/** As precise as the device was, plus a place going from °F to the larger °C degree. */
function places(nativeText: string, from: TempUnit, to: TempUnit) {
  return Math.min(3, decimalsOf(nativeText) + (from === '°F' && to === '°C' ? 1 : 0))
}

function convertNumber(n: number, from: TempUnit, to: TempUnit): number {
  const k = 10 ** places(String(n), from, to)
  return Math.round(convertTemp(n, from, to) * k) / k
}

function asUnit(u: unknown): TempUnit | null {
  if (typeof u !== 'string') return null
  const c = u.trim().replace(/^°/, '').toLowerCase()
  return c === 'c' || c === 'celsius' ? '°C' : c === 'f' || c === 'fahrenheit' ? '°F' : null
}

/** The unit an entity's state is written in, if it's one whose temperatures are converted. */
export function nativeUnit(e: Pick<HassEntity, 'entity_id' | 'attributes'>): TempUnit | null {
  const domain = e.entity_id.split('.')[0]
  if (domain === 'sensor') return e.attributes.device_class === 'temperature' ? asUnit(e.attributes.unit_of_measurement) : null
  if (domain === 'climate' || domain === 'water_heater' || domain === 'weather') return asUnit(e.attributes.temperature_unit)
  return null
}

function convertKeys(attrs: HassAttributes, keys: string[], from: TempUnit, to: TempUnit) {
  for (const k of keys) if (typeof attrs[k] === 'number') attrs[k] = convertNumber(attrs[k] as number, from, to)
}

/** A state as a device wrote it, in the home's unit `to` (the same object when nothing changes). */
export function inHomeUnits(e: HassEntity, to: TempUnit): HassEntity {
  const from = nativeUnit(e)
  if (!from || from === to) return e
  const domain = e.entity_id.split('.')[0]
  const attrs: HassAttributes = { ...e.attributes }
  let state = e.state
  if (domain === 'sensor') {
    const v = Number(state)
    if (state.trim() !== '' && Number.isFinite(v)) state = convertTemp(v, from, to).toFixed(places(state.trim(), from, to))
    attrs.unit_of_measurement = to
  } else if (domain === 'weather') {
    convertKeys(attrs, WEATHER_KEYS, from, to)
    for (const list of ['forecast', 'forecast_hourly', 'forecast_twice_daily']) {
      const items = attrs[list]
      if (Array.isArray(items)) attrs[list] = items.map((f) => (f && typeof f === 'object' ? (convertKeys((f = { ...f }), WEATHER_KEYS, from, to), f) : f))
    }
    attrs.temperature_unit = to
  } else {
    convertKeys(attrs, CLIMATE_KEYS, from, to)
    if ('target_temp_step' in attrs) attrs.target_temp_step = to === '°F' ? 1 : 0.5
    attrs.temperature_unit = to
  }
  return { ...e, state, attributes: attrs }
}

/** A temperature to set, from the home's unit to the device's, snapped to its step (else 0.1). */
export function toNative(v: number, from: TempUnit, to: TempUnit, step?: number): number {
  const s = step && step > 0 ? step : 0.1
  return Math.round((Math.round(convertTemp(v, from, to) / s) * s) * 1000) / 1000
}
