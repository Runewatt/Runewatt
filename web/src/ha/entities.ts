import type { CompressedState, EntitiesMessage, HassContext, HassEntities, HassEntity } from './types'

const iso = (unixSeconds: number): string => new Date(unixSeconds * 1000).toISOString()

function expandContext(c: CompressedState['c']): HassContext {
  if (c === undefined) return { id: '', parent_id: null, user_id: null }
  if (typeof c === 'string') return { id: c, parent_id: null, user_id: null }
  return { id: c.id ?? '', parent_id: c.parent_id ?? null, user_id: c.user_id ?? null }
}

export function expandState(entityId: string, s: CompressedState): HassEntity {
  // HA sends `lc` always and `lu` only when it differs; tolerate either being absent.
  const lc = s.lc ?? s.lu ?? 0
  const lu = s.lu ?? lc
  return {
    entity_id: entityId,
    state: s.s,
    attributes: s.a ?? {},
    context: expandContext(s.c),
    last_changed: iso(lc),
    last_updated: iso(lu),
  }
}

export function compressState(e: HassEntity): CompressedState {
  const lu = Date.parse(e.last_updated) / 1000
  const lc = Date.parse(e.last_changed) / 1000
  // Same shape as Home Assistant: `lc` always, `lu` only when it differs.
  const out: CompressedState = { s: e.state, a: e.attributes, c: e.context.id, lc }
  if (lu !== lc) out.lu = lu
  return out
}

/**
 * Apply a compressed `subscribe_entities` message.
 * Returns a NEW top-level map (and new objects for every touched entity) so that
 * reactive consumers can rely on identity changes; untouched entities keep identity.
 */
export function applyEntitiesMessage(current: HassEntities, msg: EntitiesMessage): HassEntities {
  const next: HassEntities = { ...current }

  if (msg.a) {
    for (const [id, s] of Object.entries(msg.a)) next[id] = expandState(id, s)
  }

  if (msg.r) {
    for (const id of msg.r) delete next[id]
  }

  if (msg.c) {
    for (const [id, diff] of Object.entries(msg.c)) {
      const prev = next[id]
      if (!prev) continue // diff for unknown entity: ignore (server will resend full state)
      const add = diff['+']
      const remove = diff['-']
      const attrsChanged = Boolean(add?.a || remove?.a)
      const attributes = attrsChanged ? { ...prev.attributes } : prev.attributes
      const entity: HassEntity = { ...prev }

      if (add) {
        if (add.s !== undefined) entity.state = add.s
        if (add.c !== undefined) {
          entity.context =
            typeof add.c === 'string'
              ? { ...prev.context, id: add.c }
              : { ...prev.context, ...add.c }
        }
        if (add.lc !== undefined) {
          entity.last_updated = entity.last_changed = iso(add.lc)
        } else if (add.lu !== undefined) {
          entity.last_updated = iso(add.lu)
        }
        if (add.a) Object.assign(attributes, add.a)
      }
      if (remove?.a) for (const key of remove.a) delete attributes[key]
      if (attrsChanged) entity.attributes = attributes
      next[id] = entity
    }
  }

  return next
}

/** Build the compressed diff between two entity states (used by the mock server). */
export function diffEntities(prev: HassEntity, next: HassEntity): EntitiesMessage['c'] {
  const plus: NonNullable<EntitiesMessage['c']>[string]['+'] = {}
  const minus: string[] = []
  if (prev.state !== next.state) plus.s = next.state
  if (prev.context.id !== next.context.id) plus.c = next.context.id
  const lc = Date.parse(next.last_changed) / 1000
  const lu = Date.parse(next.last_updated) / 1000
  if (next.last_changed !== prev.last_changed) plus.lc = lc
  else if (next.last_updated !== prev.last_updated) plus.lu = lu
  const changedAttrs: Record<string, unknown> = {}
  for (const [k, v] of Object.entries(next.attributes)) {
    if (JSON.stringify(prev.attributes[k]) !== JSON.stringify(v)) changedAttrs[k] = v
  }
  for (const k of Object.keys(prev.attributes)) if (!(k in next.attributes)) minus.push(k)
  if (Object.keys(changedAttrs).length) plus.a = changedAttrs
  const d: NonNullable<EntitiesMessage['c']>[string] = { '+': plus }
  if (minus.length) d['-'] = { a: minus }
  return { [next.entity_id]: d }
}
