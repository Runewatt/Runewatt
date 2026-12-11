import { expect, it } from 'vitest'
import { groupedNetwork, networkRows } from './networkGroups'
import type { NetworkHost } from './types'

it('shows one server with all its addresses, preferring its physical LAN address', () => {
  const rows = networkRows([
    ...['172.17.0.1', '172.20.0.1', '172.21.0.1'].map(address => ({ address, kind: 'this' as const, services: [], network: { kind: 'container' as const, evidence: 'interface' as const } })),
    { address: '192.168.1.2', kind: 'this', services: [] },
    { address: '192.168.1.3', kind: 'computer', services: [] },
  ])
  expect(rows).toHaveLength(2)
  const server = rows.find(r => r.kind === 'this')!
  expect(server.address).toBe('192.168.1.2')
  expect(server.addresses).toHaveLength(4)
  expect(groupedNetwork(rows).map(g => [g.id, g.hosts.length])).toEqual([['computers', 1], ['server', 1]])
})

it('groups by matched device type and separates evidenced virtual networks, not private ranges', () => {
  const hosts: NetworkHost[] = [
    { address: '172.20.0.4', kind: 'computer', services: [], network: { kind: 'container', evidence: 'interface', interface: 'br-test' } },
    { address: '172.21.0.4', kind: 'computer', services: [] },
    { address: '192.168.1.5', kind: 'unknown', model: 'iPhone15,2', services: [] },
    { address: '192.168.1.7', kind: 'unknown', model: 'PS5', services: [] },
  ]
  const groups = groupedNetwork(networkRows(hosts))
  expect(groups.map(g => g.id)).toEqual(['personal', 'computers', 'entertainment', 'virtual'])
  expect(groups.find(g => g.id === 'computers')!.hosts[0]!.address).toBe('172.21.0.4')
})
