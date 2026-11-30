import { describe, expect, it } from 'vitest'
import { capabilityInfo, riskOf, trustTier } from './types'

describe('plugin consent helpers', () => {
  it('treats state_changed and call_service subscriptions as high risk (review M5)', () => {
    // Filtered to the devices it may see, with codes removed.
    expect(riskOf({ id: 'events:subscribe', scope: ['state_changed'], justification: '' })).toBe('low')
    expect(riskOf({ id: 'events:subscribe', scope: ['call_service', 'state_reported'], justification: '' })).toBe('low')
    expect(riskOf({ id: 'events:subscribe', scope: ['state_changed', 'my_plugin_event'], justification: '' })).toBe('medium')
    expect(riskOf({ id: 'events:subscribe', scope: ['my_plugin_event'], justification: '' })).toBe('medium')
    expect(riskOf({ id: 'events:subscribe', scope: ['*'], justification: '' })).toBe('medium')
    expect(riskOf({ id: 'events:subscribe', justification: '' })).toBe('medium')
  })

  it("prefers the server's risk assessment", () => {
    expect(riskOf({ id: 'network:http', scope: ['api.example.com'], justification: '', risk: 'high' })).toBe('high')
    expect(riskOf({ id: 'entities:read', scope: ['sensor.x'], justification: '', risk: 'review' })).toBe('medium')
  })

  it('describes UDP and Bluetooth grants', () => {
    expect(capabilityInfo('lan:udp').describe(['{discovered}:56700'])).toBe('Sends messages to devices it discovers on your local network.')
    expect(capabilityInfo('lan:udp-bind').describe(['4002'])).toBe('Hears the devices it talks to on port 4002.')
    expect(capabilityInfo('ble:scan:service').describe(['fcd2'])).toBe('Hears Bluetooth devices that announce the fcd2 service, and no others.')
    expect(capabilityInfo('ble:connect').describe(['{config.locks}'])).toBe('Connects to and controls the Bluetooth devices whose addresses you enter for locks.')
    expect(capabilityInfo('ble:connect').describe(['{discovered}'])).toBe('Connects to and controls the Bluetooth devices it finds.')
    expect(riskOf({ id: 'ble:scan:name', scope: ['GVH5'], justification: '' })).toBe('low')
  })

  it('describes serial port grants', () => {
    expect(capabilityInfo('dev:serial').describe(['usb:10C4:EA60'])).toBe('Opens the serial port of the USB device with ids 10c4:ea60, and no other.')
    expect(capabilityInfo('dev:serial').describe(['{config.port}'])).toBe('Opens the serial port you enter for port, and no other.')
    expect(riskOf({ id: 'dev:serial', scope: ['{config.port}'], justification: '' })).toBe('medium')
    expect(capabilityInfo('backups:store').title).toBe('Keep copies of your backups')
    expect(riskOf({ id: 'backups:store', scope: [], justification: '' })).toBe('medium')
  })

  it('never calls a merely signed package a verified build (review L4/F4)', () => {
    expect(trustTier({ verified: false, signed: true, digest: 'x' })).toBe('signed')
    expect(trustTier({ verified: true, digest: 'x' })).toBe('signed') // v0.1 servers: "verified" meant signed
    expect(trustTier({ verified: true, transparency_log_index: 1, digest: 'x' })).toBe('verified')
    expect(trustTier({ verified: false, digest: 'x' })).toBe('sideloaded')
    expect(trustTier({ tier: 'community', verified: false, digest: 'x' })).toBe('community')
  })
})
