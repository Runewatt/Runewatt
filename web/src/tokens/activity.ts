/** One entry from `runewatt/activity/list` (GET /api/runewatt/activity). */
export interface ActivityEntry {
  time: string
  kind: 'service_call' | 'state_changed' | 'event'
  context_id: string
  /** true: the request itself; false: something that followed from it (a plugin handling the call). */
  direct: boolean
  actor: {
    user_name: string
    token_kind: 'user' | 'mcp' | 'card' | 'share' | 'automation'
    /** For an automation run, token_id is `automation.<id>` and token_name its name. */
    via: 'rest' | 'websocket' | 'mcp' | 'automation'
    user_id?: string
    token_id?: string
    token_name?: string
  }
  domain?: string
  service?: string
  entity_ids?: string[]
  entity_id?: string
  from?: string | null
  to?: string | null
  event_type?: string
}

export const VIA_LABEL: Record<ActivityEntry['actor']['via'], string> = {
  rest: 'REST API',
  websocket: 'app or WebSocket',
  mcp: 'MCP',
  automation: 'automation',
}

const humanize = (s: string) => s.replace(/_/g, ' ')

/** "Called light.turn_on for Living Room Lamp", "Living Room Lamp: off → on", "Fired garage opened". */
export function describeActivity(e: ActivityEntry, nameOf: (entityId: string) => string = (id) => id): string {
  switch (e.kind) {
    case 'service_call': {
      const targets = e.entity_ids ?? []
      const what = `${e.domain}.${e.service ?? ''}`
      if (!targets.length) return `Called ${what}`
      const names = targets.slice(0, 3).map(nameOf).join(', ')
      const more = targets.length > 3 ? ` and ${targets.length - 3} more` : ''
      return `Called ${what} for ${names}${more}`
    }
    case 'state_changed': {
      const name = nameOf(e.entity_id ?? '')
      if (e.to == null) return `${name} was removed`
      if (e.from == null) return `${name} appeared as ${humanize(e.to)}`
      return `${name}: ${humanize(e.from)} → ${humanize(e.to)}`
    }
    case 'event':
      return `Fired ${humanize(e.event_type ?? 'an event')}`
  }
}
