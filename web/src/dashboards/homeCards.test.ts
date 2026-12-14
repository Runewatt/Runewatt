import { describe, expect, it } from 'vitest'
import type { HassEntities, HassEntity } from '@/ha/types'
import { comfortOf, comfortRange, firstName, indoorClimate, moodIcon, moodTiles, muteTargets, optionLabel, SCENE_FRESH_MS } from './homeCards'
import type { Card } from './types'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity
const all = (...es: HassEntity[]): HassEntities => Object.fromEntries(es.map((e) => [e.entity_id, e]))

describe('welcome name', () => {
  it('greets by first name only', () => {
    expect(firstName('Sam Rivera')).toBe('Sam')
    expect(firstName('  Nick  ')).toBe('Nick')
    expect(firstName('')).toBe('')
    expect(firstName(null)).toBe('')
    expect(firstName(undefined)).toBe('')
  })
})

describe('comfort words', () => {
  const card: Card = { id: 'c', type: 'climate', entities: [] }
  it('uses a sensible range per unit', () => {
    expect(comfortRange(card, '°F')).toEqual([68, 76])
    expect(comfortRange(card, '°C')).toEqual([20, 24.5])
    expect(comfortRange({ ...card, options: { comfort_low: 65, comfort_high: 70 } }, '°F')).toEqual([65, 70])
    // A backwards range falls back to the default instead of calling everything cool.
    expect(comfortRange({ ...card, options: { comfort_low: 80, comfort_high: 70 } }, '°F')).toEqual([68, 76])
  })
  it('says cool, just right or warm', () => {
    expect(comfortOf(67.8, [68, 76])).toBe('cool')
    expect(comfortOf(68, [68, 76])).toBe('right')
    expect(comfortOf(72, [68, 76])).toBe('right')
    expect(comfortOf(76, [68, 76])).toBe('right')
    expect(comfortOf(76.1, [68, 76])).toBe('warm')
  })
})

describe('indoor climate', () => {
  const sensors = all(
    ent('sensor.den_temperature', '67.8', { unit_of_measurement: '°F', device_class: 'temperature', friendly_name: 'Den' }),
    ent('sensor.den_humidity', '48.8', { unit_of_measurement: '%', device_class: 'humidity' }),
    ent('sensor.loft_temperature', '73.0', { unit_of_measurement: '°F', device_class: 'temperature', friendly_name: 'Loft Temperature' }),
    ent('sensor.loft_humidity', '51.9', { unit_of_measurement: '%' }),
    ent('sensor.shed_temperature', '21', { unit_of_measurement: '°C' }),
    ent('sensor.dead_temperature', 'unavailable', { unit_of_measurement: '°F' }),
  )
  const ids = ['sensor.den_temperature', 'sensor.den_humidity', 'sensor.loft_temperature', 'sensor.loft_humidity', 'sensor.shed_temperature', 'sensor.dead_temperature']

  it('averages the readings in one unit and skips the rest', () => {
    const c = indoorClimate({ id: 'c', type: 'climate', entities: ids }, sensors, '°C')
    expect(c.unit).toBe('°F')
    expect(c.temperature).toBeCloseTo(70.4)
    expect(c.humidity).toBeCloseTo(50.35)
    expect(c.temps.map((r) => r.name)).toEqual(['Den', 'Loft'])
    expect(c.humidities).toHaveLength(2)
  })
  it('can read the first sensor alone', () => {
    const c = indoorClimate({ id: 'c', type: 'climate', entities: ids, options: { combine: 'first' } }, sensors, '°C')
    expect(c.temperature).toBe(67.8)
    expect(c.humidity).toBe(48.8)
  })
  it('has no reading while nothing reports a number', () => {
    const c = indoorClimate({ id: 'c', type: 'climate', entities: ['sensor.dead_temperature', 'sensor.gone'] }, sensors, '°C')
    expect(c.temperature).toBeNull()
    expect(c.humidity).toBeNull()
    expect(c.unit).toBe('°C')
  })
})

