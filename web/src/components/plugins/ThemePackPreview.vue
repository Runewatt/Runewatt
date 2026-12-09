<script setup lang="ts">
import { computed, nextTick, onMounted, onBeforeUnmount, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { locale, readerLanguage, t } from '@/i18n'
import type { RegistryPlugin, ThemePackSummary } from '@/plugins/types'
const props = defineProps<{ themes: ThemePackSummary['themes']; source?: RegistryPlugin }>()
const hass = useHass()
const root = ref<HTMLElement | null>(null)
const loaded = ref<ThemePackSummary['themes'] | null>(null)
type Status = 'tpp.loading' | 'tpp.none' | 'tpp.unavailable'
const status = ref<Status>('tpp.loading')
const themes = computed(() => loaded.value ?? props.themes)
const chosen = ref<Record<string, string>>({})
const families = computed(() => {
  const groups = new Map<string, ThemePackSummary['themes']>()
  for (const th of themes.value) { const key = th.family ?? th.id; groups.set(key, [...(groups.get(key) ?? []), th]) }
  return [...groups].map(([name, variants]) => ({ name, variants, theme: variants.find((th) => th.id === chosen.value[name]) ?? variants[0]! }))
})
let observer: IntersectionObserver | undefined
// The previews sit side by side in a strip that scrolls a theme at a time, with arrows at whichever end has more.
const strip = ref<HTMLElement | null>(null)
const canBack = ref(false)
const canForward = ref(false)
function measure() {
  const el = strip.value
  if (!el) return
  canBack.value = el.scrollLeft > 2
  canForward.value = el.scrollLeft + el.clientWidth < el.scrollWidth - 2
}
function page(direction: 1 | -1) {
  const el = strip.value
  if (!el) return
  const reduce = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
  el.scrollBy({ left: direction * el.clientWidth * 0.9, behavior: reduce ? 'auto' : 'smooth' })
}
let resized: ResizeObserver | undefined
watch(() => themes.value.length, () => void nextTick(measure))
async function load() {
  observer?.disconnect()
  if (!hass.conn || !props.source) return
  try {
    const p = await hass.conn.sendMessagePromise<RegistryPlugin>({ type: 'runewatt/plugins/inspect', ref: props.source.ref, language: readerLanguage.value })
    loaded.value = p.theme_pack?.themes ?? []
    if (!loaded.value.length) status.value = 'tpp.none'
  } catch { status.value = 'tpp.unavailable' }
}
onMounted(() => {
  if (typeof ResizeObserver !== 'undefined' && strip.value) {
    resized = new ResizeObserver(measure)
    resized.observe(strip.value)
  }
  measure()
  if (themes.value.length || !props.source?.listing_only) return
  if (typeof IntersectionObserver === 'undefined') { void load(); return }
  observer = new IntersectionObserver((entries) => { if (entries.some((e) => e.isIntersecting)) void load() })
  if (root.value) observer.observe(root.value)
})
onBeforeUnmount(() => {
  observer?.disconnect()
  resized?.disconnect()
})
// The scene's clock reads the same Thursday morning in every language.
const when = computed(() => {
  const d = new Date(2026, 0, 1, 8, 24)
  return `${d.toLocaleDateString(locale.value, { weekday: 'long' })} · ${d.toLocaleTimeString(locale.value, { hour: '2-digit', minute: '2-digit' })}`
})
const color = (value: string | undefined, fallback: string) => value && /^#[0-9a-f]{3,8}$/i.test(value) ? value : fallback
</script>
<template>
  <div ref="root" class="tpp">
    <div ref="strip" class="previews" @scroll.passive="measure">
      <div v-for="family in families" :key="family.name" class="preview" :style="{ '--p-bg': color(family.theme.palette?.bg, 'var(--bg)'), '--p-ink': color(family.theme.palette?.ink, 'var(--ink)'), '--p-surface': color(family.theme.palette?.surface, 'var(--surface)'), '--p-line': color(family.theme.palette?.line, 'var(--line)'), '--p-accent': color(family.theme.palette?.accent, 'var(--accent)'), '--p-accent-ink': color(family.theme.palette?.['accent-ink'], 'var(--accent-ink)') }">
        <header><strong>{{ family.name }}</strong><span>{{ family.theme.variant ?? family.theme.scheme }}</span></header>
        <div class="scene" role="img" :aria-label="t('tpp.scene')">
          <div class="hero"><small>{{ t('tpp.glance') }}</small><b>{{ t('tpp.hero') }}</b><span>{{ when }}</span></div>
          <div class="weather"><span>☀</span><b>21°</b><small>{{ t('tpp.living') }}</small></div>
          <div class="lights"><small>{{ t('tpp.lights') }}</small><i></i><span>{{ t('tpp.warm') }}</span></div>
          <div class="energy"><small>{{ t('tpp.energy') }}</small><b>4.2 <em>kWh</em></b><svg viewBox="0 0 120 24" aria-hidden="true"><path d="M0 22 L12 18 L24 20 L36 8 L48 13 L60 6 L72 11 L84 3 L96 9 L108 4 L120 1" /></svg></div>
        </div>
        <div v-if="family.variants.length > 1" class="swatches" role="group" :aria-label="t('tpp.palette')">
          <button v-for="v in family.variants" :key="v.id" type="button" :aria-label="t('tpp.preview', { name: v.variant ?? v.name })" :aria-pressed="family.theme.id === v.id" @click.stop="chosen[family.name] = v.id">
            <i v-for="key in ['bg', 'ink', 'accent']" :key="key" :style="{ background: color(v.palette?.[key], 'var(--surface)') }"></i><span>{{ v.variant ?? v.name }}</span>
          </button>
        </div>
      </div>
    </div>
    <button v-if="canBack" class="nav back" type="button" :aria-label="t('tpp.prev')" @click="page(-1)"><Icon name="chevron" :size="18" /></button>
    <button v-if="canForward" class="nav forward" type="button" :aria-label="t('tpp.next')" @click="page(1)"><Icon name="chevron" :size="18" /></button>
    <p v-if="!themes.length" class="sub">{{ t(status) }}</p>
  </div>
</template>
<style scoped>
.tpp { position: relative; min-width: 0; }
/* Side by side, each a fixed tile's width, so a pack's themes compare at a glance; more than fit scroll, a theme at a
   time, and a narrow card shows one with the next peeking in. */
.previews {
  display: grid; grid-auto-flow: column; grid-auto-columns: minmax(min(260px, 88%), 340px); gap: 12px;
  overflow-x: auto; overscroll-behavior-x: contain; scroll-snap-type: x mandatory; scrollbar-width: thin;
  padding-bottom: 4px;
}
.nav {
  position: absolute; top: calc(50% - 18px); width: 36px; height: 36px; display: grid; place-items: center;
  border-radius: 50%; border: var(--outline); background: var(--surface-2, var(--surface)); color: var(--ink);
  box-shadow: 0 2px 10px rgb(0 0 0 / .35);
}
.nav.back { left: -12px; } .nav.back .icon { transform: scaleX(-1); }
.nav.forward { right: -12px; }
.preview { scroll-snap-align: start; padding: 16px; border-radius: 14px; border: 1px solid var(--p-line); background: var(--p-bg); color: var(--p-ink); }
header { display: flex; justify-content: space-between; gap: 8px; font-size: 14px; }
header > span { opacity: .7; }
.scene { display: grid; grid-template-columns: 1.5fr 1fr; gap: 10px; margin-top: 16px; font-family: ui-sans-serif, system-ui; }
.scene > div { display: grid; align-content: space-between; gap: 8px; padding: 12px; border-radius: 10px; background: var(--p-surface); border: 1px solid var(--p-line); }
.scene .hero { background: transparent; border: 0; padding-left: 0; }
small { font-size: 10px; opacity: .8; } .hero small { letter-spacing: .1em; text-transform: uppercase; }
.hero b { font-size: 22px; line-height: 1.12; letter-spacing: -.04em; max-width: 7em; text-wrap: balance; }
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
