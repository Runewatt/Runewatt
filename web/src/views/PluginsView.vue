<script setup lang="ts">
import { officialPluginId } from '@/plugins/identity'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { RouterLink, useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { errorText, missingSettings, setupNote } from '@/plugins/errorText'
import { NEW_PLUGINS } from '@/news'
import CapabilitySheet from '@/components/plugins/CapabilitySheet.vue'
import FoundDeviceList from '@/components/plugins/FoundDeviceList.vue'
import NetworkPanel from '@/components/plugins/NetworkPanel.vue'
import { useNetwork } from '@/stores/network'
import { networkRows } from '@/plugins/networkGroups'
import { filterNetworkHosts } from '@/plugins/networkSearch'
import ProvenanceBlock from '@/components/plugins/ProvenanceBlock.vue'
import PluginStatsLine from '@/components/plugins/PluginStatsLine.vue'
import PluginVersion from '@/components/plugins/PluginVersion.vue'
import PluginLogs from '@/components/plugins/PluginLogs.vue'
import Sheet from '@/components/Sheet.vue'
import ThemePackPreview from '@/components/plugins/ThemePackPreview.vue'
import RegistryAccounts from '@/components/plugins/RegistryAccounts.vue'
import { usePlugins } from '@/stores/plugins'
import { usePluginUpdates } from '@/stores/pluginUpdates'
import { useHass } from '@/stores/hass'
import type { ConsentDiff, FoundPlugin, GithubAccount, InstalledPlugin, PluginStatus, RegistryPlugin, WorkerStatus, WorkerTier } from '@/plugins/types'
import { capabilityInfo, riskOf } from '@/plugins/types'
import { cap } from '@/utils/entity'
import { aroundLink, locale, slotted, t, type Key } from '@/i18n'
import { vRoving } from '@/composables/roving'
import { useBusy, vBusy } from '@/composables/busy'
import { useToasts } from '@/stores/toasts'

const plugins = usePlugins()
const hass = useHass()
/** What's being done on the server for a button on this page, so the button shows it the moment it's pressed. */
const busy = useBusy()
const route = useRoute()
const router = useRouter()
// What's installed and the catalog to browse for more, each split into plugins and theme packs.
// ?browse opens the catalog, and ?browse=theme opens it on theme packs (the dashboard theme picker links there).
// ?network opens the Network tab: everything on the network, plugin or not.
const tab = ref<'installed' | 'browse' | 'network'>('installed')
const network = useNetwork()
const kind = ref<'plugins' | 'themes'>(route.query.browse === 'theme' ? 'themes' : 'plugins')
const onlyThemes = computed(() => kind.value === 'themes')
const isTheme = (p: RegistryPlugin) => p.kind === 'theme' || p.category === 'theme'
const q = ref('')
const matchingNetwork = computed(() => filterNetworkHosts(networkRows(network.view?.hosts ?? []), q.value, id =>
  [...plugins.installed, ...plugins.results].find(p => officialPluginId(p.id) === officialPluginId(id))?.name ?? id))
const words = computed(() => q.value.trim().toLowerCase().split(/\s+/).filter(Boolean))
/** Use the same immediate search for installed items and the complete loaded catalog. */
const matches = (p: RegistryPlugin) => {
  if (!words.value.length) return true
  const hay = [p.name, p.id, p.publisher, p.summary, p.category, ...(p.tags ?? [])].join(' ').toLowerCase()
  return words.value.every((w) => hay.includes(w))
}
const installedPlugins = computed(() => plugins.installed.filter((p) => !isTheme(p) && matches(p)))
const installedThemes = computed(() => plugins.installed.filter((p) => isTheme(p) && matches(p)))
/** Installed plugins and theme packs with an update from Runewatt's catalogs; the Updates chip lists only them. */
const withUpdates = computed(() => plugins.installed.filter((p) => p.update && matches(p)))
const onlyUpdates = ref(false)
const listed = computed(() => onlyUpdates.value ? withUpdates.value : onlyThemes.value ? installedThemes.value : installedPlugins.value)
const catalogMatches = computed(() => plugins.results.filter(matches))
const catalogPlugins = computed(() => catalogMatches.value.filter((p) => !isTheme(p)))
const catalogThemes = computed(() => catalogMatches.value.filter(isTheme))
const shown = computed(() => onlyThemes.value ? catalogThemes.value : catalogPlugins.value)
/** A tag on a card searches for it in the catalog, among plugins or theme packs like it. */
function searchTag(tag: string, p: RegistryPlugin) {
  q.value = tag
  kind.value = isTheme(p) ? 'themes' : 'plugins'
  tab.value = 'browse'
}
const logPlugin = ref<InstalledPlugin | null>(null)
function openLogs(p: InstalledPlugin) { logPlugin.value = p }
const capsFor = (p: RegistryPlugin) => [...new Map(p.capabilities.map((c) => [capabilityInfo(c.id).title, c])).values()]
/** A card's tags, without the ones it already says: in the catalog the category is the card's eyebrow. */
const tagsFor = (p: RegistryPlugin, catalog = false) =>
  [...new Set(p.tags ?? [p.category])].filter((x) => x !== 'utility' && x !== 'theme' && !(catalog && x === p.category)).slice(0, 6)

const sheet = ref<{
  plugin: RegistryPlugin | InstalledPlugin
  mode: 'install' | 'edit'
  diff?: ConsentDiff | null
  /** Reviewing an installed plugin's update: which one, the version it replaces and the grants to start from. */
  upgrade?: { pluginId: string; from: string; grants: string[] }
} | null>(null)

// An update from Runewatt's own catalogs: held for the owner's OK when it asks for more than was approved (or isn't
// Runewatt's own), or just available when automatic updates are off. Review update opens the consent sheet on what
// changed; Not now keeps it on the card but stops counting it on the navigation.
const later = usePluginUpdates()
const reviewing = ref('')
/** Updates that need the owner's OK and haven't been put off: the banner's count. */
const needsOk = computed(() => plugins.installed.filter((p) => p.update?.needs_ok && !later.putOffNow(p.plugin_id, p.update.version)))
async function reviewUpdate(p: InstalledPlugin) {
  if (!p.update || reviewing.value) return
  reviewing.value = p.plugin_id
  try {
    const prepared = await plugins.prepareUpdate(p)
    if (prepared) sheet.value = { plugin: prepared.plugin, mode: 'install', diff: prepared.diff, upgrade: { pluginId: p.plugin_id, from: p.version, grants: prepared.grants } }
  } finally {
    reviewing.value = ''
  }
}
function putOff() {
  const up = sheet.value?.upgrade
  if (up && sheet.value) {
    later.putOff(up.pluginId, sheet.value.plugin.version)
    useToasts().push(t('pv.upd_later', { name: sheet.value.plugin.name }))
  }
  sheet.value = null
}
/** The banner's button: the one update, or the list of them. */
function showUpdates() {
  if (needsOk.value.length === 1) void reviewUpdate(needsOk.value[0]!)
  else {
    q.value = ''
    onlyUpdates.value = true
  }
}
const UPDATE_HINT: Record<NonNullable<InstalledPlugin['update']>['held'], Key> = {
  review: 'pv.upd_h_review',
  not_official: 'pv.upd_h_not_official',
  auto_update_off: 'pv.upd_h_off',
  failed: 'pv.upd_h_failed',
  pending: 'pv.upd_h_pending',
  newer_runewatt: 'pv.upd_h_newer',
}
function updateHint(p: InstalledPlugin): string {
  const u = p.update!
  return t(UPDATE_HINT[u.held] ?? 'pv.upd_h_off', { reason: u.reason ?? '' })
}

/** Open the install sheet with the real manifest (network listings are inspected first) and,
 *  for an upgrade, the consent diff. */
async function openInstall(p: RegistryPlugin) {
  await busy.run(`open:${p.id}`, async () => {
    const prepared = await plugins.prepare(p)
    if (prepared) sheet.value = { plugin: prepared.plugin, mode: 'install', diff: prepared.diff }
  })
}

// Where plugins come from besides the catalog, in a sheet of their own: GitHub repositories
// (what's been installed from them, and looking up another) and private registries.
const sourcesOpen = ref(false)
const fromGithubInstalled = computed(() => plugins.installed.filter((p) => p.github))
/** `owner/repo`, as GitHub knows it. */
const repoName = (repo: string) => `github.com/${repo}`

// Install from GitHub: a repository (or release link) whose release has a .rwp.
const repo = ref('')
const looking = ref(false)
async function fromGithub() {
  const source = repo.value.trim()
  if (!source || looking.value) return
  looking.value = true
  try {
    const p = await plugins.fromGithub(source)
    if (p) await openInstall(p)
    if (sheet.value) sourcesOpen.value = false
  } finally {
    looking.value = false
  }
}

// A newer release of a plugin installed from GitHub: looked up like a new install, so the
// sheet shows what it was built by and what changes.
const updating = ref('')
async function updateFromGithub(p: InstalledPlugin) {
  const u = plugins.githubUpdates[p.id]
  if (!u || updating.value) return
  updating.value = p.id
  try {
    const found = await plugins.fromGithub(u.repo)
    if (found) await openInstall(found)
  } finally {
    updating.value = ''
  }
}

// The GitHub sign-in for private repositories (admins only: null hides it).
const account = ref<GithubAccount | null>(null)
const token = ref('')
const signingIn = ref(false)
async function githubSignIn() {
  const t = token.value.trim()
  if (!t || signingIn.value) return
  signingIn.value = true
  try {
    const a = await plugins.githubSignIn(t)
    if (a) {
      account.value = a
      token.value = ''
    }
  } finally {
    signingIn.value = false
  }
}
async function githubSignOut() {
  const a = await busy.run('gh-sign-out', () => plugins.githubSignOut())
  if (a) account.value = a
}

let ready = false
let routeEpoch = 0
let alive = true
async function revealRoute() {
  const epoch = ++routeEpoch
  tab.value = route.query.network !== undefined ? 'network' : route.query.browse !== undefined || route.query.plugin ? 'browse' : 'installed'
  kind.value = route.query.browse === 'theme' ? 'themes' : 'plugins'
  // A link can start a search (Energy's "Find plugins" asks for energy).
  q.value = typeof route.query.q === 'string' ? route.query.q.slice(0, 80) : ''
  onlyUpdates.value = false
  sheet.value = null
  // ?update=<id> (from the Updates panel): review that plugin's update.
  const upd = route.query.update
  if (typeof upd === 'string') {
    if (!ready) return
    const p = plugins.installed.find((x) => officialPluginId(x.plugin_id) === officialPluginId(upd))
    if (p?.update) {
      kind.value = isTheme(p) ? 'themes' : 'plugins'
      await reviewUpdate(p)
    } else onlyUpdates.value = true
    return
  }
  // ?logs=<id> (from Settings › Logs and Health): that plugin's own log.
  const logs = route.query.logs
  if (typeof logs === 'string') {
    if (!ready) return
    const p = plugins.installed.find((x) => officialPluginId(x.id) === officialPluginId(logs))
    if (p) openLogs(p)
    return
  }
  const id = route.query.plugin
  if (!ready || typeof id !== 'string') return
  const installed = plugins.installed.find(p => officialPluginId(p.id) === officialPluginId(id))
  if (installed) {
    sheet.value = { plugin: installed, mode: 'edit' }
    return
  }
  await plugins.search('')
  if (!alive || epoch !== routeEpoch) return
  const plugin = plugins.results.find(p => officialPluginId(p.id) === officialPluginId(id))
  if (!plugin) { useToasts().push(t('pv.link_missing'), 'error'); return }
  const prepared = await plugins.prepare(plugin)
  if (!alive || epoch !== routeEpoch) return
  if (prepared) sheet.value = { plugin: prepared.plugin, mode: 'install', diff: prepared.diff }
}
watch(() => route.fullPath, () => { void revealRoute() }, { immediate: true })
onBeforeUnmount(() => { alive = false; routeEpoch++ })
let loadEpoch = 0
async function refreshPage() {
  const epoch = ++loadEpoch
  ready = false
  routeEpoch++
  await plugins.refresh()
  await plugins.search('')
  if (!alive || epoch !== loadEpoch) return
  ready = true
  if (route.query.plugin || route.query.update || route.query.logs) await revealRoute()
  account.value = await plugins.githubAccount()
}
onMounted(refreshPage)

// The plugin process: its memory and uptime change, and it may have started again.
const proc = computed(() => plugins.process)
const workers = computed(() => proc.value?.workers ?? null)
/** The lockdown and the memory cap are the same for every tier's process: shown once, from a running one. */
const lead = computed(() => workers.value?.find((w) => w.running) ?? workers.value?.[0] ?? null)
const memoryUsed = computed(() => (workers.value ?? []).reduce((n, w) => n + (w.running ? (w.memory_used_bytes ?? w.rss_bytes ?? 0) : 0), 0))
const TIER_LABEL: Record<WorkerTier, Key> = { trusted: 'pv.t_trusted', community: 'pv.t_community', sideloaded: 'pv.t_sideloaded' }
const STATUS: Record<PluginStatus, Key> = {
  running: 'pv.s_running',
  starting: 'pv.s_starting',
  retrying: 'pv.s_retrying',
  stopped: 'pv.s_stopped',
  crashed: 'pv.s_crashed',
  disabled: 'pv.s_disabled',
  invalid: 'pv.s_invalid',
  active: 'pv.s_active',
}
const statusText = (s: PluginStatus) => (STATUS[s] ? t(STATUS[s]) : cap(s))
/** The row's state: a plugin waiting for its settings isn't shown as crashed. */
const rowStatus = (p: InstalledPlugin) => (p.needs_setup && p.status !== 'disabled' ? 'needs_setup' : p.status)
/** What to do so a plugin waiting for setup starts: the settings it lacks, by their titles, or what it said. */
function setupHint(p: InstalledPlugin): string {
  const raw = p.last_error ?? ''
  const props = (p.config_schema?.properties ?? {}) as Record<string, { title?: unknown } | undefined>
  const fields = missingSettings(raw).map((k) => (typeof props[k]?.title === 'string' && props[k]!.title ? String(props[k]!.title) : k))
  if (fields.length) return t('pv.needs_fields', { fields: new Intl.ListFormat(locale.value, { type: 'conjunction' }).format(fields) })
  return setupNote(raw) ?? t('pv.needs_setup_hint')
}
/** One tier's line: how many plugins, how long up, restarts and memory, as one sentence. */
function workerLine(w: WorkerStatus) {
  let s = w.running ? t('pv.w_running', { count: w.plugins, time: uptime(w.uptime_secs) }) : t('pv.w_starting')
  if (w.restarts) s += t('pv.w_restarts', { count: w.restarts })
  const used = w.memory_used_bytes ?? w.rss_bytes
  if (w.running && used) s += t('pv.w_using', { mem: mib(used) })
  return s + t('pv.end')
}
const processTimer = setInterval(() => {
  if (proc.value?.enabled && tab.value === 'installed') void plugins.refreshProcess()
}, 10_000)
onBeforeUnmount(() => clearInterval(processTimer))
/** Memory in MB, the unit the plugin cards use too. */
const mib = (bytes: number) => `${Math.round(bytes / (1 << 20)).toLocaleString(locale.value)} MB`
function uptime(secs: number) {
  if (secs < 120) return t('pv.up_s', { n: secs })
  if (secs < 7200) return t('pv.up_min', { n: Math.round(secs / 60) })
  if (secs < 172_800) return t('pv.up_h', { n: Math.round(secs / 3600) })
  return t('pv.up_days', { count: Math.round(secs / 86_400) })
}
/** What the process can't do, as it reported when it started. */
/** Something about the plugin process wants a look: then its card starts open. */
const procTrouble = computed(() => {
  if (!proc.value?.supported || !workers.value || !lead.value) return true
  if (!lead.value.memory_cap_bytes || lockdown.value.some((c) => !c.ok)) return true
  return workers.value.some((w) => w.oom_kills || w.last_exit)
})
const lockdown = computed(() => {
  const l = lead.value?.lockdown
  if (!l) return []
  return [
    { ok: l.landlock_fs, label: t('pv.no_files'), why: l.landlock_error ? `Landlock: ${l.landlock_error}` : t('pv.why_landlock') },
    { ok: l.seccomp, label: t(l.seccomp_log_only ? 'pv.seccomp_log' : 'pv.no_net'), why: t('pv.why_seccomp') },
    { ok: l.no_new_privs && l.not_dumpable, label: t('pv.no_priv'), why: t('pv.why_not_set') },
  ]
})
watch(
  () => hass.conn,
  refreshPage,
)

const installedIds = computed(() => new Set(plugins.installed.map((p) => p.id)))
/** The Installed button on a catalog card: the plugin's settings, or the themes a pack added. */
function openInstalled(id: string) {
  const p = plugins.installed.find((x) => x.id === id)
  if (!p) return
  if (isTheme(p)) void router.push('/dashboards/themes')
  else sheet.value = { plugin: p, mode: 'edit' }
}
/** Devices Runewatt heard on the network or found plugged in, for catalog plugins not installed yet. */
const foundNew = computed(() => (plugins.discovered?.found ?? []).filter((f) => !installedIds.value.has(f.plugin_id)))
const foundFor = (id: string) => plugins.discovered?.found.find((f) => f.plugin_id === id)
const deviceList = (f: FoundPlugin) => f.devices.map((d) => d.label).join(', ')
/** Review a found plugin's install, from the whole catalog whatever the search says. */
async function reviewFound(f: FoundPlugin) {
  await reviewId(f.plugin_id)
}
async function reviewId(id: string) {
  await busy.run(`open:${id}`, async () => {
    let p = plugins.results.find((r) => r.id === id)
    if (!p) {
      q.value = ''
      await plugins.search('')
      p = plugins.results.find((r) => r.id === id)
    }
    if (p) {
      const prepared = await plugins.prepare(p)
      if (prepared) sheet.value = { plugin: prepared.plugin, mode: 'install', diff: prepared.diff }
    }
  })
}
/** Row actions, one at a time per plugin and action. */
const setEnabled = (p: InstalledPlugin, on: boolean) => busy.run(`enable:${p.plugin_id}`, () => plugins.setEnabled(p, on))
const uninstall = (p: InstalledPlugin) => busy.run(`remove:${p.plugin_id}`, () => plugins.uninstall(p))
const mb = (b: number) => (b / 1024 / 1024).toLocaleString(locale.value, { minimumFractionDigits: 1, maximumFractionDigits: 1 })
const noneParts = computed(() => aroundLink(t('pv.none')))
const tokenHint = computed(() => slotted(t('pv.gh_token_hint')))
const signedIn = computed(() => slotted(t('pv.gh_signed')))
const statusClass = (s: string) => (s === 'running' || s === 'active' ? 'pill-on' : s === 'crashed' || s === 'invalid' ? 'pill-danger' : s === 'starting' || s === 'retrying' ? 'pill-warn' : '')
const highRisk = (p: RegistryPlugin) =>
  p.capabilities.some((c) => riskOf(c) === 'high') || !!p.consent?.entity_domains.some((d) => d.sensitive)

/** The sheet's Install, Update or Save: shown busy in the sheet until the server has done it. */
function confirm(grants: string[]) {
  return busy.run('confirm', () => approve(grants))
}
async function approve(grants: string[]) {
  if (!sheet.value) return
  const selected = sheet.value
  const { plugin, mode, diff, upgrade } = sheet.value
  if (mode === 'install') {
    if (await plugins.install(plugin, grants, !!diff, !!upgrade)) {
      if (sheet.value !== selected) return
      const installed = plugins.installed.find(p => officialPluginId(p.id) === officialPluginId(plugin.id))
      sheet.value = installed && !upgrade && !isTheme(plugin) && (installed.setup || installed.config_schema?.properties)
        ? { plugin: installed, mode: 'edit' } : null
      tab.value = 'installed'
      kind.value = isTheme(plugin) ? 'themes' : 'plugins'
      if ((plugin as RegistryPlugin).github) repo.value = ''
    }
  }
}

/** An installed plugin's one Save: its settings, then its permissions, whichever changed. */
function saveChanges(changes: { grants: string[] | null; config: Record<string, unknown> | null }) {
  return busy.run('confirm', async () => {
    const s = sheet.value
    if (s?.mode !== 'edit') return
    const p = s.plugin as InstalledPlugin
    if (changes.config && !(await plugins.setConfig(p, changes.config))) return
    if (changes.grants) await plugins.setGrants(p, changes.grants)
    if (sheet.value === s && !p.setup) sheet.value = null
  })
}
</script>

<template>
  <div class="page">
    <header class="head">
      <h1>{{ t('nav.plugins') }}<NewPip id="risk-ratings" /></h1>
      <p class="sub">{{ t('pv.sub') }}</p>
    </header>

    <div v-if="plugins.supported === false" class="unsupported">
      <Icon name="package" :size="28" />
      <div>
        <h2>{{ t('pv.unsupported_h') }}</h2>
        <p>{{ t('pv.unsupported') }}</p>
      </div>
    </div>

    <template v-else>
      <div v-if="plugins.catalog?.stale" class="stale" role="status">
        <Icon name="alert" :size="20" />
        <p>
          <strong>{{ t('pv.stale') }}</strong>
          {{ t(plugins.catalog.plugins ? 'pv.stale_last' : 'pv.stale_unverified') }}
          <template v-if="plugins.catalog.problem"> ({{ plugins.catalog.problem }})</template>
        </p>
        <button v-busy="busy.is('catalog')" class="btn btn-small" type="button" @click="busy.run('catalog', plugins.refreshCatalog)">{{ t('gen.try_again') }}</button>
      </div>
      <div v-if="needsOk.length" class="upd-banner" role="status" data-testid="updates-banner">
        <Icon name="shield" :size="20" />
        <p>
          <strong>{{ t('pv.upd_banner', { count: needsOk.length }) }}</strong>
          {{ t('pv.upd_banner_p', { count: needsOk.length }) }}
        </p>
        <button class="btn btn-small btn-primary" type="button" data-testid="updates-banner-btn" v-busy="!!reviewing" @click="tab = 'installed'; showUpdates()">
          {{ t(needsOk.length === 1 ? 'pv.review_update' : 'pv.upd_show') }}
        </button>
      </div>
      <div class="bar-row">
        <div class="tabs" role="tablist" v-roving :aria-label="t('nav.plugins')">
          <button role="tab" type="button" class="tab" :aria-selected="tab === 'installed'" aria-controls="panel-installed" id="tab-installed" @click="tab = 'installed'">
            {{ t('pv.installed') }} <span class="count">{{ installedPlugins.length + installedThemes.length }}</span>
          </button>
          <button role="tab" type="button" class="tab" :aria-selected="tab === 'browse'" aria-controls="panel-browse" id="tab-browse" @click="tab = 'browse'"><Icon name="search" :size="16" />{{ t('pv.browse') }} <span class="count">{{ catalogMatches.length }}</span></button>
          <button role="tab" type="button" class="tab" :aria-selected="tab === 'network'" aria-controls="panel-network" id="tab-network" data-testid="tab-network" @click="tab = 'network'">
            <Icon name="mdi:lan" :size="16" />{{ t('net.tab') }}<span v-if="network.view" class="count">{{ matchingNetwork.length }}</span><NewPip id="network-tab" />
          </button>
        </div>
        <label class="searchbox">
          <Icon name="search" :size="18" />
          <span class="visually-hidden">{{ t('pv.search') }}</span>
          <input v-model="q" type="search" class="sinput" data-testid="plugin-search" :placeholder="t(tab === 'network' ? 'net.search_ph' : 'pv.search_ph')" />
        </label>
      </div>

      <section v-if="tab === 'network'" id="panel-network" role="tabpanel" aria-labelledby="tab-network">
        <NetworkPanel v-model:q="q" :map="route.query.network === 'map'" :opening="(id: string) => busy.is(`open:${id}`)" @review="reviewId" />
      </section>

      <section v-show="tab === 'installed'" id="panel-installed" role="tabpanel" aria-labelledby="tab-installed">
        <div class="browse-row">
          <div class="filters" role="group" :aria-label="t('pv.installed')">
            <button type="button" class="fchip" data-testid="installed-plugins" :aria-pressed="kind === 'plugins' && !onlyUpdates" @click="kind = 'plugins'; onlyUpdates = false"><Icon name="package" :size="15" />{{ t('nav.plugins') }} <span class="count">{{ installedPlugins.length }}</span></button>
            <button type="button" class="fchip" data-testid="installed-themes" :aria-pressed="kind === 'themes' && !onlyUpdates" @click="kind = 'themes'; onlyUpdates = false"><Icon name="brush" :size="15" />{{ t('pv.themes') }} <span class="count">{{ installedThemes.length }}</span><NewPip id="installed-kinds" /></button>
            <button v-if="withUpdates.length || onlyUpdates" type="button" class="fchip" data-testid="installed-updates" :aria-pressed="onlyUpdates" @click="onlyUpdates = !onlyUpdates"><Icon name="download" :size="15" />{{ t('pv.updates') }} <span class="count">{{ withUpdates.length }}</span></button>
          </div>
        </div>
        <details v-if="proc?.enabled && !onlyThemes && !onlyUpdates" class="process" data-testid="plugin-process" :open="procTrouble || undefined">
          <summary>
            <Icon name="shield" :size="20" />
            <span class="process-sum">
              <h2>{{ t('pv.proc_h') }} <NewPip id="plugin-process" /></h2>
              <span v-if="!procTrouble && lead?.memory_cap_bytes" class="meta">{{ t('pv.proc_mem', { used: mib(memoryUsed), cap: mib(lead.memory_cap_bytes) }) }}</span>
            </span>
            <Icon name="chevron" :size="16" class="chev" />
          </summary>
          <div class="process-body">
            <p v-if="!proc.supported" class="meta">{{ t('pv.proc_unsupported') }}</p>
            <p v-else-if="!workers" class="meta">{{ t('pv.proc_failed') }}</p>
            <p v-else-if="!lead" class="meta">{{ t('pv.proc_waiting') }}</p>
            <template v-else>
              <p class="meta">
                {{ t('pv.proc_body') }}
                <template v-if="lead.memory_cap_bytes">{{ t('pv.proc_mem', { used: mib(memoryUsed), cap: mib(lead.memory_cap_bytes) }) }}</template>
              </p>
              <NewPip id="plugin-workers" />
              <ul class="tiers" data-testid="plugin-workers">
                <li v-for="w in workers" :key="w.tier" :data-tier="w.tier">
                  <span class="tier-name">{{ t('pv.tier', { tier: t(TIER_LABEL[w.tier]) }) }}</span>{{ ' ' }}
                  <span class="meta">
                    {{ workerLine(w) }}
                    <template v-if="w.oom_kills">{{ t('pv.oom', { count: w.oom_kills }) }}</template>
                    <template v-if="w.last_exit">{{ t('pv.last_exit', { exit: w.last_exit }) }}</template>
                  </span>
                </li>
              </ul>
              <ul class="checks">
                <li v-for="c in lockdown" :key="c.label" :class="{ off: !c.ok }">
                  <Icon :name="c.ok ? 'check' : 'alert'" :size="14" />{{ c.ok ? c.label : t('pv.check_off', { label: c.label, why: c.why }) }}
                </li>
                <li v-if="lead.memory_cap_bytes"><Icon name="check" :size="14" />{{ t('pv.cap_ok', { cap: mib(lead.memory_cap_bytes) }) }}</li>
                <li v-else-if="lead.memory_cap_error" class="off"><Icon name="alert" :size="14" />{{ t('pv.no_cap', { error: lead.memory_cap_error }) }}</li>
              </ul>
            </template>
          </div>
        </details>
        <ul class="installed">
          <li v-for="p in listed" :key="p.plugin_id" class="inst" :class="{ theme: isTheme(p) }" :data-status="rowStatus(p)">
            <div class="inst-main">
              <div class="inst-head">
                <h2 class="pname">{{ p.name }}</h2>
                <PluginVersion :version="p.version" />
                <div class="caps"><button v-for="tag in tagsFor(p)" :key="tag" type="button" class="pill" @click="searchTag(tag, p)">{{ cap(tag) }}</button></div>
                <span v-if="rowStatus(p) === 'needs_setup'" class="pill pill-warn" data-testid="needs-setup"><span class="dot" aria-hidden="true"></span>{{ t('pv.s_needs_setup') }}<NewPip id="nav-attention" /></span>
                <span v-else class="pill" :class="statusClass(p.status)"><span class="dot" aria-hidden="true"></span>{{ statusText(p.status) }}</span>
                <ProvenanceBlock :provenance="p.provenance" compact />
              </div>
              <p v-if="isTheme(p)" class="meta">
                {{
                  t('pv.theme_meta', {
                    themes: t('pv.n_themes', { count: p.theme_pack?.themes.length ?? 0 }),
                    templates: p.theme_pack?.templates.length ? t('pv.n_templates', { count: p.theme_pack.templates.length }) : '',
                  })
                }}
                <RouterLink to="/dashboards/themes" class="link">{{ t('pv.open_themes') }}</RouterLink><NewPip id="theme-previews" />
              </p>
              <p v-if="foundFor(p.id)" class="meta found-on" data-testid="found-devices">
                <Icon name="search" :size="16" />{{ t('pv.found_n', { count: foundFor(p.id)!.devices.length, devices: deviceList(foundFor(p.id)!) }) }}<NewPip id="found-nearby" />
              </p>
              <FoundDeviceList v-if="foundFor(p.id)" :devices="foundFor(p.id)!.devices" />
              <p v-if="plugins.githubUpdates[p.id]" class="meta upd" data-testid="github-update">
                <Icon name="package" :size="16" />{{
                  t('pv.gh_update', { latest: plugins.githubUpdates[p.id]!.latest, repo: plugins.githubUpdates[p.id]!.repo, installed: plugins.githubUpdates[p.id]!.installed })
                }}<NewPip id="github-updates" />
              </p>
              <p v-if="p.update" class="upd-note" :class="{ ask: p.update.needs_ok }" data-testid="plugin-update" :data-held="p.update.held">
                <Icon :name="p.update.needs_ok ? 'shield' : 'download'" :size="16" />
                <span>
                  <strong>{{ t(p.update.needs_ok ? 'pv.upd_needs_ok' : 'pv.upd_available', { version: p.update.version }) }}</strong>
                  {{ updateHint(p) }}<NewPip id="update-review" />
                </span>
              </p>
              <p v-if="rowStatus(p) === 'needs_setup'" class="err warn" role="status"><Icon name="sliders" :size="16" />{{ setupHint(p) }}</p>
              <p v-else-if="(p.status === 'crashed' || p.status === 'invalid') && p.last_error" class="err" role="alert"><Icon name="alert" :size="16" />{{ errorText(p.last_error, true) }}</p>
              <p v-else-if="p.status === 'retrying'" class="err warn" role="status"><Icon name="clock" :size="16" />{{ t('pv.retrying', { error: errorText(p.last_error ?? '') }) }}<NewPip id="plugin-retrying" /></p>
              <p v-if="p.status === 'invalid'" class="meta">{{ t('pv.invalid_hint') }}</p>
              <p v-for="w in p.warnings ?? []" :key="w" class="err warn" role="alert"><Icon name="alert" :size="16" />{{ w }}</p>
            </div>
            <ThemePackPreview v-if="isTheme(p)" :themes="p.theme_pack?.themes ?? []" :source="p" />
            <div v-if="!isTheme(p)" class="meters" :aria-label="t('pv.resources', { name: p.name })">
              <div class="meter">
                <span class="mk"><Icon name="cpu" :size="15" /> CPU</span>
                <span class="mv">{{ p.resources.cpu_pct.toLocaleString(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 }) }}%</span>
                <span class="bar"><span :style="{ width: `${Math.min(100, Math.max(0, p.resources.cpu_pct))}%` }"></span></span>
              </div>
              <div class="meter">
                <span class="mk"><Icon name="memory" :size="15" /> {{ t('pv.memory') }}</span>
                <span class="mv">{{ t('pv.mem_of', { used: mb(p.resources.mem_bytes), limit: mb(p.resources.mem_limit_bytes) }) }}</span>
                <span class="bar"><span :style="{ width: `${p.resources.mem_limit_bytes ? Math.min(100, (p.resources.mem_bytes / p.resources.mem_limit_bytes) * 100) : 0}%` }"></span></span>
              </div>
            </div>
            <div class="actions">
              <button v-if="p.status !== 'invalid' && !isTheme(p)" class="btn btn-small" :class="{ 'btn-primary': rowStatus(p) === 'needs_setup' }" type="button" @click="sheet = { plugin: p, mode: 'edit' }"><Icon :name="p.config_schema?.properties || p.setup ? 'sliders' : 'shield'" :size="16" />{{ t(rowStatus(p) === 'needs_setup' ? 'pv.set_up' : p.config_schema?.properties ? 'nav.settings' : 'pv.permissions') }}</button>
              <RouterLink v-if="!isTheme(p)" class="btn btn-small entity-count" :to="{ path: '/entities', query: { plugin: p.id } }">{{ t('pv.n_entities', { count: p.entities, n: p.entities.toLocaleString(locale) }) }} <Icon name="chevron" :size="16" /></RouterLink>
              <button v-if="!isTheme(p)" class="btn btn-small" type="button" @click="openLogs(p)">{{ t('pv.logs') }}</button>
              <button
                v-if="plugins.githubUpdates[p.id] && p.status !== 'invalid'"
                class="btn btn-small btn-primary"
                type="button"
                data-testid="github-update-btn"
                v-busy="updating === p.id"
                @click="updateFromGithub(p)"
              >
                <Icon name="download" :size="16" />{{ t('pv.update_to', { version: plugins.githubUpdates[p.id]!.latest }) }}
              </button>
              <button
                v-if="p.update && p.update.held !== 'newer_runewatt' && p.status !== 'invalid'"
                class="btn btn-small"
                :class="{ 'btn-primary': p.update.needs_ok }"
                type="button"
                data-testid="review-update"
                v-busy="reviewing === p.plugin_id"
                @click="reviewUpdate(p)"
              >
                <Icon name="download" :size="16" />{{ p.update.needs_ok ? t('pv.review_update') : t('pv.update_to', { version: p.update.version }) }}
              </button>
              <button v-if="p.status === 'invalid'" v-busy="busy.is(`remove:${p.plugin_id}`)" class="btn btn-small btn-primary" type="button" @click="uninstall(p)"><Icon name="trash" :size="16" />{{ t('ap.remove') }}</button>
              <button v-else-if="(p.status === 'crashed' || p.status === 'retrying') && rowStatus(p) !== 'needs_setup'" class="btn btn-small" :class="{ 'btn-primary': p.status === 'crashed' }" type="button" v-busy="busy.is(`enable:${p.plugin_id}`)" @click="setEnabled(p, true)"><Icon name="restart" :size="16" />{{ t(p.status === 'retrying' ? 'pv.try_now' : 'pv.restart') }}</button>
              <button v-else-if="p.status === 'disabled' || p.status === 'stopped'" v-busy="busy.is(`enable:${p.plugin_id}`)" class="btn btn-small" type="button" @click="setEnabled(p, true)"><Icon name="play" :size="14" filled />{{ t('pv.start') }}</button>
              <button v-else v-busy="busy.is(`enable:${p.plugin_id}`)" class="btn btn-small" type="button" :disabled="p.status === 'starting'" @click="setEnabled(p, false)"><Icon name="stop" :size="14" />{{ t(isTheme(p) ? 'hh.turn_off' : 'sp.stop') }}</button>
              <button v-if="p.status !== 'invalid'" v-busy="busy.is(`remove:${p.plugin_id}`)" class="btn btn-small remove" type="button" :aria-label="t('pv.remove_named', { name: p.name })" @click="uninstall(p)"><Icon name="trash" :size="16" /></button>
            </div>
          </li>
          <template v-if="!listed.length && !plugins.loading">
            <li v-if="q.trim()" class="none">{{ t('pv.no_match_installed', { q: q.trim() }) }}</li>
            <li v-else-if="onlyUpdates" class="none">{{ t('pv.upd_none') }}</li>
            <li v-else-if="onlyThemes" class="none">
              {{ t('pv.no_themes') }} <button class="link" type="button" @click="kind = 'themes'; tab = 'browse'">{{ t('pv.browse_themes') }}</button>
            </li>
            <li v-else class="none">
              {{ noneParts[0] }}<button class="link" type="button" @click="kind = 'plugins'; tab = 'browse'">{{ t('pv.browse_catalog') }}</button>{{ noneParts[1] }}
            </li>
          </template>
        </ul>
      </section>

      <section v-show="tab === 'browse'" id="panel-browse" role="tabpanel" aria-labelledby="tab-browse">
        <div class="browse-row">
          <div class="filters" role="group" :aria-label="t('pv.browse')">
            <button type="button" class="fchip" data-testid="browse-plugins" :aria-pressed="kind === 'plugins'" @click="kind = 'plugins'"><Icon name="package" :size="15" />{{ t('nav.plugins') }} <span class="count">{{ catalogPlugins.length }}</span></button>
            <button type="button" class="fchip" data-testid="browse-themes" :aria-pressed="kind === 'themes'" @click="kind = 'themes'"><Icon name="brush" :size="15" />{{ t('pv.themes') }} <span class="count">{{ catalogThemes.length }}</span></button>
          </div>
          <button type="button" class="btn btn-small sources-btn" data-testid="plugin-sources" aria-haspopup="dialog" @click="sourcesOpen = true">
            <Icon name="link" :size="16" />{{ t('pv.sources') }}<NewPip id="plugin-sources" />
          </button>
        </div>

        <section v-if="!onlyThemes && !q.trim() && plugins.discovered?.enabled" class="found" data-testid="found-nearby" aria-labelledby="found-h">
          <div class="found-head">
            <h2 id="found-h"><Icon name="search" :size="18" /> {{ t('pv.found_h') }}<NewPip :ids="['found-nearby', 'found-media']" /></h2>
            <button v-busy="plugins.discovering" class="btn btn-small" type="button" @click="plugins.discover()">
              <Icon name="restart" :size="16" />{{ t('pv.found_again') }}
            </button>
          </div>
          <p class="found-hint">{{ t('pv.found_hint') }}</p>
          <ul v-if="foundNew.length" class="found-list">
            <li v-for="f in foundNew" :key="f.plugin_id" class="found-item">
              <div class="found-text">
                <b>{{ f.name }}</b>
                <span class="meta">{{ deviceList(f) }}</span>
                <FoundDeviceList :devices="f.devices" />
              </div>
              <button v-busy="busy.is(`open:${f.plugin_id}`)" class="btn btn-small btn-primary" type="button" @click="reviewFound(f)">{{ t('pv.review') }}</button>
            </li>
          </ul>
          <p v-else class="meta">{{ t(plugins.discovered.scanned_at ? 'pv.found_none' : 'pv.found_not_yet') }}</p>
        </section>

        <ul class="catalog">
          <li v-for="p in shown" :key="p.ref" class="entry" :class="{ theme: isTheme(p) }">
            <div class="entry-head">
              <span v-if="isTheme(p)" class="cat theme-badge"><Icon name="brush" :size="13" /> {{ t('pv.theme') }}</span>
              <span v-else class="cat">{{ p.category === 'utility' ? t('pv.integration') : cap(p.category) }}</span>
              <ProvenanceBlock :provenance="p.provenance" compact />
            </div>
            <div class="inst-head">
              <h2 class="pname">{{ p.name }}<NewPip v-if="NEW_PLUGINS[p.id]" :ids="NEW_PLUGINS[p.id]" /></h2>
              <PluginVersion :version="p.version" />
            </div>
            <div v-if="tagsFor(p, true).length" class="caps"><button v-for="tag in tagsFor(p, true)" :key="tag" type="button" class="pill" @click="searchTag(tag, p)">{{ cap(tag) }}</button></div>
            <p class="psum">{{ p.summary }}</p>
            <PluginStatsLine :stats="p.stats" />
            <ThemePackPreview v-if="isTheme(p)" :themes="p.theme_pack?.themes ?? []" :source="p" />
            <div v-else class="caps" :aria-label="t('pv.perms_requested', { count: p.capabilities.length })">
              <span v-for="c in capsFor(p)" :key="c.capability ?? c.id" class="cap-chip" :data-risk="riskOf(c)">{{ capabilityInfo(c.id).title }}</span>
            </div>
            <div class="entry-foot">
              <span v-if="isTheme(p)" class="pill">{{ t('pv.no_perms') }}</span>
              <span v-else-if="highRisk(p)" class="pill pill-danger">{{ t('pv.sensitive') }}</span>
              <button v-if="installedIds.has(p.id)" class="btn btn-small" type="button" data-testid="open-installed" :title="t(isTheme(p) ? 'pv.open_themes' : 'nav.settings')" @click="openInstalled(p.id)"><Icon name="check" :size="16" />{{ t('pv.is_installed') }}</button>
              <button v-else v-busy="busy.is(`open:${p.id}`)" class="btn btn-small btn-primary" type="button" @click="openInstall(p)">{{ t('pv.review') }}</button>
            </div>
          </li>
          <li v-if="!shown.length" class="none">{{ t(onlyThemes ? 'pv.no_match_themes' : 'pv.no_match', { q }) }}</li>
        </ul>
      </section>
    </template>

    <Sheet :open="sourcesOpen" labelledby="sources-title" width="600px" @close="sourcesOpen = false">
      <section class="sources-sheet" data-testid="sources-sheet">
        <div class="log-head"><h2 id="sources-title">{{ t('pv.sources_h') }}</h2><button type="button" class="icon-btn" :aria-label="t('pv.close_sources')" @click="sourcesOpen = false"><Icon name="close" /></button></div>
        <p class="meta">{{ t('pv.sources_p') }}</p>
        <section class="src" aria-labelledby="src-gh">
          <h3 id="src-gh" class="src-h"><Icon name="package" :size="16" /> {{ t('pv.gh_repos') }}</h3>
          <ul v-if="fromGithubInstalled.length" class="src-list" data-testid="github-installed">
            <li v-for="p in fromGithubInstalled" :key="p.id">
              <strong>{{ p.name }}</strong>
              <a :href="`https://${repoName(p.github!.repo)}`" target="_blank" rel="noopener noreferrer">{{ repoName(p.github!.repo) }}</a>
              <span class="meta">v{{ p.version }}</span>
            </li>
          </ul>
          <p v-else class="meta">{{ t('pv.gh_none') }}</p>
          <form class="gh" data-testid="from-github" @submit.prevent="fromGithub">
            <label class="gh-label" for="gh-repo"><Icon name="plus" :size="16" /> {{ t('pv.gh_label') }}<NewPip id="from-github" /></label>
            <p class="gh-hint">{{ t('pv.gh_hint') }}</p>
            <div class="gh-row">
              <input id="gh-repo" v-model="repo" class="gh-input" type="text" inputmode="url" autocomplete="off" spellcheck="false" placeholder="owner/repo" />
              <button v-busy="looking" class="btn btn-small" type="submit" :disabled="!repo.trim()">{{ t('pv.look_up') }}</button>
            </div>
            <div v-if="account" class="gh-acct" data-testid="github-account">
              <p v-if="account.signed_in" class="gh-signed">
                <template v-for="(s, i) in signedIn" :key="i"><b v-if="s.slot === 'login'">{{ account.login }}</b><template v-else>{{ s.text }}</template></template><NewPip id="github-private" />
                <button v-busy="busy.is('gh-sign-out')" type="button" class="gh-link" @click="githubSignOut">{{ t('op.sign_out') }}</button>
              </p>
              <details v-else>
                <summary>{{ t('pv.gh_private_q') }}<NewPip id="github-private" /></summary>
                <p class="gh-hint">
                  <template v-for="(s, i) in tokenHint" :key="i"
                    ><a v-if="s.slot === 'link'" href="https://github.com/settings/personal-access-tokens/new" target="_blank" rel="noopener">{{ t('pv.gh_token_link') }}</a
                    ><b v-else-if="s.slot === 'contents'">Contents</b><template v-else>{{ s.text }}</template></template
                  >
                  {{ t('pv.gh_keeps') }}
                </p>
                <div class="gh-row">
                  <input v-model="token" class="gh-input" type="password" autocomplete="off" spellcheck="false" placeholder="github_pat_…" :aria-label="t('pv.gh_token')" @keydown.enter.prevent="githubSignIn" />
                  <button v-busy="signingIn" class="btn btn-small" type="button" :disabled="!token.trim()" @click="githubSignIn">{{ t('lg.sign_in') }}</button>
                </div>
              </details>
            </div>
          </form>
        </section>
        <RegistryAccounts v-if="account" class="src" />
      </section>
    </Sheet>
    <PluginLogs :plugin="logPlugin" @close="logPlugin = null" />
    <CapabilitySheet
      :plugin="sheet?.plugin ?? null"
      :mode="sheet?.mode ?? 'install'"
      :diff="sheet?.diff ?? null"
      :upgrade="sheet?.upgrade ?? null"
      :busy="busy.is('confirm')"
      @close="sheet = null"
      @later="putOff"
      @confirm="confirm"
      @save="saveChanges"
    />
  </div>
