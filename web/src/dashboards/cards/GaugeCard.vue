<script setup lang="ts">
import { computed } from 'vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { t, type Key } from '@/i18n'
import { METER_CELLS, litCells, meterColor, meterFrac, severityEnd, tickAngles, useMeterStyle } from '../meter'
import CardMissing from './CardMissing.vue'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const value = computed(() => Number(e.value?.state))
const min = computed(() => props.card.options?.min ?? 0)
const max = computed(() => props.card.options?.max ?? 100)
const unit = computed(() => props.card.options?.unit ?? String(e.value?.attributes.unit_of_measurement ?? ''))
const frac = computed(() => meterFrac(value.value, min.value, max.value))
const style = useMeterStyle(() => props.card.options)
// The theme's warn or danger color past the card's levels, else its band, own color or the accent.
const meter = computed(() => meterColor(value.value, props.card.options, e.value))
const title = computed(() => props.card.title || (e.value ? entityName(e.value) : ''))
const shown = computed(() => (Number.isFinite(value.value) ? String(Math.round(value.value * 10) / 10) : '—'))
const SEVERITY: Record<'low' | 'high', Record<'warn' | 'danger', Key>> = {
  low: { warn: 'meter.low', danger: 'meter.very_low' },
  high: { warn: 'meter.high', danger: 'meter.very_high' },
}
const tag = computed(() => {
  const end = severityEnd(props.card.options, e.value)
  return end && meter.value.severity !== 'ok' ? t(SEVERITY[end][meter.value.severity]) : ''
})
const valueText = computed(() => [`${shown.value}${unit.value ? ` ${unit.value}` : ''}`, tag.value].filter(Boolean).join(', '))

// The arc: 240° of a circle.
const R = 52
const C = 2 * Math.PI * R
const ARC = (240 / 360) * C
// The ruled arc: square ticks, every fifth one longer, lit up to the reading.
const TICKS = tickAngles(41).map((a, i) => {
  const rad = (a * Math.PI) / 180
  const major = i % 5 === 0
  const r1 = major ? 43 : 46
  const r2 = 60
  return { i, major, x1: 70 + r1 * Math.sin(rad), y1: 70 - r1 * Math.cos(rad), x2: 70 + r2 * Math.sin(rad), y2: 70 - r2 * Math.cos(rad) }
})
const litTicks = computed(() => litCells(frac.value, TICKS.length))
const lit = computed(() => litCells(frac.value, METER_CELLS))
</script>

