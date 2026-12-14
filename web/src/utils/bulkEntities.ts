// Changing several entities at once from the entities page: hide or show, disable or enable, put
// in an area, or remove. Each is the same registry command the entity's own settings send, one
// per entity, sent a few at a time over the open connection (the server saves the registry once
// for a burst of changes). Entities a change doesn't apply to are left out, not failed.
import type { EntityRegistryEntry } from '@/ha/registry'

export type BulkAction =
  | { kind: 'hide' }
  | { kind: 'show' }
  | { kind: 'disable' }
  | { kind: 'enable' }
  | { kind: 'area'; area_id: string | null }
  | { kind: 'remove' }

export type BulkMsg = Record<string, unknown> & { type: string; entity_id: string }

/** At most this many selected entities are changed at once. */
export const MAX_BULK = 2000
/** Commands in flight at once. */
const IN_FLIGHT = 8

/**
 * The commands for `action` on `ids`. `removable` says which entities can be removed (nothing
 * provides them any more: the same rule as the entity's own Remove button).
 */
export function bulkCommands(action: BulkAction, ids: Iterable<string>, registry: Map<string, EntityRegistryEntry>, removable: (id: string) => boolean): BulkMsg[] {
  const out: BulkMsg[] = []
  const update = (entity_id: string, patch: Record<string, unknown>) => out.push({ type: 'config/entity_registry/update', entity_id, ...patch })
  for (const id of ids) {
    const e = registry.get(id)
    if (!e) continue
    switch (action.kind) {
      case 'hide':
        if (!e.hidden_by && !e.disabled_by) update(id, { hidden_by: 'user' })
        break
      case 'show':
        // Hidden because another plugin's entities were picked for the device: that's changed
        // under the device's "Comes from", not here.
        if (e.hidden_by === 'user') update(id, { hidden_by: null })
        break
      case 'disable':
        if (!e.disabled_by) update(id, { disabled_by: 'user' })
        break
      case 'enable':
        if (e.disabled_by) update(id, { disabled_by: null })
        break
      case 'area':
        if ((e.area_id ?? null) !== action.area_id) update(id, { area_id: action.area_id })
        break
      case 'remove':
        if (removable(id)) out.push({ type: 'config/entity_registry/remove', entity_id: id })
        break
    }
  }
  return out.slice(0, MAX_BULK)
}

export interface BulkResult {
  done: string[]
  failed: { entity_id: string; message: string }[]
}

/** Sends `msgs`, a few at a time; one failing doesn't stop the rest. */
export async function runBulk(msgs: BulkMsg[], send: (msg: BulkMsg) => Promise<unknown>): Promise<BulkResult> {
  const result: BulkResult = { done: [], failed: [] }
  let next = 0
  async function worker() {
    while (next < msgs.length) {
      const msg = msgs[next++]!
      try {
        await send(msg)
        result.done.push(msg.entity_id)
      } catch (e) {
        result.failed.push({ entity_id: msg.entity_id, message: e instanceof Error ? e.message : String(e) })
      }
    }
  }
  await Promise.all(Array.from({ length: Math.min(IN_FLIGHT, msgs.length) }, worker))
  return result
}

/** The ids from `anchor` to `to` in `order`, both included (a shift-click range). */
export function range(order: string[], anchor: string | null, to: string): string[] {
  const b = order.indexOf(to)
  const a = anchor === null ? -1 : order.indexOf(anchor)
  if (b < 0) return []
  if (a < 0) return [to]
  return order.slice(Math.min(a, b), Math.max(a, b) + 1)
}
