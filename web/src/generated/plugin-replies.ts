// Written by crates/runewatt-server/src/web_types.rs from the types the server sends. Don't edit:
// change the type in Rust and run `cargo test -p runewatt-server web_types`.

import type { CardOptions } from '@/dashboards/types'
import type { JsonSchema } from '@/plugins/types'

/** One thing a plugin asks to be allowed. */
export type CapabilityRequest = {
  /** The kind of capability, for its words and risk: `network:http`, `entities:read`, … */
  id: string
  /** The exact grant from the manifest, such as `entities:read:light.*`: what is approved. */
  capability: string
  /** What it is limited to, such as a list of hosts or a domain. */
  scope: Array<string>
  /** The author's reason, shown as they wrote it. */
  justification: string
  /** It can be declined without breaking the plugin. */
  optional: boolean
  risk: "low" | "review" | "high"
}

/** How much a package can be trusted, strongest first. */
export type TrustTier = "verified" | "repo" | "signed" | "community" | "sideloaded"

/** Where a package comes from, and what vouches for it. */
export type Provenance = {
  tier: TrustTier
  /** One line for people, such as "Signed by Alice (3f2a…)". */
  label: string
  /** The build itself was checked (a Sigstore attestation a signed catalog pins). */
  verified: boolean
  /** Signed by a key in the trust store. */
  signed: boolean
  /** The name of the trusted key that signed it. */
  signer?: string
  /** Signers whose keys aren't in the trust store. */
  untrusted_signers?: Array<string>
  /** Where it was built: only from a checked build, never from the manifest. */
  source_repo?: string
  commit?: string
  workflow?: string
  /** Where the attestation is in Rekor, the public log. */
  transparency_log_index?: number
  /** What the manifest claims (the packager's word, unchecked). */
  claimed_author?: string
  claimed_repo?: string
  /** The GitHub repository it was installed from or looked up in (`github.com/alice/thermo`). */
  github_repo?: string
  /** SHA-256 of the `.rwp`, in hex. */
  digest: string
}

/** One setting, as shown at consent and in the config form. */
export type ConfigField = {
  name: string
  type: string
  title: string | null
  required: boolean
}

/** A kind of entity a plugin creates. */
export type ConsentDomain = {
  domain: string
  /** Locks, alarms, covers, cameras and the like. */
  sensitive: boolean
}

/** A page a plugin adds to the app. */
export type ConsentPage = {
  title: string
  placements: Array<string>
  services: Array<string>
}

/** What the owner agrees to besides capabilities. */
export type Consent = {
  /** The service and event namespaces the plugin owns. */
  domains: Array<string>
  entity_domains: Array<ConsentDomain>
  network_allow: Array<string>
  allow_insecure_http: boolean
  memory_mb: number
  storage_kb: number
  /** The settings its config schema declares. */
  config_fields: Array<ConfigField>
  ui_pages: Array<ConsentPage>
}

/** A capability a new version asks for. */
export type NewCapability = {
  capability: string
  risk: "low" | "review" | "high"
  justification: string
  /** As on a `CapabilityRequest`, so it can be said in words. */
  id: string
  scope: Array<string>
}

/** A setting a grant reads whose default the new version changes. */
export type DefaultChange = {
  key: string
  old: unknown
  new: unknown
}

/**
 * Who signed the installed copy, and who signed the package replacing it, when they share no
 * key: a different publisher (or nobody anyone trusts) takes over what the plugin may do.
 */
export type SignerChange = {
  /** Trusted signers of the installed copy, "name (key id)". */
  old: Array<string>
  /** Trusted signers of the new package; empty when none. */
  new: Array<string>
}

/** What a new version asks for beyond what was approved. */
export type ConsentDiff = {
  new_capabilities: Array<NewCapability>
  removed_capabilities: Array<string>
  network_allow_added: Array<string>
  insecure_http_enabled: boolean
  domains_added: Array<string>
  entity_domains_added: Array<string>
  sensitive_entity_domains_added: Array<string>
  /** Settings a grant reads whose default the update changes. */
  grant_defaults_changed: Array<DefaultChange>
  /** Set when the package isn't signed by whoever signed the installed copy. */
  signer_changed?: SignerChange
  /** All of it in words, a line each. */
  summary: Array<string>
  max_risk: "low" | "review" | "high"
}

