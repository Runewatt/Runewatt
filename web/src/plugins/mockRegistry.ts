import type { ConsentDiff, Discovered, FoundPlugin, InstalledPlugin, PluginUpdate, RegistryPlugin } from './types'
import { demoPackRegistry } from '@/dashboards/mock'

// Demo-mode catalog. Trust tiers are shown the way the real server reports them: "Verified
// build" only for keyless build provenance, "Signed by <key>" for trusted ed25519 keys, and
// manifest authorship only ever as a claim (v0.1 review L4 / F4).

const sha = (seed: string) => {
  let h = 0x811c9dc5
  let out = ''
  for (let round = 0; round < 8; round++) {
    for (const ch of seed + round) h = Math.imul(h ^ ch.charCodeAt(0), 0x01000193) >>> 0
    out += h.toString(16).padStart(8, '0')
  }
  return `sha256:${out}`
}

/** A day `days` before today, for demo stats that stay as fresh as the demo. */
const daysAgo = (days: number) => new Date(Date.now() - days * 86_400_000).toISOString()
const today = () => daysAgo(0).slice(0, 10)

export const MOCK_REGISTRY: RegistryPlugin[] = [
  {
    ref: 'ghcr.io/lumen-labs/runewatt-hue:1.4.0', id: 'hue', name: 'Philips Hue', version: '1.4.0', publisher: 'lumen-labs',
    summary: 'Hue lights, rooms, scenes and sensors, with live updates and button or dial actions for automations.',
    dashboard_suggestion: { title: 'Lighting', icon: 'mdi:lightbulb-group', sections: [{ title: 'Your lights', icon: 'mdi:lightbulb-group', domains: ['light'], keywords: [] }] },
    category: 'lights', size_bytes: 1_840_000, updated: '2026-11-12',
    capabilities: [
      { id: 'entities:write', justification: 'Each Hue light, room and scene becomes an entity.' },
      { id: 'net:mdns', scope: ['_hue._tcp'], justification: 'Finds your Hue Bridge automatically.' },
      { id: 'net:lan', scope: ['Hue Bridge (port 443)'], justification: 'Talks to the bridge’s local API.' },
      { id: 'storage:kv', justification: 'Remembers the bridge pairing key.' },
    ],
    provenance: { tier: 'verified', verified: true, signed: false, source_repo: 'github.com/lumen-labs/runewatt-hue', workflow: '.github/workflows/release.yml', commit: '9f3c2ab', transparency_log_index: 148_220_913, digest: sha('hue') },
    consent: { domains: ['hue'], entity_domains: [{ domain: 'light', sensitive: false }, { domain: 'scene', sensitive: false }, { domain: 'sensor', sensitive: false }], network_allow: [], allow_insecure_http: false, memory_mb: 32, storage_kb: 64 },
  },
  {
    ref: 'ghcr.io/runewatt-community/open-meteo:0.9.2', id: 'open_meteo', name: 'Open-Meteo weather', version: '0.9.2', publisher: 'Runewatt community',
    summary: 'Free hourly forecasts and current conditions for your home’s location. No account needed.',
    category: 'weather', size_bytes: 610_000, updated: '2026-10-30',
    capabilities: [
      { id: 'entities:write', justification: 'Creates a weather entity and a few sensors.' },
      { id: 'network:http', scope: ['api.open-meteo.com'], justification: 'Downloads the forecast.' },
      { id: 'timers', justification: 'Refreshes the forecast every 15 minutes.' },
    ],
    provenance: { tier: 'signed', verified: false, signed: true, signer: 'Runewatt community', claimed_author: 'runewatt-community', claimed_repo: 'github.com/runewatt-community/open-meteo', digest: sha('meteo') },
    consent: { domains: ['open_meteo'], entity_domains: [{ domain: 'weather', sensitive: false }, { domain: 'sensor', sensitive: false }], network_allow: ['api.open-meteo.com'], allow_insecure_http: false, memory_mb: 16, storage_kb: 64 },
  },
  {
    ref: 'ghcr.io/voltwise/runewatt-energy:2.1.0', id: 'energy_tariffs', name: 'Energy tariffs', version: '2.1.0', publisher: 'Catalog listing',
    summary: 'Time-of-use electricity prices and a cost sensor for your whole-home power meter.',
    category: 'energy', size_bytes: 920_000, updated: '2026-11-03',
    capabilities: [
      { id: 'entities:write', justification: 'Adds price and cost sensors.' },
      { id: 'entities:read', scope: ['sensor.home_power'], justification: 'Reads your power meter to calculate cost.' },
      { id: 'network:http', scope: ['api.voltwise.io'], justification: 'Fetches tomorrow’s prices.' },
      { id: 'secrets:read', scope: ['voltwise_api_key'], justification: 'Signs in to your utility account.', optional: true },
    ],
    provenance: { tier: 'community', verified: false, signed: false, claimed_author: 'Voltwise Energy Ltd', claimed_repo: 'github.com/voltwise/runewatt-energy', digest: sha('energy') },
  },
  // Community catalog plugins (demo data: made-up repositories under demo-* owners). Built by the
  // repository each names, with the public numbers the daily crawl read from GitHub.
  {
    ref: 'io.github.demo-nightjar.away-mode@0.3.1', id: 'io.github.demo-nightjar.away-mode', name: 'Away mode', version: '0.3.1', publisher: 'github.com/demo-nightjar',
    summary: 'Makes the house look lived-in while you travel by replaying last week’s lighting pattern.',
    category: 'security', size_bytes: 380_000, updated: '2026-09-18',
    capabilities: [
      { id: 'entities:read', scope: ['light.*'], justification: 'Learns when your lights are normally on.' },
      { id: 'services:call', scope: ['light.turn_on', 'light.turn_off'], justification: 'Switches lights while you are away.' },
      { id: 'events:subscribe', scope: ['state_changed'], justification: 'Records the lighting pattern.' },
      { id: 'timers', justification: 'Schedules the replay.' },
    ],
    provenance: { tier: 'repo', label: 'Built by github.com/demo-nightjar/away-mode (checked at install)', verified: false, signed: false, source_repo: 'github.com/demo-nightjar/away-mode', github_repo: 'github.com/demo-nightjar/away-mode', workflow: '.github/workflows/release.yml', claimed_repo: 'github.com/demo-nightjar/away-mode', digest: sha('away') },
    source: { repo: 'demo-nightjar/away-mode', repo_id: 901_000_101 },
    stats: { stars: 1_240, forks: 37, downloads: 8_620, latest_release_at: daysAgo(3), pushed_at: daysAgo(2), as_of: today() },
    consent: { domains: ['away_mode'], entity_domains: [{ domain: 'switch', sensitive: false }], network_allow: [], allow_insecure_http: false, memory_mb: 16, storage_kb: 256 },
  },
  {
    ref: 'io.github.demo-tidewater.pool-pump@1.2.0', id: 'io.github.demo-tidewater.pool-pump', name: 'Pool pump scheduler', version: '1.2.0', publisher: 'github.com/demo-tidewater',
    summary: 'Runs the pool pump when power is cheapest, long enough to turn the water over each day.',
    category: 'energy', size_bytes: 290_000, updated: '2026-12-01',
    capabilities: [
      { id: 'entities:read', scope: ['sensor.electricity_price'], justification: 'Reads the price forecast.' },
      { id: 'services:call', scope: ['switch.turn_on', 'switch.turn_off'], justification: 'Switches the pump.' },
      { id: 'timers', justification: 'Plans the day’s runs.' },
    ],
    provenance: { tier: 'repo', label: 'Built by github.com/demo-tidewater/pool-pump (checked at install)', verified: false, signed: false, source_repo: 'github.com/demo-tidewater/pool-pump', github_repo: 'github.com/demo-tidewater/pool-pump', workflow: '.github/workflows/release.yml', digest: sha('pool') },
    source: { repo: 'demo-tidewater/pool-pump', repo_id: 901_000_202, fork_of: 'demo-sam/pool-pump' },
    stats: { stars: 18, forks: 2, downloads: 412, latest_release_at: daysAgo(12), pushed_at: daysAgo(12), as_of: today() },
  },
  {
    ref: 'io.github.demo-lampwright.hue-lights@0.1.0', id: 'io.github.demo-lampwright.hue-lights', name: 'Philips Hue', version: '0.1.0', publisher: 'github.com/demo-lampwright',
    summary: 'Hue lights over the bridge’s local API.',
    category: 'lights', size_bytes: 510_000, updated: '2026-07-14',
    capabilities: [
      { id: 'entities:write', justification: 'Each Hue light becomes an entity.' },
      { id: 'net:lan', scope: ['Hue Bridge (port 443)'], justification: 'Talks to the bridge.' },
    ],
    provenance: { tier: 'repo', label: 'Built by github.com/demo-lampwright/hue-lights (checked at install)', verified: false, signed: false, source_repo: 'github.com/demo-lampwright/hue-lights', github_repo: 'github.com/demo-lampwright/hue-lights', workflow: '.github/workflows/release.yml', digest: sha('lampwright') },
    source: { repo: 'demo-lampwright/hue-lights', repo_id: 901_000_303, archived: true },
    stats: { stars: 3, downloads: 41, latest_release_at: daysAgo(152), pushed_at: daysAgo(150), as_of: today() },
    similar_to: [{ id: 'hue', name: 'Philips Hue' }],
  },
  {
    ref: 'ghcr.io/zz-tinker/everything-bridge:0.0.7', id: 'everything_bridge', name: 'Everything bridge', version: '0.0.7', publisher: 'Unverified publisher',
    summary: 'Mirrors every entity to an MQTT broker of your choice.',
    category: 'utility', size_bytes: 2_400_000, updated: '2026-08-02',
    capabilities: [
      { id: 'entities:read', justification: 'Mirrors everything.' },
      { id: 'services:call', justification: 'Lets MQTT commands control the house.' },
      { id: 'net:lan', justification: 'Connects to your broker.' },
    ],
    provenance: { tier: 'sideloaded', verified: false, signed: false, claimed_author: 'zz-tinker', digest: sha('everything') },
  },
  {
    ref: 'ghcr.io/runewatt-community/zigbee-serial:1.0.0', id: 'zigbee', name: 'Zigbee coordinator', version: '1.0.0', publisher: 'runewatt-community',
    summary: 'Pair Zigbee sensors, bulbs and switches through a USB coordinator stick.',
    category: 'utility', size_bytes: 3_100_000, updated: '2026-11-20',
    capabilities: [
      { id: 'entities:write', justification: 'Each paired device becomes entities.' },
      { id: 'dev:serial', scope: ['usb:10c4:ea60'], justification: 'Talks to the coordinator stick.' },
      { id: 'services:register', justification: 'Adds “permit join” and “remove device” actions.' },
      { id: 'storage:kv', justification: 'Stores the network key and device table.' },
    ],
    provenance: { tier: 'verified', verified: true, signed: false, source_repo: 'github.com/runewatt-community/zigbee-serial', workflow: '.github/workflows/release.yml', commit: 'a1b2c3d', transparency_log_index: 149_001_550, digest: sha('zigbee') },
    consent: { domains: ['zigbee'], entity_domains: [{ domain: 'light', sensitive: false }, { domain: 'sensor', sensitive: false }, { domain: 'binary_sensor', sensitive: false }, { domain: 'switch', sensitive: false }, { domain: 'lock', sensitive: true }, { domain: 'cover', sensitive: true }], network_allow: [], allow_insecure_http: false, memory_mb: 64, storage_kb: 1024 },
  },
  // Theme packs (appearance only): the official packs from plugins/themes.
  ...demoPackRegistry(),
]

