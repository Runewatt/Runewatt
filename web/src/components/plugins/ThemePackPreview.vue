<script setup lang="ts">
import { computed, onMounted, onBeforeUnmount, ref } from 'vue'
import { useHass } from '@/stores/hass'
import { readerLanguage } from '@/i18n'
import type { RegistryPlugin, ThemePackSummary } from '@/plugins/types'
const props = defineProps<{ themes: ThemePackSummary['themes']; source?: RegistryPlugin }>()
const hass = useHass()
const root = ref<HTMLElement | null>(null)
const loaded = ref<ThemePackSummary['themes'] | null>(null)
const status = ref('Loading preview...')
const themes = computed(() => loaded.value ?? props.themes)
const chosen = ref<Record<string, string>>({})
const families = computed(() => {
  const groups = new Map<string, ThemePackSummary['themes']>()
  for (const t of themes.value) { const key = t.family ?? t.id; groups.set(key, [...(groups.get(key) ?? []), t]) }
  return [...groups].map(([name, variants]) => ({ name, variants, theme: variants.find(t => t.id === chosen.value[name]) ?? variants[0]! }))
})
let observer: IntersectionObserver | undefined
async function load() {
  observer?.disconnect()
  if (!hass.conn || !props.source) return
  try {
    const p = await hass.conn.sendMessagePromise<RegistryPlugin>({ type: 'runewatt/plugins/inspect', ref: props.source.ref, language: readerLanguage.value })
    loaded.value = p.theme_pack?.themes ?? []
    if (!loaded.value.length) status.value = 'No preview in this package.'
  } catch { status.value = 'Preview unavailable.' }
}
onMounted(() => {
  if (themes.value.length || !props.source?.listing_only) return
  if (typeof IntersectionObserver === 'undefined') { void load(); return }
  observer = new IntersectionObserver((entries) => { if (entries.some((e) => e.isIntersecting)) void load() })
  if (root.value) observer.observe(root.value)
})
onBeforeUnmount(() => observer?.disconnect())
const color = (value: string | undefined, fallback: string) => value && /^#[0-9a-f]{3,8}$/i.test(value) ? value : fallback
</script>
<template>
  <div ref="root" class="previews">
    <div v-for="family in families" :key="family.name" class="preview" :style="{ '--p-bg': color(family.theme.palette?.bg, 'var(--bg)'), '--p-ink': color(family.theme.palette?.ink, 'var(--ink)'), '--p-surface': color(family.theme.palette?.surface, 'var(--surface)'), '--p-line': color(family.theme.palette?.line, 'var(--line)'), '--p-accent': color(family.theme.palette?.accent, 'var(--accent)'), '--p-accent-ink': color(family.theme.palette?.['accent-ink'], 'var(--accent-ink)') }">
      <header><strong>{{ family.name }}</strong><span>{{ family.theme.variant ?? family.theme.scheme }}</span></header>
      <div class="scene" aria-label="Illustrative dashboard preview">
        <div class="hero"><small>HOME, AT A GLANCE</small><b>Make room<br>for your day.</b><span>Thursday · 08:24</span></div>
        <div class="weather"><span>☀</span><b>21°</b><small>Living room</small></div>
        <div class="lights"><small>Evening lights</small><i></i><span>Warm &amp; low</span></div>
        <div class="energy"><small>Energy today</small><b>4.2 <em>kWh</em></b><svg viewBox="0 0 120 24" aria-hidden="true"><path d="M0 22 L12 18 L24 20 L36 8 L48 13 L60 6 L72 11 L84 3 L96 9 L108 4 L120 1" /></svg></div>
      </div>
      <div v-if="family.variants.length > 1" class="swatches" aria-label="Preview palette">
        <button v-for="t in family.variants" :key="t.id" type="button" :aria-label="`Preview ${t.variant ?? t.name}`" :aria-pressed="family.theme.id === t.id" @click.stop="chosen[family.name] = t.id">
          <i v-for="key in ['bg', 'ink', 'accent']" :key="key" :style="{ background: color(t.palette?.[key], 'var(--surface)') }"></i><span>{{ t.variant ?? t.name }}</span>
        </button>
      </div>
    </div>
    <p v-if="!themes.length" class="sub">{{ status }}</p>
  </div>
</template>
<style scoped>
.previews { display: grid; gap: 8px; min-width: 0; }
.preview { padding: 16px; border-radius: 14px; border: 1px solid var(--p-line); background: var(--p-bg); color: var(--p-ink); }
header { display: flex; justify-content: space-between; gap: 8px; font-size: 14px; }
header > span { opacity: .7; }
.scene { display: grid; grid-template-columns: 1.5fr 1fr; gap: 10px; margin-top: 16px; font-family: ui-sans-serif, system-ui; }
.scene > div { display: grid; align-content: space-between; gap: 8px; padding: 12px; border-radius: 10px; background: var(--p-surface); border: 1px solid var(--p-line); }
.scene .hero { background: transparent; border: 0; padding-left: 0; }
small { font-size: 10px; opacity: .8; } .hero small { letter-spacing: .1em; }
.hero b { font-size: 22px; line-height: 1.12; letter-spacing: -.04em; }
.hero > span, .lights > span { font-size: 10px; opacity: .75; }
.scene .weather { background: var(--p-accent); color: var(--p-accent-ink); }
.weather > span { font-size: 22px; }.weather b { font-size: 32px; line-height: 1; }
.lights i { width: 34px; height: 18px; border-radius: 20px; background: var(--p-accent); position: relative; }
.lights i::after { content: ''; position: absolute; width: 12px; height: 12px; border-radius: 50%; right: 3px; top: 3px; background: var(--p-accent-ink); }
.energy b { font-size: 18px; } em { font-size: 10px; font-style: normal; font-weight: normal; }
svg { width: 100%; height: 24px; }path { fill: none; stroke: var(--p-accent); stroke-width: 2; }
.swatches { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 14px; }
.swatches button { display: flex; align-items: center; padding: 4px; border: 1px solid var(--p-line); border-radius: 6px; font-size: 11px; }
.swatches button[aria-pressed=true] { outline: 2px solid var(--p-accent); outline-offset: 1px; }
.swatches i { width: 9px; height: 20px; }.swatches span { margin: 0 4px; }
</style>
