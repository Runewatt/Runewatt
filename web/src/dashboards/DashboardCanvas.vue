<script setup lang="ts">
import { themeVars } from '@/themes/apply'
import { computed, provide } from 'vue'
import { useThemeStore } from '@/stores/theme'
import type { Card, Dashboard, DashboardTheme } from './types'
import { compileTheme, fromAppTheme, type AssetResolver } from './theme'
import DashSection from './DashSection.vue'
import DashCard from './DashCard.vue'
import EntityBadges from './EntityBadges.vue'
import { ACTION_LAYOUT, themeActionLayout } from './actionLayout'
import { METER_STYLE, themeMeterStyle } from './meter'
import { THEME_TEXT } from '@/themes/text'

const props = defineProps<{
  dashboard: Dashboard
  theme: DashboardTheme | null
  editing?: boolean
  /** Inside the theme editor: the background is contained instead of filling the page. */
  preview?: boolean
  resolveAsset?: AssetResolver
  /** Screen mode: only this card, filling the page (ScreenMode.vue). */
  only?: Card | null
}>()
const emit = defineEmits<{ editCard: [sectionId: string, card: Card | null] }>()
const app = useThemeStore()
const fixedApp = computed(() => (props.dashboard.theme?.startsWith('app:') ? app.sharedTheme(props.dashboard.theme.slice(4)) : undefined))

// With no dashboard theme, overrides (dashboard, section, card) cascade on the app theme.
const base = computed<DashboardTheme | null>(() => props.theme ?? fromAppTheme(app.active as unknown as Parameters<typeof fromAppTheme>[0]))
const compiled = computed(() => (base.value ? compileTheme(base.value, props.resolveAsset ?? (() => null), props.dashboard.theme_overrides) : null))
/** Variables for the scope: none when following the app theme without overrides (just inherit). */
const scopeVars = computed(() => {
  const vars = { ...(props.theme || props.dashboard.theme_overrides ? (compiled.value?.vars ?? {}) : {}), ...(fixedApp.value ? themeVars(fixedApp.value, { texture: app.textures[fixedApp.value.id] }) : {}) }
  if (fixedApp.value && props.dashboard.theme_overrides?.palette) {
    for (const key of Object.keys(props.dashboard.theme_overrides.palette)) {
      const value = compiled.value?.vars[`--${key}`]
      if (value) vars[`--${key}`] = value
    }
  }
  return vars
})
// Button rows that don't pick a layout follow the theme (an app theme's widgets.actions).
provide(ACTION_LAYOUT, computed(() => themeActionLayout(fixedApp.value ?? app.active, !!props.theme)))
// How gauge cards draw their value: a pinned app theme's, a dashboard theme's, or the app's.
provide(METER_STYLE, computed(() => themeMeterStyle(fixedApp.value, props.theme, app.active)))
// The theme's subtitle under the headline: a pinned app theme's, a dashboard theme's own, or the
// app theme's (a dashboard theme has no brand; the rail shows the app theme's).
provide(THEME_TEXT, computed(() => (fixedApp.value ? fixedApp.value.text : props.theme ? props.theme.text : app.active.text)))
const hasImage = computed(() => !!scopeVars.value['--dash-bg-image'])
const dashCols = computed(() => Math.max(1, Math.min(4, props.dashboard.columns ?? 1)))
defineExpose({ compiled })
</script>

<template>
  <div
    class="scope"
    :class="{ preview, themed: !!theme, screen: !!only }"
    :style="scopeVars"
    :data-scheme="theme?.scheme"
    :data-icons="compiled?.icons"
    :data-motion="compiled?.motion"
    :data-density="compiled?.density"
    data-dashboard-scope
  >
    <div v-if="theme || dashboard.theme_overrides" class="bg" :class="{ image: hasImage, app: !!fixedApp && !dashboard.theme_overrides?.background }" aria-hidden="true"></div>
    <div v-if="only" class="only">
      <DashCard :card="only" :compiled="compiled" :cols="1" />
    </div>
    <div v-else class="body" :class="{ multi: dashCols > 1 }" :style="{ '--dash-cols-max': dashCols }">
      <slot name="before" />
      <EntityBadges v-if="dashboard.badges?.length" :ids="dashboard.badges" class="dash-badges" />
      <DashSection
        v-for="(s, i) in dashboard.sections"
        :key="s.id"
        :section="s"
        :compiled="compiled"
        :theme="base"
        :editing="editing"
        :index="i"
        :total="dashboard.sections.length"
        @edit-card="(c) => emit('editCard', s.id, c)"
      />
      <slot />
    </div>
  </div>
</template>

<style scoped>
.scope {
  position: relative;
  color: var(--ink);
  font-family: var(--font-body);
  font-weight: var(--body-weight, 400);
  color-scheme: inherit;
}
.scope.themed {
  text-shadow: none;
}
.scope.themed[data-scheme='dark'] {
  color-scheme: dark;
}
.scope.themed[data-scheme='light'] {
  color-scheme: light;
}
.bg {
  position: fixed;
  inset: 0 0 0 var(--nav-w);
  z-index: 0;
  pointer-events: none;
  background: var(--dash-bg);
}
.bg.app { background-color: var(--bg); background-image: var(--page-art); background-size: var(--page-art-size); background-position: var(--page-art-position, 0 0); }
.preview .bg {
  position: absolute;
  inset: 0;
  border-radius: inherit;
}
.bg.image::before,
.bg.image::after {
  content: '';
  position: absolute;
  inset: 0;
}
.bg.image::before {
  background-image: var(--dash-bg-image);
  background-size: var(--dash-bg-size, cover);
  background-repeat: var(--dash-bg-repeat, no-repeat);
  background-position: center;
}
/* The dim layer guarantees a readable floor over any image (min 35%, enforced by the validator). */
.bg.image::after {
  background: var(--bg);
  opacity: var(--dash-bg-dim, 0.5);
}
.body {
  position: relative;
  z-index: 1;
}
/* Screen mode: one card, edge to edge, over the dashboard's background. */
.scope.screen,
.only {
  position: absolute;
  inset: 0;
}
.screen .bg {
  inset: 0;
}
.only {
  z-index: 1;
  display: flex;
}
.only > :deep(.cell) {
  flex: 1;
}
.only :deep(.dcard) {
  border-radius: 0;
}
.dash-badges {
  margin-bottom: 22px;
  grid-column: 1 / -1;
}
/* Sections side by side (Lovelace's sections view): fewer on narrower screens, up to the
   dashboard's columns. Slots (hero, add-section) span the full width. */
.body.multi {
  --dash-cols: var(--dash-cols-max);
  display: grid;
  grid-template-columns: repeat(var(--dash-cols), minmax(0, 1fr));
  column-gap: 28px;
  align-items: start;
}
.body.multi > :deep(:not(section)) {
  grid-column: 1 / -1;
}
@media (max-width: 1560px) {
  .body.multi {
    --dash-cols: min(var(--dash-cols-max), 3);
  }
}
@media (max-width: 1180px) {
  .body.multi {
    --dash-cols: min(var(--dash-cols-max), 2);
  }
}
@media (max-width: 820px) {
  .body.multi {
    --dash-cols: 1;
  }
}
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .bg {
    inset: 0;
  }
}
@media (prefers-reduced-motion: reduce) {
  .scope {
    --motion-k: 0;
  }
}
.scope[data-motion='none'] :deep(*) {
  transition-duration: 0ms !important;
  animation-duration: 0ms !important;
}
</style>
