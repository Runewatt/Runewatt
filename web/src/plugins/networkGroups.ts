import type { NetworkHost } from './types'
import { byAddress } from './network'
import { deviceIdentity } from './deviceIdentity'

export type NetworkRow = NetworkHost & { addresses: string[] }
export type NetworkGroup = 'personal' | 'computers' | 'entertainment' | 'home' | 'printers' | 'infrastructure' | 'unknown' | 'virtual' | 'server'
const order: NetworkGroup[] = ['personal', 'computers', 'entertainment', 'home', 'printers', 'infrastructure', 'unknown', 'virtual', 'server']

/** The scanner retains every local address for probe safety; the UI shows one server. */
export function networkRows(hosts: NetworkHost[]): NetworkRow[] {
  const own = hosts.filter(h => h.kind === 'this').sort((a, b) => Number(!!a.network) - Number(!!b.network) || byAddress(a, b))
  const rows = hosts.filter(h => h.kind !== 'this').map(h => ({ ...h, addresses: [h.address] }))
  if (own.length) {
    const main = own[0]!
    const services = [...new Map(own.flatMap(h => h.services).map(s => [JSON.stringify(s), s])).values()]
    rows.push({ ...main, addresses: [...new Set(own.map(h => h.address))], services, plugins: [...new Set(own.flatMap(h => h.plugins ?? []))] })
  }
  return rows.sort(byAddress)
}

export function networkGroup(host: NetworkHost): NetworkGroup {
  if (host.kind === 'this') return 'server'
  if (host.network) return 'virtual'
  switch (deviceIdentity(host).kind) {
    case 'personal': return 'personal'
    case 'computer': case 'storage': return 'computers'
    case 'game': case 'tv': case 'speaker': case 'media': return 'entertainment'
    case 'light': case 'smart': case 'camera': case 'hub': return 'home'
    case 'printer': return 'printers'
    case 'router': return 'infrastructure'
    default: return 'unknown'
  }
}

export function groupedNetwork(rows: NetworkRow[]) {
  return order.map(id => ({ id, hosts: rows.filter(h => networkGroup(h) === id) })).filter(g => g.hosts.length)
}
