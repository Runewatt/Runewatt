// Proposed Runewatt plugin management API (served over the same WebSocket as HA's API,
// under the `runewatt/` command namespace so real HA clients ignore it).
//
//   runewatt/plugins/list                      -> InstalledPlugin[]  (with `update` when Runewatt's own
//     catalogs have a newer release: PluginUpdate; Review update = inspect + plan its `ref`, then
//     install it with accept_changes when the plan's diff needs consent)
//   runewatt/plugins/search  {query?}          -> RegistryPlugin[]
//   runewatt/plugins/inspect {ref}             -> RegistryPlugin          (full manifest + requested capabilities)
//   runewatt/plugins/install {ref, grants[]}   -> InstalledPlugin
//   runewatt/plugins/uninstall {plugin_id}     -> null
//   runewatt/plugins/set_enabled {plugin_id, enabled} -> InstalledPlugin
//   runewatt/plugins/set_grants {plugin_id, grants[]} -> InstalledPlugin
//   runewatt/plugins/set_config {plugin_id, config}   -> InstalledPlugin  (validated against config_schema)
//   runewatt/plugins/plan {ref}                -> InstallPlan  (fresh request or upgrade diff)
//   runewatt/plugins/install {ref, grants[], accept_changes?, expected_sha256?} -> InstalledPlugin
//     (expected_sha256: the digest the consent sheet showed; refused with
//      `package_changed` if the catalog now serves different bytes)
//        (an upgrade that widens what was approved fails with code `needs_consent` unless accept_changes)
//   runewatt/plugins/from_github {source}       -> RegistryPlugin  (admin; owner/repo or a release
//     link; its `ref` is `github:owner/repo@version` for plan and install)
//   runewatt/plugins/github_account               -> GithubAccount  (admin; never the token)
//   runewatt/plugins/github_set_token {token}     -> GithubAccount  (checked with GitHub first)
//   runewatt/plugins/github_sign_out              -> GithubAccount
//   runewatt/plugins/github_updates               -> Record<id, GithubUpdate>  (admin; plugins whose
//     repository has a newer release, asked of GitHub at most hourly)
//   runewatt/plugins/catalog_status / refresh_catalog -> CatalogStatus
//   runewatt/plugins/worker                    -> PluginProcess  (the separate plugin process)
//   runewatt/plugins/subscribe                 -> events: PluginStatsEvent  (every ~2s)
//   runewatt/plugins/attention                 -> events: {plugins: {setup, broken, updates?: [{id, version}]}}
//     now and on change (`updates`: releases held for the owner's OK)

import { locale, t, type Key } from '@/i18n'
import type * as Sent from '@/generated/plugin-replies'

// What the server sends is written from its own types (`crates/runewatt-server/src/web_types.rs`).
export type {
  ConfigChoice,
  DashboardSuggestion,
  Discovered,
  FoundDevice,
  FoundPlugin,
  GithubAccount,
  GithubUpdate,
  HostKind,
  HostService,
  Inspection,
  NetworkHost,
  NetworkView,
  OpenPort,
  PluginProcess,
  PluginSetup,
  PluginSource,
  PluginStats,
  PluginStatus,
  SetupLink,
  SetupStatus,
  SuggestionMatch,
  ThemePackSummary,
  TrustTier,
  WorkerStatus,
  WorkerTier,
} from '@/generated/plugin-replies'

/**
 * What the server sends, with what older servers (and the demo) leave out marked optional, and
 * the parts in `Parts` in place of the server's own. A field the server renames or drops stops
 * this from compiling.
 */
type Older<T, Missing extends keyof T, Parts extends { [K in keyof Parts]: K extends keyof T ? unknown : never } = object> = Omit<T, Missing | keyof Parts> & Partial<Pick<T, Missing>> & Parts

/** `capability` is absent in the demo, where `id` doubles as the grant key. */
export type CapabilityRequest = Older<Sent.CapabilityRequest, 'capability' | 'scope' | 'optional' | 'risk'>

export type Consent = Older<Sent.Consent, 'config_fields' | 'ui_pages'>

