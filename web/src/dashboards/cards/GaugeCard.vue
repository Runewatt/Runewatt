<script setup lang="ts">
import { computed } from 'vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import CardMissing from './CardMissing.vue'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const value = computed(() => Number(e.value?.state))
const min = computed(() => props.card.options?.min ?? 0)
const max = computed(() => props.card.options?.max ?? 100)
const unit = computed(() => props.card.options?.unit ?? String(e.value?.attributes.unit_of_measurement ?? ''))
const frac = computed(() => (Number.isFinite(value.value) ? Math.max(0, Math.min(1, (value.value - min.value) / (max.value - min.value || 1))) : 0))
const color = computed(() => {
  const bands = [...(props.card.options?.bands ?? [])].sort((a, b) => a.from - b.from)
  let c = 'var(--accent)'
  for (const b of bands) if (value.value >= b.from) c = b.color
  return c
})
// A 240° arc.
const R = 52
const C = 2 * Math.PI * R
const ARC = (240 / 360) * C
</script>

<template>
  <CardMissing v-if="!e" :entity="card.entity" />
  <div v-else class="dcard gauge" role="meter" :aria-valuemin="min" :aria-valuemax="max" :aria-valuenow="Number.isFinite(value) ? value : undefined" :aria-label="card.title || entityName(e)">
    <span class="dcard-title">{{ card.title || entityName(e) }}</span>
    <svg viewBox="0 0 140 120" class="arc" aria-hidden="true">
      <circle cx="70" cy="70" :r="R" fill="none" stroke="var(--surface-3)" stroke-width="12" stroke-linecap="round" :stroke-dasharray="`${ARC} ${C}`" transform="rotate(150 70 70)" />
      <circle
        cx="70"
        cy="70"
        :r="R"
        fill="none"
        :stroke="color"
        stroke-width="12"
        stroke-linecap="round"
        :stroke-dasharray="`${ARC * frac} ${C}`"
        transform="rotate(150 70 70)"
        class="fill"
      />
      <text x="70" y="74" text-anchor="middle" class="num">{{ Number.isFinite(value) ? Math.round(value * 10) / 10 : '—' }}</text>
      <text x="70" y="94" text-anchor="middle" class="unit">{{ unit }}</text>
    </svg>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.gauge {
  align-items: center;
}
.gauge .dcard-title {
  align-self: flex-start;
}
.arc {
  width: 100%;
  max-width: 170px;
  margin-top: -6px;
}
.fill {
  transition: stroke-dasharray calc(600ms * var(--motion-k, 1)) var(--ease-out);
}
.num {
  font-family: var(--font-num, var(--font-display));
  font-weight: var(--weight-strong);
  font-size: 26px;
  fill: var(--ink);
  font-variant-numeric: tabular-nums;
}
.unit {
  font-size: 11px;
  fill: var(--ink-muted);
}
</style>
