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
import type { CardOptions } from '@/dashboards/types'

export type Risk = 'low' | 'medium' | 'high'

export interface CapabilityRequest {
  /** Capability kind, used for copy and risk: "network:http", "entities:read", "services:call", ... */
  id: string
  /**
   * The exact capability string from the plugin manifest (runewatt-pkg grammar), e.g.
   * "entities:read:light.*" or "services:call:light.turn_on". This is what gets granted.
   * Absent for mock/demo entries, where `id` doubles as the grant key.
   */
  capability?: string
  /** Scope the capability is limited to, e.g. a host list or a domain. */
  scope?: string[]
  /** Author's justification, shown verbatim in the approval sheet. */
  justification: string
  /** Optional capabilities can be declined without breaking the plugin. */
  optional?: boolean
  /** Server-assessed risk (runewatt-pkg `Capability::risk`). Wins over the client's guess. */
  risk?: 'low' | 'review' | 'high'
}

/** How much a package can be trusted, strongest first (runewatt-pkg `TrustTier`). `repo`: installed
 *  from a GitHub repository an admin typed, built by one of its workflows (attestation checked). */
export type TrustTier = 'verified' | 'repo' | 'signed' | 'community' | 'sideloaded'

/** What the user consents to besides capabilities. */
export interface Consent {
  ui_pages?: {title:string;placements:string[];services:string[]}[]
  /** Service / event namespaces the plugin owns. */
  domains: string[]
  /** Entity types it creates; sensitive ones (locks, alarms, covers, cameras...) are flagged. */
  entity_domains: { domain: string; sensitive: boolean }[]
  network_allow: string[]
  allow_insecure_http: boolean
  memory_mb: number
  storage_kb: number
  /** Settings the plugin's (flat) config schema declares. Optional for older servers. */
  config_fields?: { name: string; type: string; title: string | null; required: boolean }[]
}

export interface ConsentDiff {
  /** `id` and `scope` as on a CapabilityRequest, so it can be said in words (newer servers). */
  new_capabilities: { capability: string; risk: 'low' | 'review' | 'high'; justification: string; id?: string; scope?: string[] }[]
  removed_capabilities: string[]
  network_allow_added: string[]
  insecure_http_enabled: boolean
  domains_added: string[]
  entity_domains_added: string[]
  sensitive_entity_domains_added: string[]
  /** Settings a grant reads whose default the update changes. Optional for older servers. */
  grant_defaults_changed?: { key: string; old: unknown; new: unknown }[]
  /** The package isn't signed by whoever signed the installed copy (absent when it is). */
  signer_changed?: { old: string[]; new: string[] }
  summary: string[]
  max_risk: 'low' | 'review' | 'high'
}

export interface InstallPlan {
  kind: { kind: 'fresh' | 'upgrade' | 'downgrade' | 'reinstall' | 'replace'; from?: string }
  needs_consent: boolean
  diff: ConsentDiff | null
  consent: Consent
}

/** The GitHub sign-in used for private repositories. */
export interface GithubAccount {
  signed_in: boolean
  login?: string
  /** `token`: a token an admin pasted. */
  kind?: string
}

/** How the plugin process locked itself down when it started. */
export interface WorkerLockdown {
  no_new_privs: boolean
  not_dumpable: boolean
  /** The kernel's Landlock version, 0 without Landlock. */
  landlock_abi: number
  /** No file can be opened. */
  landlock_fs: boolean
  /** No TCP port can be bound or connected to. */
  landlock_net: boolean
  landlock_scoped: boolean
  landlock_error: string | null
  /** The system call allowlist is installed. */
  seccomp: boolean
  /** It logs instead of stopping the process (a troubleshooting switch). */
  seccomp_log_only: boolean
}

/** Which plugins share a process: only those trusted as much. */
export type WorkerTier = 'trusted' | 'community' | 'sideloaded'

/** One trust tier's plugin process. */
export interface WorkerStatus {
  tier: WorkerTier
  running: boolean
  /** Plugins running in it now. */
  plugins: number
  pid: number | null
  uptime_secs: number
  /** Processes started after the first, because one ended. */
  restarts: number
  last_exit: string | null
  rss_bytes: number | null
  lockdown: WorkerLockdown | null
  /** Shared by every tier's process. */
  memory_cap_bytes: number | null
  memory_used_bytes: number | null
  /** Why there's no memory cap, when there isn't. */
  memory_cap_error: string | null
  /** Processes the kernel stopped for going over the cap. */
  oom_kills: number
}

/** The separate plugin process (Settings › Plugins › Runtime). */
export interface PluginProcess {
  /** The setting is on (as Runewatt started). */
  enabled: boolean
  /** Linux: the only place it works. */
  supported: boolean
  /** One per trust tier that has started; null while plugins run inside Runewatt. */
  workers: WorkerStatus[] | null
}

