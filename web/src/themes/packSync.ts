import { defineStore } from 'pinia'
import { ref, toRaw, watch, watchEffect } from 'vue'
import { HassCommandError } from '@/ha/client'
import { t } from '@/i18n'
import { officialPluginId } from '@/plugins/identity'
import type { InstalledPlugin, RegistryPlugin } from '@/plugins/types'
import { useAccounts } from '@/stores/accounts'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { useThemeStore } from '@/stores/theme'
import { useDashboards } from '@/dashboards/store'
import { useToasts } from '@/stores/toasts'
import { movedTheme } from './moved'
import { checkFaces, loadFaces, loadPackFaces, pruneFontCache } from './packFonts'
import { dashboardFaceFamily, dashboardFaces } from '@/dashboards/theme'
import { themeFaces, type PackFonts } from '@/dashboards/packFaces'
import type { DashboardTheme, ThemeEntry } from '@/dashboards/types'
import type { Theme } from './schema'

/** Where a moved style's pack stands while the saved choice shows its stand-in.
 *  installing: on its way. admin: only an admin can install it. off: installed but turned off.
 *  unavailable: no catalog here offers it (or the server is out of reach). failed: the install
 *  was refused. */
export type MovedStatus = 'installing' | 'admin' | 'off' | 'unavailable' | 'failed'

/** A catalog result is installed without asking only if it's the official pack itself: a
 *  signed theme pack that asks for nothing. */
export function safeMovedPack(p: RegistryPlugin, pack: string): boolean {
  return (
    officialPluginId(p.id) === pack &&
    p.kind === 'theme' &&
    (p.capabilities ?? []).length === 0 &&
    (p.provenance?.signed === true || p.provenance?.verified === true || p.provenance?.tier === 'verified' || p.provenance?.tier === 'signed')
  )
}

/**
 * Keeps the theme store's pack themes in step with the server, and installs the official pack
 * for a saved style that moved out of the app (themes/moved.ts). Every release bundles the
 * official catalog, so this works without internet; when the server is out of reach the cached
 * pack themes still apply, and a style never fetched shows its stand-in until it's back.
 */
