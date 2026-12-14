<script setup lang="ts">
import { computed, useId } from 'vue'
import { locale, t as tr } from '@/i18n'
import { seriesSummary } from '@/utils/chartText'

const props = withDefaults(
  defineProps<{ points: { t: number; v: number }[]; height?: number; color?: string; showAxis?: boolean; unit?: string; label?: string }>(),
  { height: 44, color: 'var(--accent)', showAxis: false, unit: '' },
)

const gid = useId()
const W = 300
const BARS = 24

const geom = computed(() => {
  const pts = props.points
  if (pts.length < 2) return null
  const t0 = pts[0]!.t
  const t1 = pts[pts.length - 1]!.t
  let lo = Infinity
  let hi = -Infinity
  for (const p of pts) {
    lo = Math.min(lo, p.v)
    hi = Math.max(hi, p.v)
  }
  const pad = (hi - lo) * 0.15 || 1
  const vlo = lo - pad
  const vhi = hi + pad
  const H = props.height
  const x = (t: number) => ((t - t0) / (t1 - t0 || 1)) * W
  const y = (v: number) => H - ((v - vlo) / (vhi - vlo)) * H
  // Step-free smooth-ish line: simple polyline with rounded joins reads cleanly at this size.
  const line = pts.map((p, i) => `${i ? 'L' : 'M'}${x(p.t).toFixed(1)},${y(p.v).toFixed(1)}`).join('')
  const area = `${line}L${W},${H}L0,${H}Z`
  // The same readings held flat until the next one, for a theme's stepped chart.
  const steps = pts.map((p, i) => (i ? `H${x(p.t).toFixed(1)}V${y(p.v).toFixed(1)}` : `M0,${y(p.v).toFixed(1)}`)).join('')
  const stepArea = `${steps}H${W}V${H}H0Z`
  // And as bars: the span cut in BARS slots, each the mean of its readings (an empty slot keeps the last).
  const sums = new Array<number>(BARS).fill(0)
  const counts = new Array<number>(BARS).fill(0)
  for (const p of pts) {
    const i = Math.min(BARS - 1, Math.floor(((p.t - t0) / (t1 - t0 || 1)) * BARS))
    sums[i]! += p.v
    counts[i]! += 1
  }
  const slot = W / BARS
  let held = pts[0]!.v
  let bars = ''
  for (let i = 0; i < BARS; i++) {
    if (counts[i]) held = sums[i]! / counts[i]!
    bars += `M${(i * slot + 1).toFixed(1)},${H}V${y(held).toFixed(1)}h${(slot - 2).toFixed(1)}V${H}Z`
  }
  const last = pts[pts.length - 1]!
  return { line, area, steps, stepArea, bars, lo, hi, lastX: x(last.t), lastY: y(last.v), t0, t1 }
})

const summary = computed(() => {
  const words = seriesSummary(props.points, props.unit)
  return props.label ? tr('ch.named', { name: props.label, summary: words }) : words
})

const fmtTime = (t: number) => new Date(t).toLocaleTimeString(locale.value, { hour: 'numeric', minute: '2-digit' })
const fmt = (v: number) => v.toLocaleString(locale.value, { maximumFractionDigits: 1 })
</script>

<template>
  <div class="spark" :class="{ axis: showAxis }">
    <svg v-if="geom" :viewBox="`0 0 ${W} ${height}`" preserveAspectRatio="none" :height="height" role="img" :aria-label="summary">
      <defs>
        <linearGradient :id="gid" x1="0" x2="0" y1="0" y2="1">
          <stop offset="0" :stop-color="color" stop-opacity="0.28" />
          <stop offset="1" :stop-color="color" stop-opacity="0" />
        </linearGradient>
      </defs>
      <!-- All three forms are drawn; the theme shows one (themes/apply.ts widgetVars). -->
      <g class="as-line">
        <path :d="geom.area" :fill="`url(#${gid})`" />
        <path :d="geom.line" fill="none" :stroke="color" stroke-width="2" vector-effect="non-scaling-stroke" stroke-linejoin="round" stroke-linecap="round" />
      </g>
      <g class="as-steps">
        <path :d="geom.stepArea" :fill="`url(#${gid})`" />
        <path :d="geom.steps" fill="none" :stroke="color" stroke-width="2" vector-effect="non-scaling-stroke" stroke-linejoin="miter" />
      </g>
      <path class="as-bars" :d="geom.bars" :fill="color" />
    </svg>
    <div v-if="geom && showAxis" class="labels">
      <span>{{ fmtTime(geom.t0) }}</span>
      <span>{{ tr('dt.low_high', { lo: fmt(geom.lo) + (unit ?? ''), hi: fmt(geom.hi) + (unit ?? '') }) }}</span>
      <span>{{ tr('dr.now') }}</span>
    </div>
  </div>
</template>

<style scoped>
.spark svg {
  display: block;
  width: 100%;
  overflow: visible;
}
.as-line {
  display: var(--chart-line, inline);
}
.as-steps {
  display: var(--chart-steps, none);
}
.as-bars {
  display: var(--chart-bars, none);
  fill-opacity: 0.85;
}
.labels {
  display: flex;
  justify-content: space-between;
  font-size: var(--t-xs);
  color: var(--ink-muted);
  margin-top: 6px;
  font-variant-numeric: tabular-nums;
}
</style>