export interface CatalogStatus {
  configured: boolean
  name: string | null
  fresh: boolean
  stale: boolean
  signer: string | null
  plugins: number
  problem: string | null
}

/** A device Runewatt heard that a catalog plugin is for (`runewatt/plugins/discovered`). */
export interface FoundDevice {
  via: 'mdns' | 'ssdp' | 'usb' | 'ble' | 'probe' | 'mqtt'
  /** What the device calls itself (its own text). */
  label: string
  address?: string
  /** Its own web page (`http://<address>/`). */
  page?: string
  /** Runewatt can point it at the built-in MQTT broker (runewatt/plugins/setup_device). */
  setup?: { kind: 'tasmota'; broker?: string; locked: boolean }
  /** Pointed at the broker since the scan; it restarts and joins. */
  set_up?: boolean
}

export interface FoundPlugin {
  plugin_id: string
  name: string
  installed: boolean
  devices: FoundDevice[]
}

export interface Discovered {
  enabled: boolean
  scanning: boolean
  /** Unix seconds of the last scan; null before the first. */
  scanned_at: number | null
  found: FoundPlugin[]
}

/** What a network host is, as the server guesses it. */
export type HostKind = 'this' | 'router' | 'printer' | 'camera' | 'game' | 'tv' | 'speaker' | 'media' | 'storage' | 'hub' | 'light' | 'smart' | 'computer' | 'personal' | 'unknown'

/** One thing a host advertises: an mDNS service type (`_airplay._tcp`) or an SSDP device or service type. */
export interface HostService {
  via: 'mdns' | 'ssdp'
  type: string
  name?: string
  port?: number
  /** Its mDNS TXT record: model ids, firmware versions and the like (the device's own text). */
  txt?: Record<string, string>
}

/** A game console or a Steam client, from the discovery protocol it answered. */
export interface HostConsole {
  platform: 'playstation' | 'xbox' | 'steam'
  /** `PS5`, `Xbox`, `Steam Deck`, `Steam on Windows`… */
  model: string
  name?: string
  state: 'on' | 'standby'
  /** The game or app it's running (PlayStation). */
  playing?: string
  version?: string
  /** PlayStation host id, Xbox Live ID, Steam instance id. */
  id?: string
  /** Steam: signed-in users. */
  users?: number
  in_game?: boolean
  locked?: boolean
}

/** One host on the network (`runewatt/plugins/network`). Names and models are the device's own text. */
export interface NetworkHost {
  address: string
  network?: { kind: 'container' | 'vpn' | 'virtual'; evidence: 'interface' | 'mac'; interface?: string }
  mac?: string
  /** Who made its network card, from the MAC address. */
  maker?: string
  /** It makes up its MAC address for privacy. */
  private_mac?: boolean
  name?: string
  hostname?: string
  model?: string
  kind: HostKind
  services: HostService[]
  /** Catalog plugins discovery found here. */
  plugins?: string[]
  page?: string
  console?: HostConsole
}

export interface NetworkView {
  scanning: boolean
  /** Unix seconds of the last scan; null before the first. */
  scanned_at: number | null
  hosts: NetworkHost[]
}

/** What a web server on an open port answered to `GET /` (`runewatt/plugins/inspect_device`). */
export interface PortHttp {
  url: string
  status: number
  server?: string
  title?: string
  /** `WWW-Authenticate`: it wants a login. */
  auth?: string
  location?: string
  content_type?: string
}

/** A port that accepted a connection. */
export interface OpenPort {
  port: number
  /** What usually listens there (`http`, `telnet`, `Global Caché`). */
  usually: string
  /** What it said first, as printable text. */
  greeting?: string
  http?: PortHttp
}

export interface Inspection {
  host: NetworkHost
  ports: OpenPort[]
}

export interface Provenance {
  /** Trust tier; absent on old servers (derive with `trustTier`). */
  tier?: TrustTier
  /** Server-written one-line label, e.g. "Signed by Alice (3f2a...)". */
  label?: string
  /** Keyless build provenance verified (Sigstore attestation pinned by a signed catalog). */
  verified: boolean
  /** Signed by a key in the user's trust store. */
  signed?: boolean
  /** Name of the trusted key that signed it. */
  signer?: string
  /** Only set from verified build provenance, never from the manifest. */
  source_repo?: string
  commit?: string
  workflow?: string
  /** Rekor log index of the build attestation. */
  transparency_log_index?: number
  /** @deprecated v0.1 name of transparency_log_index */
  log_index?: number
  /** What the manifest *claims* (packager-controlled, unverified). */
  claimed_author?: string
  claimed_repo?: string
  /** Installed from (or looked up in) this GitHub repository, e.g. "github.com/alice/thermo". */
  github_repo?: string
  /** sha256 digest of the .rwp */
  digest: string
}

