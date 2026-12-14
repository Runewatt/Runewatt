<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import type { IconName } from '@/components/icons'
import { themeFamilies, type ThemeFamily } from '@/themes/families'
import ThemePreview from '@/components/settings/ThemePreview.vue'
import { useThemeStore, type ThemeMode } from '@/stores/theme'
import { useAccounts } from '@/stores/accounts'
import { useThemePacks } from '@/themes/packSync'
import { movedTheme } from '@/themes/moved'
import { useToasts } from '@/stores/toasts'
import type { Theme } from '@/themes/schema'
import { LANGUAGES, browserLocale, chooseLanguage, chosen, languageName, t, type Key } from '@/i18n'
import { vRoving } from '@/composables/roving'
import { vBusy } from '@/composables/busy'

const theme = useThemeStore()
const toasts = useToasts()
const packs = useThemePacks()
const accounts = useAccounts()
// The previews show packs' themes in their own fonts.
watch(() => theme.packThemes, (list) => packs.loadFonts(list.map((p) => p.theme.id)), { immediate: true })

/** A saved style that became a theme pack: what's showing instead, and what happens next. */
function movedNote(id: string): string {
  const moved = movedTheme(id)!
  const meanwhile = t('ap.moved_meanwhile', { fallback: paletteLabel(moved.fallback) })
  const status = packs.status[id]
  const next = status === 'installing' ? t('ap.moved_installing')
    : status === 'off' ? t('ap.moved_off')
    : status === 'unavailable' ? t('ap.moved_unavailable')
    : status === 'failed' ? t('ap.moved_failed')
    : !accounts.me?.is_admin ? t('ap.moved_admin')
    : ''
  return next ? `${meanwhile} ${next}` : meanwhile
}
/** A palette by its style and name, e.g. "Nocturne Jade". */
function paletteLabel(id: string): string {
  const palette = theme.byId(id)
  const family = themeFamilies(theme.themes).find((f) => f.palettes.some((p) => p.id === id))
  if (!palette || !family) return palette?.name ?? id
  const style = familyName(family)
  return style === palette.name ? style : `${style} ${palette.name}`
}
const canInstall = (id: string) => !!accounts.me?.is_admin && packs.status[id] !== 'off'

const MODES: { id: ThemeMode; label: Key; icon: IconName }[] = [
  { id: 'light', label: 'ap.light', icon: 'sun' },
  { id: 'system', label: 'ap.match', icon: 'monitor' },
  { id: 'dark', label: 'ap.dark', icon: 'moon' },
]
const ACCENTS = ['#2747D6', '#8EA2FF', '#0B6E85', '#2E6A3A', '#C43D27', '#FF4FA3', '#A06CFF', '#D9B26F']

const modeHint = computed(() => {
  if (theme.mode === 'system') return t(theme.systemDark ? 'ap.hint_system_dark' : 'ap.hint_system_light', { theme: theme.active.name })
  return t('ap.hint_fixed', { theme: theme.active.name })
})

const slots = computed(() => [
  { scheme: 'light' as const, title: t('ap.light_theme'), sub: t('ap.light_sub'), list: theme.lightThemes, selected: theme.lightId },
  { scheme: 'dark' as const, title: t('ap.dark_theme'), sub: t('ap.dark_sub'), list: theme.darkThemes, selected: theme.darkId },
])

const rememberedPalettes = ref<Record<string, string>>({})
function choosePalette(id: string, family: string) {
  rememberedPalettes.value[family] = id
  theme.choose(id)
}
function selectedPalette(family: ThemeFamily, selected: string): Theme {
  return family.palettes.find((p) => p.id === selected) ?? family.palettes.find((p) => p.id === rememberedPalettes.value[family.id]) ?? family.palettes[0]!
}
function familyName(family: ThemeFamily): string {
  return family.id.startsWith('classic-') ? t('ap.classic') : family.palettes[0]!.name
}

// ---- import / export ----
const importOpen = ref(false)
const importText = ref('')
const importErrors = ref<string[]>([])
const importWarnings = ref<string[]>([])
const fileInput = ref<HTMLInputElement | null>(null)

function doImport(text: string) {
  const r = theme.importTheme(text)
  if (r.ok) {
    importErrors.value = []
    importWarnings.value = r.warnings
    importText.value = ''
    toasts.push(t('ap.added', { name: r.theme.name }), 'success')
  } else {
    importErrors.value = r.errors
    importWarnings.value = []
  }
}

