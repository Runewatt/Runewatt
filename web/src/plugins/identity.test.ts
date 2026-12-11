import { expect, it } from 'vitest'
import { officialPluginId, officialThemeRef } from './identity'

it('resolves shipped legacy IDs while leaving alternatives and developer fixtures alone', () => {
  expect(officialPluginId('dev.runewatt.examples.hue')).toBe('runewatt.hue')
  expect(officialPluginId('runewatt.hue')).toBe('runewatt.hue')
  expect(officialPluginId('org.alternative.hue')).toBe('org.alternative.hue')
  expect(officialPluginId('dev.runewatt.examples.hello')).toBe('dev.runewatt.examples.hello')
})

it('keeps saved theme references usable after the package rename', () => {
  expect(officialThemeRef('pack:dev.runewatt.examples.theme_linen/daylight')).toBe('pack:runewatt.theme_linen/daylight')
  expect(officialThemeRef('pack:org.alternative.theme/daylight')).toBe('pack:org.alternative.theme/daylight')
  expect(officialThemeRef('user:daylight')).toBe('user:daylight')
})
