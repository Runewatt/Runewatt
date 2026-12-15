import { defineStore } from 'pinia'
import { t as tr, type Key } from '@/i18n'
import { computed, ref, watch } from 'vue'
import { BUILTIN_THEMES, DEFAULT_DARK, DEFAULT_LIGHT } from '@/themes/builtin'
import { applyTheme } from '@/themes/apply'
import { validateTheme, type Theme, type ValidationResult } from '@/themes/schema'
import { movedTheme } from '@/themes/moved'
import { checkPackFaces, type PackFace } from '@/themes/packFonts'
import { loadJSON, saveJSON } from '@/utils/storage'

/** Each built-in theme's description in the app's language. */
const BUILTIN_TEXT: Record<string, Key> = {
  'porcelain': 'th.porcelain',
  'risograph': 'th.risograph',
  'meadow': 'th.meadow',
  'lido': 'th.lido',
  'signal': 'th.signal',
  'dusk': 'th.dusk',
  'sodium': 'th.sodium',
  'terrarium': 'th.terrarium',
  'nocturne': 'th.nocturne',
  'arcade': 'th.arcade',
  'morning-glass': 'th.morning_glass',
  'webring': 'th.webring',
  'brutal': 'th.brutal',
  'frosted': 'th.frosted',
  'phosphor': 'th.phosphor',
  'synthwave': 'th.synthwave',
  'blueprint': 'th.blueprint',
  'skyscape': 'th.skyscape',
}

export type ThemeMode = 'light' | 'dark' | 'system'

interface Persisted {
  /** v0.3: 'light' | 'dark' | 'system'. v0.1/v0.2 stored 'auto' or a theme id here. */
  mode: string
  light: string
  dark: string
  /** Up to v0.9.11 a picked accent color that replaced the theme's own. It's gone (palettes
   *  choose the color now): a stored one is ignored and dropped on load. */
  accent?: unknown
  custom: Theme[]
}

const KEY = 'runewatt.theme.v1'
/** App themes from installed theme packs, kept so they still apply at startup and offline. */
const PACKS_KEY = 'runewatt.theme.packs.v1'

/** An app theme from an installed theme pack (`runewatt/dashboards/app_themes/list`). */
export interface PackTheme {
  pack_id: string
  pack_name: string
  theme: Theme
  /** The pack fonts the theme's `font.faces` name (themes/packFonts.ts). */
  fonts?: PackFace[]
}

/** Pack themes as received or stored: each re-validated, duplicates and bad entries dropped. */
export function checkPackThemes(list: unknown): PackTheme[] {
  if (!Array.isArray(list)) return []
  const seen = new Set<string>()
  return list.flatMap((x) => {
    if (!x || typeof x !== 'object') return []
    const { pack_id, pack_name, theme, fonts } = x as Record<string, unknown>
    if (typeof pack_id !== 'string' || typeof pack_name !== 'string') return []
    const r = validateTheme(theme)
    if (!r.ok || seen.has(r.theme.id)) return []
    seen.add(r.theme.id)
    const faces = checkPackFaces(fonts, r.theme)
    return [{ pack_id, pack_name, theme: r.theme, ...(faces.length ? { fonts: faces } : {}) }]
  })
}

/** Which theme is showing, given the mode, the two slots and the device's preference. */
export function resolveActive(mode: ThemeMode, lightId: string, darkId: string, systemDark: boolean): string {
  if (mode === 'light') return lightId
  if (mode === 'dark') return darkId
  return systemDark ? darkId : lightId
}

/** Read older saved settings into the v0.3 shape. */
export function migrate(saved: Partial<Persisted>, all: Theme[]): { mode: ThemeMode; light: string; dark: string } {
  let mode: ThemeMode = 'system'
  let light = saved.light ?? DEFAULT_LIGHT
  let dark = saved.dark ?? DEFAULT_DARK
  const m = saved.mode
  if (m === 'light' || m === 'dark' || m === 'system') mode = m
  else if (m && m !== 'auto') {
    // v0.2 pinned a single theme: put it in its slot and pin that scheme.
    const t = all.find((x) => x.id === m) ?? (movedTheme(m) ? { id: m, scheme: movedTheme(m)!.scheme } : undefined)
    if (t) {
      mode = t.scheme
      if (t.scheme === 'light') light = t.id
      else dark = t.id
    }
  }
  // A style that moved into a theme pack keeps its slot until the pack arrives (themes/moved.ts).
  const valid = (id: string, scheme: 'light' | 'dark', fallback: string) =>
    all.some((t) => t.id === id && t.scheme === scheme) || movedTheme(id)?.scheme === scheme ? id : fallback
  return { mode, light: valid(light, 'light', DEFAULT_LIGHT), dark: valid(dark, 'dark', DEFAULT_DARK) }
}

