import { t, type Key } from '@/i18n'

/** One entry from `runewatt/activity/list` (GET /api/runewatt/activity). */
export interface ActivityEntry {
  time: string
  kind: 'service_call' | 'state_changed' | 'event'
  context_id: string
  /** true: the request itself; false: something that followed from it (a plugin handling the call). */
  direct: boolean
  actor: {
    user_name: string
    token_kind: 'user' | 'mcp' | 'card' | 'share' | 'session' | 'automation' | 'script' | 'satellite'
    /** For an automation run, token_id is `automation.<id>` and token_name its name; a script's, `script.<id>`.
     *  For something said to a voice satellite, token_id is its `assist_satellite` entity and token_name its name. */
    via: 'rest' | 'websocket' | 'mcp' | 'automation' | 'voice'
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

export const VIA_KEY: Record<ActivityEntry['actor']['via'], Key> = {
  rest: 'tk.via_rest',
  websocket: 'tk.via_ws',
  mcp: 'tk.via_mcp',
  automation: 'tk.via_automation',
  voice: 'tk.via_voice',
}

const humanize = (s: string) => s.replace(/_/g, ' ')

/** "Called light.turn_on for Living Room Lamp", "Living Room Lamp: off → on", "Fired garage opened". */
export function describeActivity(e: ActivityEntry, nameOf: (entityId: string) => string = (id) => id): string {
  switch (e.kind) {
    case 'service_call': {
      const targets = e.entity_ids ?? []
      const what = `${e.domain}.${e.service ?? ''}`
      if (!targets.length) return t('tk.a_called', { what })
      const names = targets.slice(0, 3).map(nameOf).join(', ')
      return targets.length > 3
        ? t('tk.a_called_more', { what, names, count: targets.length - 3 })
        : t('tk.a_called_for', { what, names })
    }
    case 'state_changed': {
      const name = nameOf(e.entity_id ?? '')
      if (e.to == null) return t('tk.a_removed', { name })
      if (e.from == null) return t('tk.a_appeared', { name, state: humanize(e.to) })
      return `${name}: ${humanize(e.from)} → ${humanize(e.to)}`
    }
    case 'event':
      return t('tk.a_fired', { event: e.event_type ? humanize(e.event_type) : t('tk.a_event') })
  }
}

/** "by Sam, from the app", "by the Porch at sunset automation", "by voice, on Kitchen", "by Claude over MCP". */
export function changedBy(e: ActivityEntry): string {
  const a = e.actor
  if (a.via === 'voice') return a.token_name ? t('by.voice_on', { name: a.token_name }) : t('by.voice')
  if (a.token_kind === 'script') return a.token_name ? t('by.script_named', { name: a.token_name }) : t('by.script')
  if (a.via === 'automation') return a.token_name ? t('by.automation_named', { name: a.token_name }) : t('by.automation')
  if (a.token_kind === 'share') return t('by.share')
  if (a.via === 'mcp') return t('by.mcp', { name: a.token_name ?? t('by.an_agent') })
  return t(a.via === 'websocket' ? 'by.app' : 'by.rest', { user: a.user_name })
}
