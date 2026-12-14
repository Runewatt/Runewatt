// The demo's logbook: entries from the demo's history, with causes like a real home's (an
// automation turned the lights off, someone unlocked the door from the app).
import type { HassEntity } from '@/ha/types'
import type { ActivityEntry } from '@/tokens/activity'
import { isContinuous, type LogbookEntry } from './model'

type Point = { s: string; lu: number }

const OWNER: ActivityEntry['actor'] = { user_name: 'Owner', token_kind: 'user', via: 'websocket' }
const automation = (id: string, name: string): ActivityEntry['actor'] => ({
  user_name: 'Owner',
  token_kind: 'automation',
  via: 'automation',
  token_id: `automation.${id}`,
  token_name: name,
})

/** Who made a demo change, by entity and state. */
function demoCause(entityId: string, state: string): Partial<LogbookEntry> {
  if (entityId.startsWith('light.') && state === 'off')
    return { context_actor: automation('motion_lights', 'Kitchen motion'), context_event_type: 'automation_triggered', context_domain: 'automation', context_name: 'Kitchen motion' }
  if (entityId.startsWith('lock.') || entityId.startsWith('switch.') || entityId.startsWith('cover.'))
    return { context_actor: OWNER, context_user_id: 'demo-user', context_event_type: 'call_service', context_domain: entityId.split('.')[0] }
  return {}
}

/** `logbook/get_events` over the demo's history: changes of state inside the window, oldest first. */
export function mockLogbook(
  history: Map<string, Point[]>,
  entity: (id: string) => HassEntity | undefined,
  start: number,
  end: number,
  ids?: string[],
): LogbookEntry[] {
  const out: LogbookEntry[] = []
  for (const [id, pts] of history) {
    if (ids && !ids.includes(id)) continue
    const e = entity(id)
    if (isContinuous(e, id)) continue
    let prev: string | undefined
    for (const p of pts) {
      if (p.s !== prev && p.lu >= start && p.lu <= end && prev !== undefined)
        out.push({ when: p.lu, entity_id: id, state: p.s, name: e?.attributes.friendly_name as string | undefined, ...demoCause(id, p.s) })
      prev = p.s
    }
  }
  return out.sort((a, b) => a.when - b.when)
}

/** A live entry for the stream, when a change belongs in it. */
export function mockLiveEntry(prev: HassEntity, next: HassEntity, ids?: string[]): LogbookEntry | null {
  if (prev.state === next.state || isContinuous(next) || (ids && !ids.includes(next.entity_id))) return null
  const by = next.context?.user_id ? { context_actor: OWNER, context_user_id: next.context.user_id, context_id: next.context.id } : {}
  return {
    when: Date.parse(next.last_updated) / 1000,
    entity_id: next.entity_id,
    state: next.state,
    name: next.attributes.friendly_name as string | undefined,
    ...by,
  }
}