async function onFile(e: Event) {
  const f = (e.target as HTMLInputElement).files?.[0]
  if (!f) return
  if (f.size > 64 * 1024) {
    importErrors.value = [t('ap.too_big')]
    return
  }
  doImport(await f.text())
  ;(e.target as HTMLInputElement).value = ''
}

function download(th: Theme) {
  const blob = new Blob([theme.exportTheme(th.id)], { type: 'application/json' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob)
  a.download = `${th.id}.runewatt-theme.json`
  a.click()
  setTimeout(() => URL.revokeObjectURL(a.href), 1000)
}

const sample = JSON.stringify(
  {
    id: 'midnight-garden',
    name: 'Midnight garden',
    scheme: 'dark',
    description: 'Night-blooming greens with a mint accent.',
    tokens: { bg: '#141B2D', surface: '#1C2540', 'surface-2': '#24304F', 'surface-3': '#2F3D63', ink: '#EEF1FA', 'ink-muted': '#A9B3CC', line: '#2C3758', accent: '#7FE0C2', 'accent-ink': '#0E2A22', on: '#7FE0C2', warn: '#F4C36A', danger: '#FF8A9A', glow: '#FFD48A', 'state-heat': '#FF9F6B' },
    radius: { s: 10, m: 18, l: 28 },
    effects: { glow: 1.1, elevation: 1 },
  },
  null,
  2,
)
</script>

<template>
  <div class="appearance">
    <section class="mode-block" aria-labelledby="mode-h">
      <h2 id="mode-h" class="visually-hidden">{{ t('ap.light_or_dark') }}</h2>
      <div class="mode" role="radiogroup" v-roving :aria-label="t('ap.light_or_dark')">
        <span class="mode-thumb" :data-pos="theme.mode" aria-hidden="true"></span>
        <button
          v-for="m in MODES"
          :key="m.id"
          type="button"
          role="radio"
          class="mode-opt"
          :aria-checked="theme.mode === m.id"
          @click="theme.setMode(m.id)"
        >
          <Icon :name="m.icon" :size="18" />
          <span>{{ t(m.label) }}</span>
        </button>
      </div>
      <p class="hint" aria-live="polite">{{ modeHint }}</p>
    </section>

    <section v-for="id in theme.missing" :key="id" class="moved" role="status" :data-testid="`moved-${id}`">
      <Icon name="download" :size="20" />
      <div class="moved-text">
        <h2 class="moved-title">{{ t('ap.moved_title', { name: movedTheme(id)!.name }) }}</h2>
        <p class="hint">{{ movedNote(id) }}</p>
      </div>
      <button v-if="canInstall(id)" v-busy="packs.status[id] === 'installing'" class="btn btn-primary" type="button" @click="packs.install(id)">
        <Icon name="download" :size="18" />{{ t('ap.moved_install') }}
      </button>
      <RouterLink v-else class="btn" :to="packs.status[id] === 'off' ? '/plugins' : '/plugins?browse=theme'">{{ t('ap.moved_plugins') }}</RouterLink>
    </section>

    <div class="slots">
      <section v-for="s in slots" :key="s.scheme" class="slot" :class="{ showing: theme.scheme === s.scheme }" :aria-labelledby="`slot-${s.scheme}`">
        <header class="slot-head">
          <h2 :id="`slot-${s.scheme}`">{{ s.title }}<NewPip v-if="s.scheme === 'light'" :ids="['theme-styles-2', 'theme-styles', 'themes-art']" /><NewPip id="theme-palettes" /></h2>
          <span class="pill pill-accent" :class="{ active: theme.scheme === s.scheme }">{{ t('ap.showing') }}</span>
        </header>
        <p class="hint">{{ s.sub }} {{ t('ap.style_hint') }}</p>
        <div class="cards" :aria-label="s.title">
          <div v-for="family in themeFamilies(s.list)" :key="family.id" class="theme-option"
            :class="{ selected: family.palettes.some((p) => p.id === s.selected) }">
            <button type="button" class="tcard"
              :aria-pressed="family.palettes.some((p) => p.id === s.selected)"
              @click="choosePalette(selectedPalette(family, s.selected).id, family.id)">
              <!-- No aria-label: the card is named by its visible theme name (the preview is aria-hidden). -->
              <ThemePreview :theme="selectedPalette(family, s.selected)" />
              <span class="tname">{{ familyName(family) }}</span>
              <span class="tick" aria-hidden="true"><Icon name="check" :size="14" /></span>
            </button>
            <div class="palettes" role="radiogroup" v-roving :aria-label="`${familyName(family)} — ${t('ap.palette')}`">
              <button v-for="palette in family.palettes" :key="palette.id" class="palette" type="button" role="radio"
                :aria-label="palette.name" :title="`${palette.name}: ${theme.describe(palette) ?? ''}`" :aria-checked="palette.id === s.selected"
                @click="choosePalette(palette.id, family.id)">
                <span class="palette-colors" aria-hidden="true"><i v-for="(color, i) in [palette.tokens.bg, palette.tokens.ink, palette.tokens.accent, palette.tokens.on]" :key="i" :style="{ background: color }"></i></span>
              </button>
            </div>
          </div>
        </div>

      </section>
    </div>
    <p class="hint more-themes">{{ t('ap.more_themes') }} <RouterLink to="/plugins?browse=theme">{{ t('ap.more_themes_link') }}</RouterLink><NewPip :ids="['hana', 'nightwire', 'shipboard', 'farmhouse-modern', 'theme-fonts-shapes', 'cassette-futurism', 'theme-packs-styles']" /></p>

    <section class="accent" aria-labelledby="accent-h">
      <div>
        <h2 id="accent-h">{{ t('ap.accent') }}</h2>
        <p class="hint">{{ t('ap.accent_hint') }}</p>
      </div>
      <div class="accents" role="radiogroup" v-roving :aria-label="t('ap.accent')">
        <button type="button" role="radio" class="acc none" :aria-checked="!theme.accent" @click="theme.accent = null">{{ t('ap.theme_default') }}</button>
        <button
          v-for="c in ACCENTS"
          :key="c"
          type="button"
          role="radio"
          class="acc"
          :aria-checked="theme.accent === c"
          :aria-label="t('ap.accent_named', { color: c })"
          :style="{ background: c }"
          @click="theme.accent = c"
        ></button>
        <label class="acc custom" :title="t('ap.pick_any')">
          <input type="color" :value="theme.accent ?? '#2747d6'" :aria-label="t('ap.custom_accent')" @input="theme.accent = ($event.target as HTMLInputElement).value" />
        </label>
      </div>
    </section>

    <section class="language" aria-labelledby="lang-h">
      <h2 id="lang-h">{{ t('language.title') }}<NewPip id="web-language" /></h2>
      <select class="input" :value="chosen" aria-labelledby="lang-h" data-testid="language" @change="chooseLanguage(($event.target as HTMLSelectElement).value)">
        <option value="">{{ t('language.browser') }} ({{ languageName(browserLocale) }})</option>
        <option v-for="l in LANGUAGES" :key="l" :value="l" :lang="l">{{ languageName(l) }}</option>
      </select>
      <p class="hint">{{ t('language.note') }}<NewPip id="names-your-language" /></p>
    </section>

    <section class="io" aria-labelledby="io-h">
      <div class="io-head">
        <div>
          <h2 id="io-h">{{ t('ap.own') }}</h2>
          <p class="hint">{{ t('ap.own_hint') }}</p>
        </div>
        <div class="row">
          <button class="btn" type="button" :aria-expanded="importOpen" @click="importOpen = !importOpen"><Icon name="upload" :size="18" />{{ t('ap.import') }}</button>
          <button class="btn btn-ghost" type="button" @click="download(theme.active)"><Icon name="download" :size="18" />{{ t('ap.export', { name: theme.active.name }) }}</button>
        </div>
      </div>
      <div v-if="importOpen" class="import">
        <textarea v-model="importText" class="input" :placeholder="sample" spellcheck="false" :aria-label="t('ap.theme_json')"></textarea>
        <ul v-if="importErrors.length" class="msgs err" role="alert">
          <li v-for="m in importErrors" :key="m">{{ m }}</li>
        </ul>
        <ul v-if="importWarnings.length" class="msgs warn">
          <li v-for="m in importWarnings" :key="m">{{ m }}</li>
        </ul>
        <div class="row">
          <button class="btn btn-primary" type="button" :disabled="!importText.trim()" @click="doImport(importText)"><Icon name="upload" :size="18" />{{ t('ap.import_theme') }}</button>
          <button class="btn" type="button" @click="fileInput?.click()">{{ t('ap.choose_file') }}</button>
          <button class="btn btn-ghost" type="button" @click="importText = sample">{{ t('ap.use_sample') }}</button>
          <input ref="fileInput" type="file" accept="application/json,.json" hidden @change="onFile" />
        </div>
      </div>
      <ul v-if="theme.custom.length" class="customs">
        <li v-for="th in theme.custom" :key="th.id">
          <span class="dotc" :style="{ background: th.tokens.accent }"></span>
          <span class="cname">{{ th.name }}</span>
          <span class="cscheme">{{ t(th.scheme === 'dark' ? 'ap.dark' : 'ap.light') }}</span>
          <button class="btn btn-small btn-ghost" type="button" @click="download(th)"><Icon name="download" :size="16" />{{ t('ap.export_short') }}</button>
          <button class="btn btn-small btn-ghost" type="button" @click="theme.removeCustom(th.id)"><Icon name="trash" :size="16" />{{ t('ap.remove') }}</button>
        </li>
      </ul>
    </section>
  </div>
</template>

<style scoped>
.appearance {
  display: grid;
  gap: 40px;
}
h2 {
  font-size: var(--t-xl);
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
  max-width: 64ch;
}

/* A saved style that's now a theme pack. */
.moved {
  display: flex;
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
  padding: 14px 18px;
  border-radius: var(--radius-m);
  background: var(--surface);
  border: 1px solid var(--line);
  border-left: 4px solid var(--notice);
}
.moved-text {
  flex: 1 1 280px;
  display: grid;
  gap: 2px;
}
.moved-title {
  font-size: var(--t-m);
}
.more-themes {
  margin-top: -24px;
}
.more-themes a {
  color: var(--link);
}

/* Mode switch: one sliding thumb, the page's one moment of motion. */
.mode-block {
  display: grid;
  gap: 12px;
}
.mode {
  position: relative;
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  width: min(100%, 480px);
  padding: 5px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: 1px solid var(--line);
  box-shadow: var(--elev-1);
}
.mode-thumb {
  position: absolute;
  top: 5px;
  bottom: 5px;
  left: 5px;
  width: calc((100% - 10px) / 3);
  border-radius: var(--radius-pill);
  background: var(--selection);
  box-shadow: 0 4px 14px color-mix(in oklab, var(--selection) 40%, transparent);
  transition: transform 420ms var(--ease-spring);
}
.mode-thumb[data-pos='system'] {
  transform: translateX(100%);
}
.mode-thumb[data-pos='dark'] {
  transform: translateX(200%);
}
.mode-opt {
  position: relative;
  z-index: 1;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  min-height: 46px;
  border-radius: var(--radius-pill);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  transition: color 240ms;
}
.mode-opt[aria-checked='true'] {
  color: var(--selection-ink);
}

/* Slots */
.slots .pill-accent {
  background: var(--selection-soft);
  color: color-mix(in oklab, var(--selection) 70%, var(--ink));
}
.slots {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 360px), 1fr));
  gap: 28px;
}
.slot {
  display: grid;
  gap: 10px;
  align-content: start;
}
.slot-head {
  display: flex;
  align-items: center;
  gap: 12px;
}
.cards {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  grid-auto-rows: 1fr;
  gap: 10px;
  margin-top: 6px;
}
.theme-option {
  display: grid;
  grid-template-rows: 1fr auto;
  min-width: 0;
  border: 2px solid transparent;
  border-radius: 14px;
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  box-shadow: 0 0 0 1px var(--line);
}
.theme-option.selected { border-color: var(--selection); }
.theme-option:has(.tcard:hover) { box-shadow: 0 0 0 1px var(--ink-muted); }
.tcard {
  position: relative;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  grid-template-rows: 104px 1fr;
  min-width: 0;
  align-items: center;
  gap: 12px;
  padding: 8px;
  text-align: left;
  border-radius: 12px;
}
.tcard:hover { background: var(--surface-2); }
.tmeta {
  display: grid;
  gap: 4px;
  min-width: 0;
  padding-right: 22px;
}
.tname {
  font-family: var(--font-display);
  font-weight: var(--weight-strong);
  font-size: var(--t-m);
  overflow-wrap: anywhere;
  display: flex;
  align-items: center;
  gap: 8px;
}
.tag {
  font-family: var(--font-body);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  background: var(--surface-2);
  border-radius: var(--radius-pill);
  padding: 1px 8px;
}
.tdesc {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.tick {
  position: absolute;
  top: 12px;
  right: 12px;
  width: 22px;
  height: 22px;
  border-radius: var(--radius-dot);
  display: grid;
  place-items: center;
  background: var(--selection);
  color: var(--selection-ink);
  transform: scale(0);
  transition: transform 260ms var(--ease-spring);
}
.theme-option.selected .tick {
  transform: scale(1);
}

.tcard :deep(.pv) { height: 104px; width: 100%; box-sizing: border-box; }
.tname { padding: 0 24px 0 4px; min-height: 3em; line-height: 1.5; }
.slot { min-width: 0; }
.slot-head { flex-wrap: wrap; }
/* Swatches wrap into rows, so a family with many palettes shows them all without scrolling. */
.palettes { display: flex; flex-wrap: wrap; align-content: flex-start; align-items: center; gap: 6px; padding: 0 8px 10px; min-height: 46px; }
.palette { flex: 0 0 36px; padding: 3px; border: 2px solid transparent; border-radius: 7px; }
.palette[aria-checked='true'] { border-color: var(--selection); }
.palette-colors { display: flex; height: 24px; overflow: hidden; border: 1px solid var(--line); border-radius: 3px; }
.palette-colors i { flex: 1; }
.mode-block > .hint { min-height: 4.5em; }
.slot-head .pill { visibility: hidden; }
.slot-head .pill.active { visibility: visible; }

/* Accent */
.accent {
  display: grid;
  gap: 14px;
}
.accents {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  align-items: center;
}
.acc {
  width: 38px;
  height: 38px;
  border-radius: var(--radius-dot);
  border: 3px solid var(--bg);
  box-shadow: 0 0 0 2px transparent;
  transition:
    box-shadow 160ms,
    transform 180ms var(--ease-spring);
}
.acc:hover {
  transform: scale(1.08);
}
.acc[aria-checked='true'] {
  box-shadow: 0 0 0 2.5px var(--ink);
}
.acc.none {
  width: auto;
  padding: 0 16px;
  border-radius: var(--radius-pill);
  border: 1px solid var(--control-line);
  background: var(--surface-2);
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
}
.acc.custom {
  display: grid;
  place-items: center;
  overflow: hidden;
  cursor: pointer;
  background: conic-gradient(#e5484d, #f5a524, #46a758, #12a5c4, #3e63dd, #8e4ec6, #e5484d);
}
.acc.custom input {
  opacity: 0;
  width: 100%;
  height: 100%;
  cursor: pointer;
}

/* Import / export */
.language {
  display: grid;
  gap: 10px;
  justify-items: start;
  padding-top: 28px;
  border-top: 1px solid var(--line);
}
.io {
  display: grid;
  gap: 16px;
  padding-top: 28px;
  border-top: 1px solid var(--line);
}
.io-head {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: flex-start;
  gap: 16px;
}
.io-head > .row {
  flex-basis: 100%;
}
.io-head > div:first-child {
  display: grid;
  gap: 6px;
}
.import {
  display: grid;
  gap: 12px;
}
.row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.msgs {
  margin: 0;
  padding: 12px 12px 12px 30px;
  border-radius: var(--radius-s);
  font-size: var(--t-s);
}
.msgs.err {
  background: var(--danger-soft);
}
.msgs.warn {
  background: var(--warn-soft);
}
.customs {
  list-style: none;
  padding: 0;
  margin: 0;
  display: grid;
  gap: 4px;
}
.customs li {
  display: flex;
  align-items: center;
  gap: 10px;
}
.cname {
  font-weight: var(--weight-strong);
}
.cscheme {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin-right: auto;
}
.dotc {
  width: 14px;
  height: 14px;
  border-radius: var(--radius-dot);
}

@media (max-width: 480px) {
  .mode-opt :deep(svg) {
    display: none;
  }
  .mode-opt {
    white-space: nowrap;
    font-size: var(--t-s);
  }
}
@media (max-width: 760px) {
  .slots {
    grid-template-columns: 1fr;
  }
  .tcard {
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
  }
}
</style>
