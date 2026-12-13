import { describe, expect, it } from 'vitest'
import { errorText, missingSettings, setupNote } from './errorText'

describe('errorText', () => {
  it('drops the host layers and starts with a capital', () => {
    expect(errorText('init failed: unavailable: request failed: api.open-meteo.com didn’t answer', true)).toBe('api.open-meteo.com didn’t answer')
    expect(errorText('init failed: the bridge wants its Local Token', true)).toBe('The bridge wants its Local Token')
    expect(errorText('init failed: the bridge wants its Local Token')).toBe('the bridge wants its Local Token')
  })
  it('keeps errors that say what they are', () => {
    expect(errorText('serial: /dev/ttyUSB0 not found', true)).toBe('Serial: /dev/ttyUSB0 not found')
    expect(errorText('permission denied: lan:http:10.0.0.5', true)).toBe('Permission denied: lan:http:10.0.0.5')
    expect(errorText('unavailable:')).toBe('unavailable:')
  })
})

describe('setup errors', () => {
  it('names the settings a plugin still needs', () => {
    expect(missingSettings('init failed: not set up yet: "host" is a required property; "api_key" is a required property')).toEqual(['host', 'api_key'])
    expect(missingSettings('serial: /dev/ttyUSB0 not found')).toEqual([])
  })
  it('keeps what the plugin itself said it needs', () => {
    expect(setupNote('init failed: invalid: not set up yet: enter your account email in the plugin\'s settings')).toBe('Enter your account email in the plugin\'s settings.')
    expect(setupNote('not set up yet: "host" is a required property')).toBeNull()
    expect(setupNote('connection refused')).toBeNull()
  })
})
