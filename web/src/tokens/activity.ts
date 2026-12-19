import { t, type Key } from '@/i18n'

/** One entry from `runewatt/activity/list` (GET /api/runewatt/activity). */
export interface ActivityEntry {
  time: string
  kind: 'service_call' | 'state_changed' | 'event' | 'change' | 'system'
  context_id: string
  /** true: the request itself; false: something that followed from it (a plugin handling the call). */
  direct: boolean
  actor: {
    user_name: string
    token_kind: 'user' | 'mcp' | 'card' | 'share' | 'session' | 'automation' | 'script' | 'satellite' | 'system'
    /** For an automation run, token_id is `automation.<id>` and token_name its name; a script's, `script.<id>`.
     *  For something said to a voice satellite, token_id is its `assist_satellite` entity and token_name its name. */
    via: 'rest' | 'websocket' | 'mcp' | 'automation' | 'voice' | 'system'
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
  /** change: the WebSocket command or REST operation id that made it. */
  command?: string
  /** change: identifying values (ids, names); never settings values. */
  target?: Record<string, string | number | boolean>
  /** change: the names of the other fields it set. */
  fields?: string[]
  /** change: whether it worked, and why not. */
  ok?: boolean
  error?: string
  /** system: `started` or `updated`, with `version` (and `previous`). */
  event?: string
  detail?: Record<string, string>
}

export const VIA_KEY: Record<ActivityEntry['actor']['via'], Key> = {
  rest: 'tk.via_rest',
  websocket: 'tk.via_ws',
  mcp: 'tk.via_mcp',
  automation: 'tk.via_automation',
  voice: 'tk.via_voice',
  system: 'tk.via_system',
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
    case 'change':
      return describeChange(e, nameOf)
    case 'system': {
      const d = {
        previous: e.detail?.previous ?? '?',
        version: e.detail?.version ?? '?',
        plugin: e.detail?.plugin ?? '?',
        running: e.detail?.running ?? '?',
      }
      if (e.event === 'plugin_updated') return t('audit.plugin_updated', d)
      if (e.event === 'update_downloaded') return t('audit.update_downloaded', d)
      if (e.event === 'update_set_aside') return t('audit.update_set_aside', d)
      return e.event === 'updated' ? t('audit.updated', d) : t('audit.started', d)
    }
  }
}

/** Phrases for the changes people make most; anything else says which command ran. */
const CHANGE_KEY: Record<string, Key> = {
  'config/entity_registry/update': 'audit.entity_update',
  'config/entity_registry/remove': 'audit.entity_remove',
  'config/device_registry/update': 'audit.device_update',
  'runewatt/device/prefer_source': 'audit.device_sources',
  'runewatt/device/separate': 'audit.device_separate',
  'config/area_registry/create': 'audit.area_create',
  'config/area_registry/update': 'audit.area_update',
  'runewatt/areas/set_photo': 'audit.area_photo_set',
  'runewatt/areas/clear_photo': 'audit.area_photo_clear',
  'config/area_registry/delete': 'audit.area_delete',
  'config/floor_registry/create': 'audit.floor_create',
  'config/floor_registry/update': 'audit.floor_update',
  'config/floor_registry/delete': 'audit.floor_delete',
  'config/label_registry/create': 'audit.label_create',
  'config/label_registry/update': 'audit.label_update',
  'config/label_registry/delete': 'audit.label_delete',
  'runewatt/plugins/install': 'audit.plugin_install',
  'runewatt/plugins/uninstall': 'audit.plugin_uninstall',
  'runewatt/plugins/set_config': 'audit.plugin_config',
  'runewatt/plugins/set_enabled': 'audit.plugin_enabled',
  'runewatt/plugins/set_grants': 'audit.plugin_grants',
  'runewatt/dashboards/save': 'audit.dashboard_save',
  'runewatt/dashboards/delete': 'audit.dashboard_delete',
  'runewatt/tokens/create': 'audit.token_create',
  'runewatt/tokens/revoke': 'audit.token_revoke',
  'runewatt/automations/save': 'audit.automation_save',
  'runewatt/automations/delete': 'audit.automation_delete',
  'runewatt/scripts/save': 'audit.script_save',
  'runewatt/scenes/save': 'audit.scene_save',
  'runewatt/settings/update': 'audit.settings_update',
  'runewatt/backups/restore': 'audit.backup_restore',
  'runewatt/updates/install': 'audit.update_install',
  'person/create': 'audit.person_create',
  'person/update': 'audit.person_update',
  'person/delete': 'audit.person_delete',
}

/** What a change was about, for people: the entity's name, else the first identifying value. */
function changeTarget(e: ActivityEntry, nameOf: (entityId: string) => string): string {
  const tg = e.target ?? {}
  const entity = tg.entity_id
  if (typeof entity === 'string') return nameOf(entity)
  for (const k of ['dashboard.title', 'dashboard.id', 'title', 'name', 'client_name', 'plugin_id', 'ref', 'dashboard_id', 'area_id', 'floor_id', 'label_id', 'device_id', 'token_id', 'user_id', 'id']) {
    const v = tg[k]
    if (typeof v === 'string' && v) return v
  }
  return ''
}

/** "Changed Porch light (name, icon)", "Installed or updated plugin runewatt.awair", "Ran runewatt/eink/next". */
export function describeChange(e: ActivityEntry, nameOf: (entityId: string) => string = (id) => id): string {
  const target = changeTarget(e, nameOf)
  const key = e.command ? CHANGE_KEY[e.command] : undefined
  let text = key ? t(key, { target }) : t(target ? 'audit.ran_on' : 'audit.ran', { command: e.command ?? '?', target })
  if (e.command === 'runewatt/plugins/set_enabled' && e.target?.enabled === false) text = t('audit.plugin_disabled', { target })
  const fields = (e.fields ?? []).map((f) => f.replace(/^(config|settings|changes|options|prefs|dashboard)\./, '')).map(humanize)
  if (fields.length) text += ` (${fields.slice(0, 6).join(', ')}${fields.length > 6 ? ', …' : ''})`
  return text
}

/** "by Sam, from the app", "by the Porch at sunset automation", "by voice, on Kitchen", "by Claude over MCP". */
export function changedBy(e: ActivityEntry): string {
  return byActor(e.actor)
}

/** The same, for an actor on its own (a logbook entry's `context_actor`). */
export function byActor(a: ActivityEntry['actor']): string {
  if (a.via === 'system') return t('by.runewatt')
  if (a.via === 'voice') return a.token_name ? t('by.voice_on', { name: a.token_name }) : t('by.voice')
  if (a.token_kind === 'script') return a.token_name ? t('by.script_named', { name: a.token_name }) : t('by.script')
  if (a.via === 'automation') return a.token_name ? t('by.automation_named', { name: a.token_name }) : t('by.automation')
  if (a.token_kind === 'share') return t('by.share')
  if (a.via === 'mcp') return t('by.mcp', { name: a.token_name ?? t('by.an_agent') })
  return t(a.via === 'websocket' ? 'by.app' : 'by.rest', { user: a.user_name })
}
