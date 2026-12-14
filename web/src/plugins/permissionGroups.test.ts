import { expect, it } from 'vitest'
import { permissionGroups } from './permissionGroups'
import type { CapabilityRequest } from './types'

const request = (id: string, scope: string, extra: Partial<CapabilityRequest> = {}): CapabilityRequest => ({
  id, capability: `${id}:${scope}`, scope: [scope], justification: 'Needed for this device.', optional: true, ...extra,
})

it('explains the port taken from the configured address without exposing its binding syntax', () => {
  const [group] = permissionGroups([request('lan:tcp', '{config.host}:{endpoint.host.443}')])
  expect(group!.rows[0]!.label).toBe('Addresses you enter (host) · Address port (default 443)')
  expect(group!.rows[0]!.scope).toEqual(['{config.host}:{endpoint.host.443}'])
})

it('groups the Elgato choices without collapsing or widening either grant', () => {
  const requests = [request('lan:discover:mdns', '_elg._tcp.local.'), request('lan:http', '{discovered}'), request('lan:http', '{config.hosts}')]
  const groups = permissionGroups(requests)
  expect(groups.map(g => g.rows.length)).toEqual([1, 2])
  expect(groups.flatMap(g => g.rows.map(c => c.key))).toEqual(requests.map(c => c.capability))
  expect(groups[1]!.rows.map(c => c.label)).toEqual(['Discovered devices', 'Addresses you enter (hosts)'])
  expect(groups[1]!.sharedDescription).toBe('Web requests (HTTP)')
})

it('preserves ports, protocols, multiple scopes, required grants and mixed server risk', () => {
  const groups = permissionGroups([
    request('lan:tcp', '{discovered}:{discovered}'),
    request('lan:tcp', '{config.host}:1883', { optional: false, risk: 'high' }),
    request('lan:udp', '[fd00::1]:5683'),
    request('lan:http', '192.168.1.0/24'),
  ])
  expect(groups).toHaveLength(1)
  const group = groups[0]!
  expect(group.rows.map(c => c.label)).toEqual(['Discovered devices · Advertised ports', 'Addresses you enter (host) · Port 1883', '[fd00::1]:5683', '192.168.1.0/24'])
  expect(group.rows[1]).toMatchObject({ risk: 'high', optional: false })
  expect(group.sharedRisk).toBeUndefined()
  expect(group.sharedDescription).toBe('')
  const other = permissionGroups([request('entities:read', 'light.*', { scope: ['light.*', 'sensor.*'] }), request('future:unknown', '*')])
  expect(other[0]!.rows[0]!.scope).toEqual(['light.*', 'sensor.*'])
  expect(other[1]!.sharedRisk).toBe('high')
})

it('puts the scan matches beside the other device searches, as a grant with no scope', () => {
  const hosts: CapabilityRequest = { id: 'lan:discover:hosts', capability: 'lan:discover:hosts', scope: [], justification: 'Finds TVs.', optional: true }
  const groups = permissionGroups([request('lan:discover:ssdp', 'upnp:rootdevice'), hosts])
  expect(groups).toHaveLength(1)
  expect(groups[0]!.id).toBe('lan-discovery')
  expect(groups[0]!.rows.map(c => c.key)).toEqual(['lan:discover:ssdp:upnp:rootdevice', 'lan:discover:hosts'])
  expect(groups[0]!.rows[1]).toMatchObject({ label: "Devices Runewatt's scan found", risk: 'low' })
  expect(groups[0]!.rows[1]!.description).toBe("Sees the devices on your network that Runewatt's own scan matched to this plugin.")
})

it('labels the certificate repin grants by their targets and warns what they allow', () => {
  const groups = permissionGroups([
    request('lan:tcp', '{discovered}:{discovered}'),
    request('lan:tls:repin', '{discovered}'),
    request('lan:tls:repin', '{config.hosts}'),
  ])
  expect(groups.map(g => g.id)).toEqual(['lan-connect', 'lan:tls:repin'])
  const repin = groups[1]!
  expect(repin.title).toBe('Accept replaced device certificates')
  expect(repin.rows.map(c => c.key)).toEqual(['lan:tls:repin:{discovered}', 'lan:tls:repin:{config.hosts}'])
  expect(repin.rows.map(c => c.label)).toEqual(['Discovered devices', 'Addresses you enter (hosts)'])
  expect(repin.sharedRisk).toBe('medium')
  expect(repin.rows[0]!.description).toBe(
    'Accepts a new certificate from devices it discovers when the device replaces its own, instead of refusing to connect. Another machine on your network could then pose as that device.',
  )
})