/** Newer releases in the demo's catalog than the ones installed. Philips Hue 1.5.0 adds Hue Sync boxes, and asks
 *  for more than was approved, so it waits for the owner's OK as the real server holds such an update. */
export const MOCK_UPDATES: RegistryPlugin[] = (() => {
  const hue = MOCK_REGISTRY.find((p) => p.id === 'hue')!
  return [{
    ...hue, ref: 'ghcr.io/lumen-labs/runewatt-hue:1.5.0', version: '1.5.0', updated: '2026-12-11', size_bytes: 1_910_000,
    summary: 'Hue lights, rooms, scenes and sensors, with live updates and button or dial actions for automations. Now with Hue Sync boxes.',
    capabilities: [
      ...hue.capabilities,
      { id: 'lan:discover:ssdp', capability: 'lan:discover:ssdp:hue-sync', scope: ['Hue Sync'], risk: 'low', justification: 'Finds your Hue Sync box.' },
      { id: 'lan:http', capability: 'lan:http:{config.sync_box}', scope: ['{config.sync_box}'], risk: 'review', justification: 'Switches the Sync box between video, music and game modes.' },
      { id: 'lan:wol', capability: 'lan:wol:{config.sync_box_mac}', scope: ['{config.sync_box_mac}'], risk: 'low', justification: 'Wakes the Sync box from standby.' },
    ],
    provenance: { ...hue.provenance, commit: '5d81e07', transparency_log_index: 152_330_118, digest: sha('hue@1.5.0') },
    consent: { ...hue.consent!, entity_domains: [...hue.consent!.entity_domains, { domain: 'select', sensitive: false }] },
  }]
})()

