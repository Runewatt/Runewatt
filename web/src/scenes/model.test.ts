import { describe, expect, it } from 'vitest'
import { calls, capture, describe as describeTarget, matches, parseTarget, scenePathLabel, writeTarget } from './model'

describe('scene model', () => {
  it('reads and writes targets as Home Assistant does', () => {
    expect(parseTarget('off')).toEqual({ state: 'off', attributes: {} })
    expect(parseTarget(true)).toEqual({ state: 'on', attributes: {} })
    expect(parseTarget({ state: 'on', brightness: 9 })).toEqual({ state: 'on', attributes: { brightness: 9 } })
    expect(() => parseTarget({})).toThrow('give a state')
    expect(writeTarget({ state: 'off', attributes: {} })).toBe('off')
    expect(writeTarget({ state: 'on', attributes: { brightness: 9 } })).toEqual({ state: 'on', brightness: 9 })
  })

  it('makes the calls the server makes', () => {
    expect(calls('light.a', parseTarget({ state: 'on', brightness: 40, color_mode: 'hs', hs_color: [1, 2], rgb_color: [3, 4, 5], friendly_name: 'x' }))).toEqual([
      ['turn_on', { brightness: 40, hs_color: [1, 2] }],
    ])
    expect(calls('light.a', parseTarget({ state: 'on', color_temp: 250 }))).toEqual([['turn_on', { color_temp_kelvin: 4000 }]])
    expect(calls('cover.a', parseTarget({ state: 'open', current_position: 20 }))).toEqual([['set_cover_position', { position: 20 }]])
    expect(calls('cover.a', parseTarget('closed'))).toEqual([['close_cover', {}]])
    expect(calls('climate.a', parseTarget({ state: 'heat', temperature: 21 }))).toEqual([['set_hvac_mode', { hvac_mode: 'heat' }], ['set_temperature', { temperature: 21 }]])
    expect(calls('climate.a', parseTarget({ state: 'heat', swing_horizontal_mode: 'wide' }))).toEqual([['set_hvac_mode', { hvac_mode: 'heat' }], ['set_swing_horizontal_mode', { swing_horizontal_mode: 'wide' }]])
    expect(calls('climate.a', parseTarget({ state: 'heat_cool', target_temp_low: 18 }))).toEqual([['set_hvac_mode', { hvac_mode: 'heat_cool' }], ['set_temperature', { target_temp_low: 18 }]])
    expect(calls('media_player.a', parseTarget({ state: 'paused', volume_level: 0.2 })).map(([s]) => s)).toEqual(['turn_on', 'volume_set', 'media_pause'])
    expect(calls('alarm_control_panel.a', parseTarget('armed_away'))).toEqual([['alarm_arm_away', {}]])
    expect(calls('input_number.a', parseTarget('3.5'))).toEqual([['set_value', { value: 3.5 }]])
    expect(() => calls('light.a', parseTarget('dim'))).toThrow('on or off')
    expect(() => calls('sensor.a', parseTarget('1'))).toThrow("can't set sensor")
  })

  it('knows when an entity already is as the scene wants', () => {
    const lit = { brightness: 40, color_mode: 'hs', hs_color: [10, 20] }
    expect(matches('light.a', 'on', lit, parseTarget({ state: 'on', brightness: 40.00001 }))).toBe(true)
    expect(matches('light.a', 'on', lit, parseTarget({ state: 'on', brightness: 41 }))).toBe(false)
    expect(matches('light.a', 'off', {}, parseTarget({ state: 'off', brightness: 41 }))).toBe(true)
    expect(matches('media_player.a', 'playing', {}, parseTarget('on'))).toBe(true)
    expect(matches('media_player.a', 'off', {}, parseTarget('on'))).toBe(false)
    expect(matches('cover.a', 'open', { position: 20 }, parseTarget({ state: 'open', current_position: 20 }))).toBe(true)
  })

  it('captures only what can be set back, and says it in words', () => {
    expect(capture('light.a', 'on', { brightness: 51, color_mode: 'color_temp', color_temp_kelvin: 2700, friendly_name: 'A', min_mireds: 1 })).toEqual({
      state: 'on',
      brightness: 51,
      color_mode: 'color_temp',
      color_temp_kelvin: 2700,
    })
    expect(capture('light.a', 'off', { brightness: null, friendly_name: 'A' })).toEqual({ state: 'off' })
    expect(describeTarget('light.a', { state: 'on', brightness: 51, color_mode: 'color_temp', color_temp_kelvin: 2700 })).toBe('On, brightness 20%, 2700 K')
    expect(describeTarget('cover.a', { state: 'open', current_position: 30 })).toBe('Open, 30% open')
    expect(describeTarget('lock.a', 'locked')).toBe('Locked')
    expect(scenePathLabel('/entities/light.a', () => 'Lamp')).toBe('Lamp')
  })
})
