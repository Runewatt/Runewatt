import { afterEach, describe, expect, it } from 'vitest'
import { loadNameSwaps, nameSwaps, swapName } from './entityNames'

const translations: Record<string, Record<string, string>> = {
  en: { 'component.thermo.entity.sensor.temperature.name': 'Temperature', 'component.thermo.entity.sensor.humidity.name': 'Humidity' },
  fr: { 'component.thermo.entity.sensor.temperature.name': 'Température', 'component.thermo.entity.sensor.humidity.name': 'Humidité' },
}

describe('plugin entity names in the reader’s language', () => {
  afterEach(() => {
    nameSwaps.value = new Map()
  })

  it('swaps the server-language name for the reader’s, and leaves named entities alone', async () => {
    const asked: Record<string, unknown>[] = []
    const ask = async (m: Record<string, unknown> & { type: string }) => {
      asked.push(m)
      return { resources: translations[(m.language as string | undefined) ?? 'en'] }
    }
    const swaps = await loadNameSwaps(
      ask,
      [
        { entity_id: 'sensor.kitchen_temperature', platform: 'thermo', translation_key: 'temperature' },
        { entity_id: 'sensor.kitchen_humidity', platform: 'thermo', translation_key: 'humidity', name: 'Steam' },
        { entity_id: 'sensor.other', platform: 'thermo' },
      ],
      'fr',
    )
    expect([...swaps]).toEqual([['sensor.kitchen_temperature', ['Temperature', 'Température']]])
    expect(asked).toEqual([
      { type: 'frontend/get_translations', category: 'entity', integration: ['thermo'] },
      { type: 'frontend/get_translations', category: 'entity', integration: ['thermo'], language: 'fr' },
    ])
    nameSwaps.value = swaps
    expect(swapName('sensor.kitchen_temperature', 'Temperature')).toBe('Température')
    expect(swapName('sensor.kitchen_temperature', 'Kitchen sensor Temperature')).toBe('Kitchen sensor Température')
    // Renamed since: not the server's name any more, so not swapped.
    expect(swapName('sensor.kitchen_temperature', 'Oven heat')).toBe('Oven heat')
    expect(swapName('sensor.other', 'Temperature')).toBe('Temperature')
  })

  it('asks nothing when no entity is named by key, and nothing changes in the server’s own language', async () => {
    let asks = 0
    const ask = async (m: Record<string, unknown> & { type: string }) => {
      asks++
      return { resources: translations[(m.language as string | undefined) ?? 'en'] }
    }
    expect((await loadNameSwaps(ask, [{ entity_id: 'light.a', platform: 'x', name: 'A' }], 'fr')).size).toBe(0)
    expect(asks).toBe(0)
    expect((await loadNameSwaps(ask, [{ entity_id: 'sensor.t', platform: 'thermo', translation_key: 'temperature' }], 'en')).size).toBe(0)
  })
})