/** What an update in MOCK_UPDATES asks for beyond the installed release, as `runewatt/plugins/plan` says it. */
export function mockUpdateDiff(next: RegistryPlugin, installed: RegistryPlugin): ConsentDiff {
  const had = new Set(installed.capabilities.map((c) => c.capability ?? c.id))
  const added = next.capabilities.filter((c) => !had.has(c.capability ?? c.id))
  const word = { low: 'Low', review: 'Review', high: 'High' } as const
  const oldDomains = new Set(installed.consent?.entity_domains.map((d) => d.domain))
  const domains = (next.consent?.entity_domains ?? []).filter((d) => !oldDomains.has(d.domain)).map((d) => d.domain)
  const new_capabilities = added.map((c) => ({ capability: c.capability ?? c.id, risk: c.risk ?? 'review', justification: c.justification, id: c.id, scope: c.scope ?? [] }))
  return {
    new_capabilities, removed_capabilities: [], network_allow_added: [], insecure_http_enabled: false, domains_added: [],
    entity_domains_added: domains, sensitive_entity_domains_added: [],
    summary: [...new_capabilities.map((c) => `new capability ${c.capability} (${word[c.risk]})`), ...(domains.length ? [`may create entities in ${domains.join(', ')}`] : [])],
    max_risk: new_capabilities.some((c) => c.risk === 'high') ? 'high' : 'review',
  }
}