export type ConsentDiff = Older<Sent.ConsentDiff, 'grant_defaults_changed', { new_capabilities: Older<Sent.NewCapability, 'id' | 'scope'>[] }>

export type InstallPlan = Older<Sent.InstallPlan, never, { diff: ConsentDiff | null; consent: Consent }>

export type CatalogStatus = Older<Sent.CatalogStatus, 'generated_at' | 'expires_at' | 'last_attempt' | 'community'>

export type Provenance = Older<Sent.Provenance, 'tier' | 'label' | 'signed'> & {
  /** @deprecated v0.1 name of transparency_log_index */
  log_index?: number
}

export function trustTier(p: Provenance): Sent.TrustTier {
  if (p.tier) return p.tier
  if (p.verified && (p.transparency_log_index ?? p.log_index) != null) return 'verified'
  if (p.verified || p.signed) return 'signed'
  return 'sideloaded'
}

export type RegistryPlugin = Older<Sent.RegistryPlugin, 'kind' | 'tags', { capabilities: CapabilityRequest[]; provenance: Provenance; consent?: Consent }>

export type PluginResources = Older<Sent.PluginResources, 'state_bytes' | 'state_bytes_limit' | 'writes_refused' | 'call_timeouts'>

export type PluginUpdate = Older<Sent.PluginUpdate, never, { changes?: ConsentDiff }>

/** What an installed plugin has besides what its package says. */
type Installation = Omit<Sent.InstalledPlugin, keyof Sent.RegistryPlugin>
export type InstalledPlugin = RegistryPlugin & Older<Installation, 'needs_setup' | 'warnings', { resources: PluginResources; update?: PluginUpdate }>

/** Which secret settings are set (`config_secrets` on an installed plugin). */
export type ConfigSecrets = NonNullable<InstalledPlugin['config_secrets']>

export type PluginStatsEvent = Older<Sent.PluginStatsEvent, 'needs_setup', { resources: PluginResources }>

/** The subset of JSON Schema the config form renders. */
export interface JsonSchema {
  readOnly?: boolean
  type?: string
  title?: string
  description?: string
  default?: unknown
  enum?: unknown[]
  /** Display labels for `enum` values, from the plugin's translations (docs/localization.md). */
  'x-enum-labels'?: Record<string, string>
  /** Show this setting under the form's collapsed "Advanced" group (true) or never (false). */
  'x-advanced'?: boolean
  /** Kept only so an older version's saved settings still load: shown only while it holds a value. */
  deprecated?: boolean
  minimum?: number
  maximum?: number
  /** The most entries a list may have. */
  maxItems?: number
  format?: string
  /** What a text value must match (checked by the server; the form uses it to pick found addresses). */
  pattern?: string
  properties?: Record<string, JsonSchema>
  /** What an array holds: one value per line, or `type: 'object'` entries with their own fields. */
  items?: JsonSchema
  required?: string[]
  additionalProperties?: boolean
}

/** How risky a capability is, as the app shows it (the server says `review` for `medium`). */
export type Risk = 'low' | 'medium' | 'high'

export interface CapabilityInfo {
  title: string
  describe: (scope?: string[]) => string
  risk: Risk
}

/** A capability as the table keeps it: its title is a message key, so it follows the language. */
interface CapabilityDef {
  title: Key
  describe: (scope?: string[]) => string
  risk: Risk
}

/** Events the host filters to what a plugin may read, with secrets removed. */
const FILTERED_EVENTS = ['state_changed', 'state_reported', 'call_service']

const list = (s: string[]) => s.join(', ')
/** "a, b and c" in the current language. */
const and = (items: string[]) => new Intl.ListFormat(locale.value, { type: 'conjunction' }).format(items)
/** One sentence for scoped and one for unscoped. */
const scoped = (some: Key, all: Key) => (s?: string[]) => (s?.length ? t(some, { list: list(s) }) : t(all))