<template>
  <CardMissing v-if="!e" :entity="card.entity" />
  <div
    v-else
    class="dcard gauge"
    :class="[`m-${style}`, { custom: meter.custom, [meter.severity]: meter.severity !== 'ok' }]"
    :style="{ '--meter': meter.color }"
    role="meter"
    :aria-valuemin="min"
    :aria-valuemax="max"
    :aria-valuenow="Number.isFinite(value) ? value : undefined"
    :aria-valuetext="valueText"
    :aria-label="title"
  >
    <div class="head">
      <span class="dcard-title">{{ title }}</span>
      <span v-if="tag" class="sev" aria-hidden="true">{{ tag }}</span>
    </div>
    <svg v-if="style === 'arc'" viewBox="0 0 140 120" class="dial" aria-hidden="true">
      <circle cx="70" cy="70" :r="R" fill="none" stroke-width="12" :stroke-dasharray="`${ARC} ${C}`" transform="rotate(150 70 70)" class="track" />
      <circle cx="70" cy="70" :r="R" fill="none" stroke="var(--meter)" stroke-width="12" :stroke-dasharray="`${ARC * frac} ${C}`" transform="rotate(150 70 70)" class="fill" />
      <text x="70" y="74" text-anchor="middle" class="num">{{ shown }}</text>
      <text x="70" y="94" text-anchor="middle" class="unit">{{ unit }}</text>
    </svg>
    <svg v-else-if="style === 'ticks'" viewBox="0 0 140 120" class="dial" aria-hidden="true">
      <line v-for="k in TICKS" :key="k.i" :x1="k.x1" :y1="k.y1" :x2="k.x2" :y2="k.y2" class="tick" :class="{ major: k.major, lit: k.i < litTicks }" />
      <text x="70" y="76" text-anchor="middle" class="num big">{{ shown }}</text>
      <text x="70" y="96" text-anchor="middle" class="unit">{{ unit }}</text>
    </svg>
    <template v-else>
      <div class="read" aria-hidden="true">
        <span class="num">{{ shown }}</span>
        <span v-if="unit" class="unit">{{ unit }}</span>
      </div>
      <div v-if="style === 'segments'" class="cells" aria-hidden="true">
        <i v-for="n in METER_CELLS" :key="n" :class="{ lit: n <= lit }"></i>
      </div>
      <div v-else class="bar" aria-hidden="true"><i :style="{ width: `${frac * 100}%` }"></i></div>
      <div class="scale" aria-hidden="true">
        <span>{{ min }}</span>
        <span>{{ max }}</span>
      </div>
    </template>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.gauge {
  align-items: center;
  /* A lit part's glow, by the theme's glow strength; none for a color the user picked. */
  --meter-glow: calc(6px * var(--glow-k, 1));
}
.head {
  align-self: stretch;
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  min-width: 0;
}
.head .dcard-title {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
/* The reading's state, in the theme's warn or danger color, lettered like captions. */
.sev {
  flex: none;
  padding: 1px 6px;
  border: 1px solid currentColor;
  border-radius: var(--radius-s, 4px);
  color: var(--meter);
  font-family: var(--label-font, var(--font-body));
  text-transform: var(--label-transform, uppercase);
  letter-spacing: var(--label-tracking, 0.06em);
  font-size: var(--t-xs, 0.72rem);
  font-weight: var(--weight-label, 600);
  line-height: 1.4;
}
.dial {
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
/* Track, ends and unlit marks in the theme's gauge colors (themes/apply.ts controlVars). */
.dial .track {
  stroke: var(--gauge-track);
}
.dial .track,
.dial .fill {
  stroke-linecap: var(--gauge-cap, round);
}
.tick {
  stroke: var(--gauge-track);
  stroke-width: 3;
  stroke-linecap: butt;
  transition: stroke calc(300ms * var(--motion-k, 1));
}
.tick.major {
  stroke-width: 4;
}
.tick.lit {
  stroke: var(--meter);
}
.m-ticks:not(.custom) .tick.lit {
  filter: drop-shadow(0 0 calc(var(--meter-glow) / 2) var(--meter));
}
.num.big {
  font-size: 30px;
}
.m-ticks:not(.custom) .num.big,
.gauge.warn .num.big,
.gauge.danger .num.big {
  fill: var(--meter);
}

/* Segments and bar: a readout over the meter, then the scale's ends. */
.m-segments,
.m-bar {
  align-items: stretch;
  justify-content: space-between;
}
.read {
  display: flex;
  align-items: baseline;
  gap: 6px;
  line-height: 1;
  color: var(--meter);
}
.custom .read {
  color: var(--ink);
}
.read .num {
  font-size: 2.6rem;
  color: inherit;
  text-shadow: 0 0 calc(var(--meter-glow) * 1.5) color-mix(in oklab, currentColor 45%, transparent);
}
.read .unit {
  font-family: var(--label-font, var(--font-body));
  letter-spacing: var(--label-tracking, 0);
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.cells {
  display: flex;
  gap: 3px;
  height: 16px;
}
.cells i {
  flex: 1;
  min-width: 2px;
  background: var(--gauge-track);
  transition:
    background calc(300ms * var(--motion-k, 1)),
    box-shadow calc(300ms * var(--motion-k, 1));
}
.cells i.lit {
  background: var(--meter);
  box-shadow: 0 0 var(--meter-glow) color-mix(in oklab, var(--meter) 55%, transparent);
}
/* A color the user picked may be as dark as the card (black ink): ring it in the text color. */
.custom .cells i.lit {
  box-shadow: inset 0 0 0 1px color-mix(in oklab, var(--ink) 45%, transparent);
}
.bar {
  height: 6px;
  background: var(--gauge-track);
}
.bar i {
  display: block;
  height: 100%;
  background: var(--meter);
  box-shadow: 0 0 var(--meter-glow) color-mix(in oklab, var(--meter) 55%, transparent);
  transition: width calc(600ms * var(--motion-k, 1)) var(--ease-out);
}
.custom .bar i {
  box-shadow: inset 0 0 0 1px color-mix(in oklab, var(--ink) 45%, transparent);
}
.scale {
  display: flex;
  justify-content: space-between;
  font-family: var(--label-font, var(--font-body));
  letter-spacing: var(--label-tracking, 0);
  font-size: var(--t-xs, 0.72rem);
  color: var(--ink-muted);
  font-variant-numeric: tabular-nums;
}
</style>