/** What a plan would do relative to the current install. */
export type PlanKind = {
  "kind": "fresh"
} | {
  "kind": "upgrade"
  from: string
} | {
  "kind": "downgrade"
  from: string
} | {
  "kind": "reinstall"
} | {
  "kind": "replace"
}

/** What installing a package would do. */
export type InstallPlan = {
  kind: PlanKind
  needs_consent: boolean
  /** null for a fresh install. */
  diff: ConsentDiff | null
  consent: Consent
}

/** What a plugin is for, from its keywords. */
export type PluginCategory = "climate" | "lights" | "energy" | "media" | "security" | "weather" | "presence" | "sensors" | "shades" | "storage" | "theme" | "utility"

/** A theme in a theme pack. */
export type PackTheme = {
  id: string
  name: string
  scheme: 'light' | 'dark'
  /** Its colors by name, for the preview. */
  palette?: Record<string, string>
  /** Themes of one family are light and dark, or other variants, of each other. */
  family: string | null
  variant: string | null
  /** An app theme (Settings › Appearance) rather than a dashboard theme. */
  app?: boolean
}

/** A dashboard template in a theme pack. */
export type PackTemplate = {
  id: string
  title: string
}

/** A service a template's buttons call. */
export type PackAction = {
  service: string
  /** It always asks for confirmation. */
  sensitive: boolean
}

/** What a theme pack contains. */
export type ThemePackSummary = {
  themes: Array<PackTheme>
  templates: Array<PackTemplate>
  actions: Array<PackAction>
  images: number
  /** Why the pack can't be read (the rest is empty then). */
  error?: string
}

/** The GitHub release a plugin was looked up in or installed from. */
export type GithubRelease = {
  /** `owner/repo` */
  repo: string
  tag: string
  /** The release file (only when looked up). */
  file?: string
}

/** The GitHub repository a community plugin (or a GitHub lookup) comes from. */
export type PluginSource = {
  /** `owner/repo` */
  repo: string
  /** GitHub's id for it (only from a catalog). */
  repo_id?: number
  /** `owner/repo` this repository is a fork of. */
  fork_of?: string
  /** Its owner archived it: read-only, no more fixes. */
  archived?: boolean
}

/** Popularity and activity, from GitHub, for people choosing between plugins. */
export type PluginStats = {
  stars?: number
  forks?: number
  /**
   * Downloads of the release packages: every fetch counts, by people, servers and bots
   * alike, so it is not a count of installs.
   */
  downloads?: number
  /** When the listed release was published (RFC 3339). */
  latest_release_at?: string
  /** The repository's last push (RFC 3339). */
  pushed_at?: string
  /** When these numbers were read (RFC 3339 date or time). */
  as_of: string
}

/** Another plugin this one's name or id looks like. */
export type SimilarPlugin = {
  id: string
  name: string
}

/** Another catalog's plugin with this id: installing this one would take its place. */
export type SameIdPlugin = {
  id: string
  name: string
  catalog: string
}

export type StatusEntity = {
  domain: string
  unique_id: string
}

export type SetupAction = {
  service: string
  title: string
  description: string
}

/**
 * A page to open while setting up. `url` is either a fixed `https` address on a host the
 * plugin already reaches (see [`declared_host`]), or `http(s)://{config.<field>}/...` with a
 * non-secret string setting as the whole host, a setting the plugin's own capabilities reach.
 */
export type SetupLink = {
  title: string
  url: string
  /** Offer a QR code of the address, to open it on a phone. */
  qr?: boolean
}

