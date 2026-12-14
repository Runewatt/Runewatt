<script setup lang="ts">
// The map card: zones to scale around home, with people and phones on them. Drawn here, with
// no map service, so where everyone is stays in the home (docs/dashboards.md, "Map").
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { t } from '@/i18n'
import { formatDistance, initials, layout, placesOf, scaleBar } from '../map'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()

const box = ref<HTMLElement | null>(null)
const size = ref({ w: 320, h: 220 })
let ro: ResizeObserver | null = null
onMounted(() => {
  if (!box.value) return
  const r = box.value.getBoundingClientRect()
  if (r.width && r.height) size.value = { w: r.width, h: r.height }
  if (typeof ResizeObserver === 'undefined') return
  ro = new ResizeObserver(([e]) => {
    const { width, height } = e!.contentRect
    if (width && height) size.value = { w: width, h: height }
  })
  ro.observe(box.value)
})
onBeforeUnmount(() => ro?.disconnect())

const imperial = computed(() => hass.config?.unit_system.length === 'mi')
const places = computed(() => placesOf(props.card.entities ?? [], hass.entities))
const view = computed(() => layout(places.value.zones, places.value.markers, size.value.w, size.value.h, imperial.value))
const bar = computed(() => {
  if (!view.value) return null
  const s = scaleBar((size.value.w / 4) * view.value.scale, imperial.value)
  return { px: s.m / view.value.scale, label: s.label }
})
const describe = (m: { name: string; where: string; accuracy?: number; inZone: boolean }) => {
  const parts = [m.where]
  if (m.accuracy) parts.push(t('mp.within', { distance: formatDistance(m.accuracy, imperial.value) }))
  if (m.inZone) parts.push(t('mp.no_exact'))
  return `${m.name}: ${parts.join(', ')}`
}
</script>

<template>
  <div class="dcard map">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <div ref="box" class="ground" data-testid="map-ground">
      <template v-if="view">
        <svg class="layer" :width="size.w" :height="size.h" aria-hidden="true">
          <g v-for="z in view.zones" :key="z.item.id" class="zone" :class="{ home: z.item.home, passive: z.item.passive }">
            <circle :cx="z.x" :cy="z.y" :r="Math.max(z.r, 4)" />
            <text :x="z.x" :y="z.y - Math.max(z.r, 4) - 6" text-anchor="middle">{{ z.item.name }}</text>
          </g>
          <circle v-for="m in view.markers.filter((m) => m.r > 14)" :key="`acc-${m.item.id}`" class="accuracy" :cx="m.x" :cy="m.y" :r="m.r" />
          <g v-if="bar" class="scale" :transform="`translate(12 ${size.h - 14})`">
            <path :d="`M0 -5V0H${bar.px}V-5`" />
            <text :x="bar.px + 6" y="0">{{ bar.label }}</text>
          </g>
        </svg>
        <button
          v-for="m in view.markers"
          :key="m.item.id"
          type="button"
          class="marker"
          :class="[m.item.kind, { approx: m.item.inZone }]"
          :style="{ left: `${m.x}px`, top: `${m.y}px` }"
          :aria-label="describe(m.item)"
          :title="describe(m.item)"
          :data-marker="m.item.id"
          @click="ui.openEntity(m.item.id)"
        >
          <span class="dot">
            <img v-if="m.item.picture" :src="m.item.picture" alt="" />
            <Icon v-else-if="m.item.kind === 'tracker'" name="phone" :size="14" />
            <template v-else>{{ initials(m.item.name) }}</template>
          </span>
          <span class="nm">{{ m.item.name }}</span>
        </button>
        <button
          v-for="f in view.far"
          :key="f.marker.id"
          type="button"
          class="far"
          :style="{ left: `${f.x}px`, top: `${f.y}px` }"
          :aria-label="`${f.marker.name}: ${f.marker.where}, ${f.away}`"
          :data-far="f.marker.id"
          @click="ui.openEntity(f.marker.id)"
        >
          <strong>{{ f.marker.name }}</strong> {{ f.away }}
        </button>
      </template>
      <p v-else class="empty" data-testid="map-empty">{{ t('cm.no_location') }}</p>
    </div>
    <p v-if="places.unplaced.length" class="unplaced" data-testid="map-unplaced">
      <span v-for="u in places.unplaced" :key="u.id">{{ u.name }}: {{ u.where }}</span>
    </p>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.map {
  gap: 8px;
}
.ground {
  position: relative;
  flex: 1;
  min-height: 120px;
  margin: 0 calc(var(--card-pad, 14px) * -0.5);
  border-radius: var(--radius-s, 8px);
  overflow: hidden;
  /* Graph paper, so it reads as ground without a map service's tiles. */
  background-color: var(--surface-2);
  background-image:
    linear-gradient(color-mix(in srgb, var(--ink) 6%, transparent) 1px, transparent 1px),
    linear-gradient(90deg, color-mix(in srgb, var(--ink) 6%, transparent) 1px, transparent 1px);
  background-size: 24px 24px;
}
.layer {
  position: absolute;
  inset: 0;
  overflow: visible;
}
.zone circle {
  fill: color-mix(in srgb, var(--accent) 12%, transparent);
  stroke: color-mix(in srgb, var(--accent) 55%, transparent);
  stroke-width: 1.5;
}
.zone.home circle {
  fill: color-mix(in srgb, var(--accent) 20%, transparent);
  stroke: var(--accent);
}
.zone.passive circle {
  stroke-dasharray: 4 3;
}
.zone text,
.scale text {
  fill: var(--ink-muted);
  font-size: 11px;
  font-weight: var(--weight-label);
}
.scale text {
  dominant-baseline: middle;
  transform: translateY(-3px);
}
.scale path {
  fill: none;
  stroke: var(--ink-muted);
  stroke-width: 1.5;
}
.accuracy {
  fill: color-mix(in srgb, var(--accent) 8%, transparent);
  stroke: color-mix(in srgb, var(--accent) 35%, transparent);
  stroke-dasharray: 2 3;
}
.marker {
  position: absolute;
  display: grid;
  justify-items: center;
  gap: 2px;
  transform: translate(-50%, -14px);
  padding: 0;
  background: none;
  border: 0;
  color: var(--ink);
}
.dot {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border-radius: var(--radius-dot);
  overflow: hidden;
  background: var(--accent);
  color: var(--accent-ink, #fff);
  font-size: 11px;
  font-weight: 800;
  box-shadow: 0 0 0 2px var(--surface), var(--elev-1);
}
.tracker .dot {
  width: 22px;
  height: 22px;
  background: var(--surface);
  color: var(--accent);
  box-shadow: 0 0 0 2px var(--accent);
}
.approx .dot {
  box-shadow: 0 0 0 2px var(--surface), 0 0 0 4px color-mix(in srgb, var(--accent) 35%, transparent);
}
.dot img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.nm {
  max-width: 96px;
  padding: 0 5px;
  border-radius: 6px;
  background: color-mix(in srgb, var(--surface) 85%, transparent);
  font-size: 11px;
  font-weight: var(--weight-strong);
  line-height: 1.5;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.marker:focus-visible .dot,
.far:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
.far {
  position: absolute;
  transform: translate(-50%, -50%);
  max-width: 60%;
  padding: 2px 8px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: var(--outline);
  box-shadow: var(--elev-1);
  color: var(--ink-muted);
  font-size: 11px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.far strong {
  color: var(--ink);
}
.empty {
  position: absolute;
  inset: 0;
  display: grid;
  place-content: center;
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.unplaced {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
</style>
