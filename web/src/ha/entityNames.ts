// Plugin entity names in the reader's language. A plugin entity registered with a
// `translation_key` and no name of its own is named when it registers, in the server's language
// (docs/localization.md, "Entity names"), and its friendly_name carries that name. The plugin's
// translations come in any language through `frontend/get_translations`, so the part of the
// friendly_name that is the server-language name is swapped for the reader's. A name someone
// gave the entity is left alone.
import { shallowRef } from 'vue'

/** Entity id → [the name in the server's language, the name in the reader's]. */
export const nameSwaps = shallowRef<ReadonlyMap<string, readonly [string, string]>>(new Map())

/** `name` with the reader's name for the entity, where it ends in the server's. */
export function swapName(entityId: string, name: string): string {
  const swap = nameSwaps.value.get(entityId)
  if (!swap) return name
  const [from, to] = swap
  if (name === from) return to
  // A name under its device's ("Kitchen sensor Temperature"): only the entity's own part changes.
  return name.endsWith(' ' + from) ? name.slice(0, name.length - from.length) + to : name
}

/** A registry entry, as far as naming goes. */
export interface Nameable {
  entity_id: string
  platform?: string | null
  translation_key?: string | null
  /** A name someone gave it. */
  name?: string | null
}

type Ask = (msg: Record<string, unknown> & { type: string }) => Promise<unknown>

const resourcesOf = (answer: unknown): Record<string, unknown> => {
  const r = answer && typeof answer === 'object' && 'resources' in answer ? (answer as { resources: unknown }).resources : answer
  return r && typeof r === 'object' ? (r as Record<string, unknown>) : {}
}

/** The swaps for `entries`, `language` being the reader's. Asks only when there's something to
 *  swap; a server without plugin translations gives none. */
export async function loadNameSwaps(ask: Ask, entries: readonly Nameable[], language: string): Promise<Map<string, [string, string]>> {
  const out = new Map<string, [string, string]>()
  const wanted = entries.filter((e) => e.translation_key && e.platform && !e.name)
  if (!wanted.length) return out
  const integration = [...new Set(wanted.map((e) => e.platform as string))]
  const [server = {}, reader = {}] = await Promise.all([
    // No language: the server's, which the names were made in.
    ask({ type: 'frontend/get_translations', category: 'entity', integration }),
    ask({ type: 'frontend/get_translations', category: 'entity', integration, language }),
  ]).then((rs) => rs.map(resourcesOf))
  for (const e of wanted) {
    const key = `component.${e.platform}.entity.${e.entity_id.slice(0, e.entity_id.indexOf('.'))}.${e.translation_key}.name`
    const from = server[key]
    const to = reader[key]
    if (typeof from === 'string' && typeof to === 'string' && from && to && from !== to) out.set(e.entity_id, [from, to])
  }
  return out
}