/**
 * A sign-in in the browser (an OAuth authorization code) that comes back to Runewatt itself.
 * When the panel runs `start`, Runewatt passes the plugin `{"redirect_uri","state"}`: the
 * redirect is Runewatt's own `/api/runewatt/oauth/callback` at the address the browser is
 * using, and `state` is a random value Runewatt keeps for ten minutes. The plugin puts both in
 * its authorization address. When the provider sends the browser back, Runewatt matches the
 * state, forgets it (it works once), and calls `finish` with `{"callback_url"}`: the whole
 * address it came back to, with the code. Then the browser returns to the plugin's settings.
 * Without that data (an older server, or a call from elsewhere) the plugin keeps its own way.
 */
export type SetupOAuth = {
  /** The setup action that starts sign-in; it must be one of `actions`. */
  start: string
  /** The service that takes the callback. It need not be a setup action. */
  finish: string
}

export type PluginSetup = {
  instructions: string
  status_entity: StatusEntity
  test_service: string
  actions?: Array<SetupAction>
  /** Short plain-text steps, shown as a numbered list under the instructions. */
  steps?: Array<string>
  /** Pages to open while setting up, such as where to create a key. */
  links?: Array<SetupLink>
  /**
   * Settings that get a "How to get this" disclosure with the steps and links, such as
   * the API key the steps explain how to create.
   */
  help_fields?: Array<string>
  /** Browser sign-in whose redirect Runewatt catches (format 1.8): see [`SetupOAuth`]. */
  oauth?: SetupOAuth
}

/** Which of the plugin's entities a part of the proposal picks. */
export type SuggestionMatch = {
  domains: Array<string>
  keywords: Array<string>
  device_classes?: Array<string>
}

export type FeaturedCard = {
  w?: number
  h?: number
  /** Options over the section's, for this card only. */
  options?: CardOptions
  /**
   * Feature an entity whose device also has an entity of this device class (a doorbell's
   * camera); otherwise the section's first.
   */
  prefer_device_class?: string
}

export type SuggestedCard = {
  /** One of [`SUGGESTED_CARD_TYPES`]. */
  type: 'tile' | 'image' | 'glance' | 'list' | 'logbook'
  w?: number
  h?: number
  title?: string
  /** The card type's options, as in a dashboard. */
  options?: CardOptions
  /** One entity shown bigger, first in the section (`tile` and `image` only). */
  feature?: FeaturedCard
}

export type DashboardSuggestionSection = {
  title: string
  icon: string
  /** Entity domains the section takes (all of the plugin's when empty). */
  domains: Array<string>
  /**
   * Words in an entity's id or name. Without `device_classes`, an entity must also be in
   * one of `domains`; with them, either a keyword or a device class picks it.
   */
  keywords: Array<string>
  /** Device classes (`door`, `motion`, `temperature`, ...) the section takes. */
  device_classes?: Array<string>
  /** The section's grid columns (2–12, default 6). */
  columns?: number
  /** How many of the dashboard's columns the section spans (1–4). */
  span?: number
  /** How the section shows what it picked. Unset: a 2×1 tile per entity. */
  card?: SuggestedCard
  /**
   * A section for each room the picked entities are in, named for the room, in the home's
   * room order; ones in no room come last under `title`.
   */
  by_area?: boolean
}

export type DashboardSuggestion = {
  title: string
  icon: string
  /** Sections side by side on wide screens (1–4). Unset: one column. */
  columns?: number
  /** Entities shown as live chips at the top of the dashboard (at most 8). */
  badges?: SuggestionMatch
  sections: Array<DashboardSuggestionSection>
}

/** A plugin that can be installed: from a catalog, or looked up on GitHub. */
export type RegistryPlugin = {
  /** `theme`: a theme pack, appearance only: no wasm, no permissions. */
  kind: 'plugin' | 'theme'
  theme_pack?: ThemePackSummary
  /** What to inspect, plan and install: `id@version`, or `github:owner/repo@version`. */
  ref: string
  id: string
  name: string
  version: string
  publisher: string
  summary: string
  category: PluginCategory
  tags: Array<string>
  capabilities: Array<CapabilityRequest>
  /** Left out where the package itself wasn't read (`listing_only`). */
  consent?: Consent
  /** The JSON Schema of its settings. */
  config_schema?: JsonSchema
  setup?: PluginSetup
  dashboard_suggestion?: DashboardSuggestion
  provenance: Provenance
  size_bytes: number
  /** ISO time, or empty when it isn't known. */
  updated: string
  /** The languages its text is translated into, English first. */
  languages?: Array<string>
  /** Described from a network catalog's words alone; inspect it before installing. */
  listing_only?: boolean
  github?: GithubRelease
  source?: PluginSource
  /** Public numbers from GitHub and release dates, as of a day. */
  stats?: PluginStats
  similar_to?: Array<SimilarPlugin>
  same_id_as?: SameIdPlugin
}

