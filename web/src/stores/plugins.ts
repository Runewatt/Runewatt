import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { HassCommandError } from '@/ha/client'
import { officialPluginId } from '@/plugins/identity'
import { grantKey } from '@/plugins/types'
import type { CatalogStatus, ConsentDiff, Discovered, GithubAccount, GithubUpdate, InstallPlan, InstalledPlugin, PluginProcess, PluginStatsEvent, RegistryPlugin } from '@/plugins/types'
import { useHass } from './hass'
import { useToasts } from './toasts'
import { readerLanguage, t } from '@/i18n'

export const usePlugins = defineStore('plugins', () => {
  const hass = useHass()
  const toasts = useToasts()
  const installed = ref<InstalledPlugin[]>([])
  const results = ref<RegistryPlugin[]>([])
  const supported = ref<boolean | null>(null)
  const loading = ref(false)
  const catalog = ref<CatalogStatus | null>(null)
  /** The separate plugin process; null on servers without one. */
  const process = ref<PluginProcess | null>(null)
  /** Newer releases of plugins installed from GitHub, by plugin id (admins only). */
  const githubUpdates = ref<Record<string, GithubUpdate>>({})
  /** Devices heard on the network that catalog plugins are for; null on servers without it, or
   *  for people who can't manage plugins. */
  const discovered = ref<Discovered | null>(null)
  const discovering = ref(false)
  let unsub: (() => Promise<void>) | null = null
  let lastQuery: string | null = null
  let searchEpoch = 0

  /** A plugins command with the language picked here, so names, descriptions, settings forms
   *  and consent sheets come back in it rather than in the server's (docs/localization.md). */
  function send<T>(msg: { type: string; [key: string]: unknown }): Promise<T> {
    return hass.conn!.sendMessagePromise<T>({ ...msg, language: readerLanguage.value })
  }

  async function refresh() {
    const c = hass.conn
    if (!c) return
    loading.value = true
    try {
      installed.value = await send<InstalledPlugin[]>({ type: 'runewatt/plugins/list' })
      supported.value = true
      catalog.value = await c.sendMessagePromise<CatalogStatus>({ type: 'runewatt/plugins/catalog_status' }).catch(() => null)
      await refreshProcess()
      // Not waited for: it may ask GitHub, and it's only for admins (and newer servers).
      void c
        .sendMessagePromise<Record<string, GithubUpdate>>({ type: 'runewatt/plugins/github_updates' })
        .then((u) => (githubUpdates.value = u ?? {}))
        .catch(() => (githubUpdates.value = {}))
      void c
        .sendMessagePromise<Discovered>({ type: 'runewatt/plugins/discovered' })
        .then((d) => (discovered.value = d ?? null))
        .catch(() => (discovered.value = null))
      if (!unsub) {
        unsub = await c.subscribeMessage<PluginStatsEvent>((ev) => {
          const p = installed.value.find((x) => x.plugin_id === ev.plugin_id)
          if (p) {
            p.status = ev.status
            p.resources = ev.resources
            if (ev.needs_setup !== undefined) p.needs_setup = ev.needs_setup
          }
        }, { type: 'runewatt/plugins/subscribe' })
      }
    } catch (e) {
      // A Home Assistant server (or older Runewatt) won't know these commands.
      if (e instanceof HassCommandError && (e.code === 'unknown_command' || e.code === 'not_found')) supported.value = false
    } finally {
      loading.value = false
    }
  }

  /** Only the installed list, for the quick actions search; the Plugins page's refresh does the rest. */
  async function loadInstalled() {
    if (!hass.conn) return
    try {
      installed.value = await send<InstalledPlugin[]>({ type: 'runewatt/plugins/list' })
      supported.value = true
    } catch (e) {
      if (e instanceof HassCommandError && (e.code === 'unknown_command' || e.code === 'not_found')) supported.value = false
    }
  }

  /** The plugin process's status again (its memory and uptime change). */
  async function refreshProcess() {
    const c = hass.conn
    if (!c) return
    process.value = await c.sendMessagePromise<PluginProcess>({ type: 'runewatt/plugins/worker' }).catch(() => null)
  }

  async function search(query = '') {
    const epoch = ++searchEpoch
    const c = hass.conn
    if (!c || supported.value === false) return
    lastQuery = query
    try {
      const found = await send<RegistryPlugin[]>({ type: 'runewatt/plugins/search', query })
      if (epoch === searchEpoch && c === hass.conn) results.value = found
    } catch {
      if (epoch === searchEpoch && c === hass.conn) results.value = []
    }
  }

  /** Real manifest (network listings are only catalog claims) and, for upgrades, the diff. */
  async function prepare(p: RegistryPlugin): Promise<{ plugin: RegistryPlugin; diff: ConsentDiff | null } | null> {
    try {
      const full = p.listing_only ? await send<RegistryPlugin>({ type: 'runewatt/plugins/inspect', ref: p.ref }) : p
      let plan: InstallPlan | null = null
      try {
        plan = await send<InstallPlan>({ type: 'runewatt/plugins/plan', ref: p.ref })
      } catch (e) {
        // Older servers (and demo mode) have no `plan`: fall back to the full request.
        if (!(e instanceof HassCommandError && e.code === 'unknown_command')) throw e
      }
      const diff = plan && plan.kind.kind !== 'fresh' && plan.needs_consent ? plan.diff : null
      return { plugin: { ...full, consent: plan?.consent ?? full.consent }, diff }
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return null
    }
  }

  /**
   * An installed plugin's update from Runewatt's own catalogs, for the consent sheet: the new release's real manifest,
   * the diff when it asks for more than was approved, and the grants to start from (what was approved and is still
   * asked for, everything it newly asks for, and whatever it can't run without).
   */
  async function prepareUpdate(p: InstalledPlugin): Promise<{ plugin: RegistryPlugin; diff: ConsentDiff | null; grants: string[] } | null> {
    const u = p.update
    if (!u) return null
    try {
      const full = await send<RegistryPlugin>({ type: 'runewatt/plugins/inspect', ref: u.ref })
      let plan: InstallPlan | null = null
      try {
        plan = await send<InstallPlan>({ type: 'runewatt/plugins/plan', ref: u.ref })
      } catch (e) {
        if (!(e instanceof HassCommandError && e.code === 'unknown_command')) throw e
      }
      const diff = plan ? (plan.needs_consent ? plan.diff : null) : (u.changes ?? null)
      const had = new Set(p.grants)
      const added = new Set(diff?.new_capabilities.map((c) => c.capability) ?? [])
      const grants = full.capabilities.map((c) => grantKey(c)).filter((k, i) => had.has(k) || added.has(k) || !full.capabilities[i]!.optional)
      return { plugin: { ...full, consent: plan?.consent ?? full.consent }, diff, grants }
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return null
    }
  }

  /** Look up a GitHub repository's latest release (or the release a link names). */
  async function fromGithub(source: string): Promise<RegistryPlugin | null> {
    try {
      return await send<RegistryPlugin>({ type: 'runewatt/plugins/from_github', source })
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return null
    }
  }

  /** Who Runewatt is signed in to GitHub as (admins only; null for everyone else). */
  async function githubAccount(): Promise<GithubAccount | null> {
    try {
      return await hass.conn!.sendMessagePromise<GithubAccount>({ type: 'runewatt/plugins/github_account' })
    } catch {
      return null
    }
  }

  async function githubSignIn(token: string): Promise<GithubAccount | null> {
    try {
      return await hass.conn!.sendMessagePromise<GithubAccount>({ type: 'runewatt/plugins/github_set_token', token })
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return null
    }
  }

  async function githubSignOut(): Promise<GithubAccount | null> {
    try {
      return await hass.conn!.sendMessagePromise<GithubAccount>({ type: 'runewatt/plugins/github_sign_out' })
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return null
    }
  }

  async function install(p: RegistryPlugin, grants: string[], acceptChanges = false, update = false) {
    try {
      const inst = await send<InstalledPlugin>({
        type: 'runewatt/plugins/install',
        ref: p.ref,
        grants,
        accept_changes: acceptChanges,
        // Install exactly the package the consent sheet showed (gate L-6).
        expected_sha256: p.provenance?.digest || undefined,
      })
      installed.value = [...installed.value.filter((x) => officialPluginId(x.plugin_id) !== officialPluginId(inst.plugin_id)), inst]
      toasts.push(update ? t('ok.updated', { name: p.name, version: p.version }) : t('ok.installed', { name: p.name }), 'success')
      setTimeout(refresh, 2500)
      return true
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return false
    }
  }

  async function uninstall(p: InstalledPlugin) {
    const c = hass.conn!
    try {
      await c.sendMessagePromise({ type: 'runewatt/plugins/uninstall', plugin_id: p.plugin_id })
      installed.value = installed.value.filter((x) => x.plugin_id !== p.plugin_id)
      toasts.push(t('ok.removed', { name: p.name }), 'success')
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  async function setEnabled(p: InstalledPlugin, enabled: boolean) {
    try {
      const next = await send<InstalledPlugin>({ type: 'runewatt/plugins/set_enabled', plugin_id: p.plugin_id, enabled })
      Object.assign(p, next)
      toasts.push(enabled ? t('ok.starting', { name: p.name }) : t('ok.stopped_name', { name: p.name }))
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  async function setGrants(p: InstalledPlugin, grants: string[]) {
    try {
      const next = await send<InstalledPlugin>({ type: 'runewatt/plugins/set_grants', plugin_id: p.plugin_id, grants })
      Object.assign(p, next)
      toasts.push(t('ok.permissions', { name: p.name }), 'success')
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  async function setConfig(p: InstalledPlugin, config: Record<string, unknown>) {
    try {
      const next = await send<InstalledPlugin>({ type: 'runewatt/plugins/set_config', plugin_id: p.plugin_id, config })
      Object.assign(p, next)
      toasts.push(t('ok.plugin_settings', { name: p.name }), 'success')
      return true
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return false
    }
  }

  /** Listen for devices again now (the server waits a minute between scans). */
  async function discover() {
    const c = hass.conn
    if (!c || discovering.value) return
    discovering.value = true
    try {
      discovered.value = await c.sendMessagePromise<Discovered>({ type: 'runewatt/plugins/discover' })
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    } finally {
      discovering.value = false
    }
  }

  /** Point a found device at the built-in MQTT broker. `needs_password`: it has a web password (or that one was wrong). */
  async function setupDevice(address: string, webPassword?: string): Promise<'ok' | 'needs_password' | 'error'> {
    const c = hass.conn
    if (!c) return 'error'
    try {
      discovered.value = await c.sendMessagePromise<Discovered>({ type: 'runewatt/plugins/setup_device', address, ...(webPassword ? { web_password: webPassword } : {}) })
      return 'ok'
    } catch (e) {
      if (e instanceof HassCommandError && e.code === 'needs_password') return 'needs_password'
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return 'error'
    }
  }

  async function refreshCatalog() {
    const c = hass.conn!
    try {
      catalog.value = await c.sendMessagePromise<CatalogStatus>({ type: 'runewatt/plugins/refresh_catalog' })
      await search('')
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  // Another language picked: show the plugins in it.
  watch(readerLanguage, () => {
    if (!hass.conn || supported.value !== true) return
    void refresh()
    if (lastQuery !== null) void search(lastQuery)
  })

  watch(
    () => hass.conn,
    () => {
      searchEpoch++
      unsub = null
      installed.value = []
      results.value = []
      discovered.value = null
      supported.value = null
    },
  )

  return { installed, results, supported, loading, catalog, process, refreshProcess, loadInstalled, githubUpdates, discovered, discovering, discover, setupDevice, refresh, search, prepare, prepareUpdate, fromGithub, githubAccount, githubSignIn, githubSignOut, install, uninstall, setEnabled, setGrants, setConfig, refreshCatalog }
})