describe('mood tiles', () => {
  const mode = ent('select.home_mode', 'home', { options: ['home', 'away', 'night', 'guests', 'vacation'] })

  it('marks the select option in use', () => {
    const tiles = moodTiles({ id: 'm', type: 'mood', entity: 'select.home_mode' }, all(mode))
    expect(tiles.map((t) => t.key)).toEqual(['home', 'away', 'night', 'guests', 'vacation'])
    expect(tiles.filter((t) => t.active).map((t) => t.key)).toEqual(['home'])
    expect(tiles[0]).toMatchObject({ label: 'At home', icon: 'home', service: 'select.select_option', data: { option: 'home' } })
    expect(tiles[2]).toMatchObject({ label: 'Goodnight', icon: 'moon' })
  })
  it('follows the select when it changes', () => {
    const tiles = moodTiles({ id: 'm', type: 'mood', entity: 'select.home_mode' }, all({ ...mode, state: 'night' }))
    expect(tiles.filter((t) => t.active).map((t) => t.key)).toEqual(['night'])
  })
  it('shows only the chosen options, with their own labels and icons', () => {
    const card: Card = {
      id: 'm',
      type: 'mood',
      entity: 'select.home_mode',
      options: { show: ['night', 'home', 'gone'], labels: { night: 'Lights out' }, icons: { home: 'leaf' } },
    }
    const tiles = moodTiles(card, all(mode))
    expect(tiles.map((t) => [t.key, t.label, t.icon, t.active])).toEqual([
      ['night', 'Lights out', 'moon', false],
      ['home', 'At home', 'leaf', true],
    ])
  })
  it('marks the newest recent scene, and running scripts', () => {
    const now = Date.parse('2026-12-14T20:00:00Z')
    const es = all(
      ent('scene.morning', new Date(now - 10 * 3600_000).toISOString(), { friendly_name: 'Morning' }),
      ent('scene.evening', new Date(now - 3600_000).toISOString(), { friendly_name: 'Evening' }),
      ent('scene.dinner', new Date(now - 2 * 3600_000).toISOString(), { friendly_name: 'Dinner' }),
      ent('script.goodnight', 'on', { friendly_name: 'Goodnight' }),
    )
    const card: Card = { id: 'm', type: 'mood', entities: ['scene.morning', 'scene.evening', 'scene.dinner', 'script.goodnight'] }
    const tiles = moodTiles(card, es, now)
    expect(tiles.map((t) => [t.key, t.active])).toEqual([
      ['scene.morning', false],
      ['scene.evening', true],
      ['scene.dinner', false],
      ['script.goodnight', true],
    ])
    expect(tiles[0]).toMatchObject({ icon: 'sunrise', service: 'scene.turn_on' })
    expect(tiles[3]).toMatchObject({ icon: 'moon', service: 'script.turn_on' })
    // Once every scene is old, none is in use.
    expect(moodTiles(card, es, now + SCENE_FRESH_MS).some((t) => t.key.startsWith('scene.') && t.active)).toBe(false)
  })
  it('names options and picks icons by their words', () => {
    expect(optionLabel('movie_night')).toBe('Movie night')
    expect(moodIcon('Movie time')).toBe('monitor')
    expect(moodIcon('Whatever')).toBe('sparkle')
  })
})

describe('mute', () => {
  it('mutes only what plays and can be muted', () => {
    const es = all(
      ent('media_player.a', 'playing', { supported_features: 8 | 4, is_volume_muted: false }),
      ent('media_player.b', 'playing', { supported_features: 4 }),
      ent('media_player.c', 'paused', { supported_features: 8 }),
      ent('light.x', 'playing', { supported_features: 8 }),
    )
    expect(muteTargets(es)).toEqual({ ids: ['media_player.a'], muted: false })
    expect(muteTargets(all({ ...es['media_player.a']!, attributes: { supported_features: 8, is_volume_muted: true } }))).toEqual({
      ids: ['media_player.a'],
      muted: true,
    })
    expect(muteTargets({})).toEqual({ ids: [], muted: false })
  })
})