/** How an installed plugin is doing. */
export type PluginStatus = "running" | "starting" | "retrying" | "stopped" | "crashed" | "disabled" | "invalid" | "active"

/** What a plugin uses. */
export type PluginResources = {
  cpu_pct: number
  mem_bytes: number
  mem_limit_bytes: number
  restarts: number
  /** Host memory the plugin pins through its entities' state, and its budget (review H1). */
  state_bytes: number
  state_bytes_limit: number
  /** State writes refused by the rate limit or the budget. */
  writes_refused: number
  /** Service calls that missed their deadline. */
  call_timeouts: number
}

/** Why a newer release didn't install by itself. */
export type UpdateHeld = "review" | "not_official" | "auto_update_off" | "failed" | "pending" | "newer_runewatt"

/** A newer release an installed plugin can take from Runewatt's own catalogs. */
export type PluginUpdate = {
  /** What to inspect, plan and install (`id@version`). */
  ref: string
  version: string
  held: UpdateHeld
  /** The owner has to approve it: counted on the navigation. */
  needs_ok: boolean
  /** Why it waits, in the server's own words (English). */
  reason?: string
  /** What it asks for beyond what was approved, when that's why it waits. */
  changes?: ConsentDiff
}

/** An installed plugin: everything about its package, and how it's doing here. */
export type InstalledPlugin = {
  plugin_id: string
  status: PluginStatus
  /** It waits for its owner: settings it requires are empty, or its setup says so. */
  needs_setup: boolean
  /** The capabilities that were approved. */
  grants: Array<string>
  /** How many entities it has. */
  entities: number
  resources: PluginResources
  /** The settings it runs with, without its secrets. */
  config?: Record<string, unknown>
  /**
   * Which secret settings are set; they're never sent back. For a list of objects, one
   * `{field: set}` per entry, in the list's order.
   */
  config_secrets?: Record<string, boolean | Record<string, boolean>[]>
  /** The asker may not see the settings (`view_for` leaves them out and sets this). */
  config_hidden?: boolean
  last_error?: string
  /** Things the owner should look at, such as an entity id another plugin holds. */
  warnings: Array<string>
  /** Why the catalog revoked it, if it did. */
  revoked?: string
  update?: PluginUpdate
  /** Only for a package that can no longer be loaded (`invalid`). */
  package_sha256?: string
  /** `theme`: a theme pack, appearance only: no wasm, no permissions. */
  kind: 'plugin' | 'theme'
  theme_pack?: ThemePackSummary
  /** What to inspect, plan and install: `id@version`, or `github:owner/repo@version`. */
  ref: string
  id: string
  name: string
  version: string
  publisher: string
  summary: string
  category: PluginCategory
  tags: Array<string>
  capabilities: Array<CapabilityRequest>
  /** Left out where the package itself wasn't read (`listing_only`). */
  consent?: Consent
  /** The JSON Schema of its settings. */
  config_schema?: JsonSchema
  setup?: PluginSetup
  dashboard_suggestion?: DashboardSuggestion
  provenance: Provenance
  size_bytes: number
  /** ISO time, or empty when it isn't known. */
  updated: string
  /** The languages its text is translated into, English first. */
  languages?: Array<string>
  /** Described from a network catalog's words alone; inspect it before installing. */
  listing_only?: boolean
  github?: GithubRelease
  source?: PluginSource
  /** Public numbers from GitHub and release dates, as of a day. */
  stats?: PluginStats
  similar_to?: Array<SimilarPlugin>
  same_id_as?: SameIdPlugin
}