const CAPABILITY_INFO: Record<string, CapabilityDef> = {
  'entities:write': { title: 'cap.t_entities_write', describe: () => t('cap.entities_write'), risk: 'low' },
  'entities:read': { title: 'cap.t_entities_read', describe: scoped('cap.entities_read_some', 'cap.entities_read_all'), risk: 'medium' },
  'events:subscribe': {
    title: 'cap.t_events_sub',
    describe: (s) => {
      if (!s?.length || s.includes('*')) return t('cap.events_all')
      const notes: string[] = []
      if (s.includes('state_changed') || s.includes('state_reported')) notes.push(t('cap.events_changes'))
      if (s.includes('call_service')) notes.push(t('cap.events_actions'))
      const other = s.filter((e) => !FILTERED_EVENTS.includes(e))
      if (other.length) notes.push(t('cap.events_other', { list: list(other) }))
      return t('cap.events_hears', { what: and(notes) })
    },
    risk: 'medium',
  },
  'events:fire': { title: 'cap.t_events_fire', describe: () => t('cap.events_fire'), risk: 'low' },
  'services:register': { title: 'cap.t_services_reg', describe: () => t('cap.services_reg'), risk: 'low' },
  'services:call': { title: 'cap.t_services_call', describe: scoped('cap.services_some', 'cap.services_all'), risk: 'high' },
  'network:http': { title: 'cap.t_http', describe: scoped('cap.http_some', 'cap.http_all'), risk: 'medium' },
  'net:lan': { title: 'cap.t_lan_talk', describe: scoped('cap.lan_some', 'cap.lan_all'), risk: 'high' },
  'net:mdns': { title: 'cap.t_discover', describe: scoped('cap.mdns_some', 'cap.mdns_all'), risk: 'medium' },
  'lan:http': { title: 'cap.t_lan_talk', describe: (s) => t('cap.lan_http', { target: lanTarget(s) }), risk: 'medium' },
  'lan:tcp': { title: 'cap.t_lan_connect', describe: (s) => t('cap.lan_tcp', { target: lanTarget(s) }), risk: 'medium' },
  'lan:discover:mdns': { title: 'cap.t_discover', describe: scoped('cap.discover_some', 'cap.discover_all'), risk: 'low' },
  'lan:discover:ssdp': { title: 'cap.t_discover', describe: scoped('cap.discover_some', 'cap.discover_all'), risk: 'low' },
  'lan:discover:hosts': { title: 'cap.t_discover', describe: () => t('cap.discover_hosts'), risk: 'low' },
  'lan:tls:repin': { title: 'cap.t_tls_repin', describe: (s) => t('cap.tls_repin', { target: lanTarget(s) }), risk: 'medium' },
  'lan:wol': { title: 'cap.t_wol', describe: () => t('cap.wol'), risk: 'low' },
  'lan:listen': { title: 'cap.t_listen', describe: () => t('cap.listen'), risk: 'medium' },
  'lan:advertise:mdns': { title: 'cap.t_advertise', describe: scoped('cap.advertise_some', 'cap.advertise_all'), risk: 'medium' },
  'lan:udp': { title: 'cap.t_lan_talk', describe: (s) => t('cap.lan_udp', { target: lanTarget(s) }), risk: 'medium' },
  'lan:udp-broadcast': { title: 'cap.t_discover', describe: () => t('cap.broadcast'), risk: 'low' },
  'lan:udp-multicast': { title: 'cap.t_discover', describe: () => t('cap.multicast'), risk: 'low' },
  'lan:udp-bind': { title: 'cap.t_hear_lan', describe: (s) => (s?.length ? t('cap.bind_port', { port: s[0]! }) : t('cap.bind')), risk: 'low' },
  'ble:scan:service': { title: 'cap.t_ble_hear', describe: (s) => t('cap.ble_service', { uuid: s?.[0] ?? '?' }), risk: 'low' },
  'ble:scan:manufacturer': { title: 'cap.t_ble_hear', describe: (s) => t('cap.ble_maker', { id: s?.[0] ?? '?' }), risk: 'low' },
  'ble:scan:name': { title: 'cap.t_ble_hear', describe: (s) => t('cap.ble_name', { prefix: s?.[0] ?? '' }), risk: 'low' },
  'ble:connect': { title: 'cap.t_ble_connect', describe: (s) => t('cap.ble_connect', { target: bleTarget(s) }), risk: 'medium' },
  'storage:kv': { title: 'cap.t_kv', describe: () => t('cap.kv'), risk: 'low' },
  'timers': { title: 'cap.t_timers', describe: () => t('cap.timers'), risk: 'low' },
  'secrets:read': { title: 'cap.t_secrets', describe: scoped('cap.secrets_some', 'cap.secrets_all'), risk: 'medium' },
  'dev:serial': { title: 'cap.t_serial', describe: (s) => t('cap.serial', { target: serialTarget(s) }), risk: 'medium' },
  'backups:store': { title: 'cap.t_backups', describe: () => t('cap.backups'), risk: 'medium' },
}