const newer = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true }) > 0

/** The newer release in the demo's catalog an installed plugin can take (`update` on runewatt/plugins/list). */
export function mockUpdateFor(p: InstalledPlugin): PluginUpdate | undefined {
  const next = MOCK_UPDATES.find((u) => u.id === p.id)
  if (!next || !newer(next.version, p.version)) return undefined
  const changes = mockUpdateDiff(next, p)
  return { ref: next.ref, version: next.version, held: 'review', needs_ok: true, reason: `it asks for ${changes.summary.join('; ')}`, changes }
}

const MB = 1024 * 1024

export function initialInstalled(): InstalledPlugin[] {
  const find = (id: string) => MOCK_REGISTRY.find((p) => p.id === id)!
  return [
    { ...find('hue'), plugin_id: 'hue', status: 'running', grants: find('hue').capabilities.map((c) => c.id), entities: 9,
      config_schema: { type: 'object', properties: { host: { type: 'string', title: 'Bridge address', description: 'Like 192.168.1.20. Leave empty to find the bridge on its own.' } } }, config: {}, resources: { cpu_pct: 0.4, mem_bytes: 6.2 * MB, mem_limit_bytes: 32 * MB, restarts: 0 } },
    // Its weather service didn't answer when it started: it waits and tries again (not a crash).
    { ...find('open_meteo'), plugin_id: 'open_meteo', status: 'retrying', grants: find('open_meteo').capabilities.map((c) => c.id), entities: 4, resources: { cpu_pct: 0, mem_bytes: 0, mem_limit_bytes: 16 * MB, restarts: 0 }, last_error: 'init failed: unavailable: request failed: api.open-meteo.com didn’t answer' },
    { ...find('runewatt.theme_linen'), plugin_id: 'runewatt.theme_linen', status: 'active', grants: [], entities: 0, resources: { cpu_pct: 0, mem_bytes: 0, mem_limit_bytes: 0, restarts: 0 } },
    // Installed from GitHub, one release behind.
    (() => {
      const p = mockGithubPlugin('sam', 'pool-pump', '1.0.0')
      return { ...p, plugin_id: p.id, status: 'running' as const, grants: p.capabilities.map((c) => c.id), entities: 2, resources: { cpu_pct: 0.1, mem_bytes: 1.9 * MB, mem_limit_bytes: 16 * MB, restarts: 0 } }
    })(),
    // Installed, but its account number isn't entered yet: waiting for setup, not crashed.
    { ...find('energy_tariffs'), plugin_id: 'energy_tariffs', status: 'crashed', needs_setup: true, grants: find('energy_tariffs').capabilities.filter((c) => !c.optional).map((c) => c.id), entities: 0,
      config_schema: { type: 'object', required: ['account'], properties: { account: { type: 'string', title: 'Account number', description: 'From your Voltwise bill.' } } }, config: {},
      resources: { cpu_pct: 0, mem_bytes: 0, mem_limit_bytes: 16 * MB, restarts: 0 }, last_error: 'not set up yet: "account" is a required property' },
    { ...find('zigbee'), plugin_id: 'zigbee', status: 'crashed', grants: find('zigbee').capabilities.map((c) => c.id), entities: 14, resources: { cpu_pct: 0, mem_bytes: 0, mem_limit_bytes: 64 * MB, restarts: 3 }, last_error: 'serial: /dev/ttyUSB0 not found. Plug in the coordinator stick, then restart the plugin.' },
    // The server wants a token: setup shows a code to enter at plex.tv/link (see DEMO_SIGN_IN).
    { ...official('plex', 'Plex', '0.1.0', 'media', 'What each Plex app is playing, with remote control, and how much each library holds.'), plugin_id: 'runewatt.plex', status: 'running', needs_setup: true,
      grants: ['lan:udp-multicast:239.0.0.250:32414', 'lan:http:{discovered}', 'network:http'], entities: 1,
      setup: { instructions: 'Plex is found on the network by itself. If a server wants a token, a code appears here: open plex.tv/link on any phone or computer signed in to your Plex account, and enter the code. This page turns to Connected by itself. Or paste a token in the settings.',
        status_entity: { domain: 'sensor', unique_id: 'connection' }, test_service: 'plex.test_connection',
        actions: [{ service: 'plex.sign_in', title: 'Get a new code', description: 'Show a fresh code for plex.tv/link, if the last one ran out.' }] },
      config_schema: { type: 'object', additionalProperties: false, properties: {
        hosts: { type: 'array', items: { type: 'string' }, title: 'Addresses (optional; Plex is found on the network)', description: 'Like 192.168.1.5 (port 32400 is assumed) or plex.lan:32400.' },
        discover: { type: 'boolean', default: true, title: 'Find Plex on the network' },
        token: { type: 'string', format: 'password', title: 'Plex token (instead of signing in)', description: 'Only if you’d rather not sign in with a code. Leave empty if the server lets Runewatt’s address in without one.' },
        poll_seconds: { type: 'integer', default: 5, minimum: 2, title: 'Poll every (seconds)' } } },
      config: {}, config_secrets: { token: false }, resources: { cpu_pct: 0.1, mem_bytes: 2.4 * MB, mem_limit_bytes: 32 * MB, restarts: 0 } },
    // Its account isn't entered yet: the plugin said so when it started.
    { ...official('ecobee', 'ecobee', '0.1.2', 'climate', 'ecobee thermostats and their room sensors, through your ecobee account.'), plugin_id: 'runewatt.ecobee', status: 'retrying', needs_setup: true,
      grants: ['network:http'], entities: 0,
      config_schema: { type: 'object', additionalProperties: false, properties: {
        username: { type: 'string', title: 'ecobee account e-mail' },
        password: { type: 'string', format: 'password', title: 'Password' },
        refresh_token: { type: 'string', format: 'password', title: 'Refresh token (instead of e-mail and password)' },
        poll_seconds: { type: 'integer', default: 180, minimum: 60, title: 'Poll every (seconds)' } } },
      config: {}, config_secrets: { password: false, refresh_token: false }, resources: { cpu_pct: 0, mem_bytes: 0, mem_limit_bytes: 32 * MB, restarts: 0 },
      last_error: 'init failed: invalid: not set up yet: enter your ecobee account\'s email and password in the plugin\'s settings' },
  ]
}

