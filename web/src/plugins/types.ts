// Proposed Runewatt plugin management API (served over the same WebSocket as HA's API,
// under the `runewatt/` command namespace so real HA clients ignore it).
//
//   runewatt/plugins/list                      -> InstalledPlugin[]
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
  new_capabilities: { capability: string; risk: 'low' | 'review' | 'high'; justification: string }[]
  removed_capabilities: string[]
  network_allow_added: string[]
  insecure_http_enabled: boolean
  domains_added: string[]
  entity_domains_added: string[]
  sensitive_entity_domains_added: string[]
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

export interface RegistryPlugin {
  /** OCI-style reference, e.g. "ghcr.io/acme/runewatt-hue:1.4.0" */
  ref: string
  id: string
  name: string
  version: string
  publisher: string
  summary: string
  category: 'lights' | 'climate' | 'energy' | 'media' | 'security' | 'weather' | 'presence' | 'utility' | 'theme'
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
  size_bytes: number
  installs?: number
  updated: string
}

export interface ThemePackSummary {
  themes: { id: string; name: string; scheme: 'light' | 'dark'; palette?: Record<string, string> }[]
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
export type PluginStatus = 'running' | 'starting' | 'stopped' | 'crashed' | 'disabled' | 'invalid' | 'active'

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

/** The subset of JSON Schema the config form renders. */
export interface JsonSchema {
  type?: string
  title?: string
  description?: string
  default?: unknown
  enum?: unknown[]
  /** Display labels for `enum` values, from the plugin's translations (docs/localization.md). */
  'x-enum-labels'?: Record<string, string>
  minimum?: number
  maximum?: number
  format?: string
  properties?: Record<string, JsonSchema>
  /** What an array holds. */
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

export interface InstalledPlugin extends RegistryPlugin {
  plugin_id: string
  status: PluginStatus
  grants: string[]
  entities: number
  resources: PluginResources
  last_error?: string
  /** The config it runs with, without its secrets. */
  config?: Record<string, unknown>
  /** Whether each secret setting (a password, a token) is set; they're never sent back. */
  config_secrets?: Record<string, boolean>
  /** Revocation reason from the catalog, if revoked. */
  revoked?: string
  /** Problems the owner should look at, e.g. a sensitive entity id another plugin holds. */
  warnings?: string[]
}

export interface PluginStatsEvent {
  plugin_id: string
  status: PluginStatus
  resources: PluginResources
}

export interface CapabilityInfo {
  title: string
  describe: (scope?: string[]) => string
  risk: Risk
}

/** Events the host filters to what a plugin may read, with secrets removed. */
const FILTERED_EVENTS = ['state_changed', 'state_reported', 'call_service']

export const CAPABILITY_INFO: Record<string, CapabilityInfo> = {
  'entities:write': { title: 'Create and update its own devices', describe: () => 'Adds entities under its own name. It cannot change entities that belong to other plugins.', risk: 'low' },
  'entities:read': { title: 'See the state of your home', describe: (s) => (s?.length ? `Reads the state of ${s.join(', ')}.` : 'Reads the state of every entity in your home.'), risk: 'medium' },
  'events:subscribe': {
    title: 'Listen to home events',
    describe: (s) => {
      if (!s?.length || s.includes('*')) return 'Hears changes and actions on the devices it may see, and other events only if it may see every device.'
      const notes: string[] = []
      if (s.includes('state_changed') || s.includes('state_reported')) notes.push('changes to the devices it may see')
      if (s.includes('call_service')) notes.push('actions run on the devices it may see, without codes or PINs')
      const other = s.filter((e) => !FILTERED_EVENTS.includes(e))
      if (other.length) notes.push(`${other.join(', ')} events`)
      return `Hears ${notes.join(' and ')}.`
    },
    risk: 'medium',
  },
  'events:fire': { title: 'Announce events', describe: () => 'Fires events that automations can react to.', risk: 'low' },
  'services:register': { title: 'Offer new actions', describe: () => 'Adds actions you can use in automations and scripts.', risk: 'low' },
  'services:call': { title: 'Control other devices', describe: (s) => (s?.length ? `Can run actions in: ${s.join(', ')}.` : 'Can run any action in your home, including locks and alarms.'), risk: 'high' },
  'network:http': { title: 'Talk to internet services', describe: (s) => (s?.length ? `Connects only to ${s.join(', ')}.` : 'Connects to any address on the internet.'), risk: 'medium' },
  'net:lan': { title: 'Talk to devices on your network', describe: (s) => (s?.length ? `Connects to ${s.join(', ')} on your local network.` : 'Connects to any device on your local network.'), risk: 'high' },
  'net:mdns': { title: 'Discover devices nearby', describe: (s) => (s?.length ? `Looks for ${s.join(', ')} on your network.` : 'Scans for devices announcing themselves on your network.'), risk: 'medium' },
  'lan:http': { title: 'Talk to devices on your network', describe: (s) => `Makes web requests to ${lanTarget(s)} on your local network.`, risk: 'medium' },
  'lan:tcp': { title: 'Connect to devices on your network', describe: (s) => `Opens connections to ${lanTarget(s)} on your local network.`, risk: 'medium' },
  'lan:discover:mdns': { title: 'Discover devices nearby', describe: (s) => (s?.length ? `Looks for ${s.join(', ')} devices on your network.` : 'Looks for devices announcing themselves on your network.'), risk: 'low' },
  'lan:discover:ssdp': { title: 'Discover devices nearby', describe: (s) => (s?.length ? `Looks for ${s.join(', ')} devices on your network.` : 'Looks for devices announcing themselves on your network.'), risk: 'low' },
  'lan:wol': { title: 'Wake a device', describe: () => 'Sends a wake-up packet to the device whose address you enter.', risk: 'low' },
  'lan:listen': { title: 'Accept connections from your network', describe: () => 'Opens a port that devices on your local network (never the internet) can connect to.', risk: 'medium' },
  'lan:advertise:mdns': { title: 'Announce itself on your network', describe: (s) => (s?.length ? `Announces itself as ${s.join(', ')} so devices can find it.` : 'Announces itself so devices can find it.'), risk: 'medium' },
  'lan:udp': { title: 'Talk to devices on your network', describe: (s) => `Sends messages to ${lanTarget(s)} on your local network.`, risk: 'medium' },
  'lan:udp-broadcast': { title: 'Discover devices nearby', describe: () => 'Calls out to every device on your local network to find the ones it supports.', risk: 'low' },
  'lan:udp-multicast': { title: 'Discover devices nearby', describe: () => 'Calls out to devices on your local network to find the ones it supports.', risk: 'low' },
  'lan:udp-bind': { title: 'Hear devices on your network', describe: (s) => (s?.length ? `Hears the devices it talks to on port ${s[0]}.` : 'Hears the devices it talks to.'), risk: 'low' },
  'ble:scan:service': { title: 'Hear Bluetooth devices nearby', describe: (s) => `Hears Bluetooth devices that announce the ${s?.[0] ?? 'one'} service, and no others.`, risk: 'low' },
  'ble:scan:manufacturer': { title: 'Hear Bluetooth devices nearby', describe: (s) => `Hears Bluetooth devices made by company ${s?.[0] ?? 'one maker'}, and no others.`, risk: 'low' },
  'ble:scan:name': { title: 'Hear Bluetooth devices nearby', describe: (s) => `Hears Bluetooth devices whose names start with "${s?.[0] ?? ''}", and no others.`, risk: 'low' },
  'ble:connect': { title: 'Connect to Bluetooth devices', describe: (s) => `Connects to and controls ${bleTarget(s)}.`, risk: 'medium' },
  'storage:kv': { title: 'Remember settings', describe: () => 'Stores a small amount of private data for itself.', risk: 'low' },
  'timers': { title: 'Run on a schedule', describe: () => 'Wakes up periodically to poll devices.', risk: 'low' },
  'secrets:read': { title: 'Use saved credentials', describe: (s) => (s?.length ? `Reads the secrets ${s.join(', ')}.` : 'Reads secrets you assign to it.'), risk: 'medium' },
  'dev:serial': { title: 'Use a serial port', describe: (s) => `Opens ${serialTarget(s)}, and no other.`, risk: 'medium' },
  'backups:store': { title: 'Keep copies of your backups', describe: () => 'Stores your backups away from this machine, encrypted so it can’t open them.', risk: 'medium' },
}

/** Human copy for a `runewatt:lan` target scope like `{config.host}:20554`, `{discovered}` or a CIDR. */
function lanTarget(s?: string[]): string {
  if (!s?.length) return 'devices'
  return s
    .map((x) => {
      const cfg = /^\{config\.(\w+)\}/.exec(x)
      if (cfg) return `the address you enter for ${cfg[1]}`
      if (x.startsWith('{discovered}')) return 'devices it discovers'
      return `any device in ${x.split(':')[0]}`
    })
    .join(', ')
}

/** Human copy for a `ble:connect` scope: `{discovered}` or `{config.<key>}`. */
function bleTarget(s?: string[]): string {
  const cfg = /^\{config\.(\w+)\}$/.exec(s?.[0] ?? '')
  return cfg ? `the Bluetooth devices whose addresses you enter for ${cfg[1]}` : 'the Bluetooth devices it finds'
}

/** Human copy for a `dev:serial` scope: `usb:<vid>:<pid>` or `{config.<key>}`. */
function serialTarget(s?: string[]): string {
  const x = s?.[0] ?? ''
  if (/^usb:[0-9a-fA-F]{4}:[0-9a-fA-F]{4}$/.test(x)) return `the serial port of the USB device with ids ${x.slice(4).toLowerCase()}`
  const cfg = /^\{config\.(\w+)\}$/.exec(x)
  return cfg ? `the serial port you enter for ${cfg[1]}` : 'one serial port'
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

export function capabilityInfo(id: string): CapabilityInfo {
  return CAPABILITY_INFO[id] ?? { title: id, describe: () => 'A capability this version of Runewatt does not recognize.', risk: 'high' }
}
