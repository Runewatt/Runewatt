import type { InstalledPlugin } from '@/plugins/types'
import type { EntityRegistryEntry } from '@/ha/registry'
import type { HassEntities } from '@/ha/types'
import type { Dashboard, Card, Section } from './types'
import { slugify, MAX_CARDS, MAX_CARDS_PER_SECTION } from './model'

/** Declarative suggestions may only select existing, visible entities owned by this plugin. */
export function suggestDashboard(plugin: InstalledPlugin, registry: EntityRegistryEntry[], entities: HassEntities): Dashboard | null {
  const proposal = plugin.dashboard_suggestion
  if (!proposal || plugin.kind === 'theme') return null
  const available = registry.filter(e => e.platform === plugin.plugin_id && !e.disabled_by && !e.hidden_by && entities[e.entity_id]).sort((a, b) => a.entity_id.localeCompare(b.entity_id))
  if (!available.length) return null
  const used = new Set<string>()
  const sections: Section[] = []
  function add(title: string, icon: string, matches: EntityRegistryEntry[]) {
    const cards: Card[] = []
    for (const e of matches) {
      if (used.has(e.entity_id) || used.size >= MAX_CARDS || cards.length >= MAX_CARDS_PER_SECTION) continue
      used.add(e.entity_id)
      cards.push({ id: `entity-${used.size}`, type: 'tile', entity: e.entity_id, w: 2 })
    }
    if (cards.length) sections.push({ id: `group-${sections.length + 1}`, title, icon, columns: 6, cards })
  }
  for (const group of proposal.sections) {
    add(group.title, group.icon, available.filter(e => {
      const domain = e.entity_id.split('.')[0]!
      const name = `${e.name ?? ''} ${e.original_name ?? ''} ${e.entity_id}`.toLowerCase()
      return (!group.domains?.length || group.domains.includes(domain)) && (!group.keywords?.length || group.keywords.some(k => name.includes(k.toLowerCase())))
    }))
  }
  add('Other devices', 'grid', available)
  return { format: 1, id: slugify(proposal.title), title: proposal.title, icon: proposal.icon, sections }
}
