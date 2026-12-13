import { defineStore } from 'pinia'
import { t as tr, type Key } from '@/i18n'
import { computed, ref, watch } from 'vue'
import { BUILTIN_THEMES, DEFAULT_DARK, DEFAULT_LIGHT } from '@/themes/builtin'
import { applyTheme } from '@/themes/apply'
import { validateTheme, type Theme, type ValidationResult } from '@/themes/schema'
import { STYLE_TEXT } from '@/themes/styles'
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
  ...STYLE_TEXT,
}

export type ThemeMode = 'light' | 'dark' | 'system'

interface Persisted {
  /** v0.3: 'light' | 'dark' | 'system'. v0.1/v0.2 stored 'auto' or a theme id here. */
  mode: string
  light: string
  dark: string
  accent: string | null
  custom: Theme[]
}

const KEY = 'runewatt.theme.v1'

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
    const t = all.find((x) => x.id === m)
    if (t) {
      mode = t.scheme
      if (t.scheme === 'light') light = t.id
      else dark = t.id
    }
  }
  const valid = (id: string, scheme: 'light' | 'dark', fallback: string) => (all.some((t) => t.id === id && t.scheme === scheme) ? id : fallback)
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
  const themes = computed(() => [...BUILTIN_THEMES, ...custom.value])
  const start = migrate(saved, themes.value)
  const mode = ref<ThemeMode>(start.mode)
  const lightId = ref(start.light)
  const darkId = ref(start.dark)
  const accent = ref<string | null>(saved.accent ?? null)

  const mq = typeof window !== 'undefined' && window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null
  const systemDark = ref(mq?.matches ?? true)
  mq?.addEventListener('change', (e) => (systemDark.value = e.matches))

  const byId = (id: string) => themes.value.find((t) => t.id === id)
  const lightThemes = computed(() => themes.value.filter((t) => t.scheme === 'light'))
  const darkThemes = computed(() => themes.value.filter((t) => t.scheme === 'dark'))

  const active = computed<Theme>(() => byId(resolveActive(mode.value, lightId.value, darkId.value, systemDark.value)) ?? BUILTIN_THEMES[0]!)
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

  watch([active, accent], ([t, a]) => withTransition(() => applyTheme(t, a)), { immediate: true })

  watch(
    [mode, lightId, darkId, accent, custom],
    () => saveJSON(KEY, { mode: mode.value, light: lightId.value, dark: darkId.value, accent: accent.value, custom: custom.value }),
    { deep: true },
  )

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
    if (BUILTIN_THEMES.some((b) => b.id === result.theme.id)) {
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
    mode, lightId, darkId, accent, custom, themes, lightThemes, darkThemes, active, scheme, systemDark,
    setMode, choose, importTheme, removeCustom, exportTheme, byId,
    isBuiltin: (id: string) => BUILTIN_THEMES.some((b) => b.id === id),
    /** A theme's description, translated for the built-in ones. */
    describe: (th: Theme): string | undefined => (BUILTIN_TEXT[th.id] && BUILTIN_THEMES.some((b) => b.id === th.id) ? tr(BUILTIN_TEXT[th.id]!) : th.description),
  }
})