/** An official plugin from this repository, for the demo's installed list. */
function official(id: string, name: string, version: string, category: RegistryPlugin['category'], summary: string): RegistryPlugin {
  return {
    ref: `ghcr.io/runewatt/${id}:${version}`, id: `runewatt.${id}`, name, version, publisher: 'Runewatt', summary, category, size_bytes: 700_000, updated: '2026-12-13',
    capabilities: [{ id: 'entities:write', justification: 'Each device becomes entities.' }],
    provenance: { tier: 'verified', verified: true, signed: false, source_repo: 'github.com/Runewatt/Runewatt', workflow: '.github/workflows/plugins.yml', commit: '55b5136', transparency_log_index: 151_220_004, digest: sha(id) },
  }
}

/** Demo mode's sign-in step: Plex's code, good for 15 minutes from when the demo starts. */
export const DEMO_SIGN_IN = { plugin_id: 'runewatt.plex', url: 'https://plex.tv/link', code: 'A1B2', lasts_ms: 15 * 60_000,
  detail: 'Plex at http://192.168.1.80:32400 wants you to sign in: open plex.tv/link and enter the code A1B2 within 15 minutes. Or paste a token in the settings.' }

/** The latest release of every repository in demo mode. */
export const MOCK_GITHUB_LATEST = '1.1.0'

