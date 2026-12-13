import { deviceIdentity } from './deviceIdentity'
import { consoleStatus, kindLabel, serviceLabels } from './network'
import { networkGroup, type NetworkRow } from './networkGroups'
import { t, type Key } from '@/i18n'

/** Shared by the tab count and device list, including the server's merged addresses. */
export function filterNetworkHosts(rows: NetworkRow[], query: string, pluginName: (id: string) => string = id => id): NetworkRow[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
  if (!words.length) return rows
  return rows.filter(h => {
    const identity = deviceIdentity(h)
    const text = [h.name, h.hostname, ...h.addresses, h.mac, h.maker, h.model,
      h.network?.kind, h.network?.interface, identity.product, kindLabel(identity.kind),
      t(`net.group.${networkGroup(h)}` as Key), consoleStatus(h), h.console?.platform,
      ...serviceLabels(h), ...(h.plugins ?? []).flatMap(id => [id, pluginName(id)])]
      .filter(Boolean).join(' ').toLowerCase()
    return words.every(word => text.includes(word))
  })
}
