<script setup lang="ts">
import { computed, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import type { IconName } from '@/components/icons'
import ThemePreview from '@/components/settings/ThemePreview.vue'
import { useThemeStore, type ThemeMode } from '@/stores/theme'
import { useToasts } from '@/stores/toasts'
import type { Theme } from '@/themes/schema'
import { LANGUAGES, browserLocale, chooseLanguage, chosen, languageName, t } from '@/i18n'

const theme = useThemeStore()
const toasts = useToasts()

const MODES: { id: ThemeMode; label: string; icon: IconName }[] = [
  { id: 'light', label: 'Light', icon: 'sun' },
  { id: 'system', label: 'Match device', icon: 'monitor' },
  { id: 'dark', label: 'Dark', icon: 'moon' },
]
const ACCENTS = ['#2747D6', '#8EA2FF', '#0B6E85', '#2E6A3A', '#C43D27', '#FF4FA3', '#A06CFF', '#D9B26F']

const modeHint = computed(() => {
  if (theme.mode === 'system') return `Your device is in ${theme.systemDark ? 'dark' : 'light'} mode, so ${theme.active.name} is showing. It switches by itself when your device does.`
  return `${theme.active.name} is showing. Runewatt ignores your device's setting until you switch back to Match device.`
})

const slots = computed(() => [
  { scheme: 'light' as const, title: 'Light theme', sub: 'Used in light mode, and by day when matching your device.', list: theme.lightThemes, selected: theme.lightId },
  { scheme: 'dark' as const, title: 'Dark theme', sub: 'Used in dark mode, and at night when matching your device.', list: theme.darkThemes, selected: theme.darkId },
])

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
    toasts.push(`Added the ${r.theme.name} theme`, 'success')
  } else {
    importErrors.value = r.errors
    importWarnings.value = []
  }
}

async function onFile(e: Event) {
  const f = (e.target as HTMLInputElement).files?.[0]
  if (!f) return
  if (f.size > 64 * 1024) {
    importErrors.value = ['That file is larger than 64 KB, which is too big to be a theme.']
    return
  }
  doImport(await f.text())
  ;(e.target as HTMLInputElement).value = ''
}

