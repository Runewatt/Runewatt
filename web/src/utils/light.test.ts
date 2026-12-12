import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { colorData, colorMode, lightHex } from './light'
import { lightColor } from './entity'

const entity = (mode: string, extra: Record<string, unknown> = {}) => ({ attributes: { supported_color_modes: [mode], color_mode: mode, ...extra } }) as unknown as HassEntity
describe('light colors', () => {
  it('converts color picks to advertised channels while preserving separate white levels', () => {
    expect(colorData(entity('rgb'), '#ff8000')).toEqual({ rgb_color: [255, 128, 0] })
    expect(colorData(entity('rgbw', { rgbw_color: [1, 2, 3, 70] }), '#ff8000')).toEqual({ rgbw_color: [255, 128, 0, 70] })
    expect(colorData(entity('rgbww', { rgbww_color: [1, 2, 3, 70, 30] }), '#ff8000')).toEqual({ rgbww_color: [255, 128, 0, 70, 30] })
    expect(colorData(entity('hs'), '#00ff00')).toEqual({ hs_color: [120, 100] })
    expect(colorData(entity('xy'), '#ff0000')).toEqual({ xy_color: [0.6401, 0.33] })
    expect(colorData(entity('xy'), '#ffffff')).toEqual({ xy_color: [0.3127, 0.329] })
    expect(colorData(entity('hs'), '#000000')).toEqual({ brightness: 0 })
  })
  it('follows current modes, rejects unsupported inputs and previews reports', () => {
    expect(colorMode(entity('color_temp', { supported_color_modes: ['color_temp', 'xy'] }))).toBe('xy')
    expect(colorMode(entity('hs', { supported_color_modes: ['rgb', 'hs'] }))).toBe('hs')
    expect(colorData(entity('onoff'), '#abcdef')).toBeUndefined()
    expect(colorData(entity('rgb'), 'bad')).toBeUndefined()
    expect(lightHex(entity('hs', { hs_color: [120, 100] }))).toBe('#00ff00')
    expect(lightHex(entity('xy', { xy_color: [0.6401, 0.33] }))).toBe('#ff0000')
    expect(lightHex(entity('rgb', { rgb_color: [NaN, 20, 30] }))).toBe('#ffffff')
    expect(lightHex(entity('xy', { xy_color: [0, 0] }))).toBe('#ffffff')
  })
  it('colors the card from the active mode and ignores stale color when white or off', () => {
    const e = { ...entity('hs', { hs_color: [120, 100], rgb_color: [255, 0, 0] }), entity_id: 'light.lamp', state: 'on' }
    expect(lightColor(e)).toBe('#00ff00')
    expect(lightColor({ ...e, attributes: { ...e.attributes, color_mode: 'color_temp' } })).toBe('var(--glow)')
    expect(lightColor({ ...e, state: 'off' })).toBeNull()
    expect(lightColor({ ...e, attributes: { rgb_color: [255, 0, 0] } })).toBe('rgb(255 0 0)')
  })
})