/** How a plugin is doing now, every couple of seconds (`runewatt/plugins/subscribe`). */
export type PluginStatsEvent = {
  plugin_id: string
  status: PluginStatus
  resources: PluginResources
  needs_setup: boolean
  last_error?: string
}

/** A release that waits for the owner's approval. */
export type HeldRelease = {
  id: string
  version: string
}

/** How many enabled plugins need their owner, and why. */
export type PluginAttention = {
  /** Waiting for setup. */
  setup: number
  /** Stopped working. */
  broken: number
  updates: Array<HeldRelease>
}

/** What needs the owner's attention, now and on change (`runewatt/plugins/attention`). */
export type Attention = {
  plugins: PluginAttention
}

/** One network catalog's state. */
export type RemoteCatalog = {
  configured: boolean
  name: string | null
  fresh: boolean
  stale: boolean
  signer: string | null
  /** Unix seconds. */
  generated_at: number | null
  expires_at: number | null
  /** How many plugins it lists. */
  plugins: number
  last_attempt: number | null
  problem: string | null
}

/** Runewatt's own catalog's state, and the community's. */
export type CatalogStatus = {
  community: RemoteCatalog
  configured: boolean
  name: string | null
  fresh: boolean
  stale: boolean
  signer: string | null
  /** Unix seconds. */
  generated_at: number | null
  expires_at: number | null
  /** How many plugins it lists. */
  plugins: number
  last_attempt: number | null
  problem: string | null
}

/** Who Runewatt is signed in to GitHub as, for private repositories. Never the token. */
export type GithubAccount = {
  signed_in: boolean
  login?: string
  /** `token`: one an admin pasted. */
  kind?: string
}

/** A newer release of a plugin installed from GitHub. */
export type GithubUpdate = {
  /** `owner/repo` */
  repo: string
  /** Release tags. */
  installed: string
  latest: string
}

/** A container registry Runewatt has a sign-in for. Never the token. */
export type RegistryAccount = {
  registry: string
  username: string
}

/**
 * Which worker a plugin runs in. Plugins share a worker only with plugins trusted as much, so
 * a plugin that escapes its sandbox reaches no more trusted plugin's grants or secrets.
 */
export type WorkerTier = "trusted" | "community" | "sideloaded"

/**
 * How the worker locked itself down (`ipc/lockdown.rs`), as it reports in `Hello`. Shown on
 * the Plugins page; the server trusts it only as far as a worker that hasn't been taken over
 * yet can be trusted, which is the moment it sends it.
 */
export type WorkerLockdown = {
  no_new_privs: boolean
  not_dumpable: boolean
  /** The kernel's Landlock ABI, 0 without Landlock. */
  landlock_abi: number
  /** No file can be opened. */
  landlock_fs: boolean
  /** No TCP port can be bound or connected to (ABI 4). */
  landlock_net: boolean
  /** No abstract Unix socket or process outside the worker can be reached (ABI 6). */
  landlock_scoped: boolean
  /** Why there's no Landlock, when there isn't. */
  landlock_error: string | null
  /** The seccomp allowlist is installed (the worker doesn't run without it). */
  seccomp: boolean
  /** It logs instead of killing (`RUNEWATT_PLUGIN_WORKER_SECCOMP=log`). */
  seccomp_log_only: boolean
}

/** A tier's plugin worker, for the Plugins page and logs. */
export type WorkerStatus = {
  /** The plugins it runs. */
  tier: WorkerTier
  /** A worker is up. */
  running: boolean
  /** Plugin instances in it now. */
  plugins: number
  pid: number | null
  /** How long the current worker has been up. */
  uptime_secs: number
  /** Workers started after the first, because one died. */
  restarts: number
  /** Why the last worker ended. */
  last_exit: string | null
  /** The worker process's resident memory, its plugins together (Linux). */
  rss_bytes: number | null
  /** How the running worker locked itself down. */
  lockdown: WorkerLockdown | null
  /**
   * The kernel memory cap the running worker is under (a cgroup v2 `memory.max`), shared by
   * every tier's worker.
   */
  memory_cap_bytes: number | null
  /** Why there's no cap, when there isn't. */
  memory_cap_error: string | null
  /** The memory charged to the running worker's cgroup, page cache included. */
  memory_used_bytes: number | null
  /** This tier's workers the kernel killed when the workers went over the cap. */
  oom_kills: number
}

