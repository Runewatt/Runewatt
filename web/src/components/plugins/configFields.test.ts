import { describe, expect, it } from 'vitest'
import { humanize, isAdvanced, orderedKeys } from './configFields'
import type { JsonSchema } from '@/plugins/types'

describe('config fields', () => {
  it('keeps the declared order', () => {
    const schema: JsonSchema = { properties: { username: {}, password: {}, refresh_token: {}, poll_seconds: { type: 'integer', default: 180 } } }
    expect(orderedKeys(schema)).toEqual(['username', 'password', 'refresh_token', 'poll_seconds'])
  })

  it('ranks keys an older package sorted: required, account, password, token, rest, tuning', () => {
    const schema: JsonSchema = {
      required: ['site'],
      properties: { api_key: {}, password: { format: 'password' }, poll_seconds: { type: 'integer', default: 30 }, site: {}, unit: {}, username: {} },
    }
    expect(orderedKeys(schema)).toEqual(['site', 'username', 'password', 'api_key', 'unit', 'poll_seconds'])
  })

  it('puts optional tuning numbers under Advanced, or what the plugin says', () => {
    expect(isAdvanced('poll_seconds', { type: 'integer', default: 30 }, false)).toBe(true)
    expect(isAdvanced('timeout_ms', { type: 'number', default: 500 }, false)).toBe(true)
    expect(isAdvanced('poll_seconds', { type: 'integer', default: 30 }, true)).toBe(false)
    expect(isAdvanced('poll_seconds', { type: 'integer', default: 30, 'x-advanced': false }, false)).toBe(false)
    expect(isAdvanced('port', { type: 'integer', default: 80 }, false)).toBe(false)
    expect(isAdvanced('port', { type: 'integer', default: 80, 'x-advanced': true }, false)).toBe(true)
  })

  it('names untitled keys in words', () => {
    expect(humanize('poll_seconds')).toBe('Poll every (seconds)')
    expect(humanize('rescan_seconds')).toBe('Rescan every (seconds)')
    expect(humanize('timeout_ms')).toBe('Timeout (milliseconds)')
    expect(humanize('api_key')).toBe('API key')
    expect(humanize('client_id')).toBe('Client ID')
    expect(humanize('mqttTopic')).toBe('MQTT topic')
    expect(humanize('password')).toBe('Password')
  })
})
