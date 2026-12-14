<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { t as tr } from '@/i18n'
import ChartTable from '@/components/ChartTable.vue'
import { chartSummary, type Series } from '@/utils/chartText'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ids = computed(() => (props.card.entities ?? []).slice(0, 6))
const hours = computed(() => props.card.options?.hours ?? 24)
const series = ref<Record<string, { t: number; v: number }[]>>({})
const COLORS = ['var(--accent)', 'var(--state-heat)', 'var(--state-cool)', 'var(--on)', 'var(--state-motion)', 'var(--warn)']

async function load() {
  const out: Record<string, { t: number; v: number }[]> = {}
  for (const id of ids.value) {
    const raw = await hass.fetchHistory(id, hours.value)
    out[id] = raw.map((p) => ({ t: p.t, v: Number(p.v) })).filter((p) => Number.isFinite(p.v))
  }
  series.value = out
}
onMounted(load)
watch([ids, hours], load)

// Append live values.
watch(
  () => ids.value.map((id) => hass.entities[id]?.last_updated).join(),
  () => {
    const next = { ...series.value }
    for (const id of ids.value) {
      const v = Number(hass.entities[id]?.state)
      if (Number.isFinite(v)) next[id] = [...(next[id] ?? []), { t: Date.now(), v }].slice(-2000)
    }
    series.value = next
  },
)

const W = 320
const BUCKETS = 24
const style = computed(() => props.card.options?.style ?? 'line')
const H = 120
const paths = computed(() => {
  const all = Object.values(series.value).flat()
  if (all.length < 2) return []
  const t1 = Date.now()
  const t0 = t1 - hours.value * 3600_000
  let lo = Infinity
  let hi = -Infinity
  for (const p of all) {
    lo = Math.min(lo, p.v)
    hi = Math.max(hi, p.v)
  }
  const pad = (hi - lo) * 0.12 || 1
  lo -= pad
  hi += pad
  const n = ids.value.length
  const bucket = (t1 - t0) / BUCKETS
  const y = (v: number) => H - ((v - lo) / (hi - lo)) * H
  return ids.value.map((id, i) => {
    const pts = (series.value[id] ?? []).filter((p) => p.t >= t0)
    const xy = pts.map((p) => [((p.t - t0) / (t1 - t0)) * W, y(p.v)] as const)
    const d = xy.map(([x, yy], j) => `${j ? 'L' : 'M'}${x.toFixed(1)},${yy.toFixed(1)}`).join('')
    const fill = xy.length ? `${d}L${xy[xy.length - 1]![0].toFixed(1)},${H}L${xy[0]![0].toFixed(1)},${H}Z` : ''
    // Bars: the mean of each time bucket, series side by side.
    const bars: { x: number; y: number; w: number; h: number }[] = []
    if (style.value === 'bar') {
      const bw = W / BUCKETS / n
      for (let b = 0; b < BUCKETS; b++) {
        const inB = pts.filter((p) => p.t >= t0 + b * bucket && p.t < t0 + (b + 1) * bucket)
        if (!inB.length) continue
        const v = inB.reduce((s, p) => s + p.v, 0) / inB.length
        const top = y(v)
        bars.push({ x: b * (W / BUCKETS) + i * bw + bw * 0.12, y: top, w: bw * 0.76, h: H - top })
      }
    }
    return { id, d, fill, bars, color: COLORS[i % COLORS.length]!, last: pts[pts.length - 1]?.v }
  })
})
const unitOf = (id: string) => String(hass.entities[id]?.attributes.unit_of_measurement ?? '')
const nameOf = (id: string) => (hass.entities[id] ? entityName(hass.entities[id]!) : id)
const span = computed(() => hours.value * 3600_000)
// Re-read on each new reading, so the words and the table follow the live line.
const until = computed(() => Math.max(Date.now(), ...Object.values(series.value).map((s) => s[s.length - 1]?.t ?? 0)))
const shown = computed<Series[]>(() => ids.value.map((id) => ({ name: nameOf(id), unit: unitOf(id), points: (series.value[id] ?? []).filter((p) => p.t >= until.value - span.value) })))
const label = computed(() => {
  const words = chartSummary(shown.value, span.value)
  return words ? `${tr('dt.chart_label', { names: ids.value.map(nameOf).join(', ') })}. ${words}` : tr('dt.chart_label', { names: ids.value.map(nameOf).join(', ') })
})
</script>

<template>
  <div class="dcard chart">
    <span class="dcard-title">{{ card.title || tr('ch.last_hours', { count: hours }) }}</span>
    <svg :viewBox="`0 0 ${W} ${H}`" preserveAspectRatio="none" class="plot" role="img" :aria-label="label">
      <template v-for="p in paths" :key="p.id">
        <template v-if="style === 'bar'">
          <rect v-for="(b, j) in p.bars" :key="j" :x="b.x" :y="b.y" :width="b.w" :height="b.h" :fill="p.color" rx="1.5" />
        </template>
        <template v-else>
          <path v-if="style === 'area'" :d="p.fill" :fill="p.color" fill-opacity="0.18" stroke="none" />
          <path :d="p.d" :stroke="p.color" fill="none" stroke-width="2.2" vector-effect="non-scaling-stroke" stroke-linejoin="round" />
        </template>
      </template>
    </svg>
    <ChartTable hidden :series="shown" :from="until - span" :to="until" :rows="Math.min(24, Math.max(6, hours))" :caption="tr('ch.caption_averages')" />
    <ul class="legend">
      <li v-for="p in paths" :key="p.id">
        <span class="swatch" :style="{ background: p.color }"></span>
        <span class="lname">{{ hass.entities[p.id] ? entityName(hass.entities[p.id]!) : p.id }}</span>
        <span class="lval">{{ p.last !== undefined ? Math.round(p.last * 10) / 10 : '—' }}{{ unitOf(p.id) }}</span>
      </li>
    </ul>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.plot {
  width: 100%;
  flex: 1;
  min-height: 70px;
}
.legend {
  list-style: none;
  display: flex;
  flex-wrap: wrap;
  gap: 4px 14px;
  font-size: var(--t-xs);
}
.legend li {
  display: flex;
  align-items: center;
  gap: 6px;
}
.swatch {
  width: 10px;
  height: 3px;
  border-radius: 2px;
}
.lname {
  color: var(--ink-muted);
}
.lval {
  font-weight: var(--weight-strong);
  font-variant-numeric: tabular-nums;
}
</style>
