import { describe, expect, it } from 'vitest'
import { inHomeUnits, nativeUnit, toNative } from './units'
import type { HassEntity } from '@/ha/types'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown>): HassEntity => ({
  entity_id,
  state,
  attributes,
  last_changed: '',
  last_updated: '',
  context: { id: 'x', parent_id: null, user_id: null },
})

// The same cases as crates/runewatt-core/src/units.rs, so the demo matches the server.
describe('temperatures in the home units', () => {
  it('converts sensors at the precision the device used', () => {
    const c = ent('sensor.t', '21.5', { device_class: 'temperature', unit_of_measurement: '°C' })
    expect(inHomeUnits(c, '°F')).toMatchObject({ state: '70.7', attributes: { unit_of_measurement: '°F' } })
    expect(inHomeUnits({ ...c, state: '22' }, '°F').state).toBe('72')
    const f = ent('sensor.t', '70', { device_class: 'temperature', unit_of_measurement: '°F' })
    expect(inHomeUnits(f, '°C').state).toBe('21.1')
    expect(inHomeUnits(c, '°C')).toBe(c)
    expect(inHomeUnits({ ...f, state: 'unavailable' }, '°C').state).toBe('unavailable')
    expect(nativeUnit(ent('sensor.h', '40', { device_class: 'humidity', unit_of_measurement: '%' }))).toBeNull()
  })

  it('converts thermostats and weather', () => {
    const t = ent('climate.x', 'heat', { temperature_unit: '°F', current_temperature: 68, temperature: 70, min_temp: 45, max_temp: 90, target_temp_step: 1 })
    expect(inHomeUnits(t, '°C').attributes).toMatchObject({ current_temperature: 20, temperature: 21.1, min_temp: 7.2, target_temp_step: 0.5, temperature_unit: '°C' })
    const w = ent('weather.x', 'rainy', { temperature_unit: '°C', temperature: 7.8, humidity: 71, forecast: [{ temperature: 10, templow: 2, precipitation: 1 }] })
    const shown = inHomeUnits(w, '°F').attributes
    expect(shown).toMatchObject({ temperature: 46, humidity: 71, forecast: [{ temperature: 50, templow: 36, precipitation: 1 }] })
    expect((w.attributes.forecast as { temperature: number }[])[0]!.temperature).toBe(10)
  })

  it('sends a temperature to set back in the device unit, on its step', () => {
    expect(toNative(72, '°F', '°C', 0.5)).toBe(22)
    expect(toNative(24, '°C', '°F', 1)).toBe(75)
    expect(toNative(70, '°F', '°C')).toBe(21.1)
  })
})