export function trustTier(p: Provenance): TrustTier {
  if (p.tier) return p.tier
  if (p.verified && (p.transparency_log_index ?? p.log_index) != null) return 'verified'
  if (p.verified || p.signed) return 'signed'
  return 'sideloaded'
}

/** Which of a plugin's entities part of its dashboard proposal picks. */
export interface SuggestionMatch {
  domains?: string[]
  keywords?: string[]
  /** With device classes, either a keyword or a device class picks an entity. */
  device_classes?: string[]
}

/** How a proposal's section shows its entities (crates/runewatt-pkg/src/dashboard_suggestion.rs). */
export interface SuggestedCard {
  /** `tile` and `image`: a card per entity; `glance`, `list`, `logbook`: one card for all. */
  type: 'tile' | 'image' | 'glance' | 'list' | 'logbook'
  w?: number
  h?: number
  title?: string
  options?: CardOptions
  /** One entity shown bigger, first: on a device with `prefer_device_class` if there is one. */
  feature?: { w?: number; h?: number; options?: CardOptions; prefer_device_class?: string }
}

export interface DashboardSuggestion {
  title: string
  icon: string
  columns?: number
  badges?: SuggestionMatch
  /** `by_area`: a section for each room its entities are in, then the rest under `title`. */
  sections: (SuggestionMatch & { title: string; icon: string; columns?: number; span?: number; card?: SuggestedCard; by_area?: boolean })[]
}

export interface RegistryPlugin {
  setup?: PluginSetup | null
  dashboard_suggestion?: DashboardSuggestion | null
  tags?: string[]
  /** OCI-style reference, e.g. "ghcr.io/acme/runewatt-hue:1.4.0" */
  ref: string
  id: string
  name: string
  version: string
  publisher: string
  summary: string
  category: 'lights' | 'climate' | 'energy' | 'media' | 'security' | 'weather' | 'presence' | 'utility' | 'theme' | 'sensors' | 'shades' | 'storage'
  /** `theme`: a theme pack — appearance only, no wasm, no permissions (absent = plugin). */
  kind?: 'plugin' | 'theme'
  /** What a theme pack contains (themes, dashboard templates and the services they call). */
  theme_pack?: ThemePackSummary | null
  capabilities: CapabilityRequest[]
  provenance: Provenance
  /** Entity types, namespaces, network and limits (absent on old servers / mock data). */
  consent?: Consent
  /** JSON Schema of the plugin's user config. */
  config_schema?: JsonSchema | null
  /** Languages the plugin's text is translated into, English first (absent on old servers). */
  languages?: string[]
  /** A network-catalog result described from catalog metadata; inspect before installing. */
  listing_only?: boolean
  /** Looked up on, or installed from, GitHub: the repository and release tag. */
  github?: { repo: string; tag: string; file?: string }
  /** The GitHub repository a community-catalog plugin (or a GitHub lookup) comes from. */
  source?: PluginSource
  /** Public numbers from GitHub and release dates, as of a day (community catalog: all of
   * them; our own catalog: only the release date). */
  stats?: PluginStats
  /** Plugins whose name or id this one looks like (the catalog flags look-alikes). */
  similar_to?: { id: string; name: string }[]
  /** Another catalog's plugin with this id: installing this one would take its place. */
  same_id_as?: { id: string; name: string; catalog?: string }
  size_bytes: number
  updated: string
}

export interface PluginSource {
  /** `owner/repo` */
  repo: string
  repo_id?: number
  /** `owner/repo` this repository is a fork of. */
  fork_of?: string
  /** The owner archived the repository: read-only, no more fixes. */
  archived?: boolean
}

export interface PluginStats {
  stars?: number
  forks?: number
  /** Downloads of the release files: every fetch counts, not installs. */
  downloads?: number
  /** ISO time of the newest release. */
  latest_release_at?: string
  pushed_at?: string
  /** The day (YYYY-MM-DD) these numbers were read. */
  as_of: string
}

export interface PluginSetup {
  instructions: string
  status_entity: { domain: string; unique_id: string }
  test_service: string
  actions?: { service: string; title: string; description: string }[]
  /** Short plain-text steps, shown numbered. */
  steps?: string[]
  /** Pages to open while setting up; `url` may have `{config.<field>}` as its whole host. */
  links?: SetupLink[]
  /** Settings that get a "How to get this" disclosure with the steps and links. */
  help_fields?: string[]
  /** Browser sign-in that comes back to Runewatt: pressing `start` opens the provider in this tab,
   * and the provider's redirect to `/api/runewatt/oauth/callback` finishes it through `finish`. */
  oauth?: { start: string; finish: string }
}