function download(t: Theme) {
  const blob = new Blob([theme.exportTheme(t.id)], { type: 'application/json' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob)
  a.download = `${t.id}.runewatt-theme.json`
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
      <h2 id="mode-h" class="visually-hidden">Light or dark</h2>
      <div class="mode" role="radiogroup" aria-label="Light or dark">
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
          <span>{{ m.label }}</span>
        </button>
      </div>
      <p class="hint" aria-live="polite">{{ modeHint }}</p>
    </section>

    <div class="slots">
      <section v-for="s in slots" :key="s.scheme" class="slot" :class="{ showing: theme.scheme === s.scheme }" :aria-labelledby="`slot-${s.scheme}`">
        <header class="slot-head">
          <h2 :id="`slot-${s.scheme}`">{{ s.title }}<NewPip v-if="s.scheme === 'light'" id="themes-art" /></h2>
          <span v-if="theme.scheme === s.scheme" class="pill pill-accent">Showing now</span>
        </header>
        <p class="hint">{{ s.sub }} The ones at the end go further: glass, patterns and old screens.</p>
        <div class="cards" role="radiogroup" :aria-label="s.title">
          <button
            v-for="t in s.list"
            :key="t.id"
            type="button"
            role="radio"
            class="tcard"
            :aria-checked="s.selected === t.id"
            :aria-label="t.name"
            @click="theme.choose(t.id)"
          >
            <ThemePreview :theme="t" />
            <span class="tmeta">
              <span class="tname">{{ t.name }}<span v-if="!theme.isBuiltin(t.id)" class="tag">imported</span></span>
              <span class="tdesc">{{ t.description ?? (t.scheme === 'dark' ? 'Dark theme' : 'Light theme') }}</span>
            </span>
            <span class="tick" aria-hidden="true"><Icon name="check" :size="14" /></span>
          </button>
        </div>
      </section>
    </div>

    <section class="accent" aria-labelledby="accent-h">
      <div>
        <h2 id="accent-h">Accent color</h2>
        <p class="hint">Recolors buttons, links and focus rings in every theme. Text on the accent switches between light and dark to stay readable.</p>
      </div>
      <div class="accents" role="radiogroup" aria-label="Accent color">
        <button type="button" role="radio" class="acc none" :aria-checked="!theme.accent" @click="theme.accent = null">Theme default</button>
        <button
          v-for="c in ACCENTS"
          :key="c"
          type="button"
          role="radio"
          class="acc"
          :aria-checked="theme.accent === c"
          :aria-label="`Accent ${c}`"
          :style="{ background: c }"
          @click="theme.accent = c"
        ></button>
        <label class="acc custom" title="Pick any color">
          <input type="color" :value="theme.accent ?? '#2747d6'" aria-label="Custom accent color" @input="theme.accent = ($event.target as HTMLInputElement).value" />
        </label>
      </div>
    </section>

    <section class="language" aria-labelledby="lang-h">
      <h2 id="lang-h">{{ t('language.title') }}<NewPip id="web-language" /></h2>
      <select class="input" :value="chosen" aria-labelledby="lang-h" data-testid="language" @change="chooseLanguage(($event.target as HTMLSelectElement).value)">
        <option value="">{{ t('language.browser') }} ({{ languageName(browserLocale) }})</option>
        <option v-for="l in LANGUAGES" :key="l" :value="l" :lang="l">{{ languageName(l) }}</option>
      </select>
      <p class="hint">{{ t('language.note') }}</p>
    </section>

    <section class="io" aria-labelledby="io-h">
      <div class="io-head">
        <div>
          <h2 id="io-h">Your own themes</h2>
          <p class="hint">A theme is a small JSON file of colors, corner sizes and fonts, and optionally a backdrop pattern and glass. Runewatt checks every color and the text contrast before using it, and never runs code from a theme. The format is in docs/ui.md.</p>
        </div>
        <div class="row">
          <button class="btn" type="button" :aria-expanded="importOpen" @click="importOpen = !importOpen"><Icon name="upload" :size="18" />Import a theme</button>
          <button class="btn btn-ghost" type="button" @click="download(theme.active)"><Icon name="download" :size="18" />Export {{ theme.active.name }}</button>
        </div>
      </div>
      <div v-if="importOpen" class="import">
        <textarea v-model="importText" class="input" :placeholder="sample" spellcheck="false" aria-label="Theme JSON"></textarea>
        <ul v-if="importErrors.length" class="msgs err" role="alert">
          <li v-for="m in importErrors" :key="m">{{ m }}</li>
        </ul>
        <ul v-if="importWarnings.length" class="msgs warn">
          <li v-for="m in importWarnings" :key="m">{{ m }}</li>
        </ul>
        <div class="row">
          <button class="btn btn-primary" type="button" :disabled="!importText.trim()" @click="doImport(importText)"><Icon name="upload" :size="18" />Import theme</button>
          <button class="btn" type="button" @click="fileInput?.click()">Choose file</button>
          <button class="btn btn-ghost" type="button" @click="importText = sample">Use the sample</button>
          <input ref="fileInput" type="file" accept="application/json,.json" hidden @change="onFile" />
        </div>
      </div>
      <ul v-if="theme.custom.length" class="customs">
        <li v-for="t in theme.custom" :key="t.id">
          <span class="dotc" :style="{ background: t.tokens.accent }"></span>
          <span class="cname">{{ t.name }}</span>
          <span class="cscheme">{{ t.scheme === 'dark' ? 'Dark' : 'Light' }}</span>
          <button class="btn btn-small btn-ghost" type="button" @click="download(t)"><Icon name="download" :size="16" />Export</button>
          <button class="btn btn-small btn-ghost" type="button" @click="theme.removeCustom(t.id)"><Icon name="trash" :size="16" />Remove</button>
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
  border-radius: 999px;
  background: var(--surface);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.mode-thumb {
  position: absolute;
  top: 5px;
  bottom: 5px;
  left: 5px;
  width: calc((100% - 10px) / 3);
  border-radius: 999px;
  background: var(--accent);
  box-shadow: 0 4px 14px color-mix(in oklab, var(--accent) 40%, transparent);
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
  border-radius: 999px;
  font-weight: 700;
  color: var(--ink-muted);
  transition: color 240ms;
}
.mode-opt[aria-checked='true'] {
  color: var(--accent-ink);
}

/* Slots */
.slots {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(420px, 1fr));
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
  gap: 10px;
  margin-top: 6px;
}
.tcard {
  position: relative;
  display: grid;
  grid-template-columns: 196px 1fr;
  align-items: center;
  gap: 16px;
  padding: 8px 16px 8px 8px;
  text-align: left;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 2px solid transparent;
  outline: var(--outline-w) solid var(--line);
  box-shadow: var(--elev-1);
  transition:
    border-color 200ms,
    transform 220ms var(--ease-spring),
    box-shadow 200ms;
}
.tcard:hover {
  transform: translateY(-2px);
  box-shadow: var(--elev-2);
}
.tcard[aria-checked='true'] {
  border-color: var(--accent);
}
.tmeta {
  display: grid;
  gap: 4px;
  min-width: 0;
  padding-right: 22px;
}
.tname {
  font-family: var(--font-display);
  font-weight: 700;
  font-size: var(--t-l);
  display: flex;
  align-items: center;
  gap: 8px;
}
.tag {
  font-family: var(--font-body);
  font-size: var(--t-xs);
  font-weight: 700;
  color: var(--ink-muted);
  background: var(--surface-2);
  border-radius: 99px;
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
  border-radius: 50%;
  display: grid;
  place-items: center;
  background: var(--accent);
  color: var(--accent-ink);
  transform: scale(0);
  transition: transform 260ms var(--ease-spring);
}
.tcard[aria-checked='true'] .tick {
  transform: scale(1);
}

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
  border-radius: 50%;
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
  border-radius: 99px;
  border: 0;
  background: var(--surface-2);
  font-size: var(--t-s);
  font-weight: 700;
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
  align-items: flex-end;
  gap: 16px;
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
  font-weight: 700;
}
.cscheme {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin-right: auto;
}
.dotc {
  width: 14px;
  height: 14px;
  border-radius: 50%;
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
    grid-template-columns: 132px 1fr;
    gap: 12px;
  }
}
</style>
