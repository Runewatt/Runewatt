<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { entityName, formatNumber } from '@/utils/entity'
import { computeStat } from '../model'
import CardMissing from './CardMissing.vue'
import { t, type Key } from '@/i18n'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const hours = computed(() => props.card.options?.hours ?? 24)
const stat = computed(() => props.card.options?.stat ?? 'mean')
const unit = computed(() => props.card.options?.unit ?? String(e.value?.attributes.unit_of_measurement ?? ''))
const pts = ref<{ t: number; v: number }[]>([])

async function load() {
  if (!props.card.entity) return
  const raw = await hass.fetchHistory(props.card.entity, hours.value)
  pts.value = raw.map((p) => ({ t: p.t, v: Number(p.v) })).filter((p) => Number.isFinite(p.v))
}
onMounted(load)
watch(() => [props.card.entity, hours.value], load)
watch(
  () => e.value?.state,
  (s) => {
    const v = Number(s)
    if (Number.isFinite(v)) pts.value = [...pts.value, { t: Date.now(), v }].slice(-2000)
  },
)

const value = computed(() => computeStat(pts.value, stat.value))
const LABEL: Record<string, Key> = { mean: 'ce.average', min: 'ce.lowest', max: 'ce.highest', change: 'ce.change', current: 'dr.now' }
const period = computed(() => (hours.value % 24 === 0 ? (hours.value === 24 ? t('sx.today') : t('cs.days', { count: hours.value / 24 })) : t('as.u_h', { n: hours.value })))
const shown = computed(() => {
  if (value.value === null) return '—'
  const s = formatNumber(Number(value.value.toFixed(Math.abs(value.value) < 10 ? 1 : 0)))
  return stat.value === 'change' && value.value > 0 ? `+${s}` : s
})

// Sparkline
const W = 200
const H = 44
const line = computed(() => {
  if (!props.card.options?.graph || pts.value.length < 2) return ''
  const t1 = Date.now()
  const t0 = t1 - hours.value * 3600_000
  const vs = pts.value.filter((p) => p.t >= t0)
  if (vs.length < 2) return ''
  let lo = Math.min(...vs.map((p) => p.v))
  let hi = Math.max(...vs.map((p) => p.v))
  const pad = (hi - lo) * 0.15 || 1
  lo -= pad
  hi += pad
  return vs.map((p, i) => `${i ? 'L' : 'M'}${(((p.t - t0) / (t1 - t0)) * W).toFixed(1)},${(H - ((p.v - lo) / (hi - lo)) * H).toFixed(1)}`).join('')
})
</script>

<template>
  <CardMissing v-if="!e" :entity="card.entity" />
  <div v-else class="dcard stat">
    <span class="dcard-title">{{ card.title || entityName(e) }}</span>
    <span class="v">
      {{ shown }}<small v-if="unit">{{ unit }}</small>
    </span>
    <span class="dcard-state">{{ t(LABEL[stat] ?? 'ce.average') }}{{ stat === 'current' ? '' : `, ${period}` }}</span>
    <svg v-if="line" class="spark" :viewBox="`0 0 ${W} ${H}`" preserveAspectRatio="none" aria-hidden="true">
      <path :d="`${line}L${W},${H}L0,${H}Z`" class="fill" />
      <path :d="line" class="stroke" />
    </svg>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.stat {
  gap: 4px;
}
.v {
  font-family: var(--font-num, var(--font-display));
  font-weight: var(--display-weight, 650);
  font-size: clamp(1.8rem, 14cqi, 2.8rem);
  line-height: 1.05;
  font-variant-numeric: tabular-nums;
  margin-top: auto;
}
.v small {
  font-size: 0.42em;
  color: var(--ink-muted);
  margin-left: 4px;
}
.spark {
  width: calc(100% + 2 * var(--card-pad, 14px));
  margin: 4px calc(-1 * var(--card-pad, 14px)) calc(-1 * var(--card-pad, 14px));
  height: 44px;
}
.stroke {
  fill: none;
  stroke: var(--accent);
  stroke-width: 2;
  vector-effect: non-scaling-stroke;
}
.fill {
  fill: color-mix(in oklab, var(--accent) 18%, transparent);
}
</style>