export interface SetupLink { title: string; url: string; qr?: boolean }

export interface SetupStatus {
  state: 'installed' | 'needs_setup' | 'needs_pairing' | 'connected' | 'unavailable'
  runtime: string
  detail?: string | null
  action_error?: string
  authorization_url?: string
  /** Sign in on another device: open `url`, enter `code`. `url_complete` carries the code
   * (for the QR code); `expires_in` is seconds left when the server answered. */
  sign_in?: { url: string; code: string; url_complete?: string; expires_in?: number }
  /** Something to do at the device itself, such as pressing its link button. */
  prompt?: { text: string; expires_in?: number }
  config_choices?: Record<string, ConfigChoice[]>
}

export interface ConfigChoice { value: string; label: string; description?: string }

export interface ThemePackSummary {
  /** `app`: an app theme (Settings › Appearance) rather than a dashboard theme. */
  themes: { id: string; name: string; scheme: 'light' | 'dark'; family?: string | null; variant?: string | null; palette?: Record<string, string>; app?: boolean }[]
  templates: { id: string; title: string }[]
  /** Services the templates' buttons call; sensitive ones always ask for confirmation. */
  actions: { service: string; sensitive: boolean }[]
  images: number
  error?: string
}

/**
 * `invalid`: the installed package can no longer be loaded (e.g. refused by stricter validation
 * after an upgrade). `active`: an enabled theme pack (nothing runs).
 */
/** `retrying`: the plugin's start-up said no (the network is down, a device doesn't answer); it tries again on its own. */
export type PluginStatus = 'running' | 'starting' | 'retrying' | 'stopped' | 'crashed' | 'disabled' | 'invalid' | 'active'

export interface PluginResources {
  cpu_pct: number
  mem_bytes: number
  mem_limit_bytes: number
  /** Restarts in the last 24h */
  restarts: number
  /** Host memory pinned by its entity states, and the budget. */
  state_bytes?: number
  state_bytes_limit?: number
  writes_refused?: number
  call_timeouts?: number
}

/**
 * Which secret settings are set: `true`/`false` for each, and for a list of objects one
 * `{field: set}` per entry, in the list's order.
 */
export type ConfigSecrets = Record<string, boolean | Record<string, boolean>[]>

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

/** A newer release of a plugin installed from GitHub. */
export interface GithubUpdate {
  /** owner/repo */
  repo: string
  /** Release tags. */
  installed: string
  latest: string
}

/**
 * Why a newer release from Runewatt's own catalogs didn't install by itself:
 * `review` it asks for more than was approved; `not_official` it isn't signed by Runewatt's own keys;
 * `auto_update_off` it asks for nothing new, but automatic updates are off; `failed` the last try failed;
 * `pending` the next check installs it; `newer_runewatt` it needs a plugin API or manifest format only a
 * newer Runewatt has, so it installs once Runewatt is updated.
 */
export type UpdateHeld = 'review' | 'not_official' | 'auto_update_off' | 'failed' | 'pending' | 'newer_runewatt'

/** A newer release an installed plugin can take (`update` on runewatt/plugins/list). */
export interface PluginUpdate {
  /** What to inspect, plan and install (`id@version`). */
  ref: string
  version: string
  held: UpdateHeld
  /** The owner has to approve it (review, not_official): counted on the navigation. */
  needs_ok: boolean
  /** The server's own words for why it waits (English). */
  reason?: string
  /** What it asks for beyond what was approved, when that's why it waits. */
  changes?: ConsentDiff
}

export interface InstalledPlugin extends RegistryPlugin {
  plugin_id: string
  status: PluginStatus
  grants: string[]
  entities: number
  resources: PluginResources
  last_error?: string
  /** The config it runs with, without its secrets. */
  config?: Record<string, unknown>
  config_hidden?: boolean
  /** Whether each secret setting (a password, a token) is set; they're never sent back. */
  config_secrets?: ConfigSecrets
  /** Revocation reason from the catalog, if revoked. */
  revoked?: string
  /** Problems the owner should look at, e.g. a sensitive entity id another plugin holds. */
  warnings?: string[]
  /** Waiting for its owner: settings it requires are empty, or its setup says to set it up or pair it. */
  needs_setup?: boolean
  /** A newer release from Runewatt's own catalogs (absent when it's up to date, or on older servers). */
  update?: PluginUpdate
}

export interface PluginStatsEvent {
  plugin_id: string
  status: PluginStatus
  needs_setup?: boolean
  resources: PluginResources
}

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
