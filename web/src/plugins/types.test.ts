import { describe, expect, it } from 'vitest'
import { riskOf, trustTier } from './types'

describe('plugin consent helpers', () => {
  it('treats state_changed and call_service subscriptions as high risk (review M5)', () => {
    expect(riskOf({ id: 'events:subscribe', scope: ['state_changed'], justification: '' })).toBe('high')
    expect(riskOf({ id: 'events:subscribe', scope: ['call_service'], justification: '' })).toBe('high')
    expect(riskOf({ id: 'events:subscribe', scope: ['my_plugin_event'], justification: '' })).toBe('medium')
  })

  it("prefers the server's risk assessment", () => {
    expect(riskOf({ id: 'network:http', scope: ['api.example.com'], justification: '', risk: 'high' })).toBe('high')
    expect(riskOf({ id: 'entities:read', scope: ['sensor.x'], justification: '', risk: 'review' })).toBe('medium')
  })

  it('never calls a merely signed package a verified build (review L4/F4)', () => {
    expect(trustTier({ verified: false, signed: true, digest: 'x' })).toBe('signed')
    expect(trustTier({ verified: true, digest: 'x' })).toBe('signed') // v0.1 servers: "verified" meant signed
    expect(trustTier({ verified: true, transparency_log_index: 1, digest: 'x' })).toBe('verified')
    expect(trustTier({ verified: false, digest: 'x' })).toBe('sideloaded')
    expect(trustTier({ tier: 'community', verified: false, digest: 'x' })).toBe('community')
  })
})