/** Demo mode's "Install from GitHub": any repository has a release built by its own workflow. */
export function mockGithubPlugin(owner: string, name: string, version = MOCK_GITHUB_LATEST): RegistryPlugin {
  const repo = `${owner}/${name}`
  const pretty = name.replace(/^runewatt-/, '').replace(/[-_]+/g, ' ')
  return {
    ref: `github:${repo}@${version}`, id: `com.github.${owner}.${name}`.toLowerCase().replace(/[^a-z0-9.]/g, '_'), name: pretty.charAt(0).toUpperCase() + pretty.slice(1), version, publisher: 'Unverified publisher',
    summary: `A plugin from github.com/${repo}.`,
    category: 'utility', size_bytes: 420_000, updated: '2026-11-29',
    capabilities: [
      { id: 'entities:write', justification: 'Each device becomes an entity.' },
      { id: 'net:lan', scope: ['the device (port 80)'], justification: 'Talks to the device on your network.' },
    ],
    provenance: { tier: 'repo', verified: false, signed: false, source_repo: `github.com/${repo}`, github_repo: `github.com/${repo}`, workflow: '.github/workflows/release.yml', commit: '4f2c9e1', transparency_log_index: 151_004_277, digest: sha(`${repo}@${version}`) },
    consent: { domains: [name.replace(/\W/g, '_')], entity_domains: [{ domain: 'switch', sensitive: false }], network_allow: [], allow_insecure_http: false, memory_mb: 16, storage_kb: 64 },
    github: { repo, tag: `v${version}`, file: `${name}-${version}.rwp` },
    source: { repo },
  }
}

/** Demo mode's devices found on the network: the Hue Bridge (installed) and a Zigbee stick. */
export function mockDiscovered(installed: string[]): Discovered {
  const found: FoundPlugin[] = [
    { plugin_id: 'hue', name: 'Philips Hue', installed: false, devices: [{ via: 'mdns', label: 'Hue Bridge - 1A2B3C', address: '192.168.1.20' }] },
    { plugin_id: 'zigbee', name: 'Zigbee coordinator', installed: false, devices: [{ via: 'usb', label: 'Sonoff Zigbee 3.0 USB Dongle Plus', address: '/dev/ttyUSB0' }] },
    { plugin_id: 'everything_bridge', name: 'Everything bridge', installed: false, devices: [{ via: 'mdns', label: 'Mosquitto on nas', address: '192.168.1.5' }] },
  ]
  return { enabled: true, scanning: false, scanned_at: Math.floor(Date.now() / 1000) - 600, found: found.map((f) => ({ ...f, installed: installed.includes(f.plugin_id) })) }
}