/** Human copy for a `runewatt:lan` target scope like `{config.host}:20554`, `{discovered}` or a CIDR. */
function lanTarget(s?: string[]): string {
  if (!s?.length) return t('cap.lt_devices')
  return s
    .map((x) => {
      const cfg = /^\{config\.(\w+(?:\.\w+)?)\}/.exec(x)
      if (cfg) return t('cap.lt_config', { key: cfg[1]! })
      if (x.startsWith('{discovered}')) return t('cap.lt_discovered')
      return t('cap.lt_cidr', { net: x.split(':')[0]! })
    })
    .join(', ')
}

/** Human copy for a `ble:connect` scope: `{discovered}` or `{config.<key>}`. */
function bleTarget(s?: string[]): string {
  const cfg = /^\{config\.(\w+)\}$/.exec(s?.[0] ?? '')
  return cfg ? t('cap.bt_config', { key: cfg[1]! }) : t('cap.bt_found')
}

/** Human copy for a `dev:serial` scope: `usb:<vid>:<pid>` or `{config.<key>}`. */
function serialTarget(s?: string[]): string {
  const x = s?.[0] ?? ''
  if (/^usb:[0-9a-fA-F]{4}:[0-9a-fA-F]{4}$/.test(x)) return t('cap.st_usb', { ids: x.slice(4).toLowerCase() })
  const cfg = /^\{config\.(\w+)\}$/.exec(x)
  return cfg ? t('cap.st_config', { key: cfg[1]! }) : t('cap.st_one')
}

/** The string to put in `grants` for a requested capability. */
export function grantKey(c: CapabilityRequest): string {
  return c.capability ?? c.id
}

/** Risk to show for a requested capability: the server's assessment wins. */
export function riskOf(c: CapabilityRequest): Risk {
  if (c.risk) return c.risk === 'review' ? 'medium' : c.risk
  const info = capabilityInfo(c.id)
  const unscoped = !c.scope?.length
  // Changes and actions are filtered to the devices it may see, codes removed: no more than its
  // entities:read grants show, and those are rated on their own.
  if (c.id === 'events:subscribe' && !unscoped && c.scope!.every((s) => FILTERED_EVENTS.includes(s))) return 'low'
  if (unscoped && info.risk === 'medium' && ['network:http', 'entities:read'].includes(c.id)) return 'high'
  return info.risk
}

/** A capability an update newly asks for, as a request the consent sheet can say in words.
 *  Older servers send only its string: the kind is the longest one the table knows that starts it. */
export function diffRequest(c: ConsentDiff['new_capabilities'][number]): CapabilityRequest {
  let id = c.id
  let scope = c.scope
  if (!id) {
    const kind = Object.keys(CAPABILITY_INFO)
      .filter((k) => c.capability === k || c.capability.startsWith(`${k}:`))
      .sort((a, b) => b.length - a.length)[0]
    id = kind ?? c.capability
    const rest = kind ? c.capability.slice(kind.length + 1) : ''
    scope = rest && rest !== '*' ? [rest] : []
  }
  return { id, capability: c.capability, scope, justification: c.justification, risk: c.risk }
}

export function capabilityInfo(id: string): CapabilityInfo {
  const d = CAPABILITY_INFO[id]
  return d ? { ...d, title: t(d.title) } : { title: id, describe: () => t('cap.unknown'), risk: 'high' }
}