export const useThemePacks = defineStore('theme-packs', () => {
  const hass = useHass()
  const theme = useThemeStore()
  const accounts = useAccounts()
  const plugins = usePlugins()
  const toasts = useToasts()
  const dashboards = useDashboards()
  const status = ref<Record<string, MovedStatus>>({})
  /** Moved styles tried automatically this visit: a refusal isn't repeated on every reconnect. */
  const tried = new Set<string>()
  let epoch = 0

  const live = () => !!hass.conn && hass.ready && hass.mode !== 'share' && !hass.offline
  const send = <T>(msg: { type: string; [key: string]: unknown }) => hass.conn!.sendMessagePromise<T>(msg)

  async function refresh() {
    if (!live()) return
    const current = epoch
    try {
      // Dashboard themes' fonts are kept too, so the dashboards' list is asked for here: the
      // store only loads it when a dashboard opens.
      const [list, boards] = await Promise.all([
        send<unknown>({ type: 'runewatt/dashboards/app_themes/list' }),
        send<unknown>({ type: 'runewatt/dashboards/themes/list' }).catch(() => []),
      ])
      if (current === epoch) {
        theme.setPackThemes(list)
        const boardFonts = (Array.isArray(boards) ? boards : []).flatMap((e: Partial<ThemeEntry> | null) => checkFaces(e?.fonts, dashboardFaces(e?.theme)))
        const kept = [...theme.packThemes.flatMap((p) => p.fonts ?? []), ...boardFonts].map((f) => f.font_id)
        void pruneFontCache(kept)
      }
    } catch {
      // Older servers have no pack app themes, and errors keep what's stored.
    }
  }

  async function find(pack: string, name: string): Promise<RegistryPlugin | null> {
    const found = await send<RegistryPlugin[]>({ type: 'runewatt/plugins/search', query: name })
    const hit = found.find((p) => officialPluginId(p.id) === pack)
    if (!hit) return null
    return hit.listing_only ? await send<RegistryPlugin>({ type: 'runewatt/plugins/inspect', ref: hit.ref }) : hit
  }

  /** Install the pack a saved style moved into. `auto`: no toast for refusals. */
  async function install(id: string, auto = false): Promise<boolean> {
    const moved = movedTheme(id)
    if (!moved || !live() || status.value[id] === 'installing') return false
    if (!accounts.me?.is_admin) {
      status.value[id] = 'admin'
      return false
    }
    const current = epoch
    status.value[id] = 'installing'
    let next: MovedStatus = 'failed'
    try {
      const have = await send<InstalledPlugin[]>({ type: 'runewatt/plugins/list' }).catch(() => [] as InstalledPlugin[])
      if (have.some((p) => officialPluginId(p.plugin_id) === moved.pack)) {
        next = 'off'
        return false
      }
      const pack = await find(moved.pack, moved.name)
      if (!pack || !safeMovedPack(pack, moved.pack)) {
        next = 'unavailable'
        return false
      }
      await send({ type: 'runewatt/plugins/install', ref: pack.ref, grants: [], expected_sha256: pack.provenance?.digest || undefined })
      await refresh()
      if (current === epoch && theme.byId(id)) {
        delete status.value[id]
        toasts.push(t('ap.pack_installed', { name: moved.name }), 'success')
        void plugins.refresh()
        return true
      }
      return false
    } catch (e) {
      next = e instanceof HassCommandError && e.code === 'unknown_command' ? 'unavailable' : 'failed'
      if (!auto) toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return false
    } finally {
      if (current === epoch && status.value[id] === 'installing') status.value[id] = next
    }
  }

  /** Moved styles someone still uses, in a theme slot here or as a dashboard's theme. */
  function wanted(): string[] {
    const fromDashboards = dashboards.list.flatMap((d) => (d.theme?.startsWith('app:') ? [d.theme.slice(4)] : []))
    return [...new Set([...theme.missing, ...fromDashboards])].filter((id) => movedTheme(id) && !theme.byId(id))
  }

  async function sync() {
    await refresh()
    for (const id of wanted()) {
      if (tried.has(id) || !live()) continue
      tried.add(id)
      await install(id, true)
    }
  }

  watch(
    () => [hass.conn, hass.ready, hass.mode, hass.offline, accounts.me?.is_admin],
    () => {
      epoch++
      for (const id of Object.keys(status.value)) if (status.value[id] === 'installing') delete status.value[id]
      // Someone who signs in as an admin later gets the automatic install too.
      if (accounts.me?.is_admin) for (const id of tried) if (status.value[id] === 'admin') tried.delete(id)
      void sync()
    },
    { immediate: true },
  )
  watch(() => dashboards.list.map((d) => d.theme).join(), () => void sync())
  // A theme pack installed, removed or turned on or off from Plugins.
  watch(
    () => plugins.installed.filter((p) => p.kind === 'theme').map((p) => `${p.plugin_id}:${p.version}:${p.status}`).join(),
    () => void refresh(),
  )

  /** A pack font's bytes from the server (null when it's out of reach). */
  async function fetchFont(fontId: string): Promise<ArrayBuffer | null> {
    if (!live()) return null
    const r = await send<{ data?: unknown }>({ type: 'runewatt/dashboards/font', font_id: fontId }).catch(() => null)
    if (typeof r?.data !== 'string') return null
    const bin = atob(r.data)
    const out = new Uint8Array(bin.length)
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i)
    return out.buffer
  }

  /** Load the pack fonts of these themes (the showing one and dashboards' pinned ones by default). */
  function loadFonts(ids?: string[]) {
    const want = new Set(ids ?? [theme.active.id, ...dashboards.list.flatMap((d) => (d.theme?.startsWith('app:') ? [d.theme.slice(4)] : []))])
    for (const p of theme.packThemes) if (want.has(p.theme.id) && p.fonts?.length) void loadPackFaces(p.theme, p.fonts, fetchFont)
    // A dashboard theme from a pack (`type.faces`): the open dashboard's, and those others use.
    const boards = new Set([dashboards.current?.theme, ...dashboards.list.map((d) => d.theme)])
    for (const e of dashboards.themes) {
      if (!boards.has(e.ref)) continue
      if (e.source === 'pack') {
        if (e.fonts?.length) void loadFaces(e.fonts, dashboardFaces(e.theme), (family) => dashboardFaceFamily(e.theme.id, family), fetchFont)
      } else loadThemeFaces(e.theme)
    }
  }
  /** Every installed pack theme with the fonts it uses (dashboard and app themes). */
  const fontLists = (): PackFonts[] => [...dashboards.themes.filter((e) => e.source === 'pack'), ...theme.packThemes]
  /**
   * Load the pack fonts a dashboard theme of your own names (`type.faces`), from the installed
   * pack that carries them, under the theme's own families: for dashboards that use it and the
   * theme editor's preview.
   */
  function loadThemeFaces(t: DashboardTheme) {
    const faces = themeFaces(t, fontLists())
    if (faces.length) void loadFaces(faces, dashboardFaces(t), (family) => dashboardFaceFamily(t.id, family), fetchFont)
  }
  watch(
    () => [theme.active.id, theme.packThemes, dashboards.list.map((d) => d.theme).join(), dashboards.current?.theme, dashboards.themes, live()],
    () => loadFonts(),
    { immediate: true },
  )

  /**
   * A theme's texture as a blob: URL, fetched like any pack image (null until it arrives, and
   * offline). Only themes from an installed pack get one: the server checked that ink reads over
   * it, and an imported theme can't borrow another image that way.
   */
  function textureFor(th: Theme | undefined): string | null {
    const image = th?.texture?.image
    if (!image || toRaw(theme.packOf(th.id)?.theme) !== toRaw(th)) return null
    return dashboards.resolveAsset(image)
  }
  watchEffect(() => {
    const ids = new Set([theme.active.id, ...dashboards.list.flatMap((d) => (d.theme?.startsWith('app:') ? [d.theme.slice(4)] : []))])
    const out: Record<string, string> = {}
    for (const id of ids) {
      const url = textureFor(theme.byId(id))
      if (url) out[id] = url
    }
    theme.textures = out
  })

  return { status, refresh, install, loadFonts, loadThemeFaces, fontLists, textureFor }
})
