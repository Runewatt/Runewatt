import { t, type Key } from '@/i18n'
import { capabilityInfo, grantKey, riskOf, type CapabilityRequest } from './types'

const connections = new Set(['lan:http', 'lan:tcp', 'lan:udp'])
/** Not connections, but scoped to the same targets: labeled like them. */
const targeted = new Set(['lan:tls:repin'])
const discovery = new Set(['lan:discover:mdns', 'lan:discover:ssdp', 'lan:discover:hosts', 'net:mdns', 'lan:udp-broadcast', 'lan:udp-multicast'])
const transport: Record<string, Key> = {
  'lan:http': 'perm.http', 'lan:tcp': 'perm.tcp', 'lan:udp': 'perm.udp',
  'lan:discover:mdns': 'perm.mdns', 'net:mdns': 'perm.legacy_mdns',
  'lan:discover:ssdp': 'perm.ssdp', 'lan:udp-broadcast': 'perm.broadcast', 'lan:udp-multicast': 'perm.multicast',
  'lan:discover:hosts': 'perm.scan_hosts',
}

function targetLabel(scope: string): string {
  const target = /^(\{discovered\}|\{config\.(\w+(?:\.\w+)?)\})(?::(.*))?$/.exec(scope)
  if (!target) return scope // Preserve literal hosts, CIDRs and IPv6 intact.
  const label = target[2] ? t('perm.configured', { key: target[2] }) : t('perm.discovered')
  const port = target[3]
  const endpoint = port && /^\{endpoint\.(\w+)\.(\d+)\}$/.exec(port)
  if (endpoint) return `${label} · ${t('perm.endpoint_port', { port: endpoint[2]! })}`
  return !port ? label : `${label} · ${port === '{discovered}' ? t('perm.discovered_ports') : t('perm.port', { port })}`
}

/** Presentation only. Every original capability remains its own grant, scope and checkbox. */
export function permissionGroups(requests: CapabilityRequest[]) {
  function row(c: CapabilityRequest) {
    const info = capabilityInfo(c.id)
    const connection = connections.has(c.id)
    return {
      ...c, key: grantKey(c), risk: riskOf(c), info,
      label: (connection || targeted.has(c.id)) && c.scope?.length ? c.scope.map(targetLabel).join(', ')
        : transport[c.id] ? t(transport[c.id]!) : c.scope?.length ? c.scope.join(', ') : info.title,
      description: connection ? t(transport[c.id]!) : info.describe(c.scope),
    }
  }
  const groups = new Map<string, { id: string; title: string; rows: ReturnType<typeof row>[]; discovered: boolean }>()
  for (const c of requests) {
    const id = connections.has(c.id) ? 'lan-connect' : discovery.has(c.id) ? 'lan-discovery'
      : c.id.startsWith('ble:scan:') ? 'ble-scan' : c.id
    let group = groups.get(id)
    if (!group) {
      group = { id, title: id === 'lan-connect' ? t('cap.t_lan_talk') : capabilityInfo(c.id).title, rows: [], discovered: false }
      groups.set(id, group)
    }
    group.rows.push(row(c))
    group.discovered ||= connections.has(c.id) && !!c.scope?.some(s => s.startsWith('{discovered}'))
  }
  return [...groups.values()].map(group => ({
    ...group,
    sharedDescription: group.id === 'lan-connect' && group.rows.every(c => c.description === group.rows[0]!.description) ? group.rows[0]!.description : '',
    sharedRisk: group.rows.every(c => c.risk === group.rows[0]!.risk) ? group.rows[0]!.risk : undefined,
  }))
}