export const useThemeStore = defineStore('theme', () => {
  const saved = loadJSON<Partial<Persisted>>(KEY, {})
  // Re-validate stored custom themes: storage is user-editable.
  const custom = ref<Theme[]>(
    (saved.custom ?? []).flatMap((t) => {
      const r = validateTheme(t)
      return r.ok ? [r.theme] : []
    }),
  )
  const packThemes = ref<PackTheme[]>(checkPackThemes(loadJSON<unknown>(PACKS_KEY, [])))
  // Built-in first, then packs, then imported: an id names one theme even if a later one reuses it.
  const themes = computed(() => {
    const out: Theme[] = []
    const ids = new Set<string>()
    for (const t of [...BUILTIN_THEMES, ...packThemes.value.map((p) => p.theme), ...custom.value]) {
      if (ids.has(t.id)) continue
      ids.add(t.id)
      out.push(t)
    }
    return out
  })
  const start = migrate(saved, themes.value)
  const mode = ref<ThemeMode>(start.mode)
  const lightId = ref(start.light)
  const darkId = ref(start.dark)

  const mq = typeof window !== 'undefined' && window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null
  const systemDark = ref(mq?.matches ?? true)
  mq?.addEventListener('change', (e) => (systemDark.value = e.matches))

  const byId = (id: string) => themes.value.find((t) => t.id === id)
  const lightThemes = computed(() => themes.value.filter((t) => t.scheme === 'light'))
  const darkThemes = computed(() => themes.value.filter((t) => t.scheme === 'dark'))

  /** A slot's theme: a moved style shows its stand-in until its pack is installed. */
  const slotTheme = (id: string, scheme: 'light' | 'dark') =>
    byId(id) ?? byId(movedTheme(id)?.fallback ?? '') ?? byId(scheme === 'light' ? DEFAULT_LIGHT : DEFAULT_DARK)!
  const active = computed<Theme>(() => {
    const light = resolveActive(mode.value, 'light', 'dark', systemDark.value) === 'light'
    return light ? slotTheme(lightId.value, 'light') : slotTheme(darkId.value, 'dark')
  })
  /** Saved choices that moved into a theme pack that isn't installed here yet. */
  const missing = computed(() =>
    [lightId.value, darkId.value].filter((id, i, all) => all.indexOf(id) === i && !byId(id) && movedTheme(id)),
  )
  /** Themes every browser on this server has, which a dashboard can name as `app:<id>`: the
   *  built-in ones and those of installed packs (an imported theme stays in its browser). */
  const sharedThemes = computed(() => themes.value.filter((t) => !custom.value.includes(t)))
  /** The theme a dashboard's `app:<id>` shows: a moved style's stand-in until its pack is here. */
  function sharedTheme(id: string): Theme | undefined {
    const find = (x: string) => sharedThemes.value.find((t) => t.id === x)
    return find(id) ?? find(movedTheme(id)?.fallback ?? '')
  }
  /** Which pack a theme came from (undefined for built-in and imported themes). */
  const packOf = (id: string) => packThemes.value.find((p) => p.theme.id === id && !BUILTIN_THEMES.some((b) => b.id === id))
  /** The scheme currently showing (useful for the mode switch when mode is 'system'). */
  const scheme = computed(() => active.value.scheme)

  function withTransition(fn: () => void) {
    const reduce = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
    type Vt = { ready?: Promise<void>; finished?: Promise<void> }
    const doc = document as Document & { startViewTransition?: (cb: () => void) => Vt | undefined }
    if (!reduce && typeof doc.startViewTransition === 'function') {
      // A transition the browser skips (page hidden or reloading) still applies the theme;
      // its promises reject, which isn't an error here.
      const t = doc.startViewTransition(fn)
      t?.ready?.catch(() => {})
      t?.finished?.catch(() => {})
    } else fn()
  }

  /** Pack themes' textures as blob: URLs by theme id, once fetched (themes/packSync.ts keeps
   *  them for the showing theme and dashboards' pinned ones). */
  const textures = ref<Record<string, string>>({})
  const textureUrl = computed(() => textures.value[active.value.id] ?? null)
  watch(active, (t) => withTransition(() => applyTheme(t, undefined, textureUrl.value)), { immediate: true })
  watch(textureUrl, (url) => applyTheme(active.value, undefined, url))

  const save = () => saveJSON(KEY, { mode: mode.value, light: lightId.value, dark: darkId.value, custom: custom.value })
  watch([mode, lightId, darkId, custom], save, { deep: true })
  // Settings saved before the accent picker went keep their old color: drop it.
  if ('accent' in saved) save()

  /** The installed packs' app themes, fresh from the server. A pack theme that was here and is
   *  gone now (its pack removed or turned off) gives its slot back to the default; a moved style
   *  that never arrived keeps its slot, showing its stand-in, until its pack is installed. */
  function setPackThemes(list: unknown) {
    const before = new Set(packThemes.value.map((p) => p.theme.id))
    packThemes.value = checkPackThemes(list)
    saveJSON(PACKS_KEY, packThemes.value)
    const gone = (id: string) => before.has(id) && !byId(id)
    if (gone(lightId.value)) lightId.value = DEFAULT_LIGHT
    if (gone(darkId.value)) darkId.value = DEFAULT_DARK
  }

  function setMode(m: ThemeMode) {
    mode.value = m
  }

  /** Pick a theme for its slot. Choosing outside the showing scheme switches to it, so the click has a visible effect. */
  function choose(id: string) {
    const t = byId(id)
    if (!t) return
    if (t.scheme === 'light') lightId.value = id
    else darkId.value = id
    if (mode.value !== 'system' && mode.value !== t.scheme) mode.value = t.scheme
    if (mode.value === 'system' && (systemDark.value ? 'dark' : 'light') !== t.scheme) mode.value = t.scheme
  }

  function importTheme(json: string): ValidationResult {
    let parsed: unknown
    try {
      parsed = JSON.parse(json)
    } catch (e) {
      return { ok: false, errors: [tr('hx.bad_json_why', { why: (e as Error).message })] }
    }
    const result = validateTheme(parsed)
    if (!result.ok) return result
    const id = result.theme.id
    if (BUILTIN_THEMES.some((b) => b.id === id) || packOf(id) || movedTheme(id)) {
      return { ok: false, errors: [tr('hx.builtin_id', { id: result.theme.id })] }
    }
    custom.value = [...custom.value.filter((t) => t.id !== result.theme.id), result.theme]
    choose(result.theme.id)
    return result
  }

  function removeCustom(id: string) {
    const t = byId(id)
    custom.value = custom.value.filter((x) => x.id !== id)
    if (t?.scheme === 'light' && lightId.value === id) lightId.value = DEFAULT_LIGHT
    if (t?.scheme === 'dark' && darkId.value === id) darkId.value = DEFAULT_DARK
  }

  function exportTheme(id: string): string {
    return JSON.stringify(byId(id), null, 2)
  }

  return {
    mode, lightId, darkId, custom, packThemes, textures, textureUrl, themes, lightThemes, darkThemes, active, scheme, systemDark, missing, sharedThemes, sharedTheme,
    setMode, choose, importTheme, removeCustom, exportTheme, byId, packOf, setPackThemes,
    isBuiltin: (id: string) => BUILTIN_THEMES.some((b) => b.id === id),
    /** A theme's description, translated for the built-in ones. */
    describe: (th: Theme): string | undefined => (BUILTIN_TEXT[th.id] && BUILTIN_THEMES.some((b) => b.id === th.id) ? tr(BUILTIN_TEXT[th.id]!) : th.description),
  }
})