/** The separate plugin process (Settings › Plugins › Runtime). */
export type PluginProcess = {
  /** The setting is on (as Runewatt started). */
  enabled: boolean
  /** Linux: the only place it works. */
  supported: boolean
  /** One per trust tier that has started; null while plugins run inside Runewatt. */
  workers: Array<WorkerStatus> | null
}

/** How a device was heard. */
export type FoundVia = "mdns" | "ssdp" | "usb" | "ble" | "probe" | "mqtt" | "http" | "host"

/** How a device can be pointed at the built-in broker. */
export type DeviceSetup = {
  /** `tasmota`: over its web API. */
  kind: 'tasmota'
  /** The broker it uses now (`host:port`), when it said. */
  broker?: string
  /** It has a web password, which is needed to set it up. */
  locked: boolean
}

/** A device a catalog plugin is for. */
export type FoundDevice = {
  via: FoundVia
  /** What the device calls itself, as it said it (untrusted text, made printable). */
  label: string
  /** Its address, port path or Bluetooth address. */
  address?: string
  /** Its own web page (`http://<address>/`). */
  page?: string
  /** Runewatt can point it at the built-in broker (`runewatt/plugins/setup_device`). */
  setup?: DeviceSetup
  /** Pointed at the built-in broker since the scan: it restarts and joins. */
  set_up?: boolean
}

/** A plugin the last scan found devices for. */
export type FoundPlugin = {
  plugin_id: string
  name: string
  installed: boolean
  devices: Array<FoundDevice>
}

/** What the last scan found (`runewatt/plugins/discovered`), one plugin suggested per device. */
export type Discovered = {
  enabled: boolean
  scanning: boolean
  /** Unix seconds; null before the first scan. */
  scanned_at: number | null
  found: Array<FoundPlugin>
}

/** What a host is, as far as what it announced tells. */
export type HostKind = "this" | "router" | "printer" | "camera" | "game" | "tv" | "speaker" | "media" | "storage" | "hub" | "light" | "smart" | "computer" | "personal" | "unknown"

/** The virtual network a host is on. */
export type HostNetwork = {
  kind: 'container' | 'vpn' | 'virtual'
  /** How it was told: by this machine's own interface, or by the MAC address. */
  evidence: 'interface' | 'mac'
  interface?: string
}

/** One thing a host advertises. */
export type HostService = {
  /** Heard by mDNS or SSDP. */
  via: FoundVia
  /**
   * The mDNS service type without `.local.` (`_airplay._tcp`), or the SSDP device or
   * service type (`urn:schemas-upnp-org:device:MediaRenderer:1`).
   */
  type: string
  /** Its instance name (mDNS) or friendly name (SSDP). */
  name?: string
  port?: number
  /** Its mDNS TXT record (model ids, firmware versions, …), at most 16 entries. */
  txt?: Record<string, string>
}

/** What a console or gaming PC said about itself. */
export type HostConsole = {
  address: string
  /** `playstation`, `xbox` or `steam`. */
  platform: 'playstation' | 'xbox' | 'steam'
  /** `PS4`, `PS5`, `Xbox`, `Steam Deck`, `Steam` (with its OS when it says). */
  model: string
  name?: string
  /** `on` or `standby`. */
  state: 'on' | 'standby'
  /** The game or app it's running, when it says. */
  playing?: string
  version?: string
  /** Its own id: PlayStation host id, Xbox Live ID, Steam instance id. */
  id?: string
  /** Steam: signed-in users; game running; screen locked; streaming. */
  users?: number
  in_game?: boolean
  locked?: boolean
  /** Steam: the computer's MAC addresses (`aa:bb:cc:dd:ee:ff`), for waking it. */
  macs?: Array<string>
}

