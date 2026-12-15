import type { DashboardSuggestion, InstalledPlugin, SuggestionMatch } from '@/plugins/types'
import type { EntityRegistryEntry } from '@/ha/registry'
import type { HassEntities } from '@/ha/types'
import type { Dashboard, Card, Section } from './types'
import { defaultSize, slugify, MAX_BADGES, MAX_CARDS, MAX_CARDS_PER_SECTION, MAX_CARD_ENTITIES, MAX_SECTIONS } from './model'

/** The home's rooms, in order, and the room an entity is in (by name). */
export interface SuggestionAreas {
  names: string[]
  of: (entityId: string) => string | undefined
}

/** Declarative suggestions may only select existing, visible entities owned by this plugin. */
export function suggestDashboard(plugin: InstalledPlugin, registry: EntityRegistryEntry[], entities: HassEntities, areas?: SuggestionAreas): Dashboard | null {
  const proposal = plugin.dashboard_suggestion
  if (!proposal || plugin.kind === 'theme') return null
  const available = registry.filter(e => e.platform === plugin.plugin_id && !e.disabled_by && !e.hidden_by && entities[e.entity_id]).sort((a, b) => a.entity_id.localeCompare(b.entity_id))
  if (!available.length) return null
  const deviceClass = (e: EntityRegistryEntry) => String(entities[e.entity_id]?.attributes.device_class ?? e.original_device_class ?? '')
  const matches = (m: SuggestionMatch) => (e: EntityRegistryEntry) => {
    const domain = e.entity_id.split('.')[0]!
    const name = `${e.name ?? ''} ${e.original_name ?? ''} ${e.entity_id}`.toLowerCase()
    const named = !!m.keywords?.length && m.keywords.some(k => name.includes(k.toLowerCase()))
    if (m.domains?.length && !m.domains.includes(domain)) return false
    // With device classes, a keyword or a device class picks; else keywords (if any) must match.
    if (m.device_classes?.length) return named || m.device_classes.includes(deviceClass(e))
    return !m.keywords?.length || named
  }
  const used = new Set<string>()
  let cardCount = 0
  const cardId = (prefix: string) => `${prefix}-${cardCount + 1}`
  const sections: Section[] = []
  const badges = proposal.badges ? available.filter(matches(proposal.badges)).slice(0, MAX_BADGES).map(e => e.entity_id) : []
  for (const id of badges) used.add(id)

  /** The entity to feature first: one on a device that has an entity of `cls`, else the first. */
  function featureFirst(list: EntityRegistryEntry[], cls?: string): EntityRegistryEntry[] {
    if (!cls) return list
    const devices = new Set(available.filter(e => e.device_id && deviceClass(e) === cls).map(e => e.device_id))
    const i = list.findIndex(e => e.device_id && devices.has(e.device_id))
    return i > 0 ? [list[i]!, ...list.slice(0, i), ...list.slice(i + 1)] : list
  }

  function add(group: DashboardSuggestion['sections'][number] | { title: string; icon: string }, list: EntityRegistryEntry[]) {
    const rule = 'card' in group && group.card ? group.card : { type: 'tile' as const, w: 2 }
    const free = list.filter(e => !used.has(e.entity_id))
    const cards: Card[] = []
    const room = () => cardCount < MAX_CARDS && cards.length < MAX_CARDS_PER_SECTION
    const sized = (c: Card, w?: number, h?: number): Card => {
      const d = defaultSize(c.type, c.entity)
      return { ...c, w: w ?? d.w, h: h ?? d.h }
    }
    if (rule.type === 'tile' || rule.type === 'image') {
      for (const [i, e] of featureFirst(free, rule.feature?.prefer_device_class).entries()) {
        if (!room()) break
        const feature = i === 0 ? rule.feature : undefined
        const options = { ...rule.options, ...feature?.options }
        used.add(e.entity_id)
        cards.push(sized({ id: cardId('entity'), type: rule.type, entity: e.entity_id, ...(rule.title ? { title: rule.title } : {}), ...(Object.keys(options).length ? { options } : {}) }, feature?.w ?? rule.w, feature?.h ?? rule.h))
        cardCount++
      }
    } else {
      for (let i = 0; i < free.length && room(); i += MAX_CARD_ENTITIES) {
        const chunk = free.slice(i, i + MAX_CARD_ENTITIES).map(e => e.entity_id)
        for (const id of chunk) used.add(id)
        cards.push(sized({ id: cardId('group'), type: rule.type, entities: chunk, ...(rule.title ? { title: rule.title } : {}), ...(rule.options ? { options: { ...rule.options } } : {}) }, rule.w ?? 6, rule.h))
        cardCount++
      }
    }
    if (!cards.length) return
    const section: Section = { id: `group-${sections.length + 1}`, title: group.title, icon: group.icon, columns: ('columns' in group && group.columns) || 6, cards }
    if ('span' in group && group.span) section.span = group.span
    sections.push(section)
  }
  for (const group of proposal.sections) {
    const list = available.filter(matches(group)).filter(e => !used.has(e.entity_id))
    // By room: a section per room in the home's order, while there's room for the sections
    // that follow; the rest under the recipe's title.
    if (group.by_area && areas) {
      const rooms = areas.names.filter(name => list.some(e => areas.of(e.entity_id) === name))
      if (sections.length + rooms.length + (proposal.sections.length - proposal.sections.indexOf(group)) + 1 <= MAX_SECTIONS) {
        for (const name of rooms) add({ ...group, title: name }, list.filter(e => areas.of(e.entity_id) === name))
      }
    }
    add(group, list)
  }
  add({ title: 'Other devices', icon: 'grid' }, available)
  if (!sections.length && !badges.length) return null
  const dashboard: Dashboard = { format: 1, id: slugify(proposal.title), title: proposal.title, icon: proposal.icon, sections }
  if (proposal.columns) dashboard.columns = proposal.columns
  if (badges.length) dashboard.badges = badges
  return dashboard
}

/** How many devices' entities a proposal shows (a logbook or list card holds many). */
export function suggestedEntityCount(d: Dashboard): number {
  return suggestedEntities(d).size
}

/** Every entity the proposal shows, once. */
function suggestedEntities(d: Dashboard): Set<string> {
  const ids = new Set<string>(d.badges ?? [])
  for (const s of d.sections) for (const c of s.cards) for (const id of [c.entity, ...(c.entities ?? [])]) if (id) ids.add(id)
  return ids
}

/** How many devices the proposal shows: a camera's motion, person and package sensors are one
 *  camera. An entity with no device counts as one. */
export function suggestedDeviceCount(d: Dashboard, deviceOf: Record<string, string>): number {
  const seen = new Set<string>()
  for (const id of suggestedEntities(d)) seen.add(deviceOf[id] ? `d:${deviceOf[id]}` : `e:${id}`)
  return seen.size
}