</template>

<style scoped>
.entity-count { background: var(--selection-soft); color: color-mix(in oklab, var(--selection) 70%, var(--ink)); }
.entity-count strong { font-size: var(--t-l); }

.upd-banner {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px 12px;
  padding: 10px 14px;
  margin-bottom: 14px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
}
.upd-banner p {
  flex: 1 1 220px;
  min-width: 0;
  font-size: var(--t-s);
}
.upd-note {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  margin: 6px 0 0;
  padding: 8px 10px;
  border-radius: var(--radius-s);
  background: var(--surface-2);
  font-size: var(--t-s);
}
.upd-note :deep(svg) {
  flex: none;
  margin-top: 2px;
}
.upd-note.ask {
  background: var(--warn-soft);
}
.upd-note.ask :deep(svg) {
  color: var(--warn);
}
.upd {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--ink);
}
.stale {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 14px;
  margin-bottom: 14px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
}
.stale p {
  flex: 1;
  font-size: var(--t-s);
}
.page {
  max-width: 1100px;
}
.process {
  padding: 14px 18px;
  margin-bottom: 14px;
  border-radius: var(--radius-m);
  background: var(--surface);
}
.process summary {
  display: flex;
  gap: 12px;
  align-items: flex-start;
  cursor: pointer;
  list-style: none;
}
.process summary::-webkit-details-marker {
  display: none;
}
.process-sum {
  flex: 1;
  min-width: 0;
  display: grid;
  gap: 2px;
}
.process .chev {
  margin-top: 4px;
  transform: rotate(90deg);
  transition: transform 0.15s;
  color: var(--ink-muted);
}
.process[open] .chev {
  transform: rotate(-90deg);
}
.process-body {
  min-width: 0;
  padding-left: 32px;
}
.process h2 {
  font-size: var(--t-l);
  display: flex;
  align-items: center;
  gap: 8px;
}
.tiers {
  list-style: none;
  margin: 8px 0 0;
  padding: 0;
  display: grid;
  gap: 2px;
}
.tiers li {
  display: flex;
  flex-wrap: wrap;
  gap: 0 8px;
}
.tier-name {
  font-weight: var(--weight-label);
}
.checks {
  list-style: none;
  margin: 8px 0 0;
  padding: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 4px 16px;
  font-size: var(--t-s);
}
.checks li {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.checks li :deep(svg) {
  color: var(--on);
}
.checks li.off {
  color: var(--ink-muted);
}
.checks li.off :deep(svg) {
  color: var(--warn);
}
.head h1 {
  font-size: var(--t-3xl);
  font-stretch: 85%;
}
.sub {
  color: var(--ink-muted);
  margin-top: 6px;
  max-width: 60ch;
}
.bar-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px 16px;
  margin: 26px 0 18px;
}
.tabs {
  display: inline-flex;
  gap: 4px;
  padding: 4px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
}
.tab {
  min-height: 40px;
  padding: 0 18px;
  border-radius: var(--radius-pill);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  display: inline-flex;
  align-items: center;
  gap: 8px;
}
.tab[aria-selected='true'] {
  background: var(--chosen);
  color: var(--chosen-ink);
}
.count {
  font-size: var(--t-xs);
  opacity: 0.7;
}
.installed,
.catalog {
  list-style: none;
  margin: 0;
  padding: 0;
}
.installed {
  display: grid;
  /* A card's widest row (its buttons) must not widen the column past the screen. */
  grid-template-columns: minmax(0, 1fr);
  gap: 12px;
}
.inst {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 260px;
  gap: 14px 24px;
  padding: 18px 20px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
}
/* A theme pack's previews take the card's whole width, side by side under its name, rather than a column beside it. */
.inst.theme {
  grid-template-columns: minmax(0, 1fr);
}
.inst[data-status='crashed'],
.inst[data-status='invalid'] {
  box-shadow: inset 4px 0 0 var(--danger);
}
.inst[data-status='retrying'],
.inst[data-status='needs_setup'] {
  box-shadow: inset 4px 0 0 var(--warn);
}
.inst-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}
.pname {
  font-size: var(--t-l);
}
.dot {
  width: 7px;
  height: 7px;
  border-radius: var(--radius-dot);
  background: currentColor;
}
.inst[data-status='starting'] .dot {
  animation: blink 0.8s infinite alternate;
}
@keyframes blink {
  to { opacity: 0.25; }
}
.meta {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin-top: 4px;
}
.err {
  display: flex;
  gap: 8px;
  align-items: flex-start;
  margin-top: 10px;
  padding: 10px 12px;
  border-radius: var(--radius-s);
  background: var(--danger-soft);
  font-size: var(--t-s);
}
.err .icon {
  color: var(--danger);
  margin-top: 2px;
}
.err.warn {
  background: var(--warn-soft);
}
.err.warn .icon {
  color: var(--warn);
}
.meters {
  display: grid;
  gap: 10px;
  align-content: center;
}
.meter {
  display: grid;
  grid-template-columns: 1fr auto;
  gap: 4px 8px;
  font-size: var(--t-xs);
}
.mk {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
}
.mv {
  font-variant-numeric: tabular-nums;
}
.bar {
  grid-column: 1 / -1;
  height: 5px;
  border-radius: var(--radius-pill);
  background: var(--surface-3);
  overflow: hidden;
}
.bar span {
  display: block;
  height: 100%;
  background: var(--accent);
  border-radius: inherit;
  transition: width 600ms var(--ease-out);
}
.actions {
  grid-column: 1 / -1;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
/* Remove sits apart, at the row's end. */
.actions .remove {
  margin-left: auto;
}
.none {
  padding: 24px 4px;
  color: var(--ink-muted);
}
.link {
  color: var(--link);
  font-weight: var(--weight-strong);
  text-decoration: underline;
}
.searchbox {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 16px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1.5px solid var(--line);
  color: var(--ink-muted);
  flex: 1 1 260px;
  max-width: 420px;
  margin-left: auto;
}
.searchbox:focus-within {
  border-color: var(--accent);
}
.sinput {
  flex: 1;
  min-width: 0;
  min-height: 48px;
  border: 0;
  background: transparent;
  outline: none;
  color: var(--ink);
}
.found {
  margin: 0 0 18px;
  padding: 14px 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1.5px solid var(--line);
}
.found-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}
/* The heading wraps its own words so the button stays beside it, not between it and the text. */
.found-head h2 {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  min-width: 0;
  font-size: var(--t-m);
}
.found-head .btn {
  flex-shrink: 0;
  white-space: nowrap;
}
.found-hint {
  margin: 4px 0 10px;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.found-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
}
.found-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 12px;
  border-radius: var(--radius-s);
  border: 1px solid var(--line);
}
.found-text {
  display: grid;
  gap: 2px;
  min-width: 0;
}
.found-text .meta {
  overflow-wrap: anywhere;
}
.found-on {
  display: flex;
  align-items: center;
  gap: 6px;
}
.browse-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin: 0 0 18px;
}
.sources-btn {
  margin-left: auto;
}
.sources-sheet {
  padding: 24px;
}
/* Each source under a rule of its own: what's been added first, then the form to add another. */
.src {
  margin-top: 18px;
  padding-top: 16px;
  border-top: 1px solid var(--line);
}
.src-h {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-m);
  margin: 0 0 8px;
}
.src-list {
  list-style: none;
  margin: 0 0 14px;
  padding: 0;
  display: grid;
  gap: 6px;
}
.src-list li {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 4px 10px;
  padding: 8px 12px;
  border-radius: var(--radius-s);
  background: var(--surface-2);
}
.src-list .meta {
  margin: 0 0 0 auto;
}
.gh {
  margin: 14px 0 0;
}
.gh-label {
  display: flex;
  align-items: center;
  gap: 8px;
  font-weight: var(--weight-strong);
}
.gh-hint {
  margin: 4px 0 10px;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.gh-row {
  display: flex;
  gap: 8px;
}
.gh-input {
  flex: 1;
  min-width: 0;
  min-height: 40px;
  padding: 0 12px;
  border-radius: var(--radius-s, 8px);
  border: 1.5px solid var(--line);
  background: transparent;
  color: var(--ink);
  font-family: var(--mono, ui-monospace, monospace);
}
.gh-acct {
  margin-top: 12px;
  font-size: var(--t-s);
}
.gh-acct summary {
  cursor: pointer;
  color: var(--ink-muted);
}
.gh-acct details[open] summary {
  color: var(--ink);
}
.gh-signed {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  margin: 0;
  color: var(--ink-muted);
}
.gh-signed b {
  color: var(--ink);
}
.gh-link {
  margin-left: auto;
  padding: 4px 6px;
  border: 0;
  background: none;
  color: var(--link);
  text-decoration: underline;
  font: inherit;
  cursor: pointer;
}
.gh-input:focus {
  border-color: var(--accent);
  outline: none;
}
.catalog {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
  gap: 14px;
}
.entry {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 18px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
}
.entry-head {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
.cat {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  color: var(--accent);
}
.psum {
  font-size: var(--t-s);
}
.caps {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  margin-top: 4px;
}
.cap-chip {
  font-size: var(--t-xs);
  padding: 2px 8px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.cap-chip[data-risk='high'] {
  background: var(--danger-soft);
  color: var(--danger);
}
.entry-foot {
  margin-top: auto;
  padding-top: 10px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.entry-foot > .btn {
  margin-left: auto;
}
.unsupported {
  display: flex;
  gap: 16px;
  margin-top: 26px;
  padding: 22px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  max-width: 640px;
}
.unsupported p {
  color: var(--ink-muted);
  margin-top: 6px;
}
@media (max-width: 760px) {
  .inst {
    grid-template-columns: minmax(0, 1fr);
  }
  .tabs {
    display: flex;
    flex-wrap: wrap;
    width: 100%;
    /* Tabs that don't fit (longer names in some languages) go to a second row instead of hiding off the edge. */
    border-radius: 24px;
  }
  .tab {
    flex: 1 0 auto;
    justify-content: center;
    gap: 5px;
    padding: 0 6px;
    font-size: var(--t-s);
    white-space: nowrap;
  }
  /* The words are enough here; the icons pushed the last tab off the edge. */
  .tab > .icon {
    display: none;
  }
  .searchbox {
    max-width: none;
    margin-left: 0;
  }
}
@media (max-width: 480px) {
  .tab {
    gap: 5px;
    padding: 0 6px;
  }
  .tab > :deep(svg) {
    display: none;
  }
}

.filters {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.fchip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 34px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  color: var(--ink-muted);
  background: var(--surface);
  border: 1px solid var(--line);
}
.fchip[aria-pressed='true'] {
  background: var(--chosen);
  color: var(--chosen-ink);
  border-color: var(--chosen);
}
.theme-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  color: var(--accent);
}
.theme-strip,
.swatch-row {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.mini-theme {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 5px 11px 5px 6px;
  border-radius: var(--radius-pill);
  font-weight: var(--weight-strong);
  font-size: var(--t-xs);
  box-shadow: inset 0 0 0 1px color-mix(in oklab, currentColor 18%, transparent);
}
.mini-theme i {
  width: 14px;
  height: 14px;
  border-radius: var(--radius-dot);
}
</style>