/** One host on the network. */
export type NetworkHost = {
  address: string
  mac?: string
  /** Who made its network card, from the MAC address. */
  maker?: string
  /** Its MAC address is one it made up (phones and computers do, for privacy). */
  private_mac?: boolean
  /** What it calls itself (untrusted text, made printable). */
  name?: string
  /** Its mDNS host name or its name in DNS. */
  hostname?: string
  /** Maker and model, as it said them. */
  model?: string
  /** A guess at what it is. */
  kind: HostKind
  services: Array<HostService>
  /** The catalog plugins the last discovery scan found here. */
  plugins?: Array<string>
  page?: string
  /** A game console or Steam: what it said about itself (on or resting, what it's playing). */
  console?: HostConsole
  /** Virtual-network evidence, kept separate from the device's type. */
  network?: HostNetwork
}

/** Every host the last network scan heard (`runewatt/plugins/network`). */
export type NetworkView = {
  scanning: boolean
  /** Unix seconds; null before the first scan. */
  scanned_at: number | null
  hosts: Array<NetworkHost>
}

/** What a web server on an open port answered to `GET /`. */
export type PortHttp = {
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
export type OpenPort = {
  port: number
  /** What usually listens there (`HTTP`, `Telnet`). */
  usually: string
  /** What the service said first (printable, at most 200 characters). */
  greeting?: string
  http?: PortHttp
}

/** A closer look at one host (`runewatt/plugins/inspect_device`). */
export type Inspection = {
  host: NetworkHost
  ports: Array<OpenPort>
}

/** How far a plugin's setup is. */
export type SetupState = "installed" | "needs_setup" | "needs_pairing" | "connected" | "unavailable"

/** Sign in on another device: open `url`, enter `code`. */
export type SetupSignIn = {
  url: string
  code: string
  /** The address with the code in it, for a QR code. */
  url_complete?: string
  /** Seconds left when the server answered. */
  expires_in?: number
}

/** Something to do at the device itself, such as pressing its link button. */
export type SetupPrompt = {
  text: string
  /** Seconds left when the server answered. */
  expires_in?: number
}

/** A value the plugin found for one of its settings. */
export type ConfigChoice = {
  value: string
  label: string
  description?: string
}

/** Where a plugin's setup is (`runewatt/plugins/setup_status`). */
export type SetupStatus = {
  state: SetupState
  runtime: PluginStatus
  /** What is wrong or still to do, in the plugin's own words. */
  detail?: string
  /** Why the setup action that was just run failed. */
  action_error?: string
  authorization_url?: string
  sign_in?: SetupSignIn
  prompt?: SetupPrompt
  /** Values found for its settings, by setting. */
  config_choices?: { [key in string]: Array<ConfigChoice> }
}

export type UiFieldKind = "text" | "number" | "boolean"

export type UiField = {
  name: string
  label: string
  kind: UiFieldKind
}

/** A button on each search result. */
export type UiAction = {
  label: string
  service: string
}

export type UiComponent = {
  "type": "text"
  text: string
} | {
  "type": "button"
  label: string
  service: string
  data: Record<string, unknown>
} | {
  "type": "form"
  label: string
  service: string
  fields: Array<UiField>
} | {
  "type": "gallery"
  request: string
  job: string
  upload_begin: string
  upload_chunk: string
  pair: string
} | {
  "type": "search"
  label: string
  service: string
  actions: Array<UiAction>
}

/** A page a plugin adds to the app, in the viewer's language. */
export type PluginPage = {
  plugin_id: string
  plugin_name: string
  /** The package's digest: a call names it, so a page never acts for another version. */
  digest: string
  /** The entity an entity's page is about. */
  entity_id: string | null
  id: string
  title: string
  icon: string
  components: Array<UiComponent>
  /** page, entity, card; an entity-bound page requires an explicitly selected owned entity. */
  placements: ('page' | 'entity' | 'card')[]
  entity_domains: Array<string>
  requires_attribute?: string
  /** Exact service names, restricted to the plugin's own namespaces/entity domains. */
  services: Array<string>
}
