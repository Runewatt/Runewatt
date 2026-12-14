<script setup lang="ts">
// One History chart: the numeric entities that share a unit, as lines over the window. Where raw
// history doesn't reach, hourly means from long-term statistics stand in, with their lows and
// highs as a band behind. Hover (or touch) reads the values at a time; dragging across the chart
// with a mouse zooms to the part dragged over.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { t } from '@/i18n'
import ChartTable from '@/components/ChartTable.vue'
import { chartSummary, chartTime, reading, type Series } from '@/utils/chartText'
import { downsample, niceTicks, timeTicks, valueAt, type Band, type Point, type Range } from './model'

export interface ChartLine {
  id: string
  name: string
  color: string
  points: Point[]
  band: Band[]
  statsUntil: number | null
}

const props = defineProps<{ lines: ChartLine[]; unit: string; range: Range; now: number }>()
const emit = defineEmits<{ zoom: [Range]; open: [string] }>()

const H = 220
const TOP = 10
const BOTTOM = 24
const LEFT = 52
const RIGHT = 8

const plotEl = ref<HTMLElement | null>(null)
const width = ref(720)
let sizer: ResizeObserver | null = null
watch(plotEl, (el) => {
  sizer?.disconnect()
  if (el && typeof ResizeObserver !== 'undefined') {
    sizer = new ResizeObserver(() => (width.value = Math.max(260, el.clientWidth || 720)))
    sizer.observe(el)
  }
})
onBeforeUnmount(() => sizer?.disconnect())

/** Lines end at the window's end, or now when that's sooner. */
const until = computed(() => Math.min(props.range.end, props.now))
const inner = computed(() => width.value - LEFT - RIGHT)
const x = (t: number) => LEFT + ((t - props.range.start) / Math.max(1, props.range.end - props.range.start)) * inner.value

/** Each line's points in the window, thinned to about two per px, held to its end. */
const shown = computed(() =>
  props.lines.map((l) => {
    const pts = l.points.filter((p) => p.t <= props.range.end)
    const thin = downsample(pts, props.range, Math.max(50, Math.round(inner.value / 2)))
    const last = thin[thin.length - 1]
    const held = last && Number.isFinite(last.v) && last.t < until.value ? [...thin, { t: until.value, v: last.v }] : thin
    return { ...l, pts: held }
  }),
)

const scale = computed(() => {
  let lo = Infinity
  let hi = -Infinity
  for (const l of shown.value) {
    for (const p of l.pts) {
      if (!Number.isFinite(p.v)) continue
      if (p.v < lo) lo = p.v
      if (p.v > hi) hi = p.v
    }
    for (const b of l.band) {
      if (b.lo < lo) lo = b.lo
      if (b.hi > hi) hi = b.hi
    }
  }
  if (!Number.isFinite(lo)) return null
  if (lo === hi) {
    lo -= 1
    hi += 1
  }
  const ticks = niceTicks(lo, hi, 4)
  const top = Math.max(hi, ticks[ticks.length - 1] ?? hi)
  const bottom = Math.min(lo, ticks[0] ?? lo)
  return { lo: bottom, hi: top, ticks }
})
const y = (v: number) => {
  const s = scale.value!
  return TOP + (1 - (v - s.lo) / (s.hi - s.lo)) * (H - TOP - BOTTOM)
}

const paths = computed(() => {
  if (!scale.value) return []
  return shown.value.map((l) => {
    let d = ''
    let pen = false
    for (const p of l.pts) {
      if (p.t < props.range.start - 1 || !Number.isFinite(p.v)) {
        pen = false
        continue
      }
      d += `${pen ? 'L' : 'M'}${x(p.t).toFixed(1)},${y(p.v).toFixed(1)}`
      pen = true
    }
    let band = ''
    if (l.band.length > 1) {
      const up = l.band.map((b, i) => `${i ? 'L' : 'M'}${x(b.t).toFixed(1)},${y(b.hi).toFixed(1)}`).join('')
      const down = [...l.band].reverse().map((b) => `L${x(b.t).toFixed(1)},${y(b.lo).toFixed(1)}`).join('')
      band = `${up}${down}Z`
    }
    return { id: l.id, color: l.color, d, band }
  })
})

/** Where statistics stand in: the earliest raw start of the lines that use them. */
const statsUntil = computed(() => {
  const ends = props.lines.map((l) => l.statsUntil).filter((v): v is number => v !== null)
  return ends.length ? Math.max(...ends) : null
})

const yTicks = computed(() => (scale.value ? scale.value.ticks.map((v) => ({ v, y: y(v), label: reading(v, props.unit) })) : []))
const xTicks = computed(() => {
  const span = props.range.end - props.range.start
  return timeTicks(props.range, inner.value).map((t) => ({ t, x: x(t), label: chartTime(t, span) }))
})

// Reading values at a time, and dragging to zoom.
const hoverT = ref<number | null>(null)
const drag = ref<{ from: number; to: number } | null>(null)
let dragging = false

function timeAt(e: PointerEvent): number {
  const svg = e.currentTarget as SVGSVGElement
  const box = svg.getBoundingClientRect()
  const px = ((e.clientX - box.left) / Math.max(1, box.width)) * width.value
  const f = Math.min(1, Math.max(0, (px - LEFT) / Math.max(1, inner.value)))
  return props.range.start + f * (props.range.end - props.range.start)
}
function onDown(e: PointerEvent) {
  if (e.pointerType !== 'mouse' || e.button !== 0) return
  const at = timeAt(e)
  drag.value = { from: at, to: at }
  dragging = true
  ;(e.currentTarget as Element).setPointerCapture?.(e.pointerId)
}
function onMove(e: PointerEvent) {
  const at = timeAt(e)
  hoverT.value = Math.min(at, until.value)
  if (dragging && drag.value) drag.value = { ...drag.value, to: at }
}
function onUp() {
  const d = drag.value
  dragging = false
  drag.value = null
  if (!d) return
  const a = Math.min(d.from, d.to)
  const b = Math.max(d.from, d.to)
  // A real drag (not a click): at least 8 px and a minute.
  if (x(b) - x(a) >= 8 && b - a >= 60_000) emit('zoom', { start: Math.round(a), end: Math.round(b) })
}
function onLeave() {
  if (!dragging) hoverT.value = null
}

const tip = computed(() => {
  const at = hoverT.value
  if (at === null) return null
  const rows = props.lines
    .map((l) => ({ id: l.id, name: l.name, color: l.color, v: valueAt(l.points, at), stat: l.statsUntil !== null && at < l.statsUntil }))
    .filter((r) => r.v !== undefined)
  if (!rows.length) return null
  return { at, x: x(at), left: (x(at) / width.value) * 100, label: chartTime(at, props.range.end - props.range.start), rows }
})

const series = computed<Series[]>(() =>
  props.lines.map((l) => ({ name: l.name, unit: props.unit, points: l.points.filter((p) => Number.isFinite(p.v) && p.t >= props.range.start && p.t <= props.range.end) })),
)
const label = computed(() => {
  const names = props.lines.map((l) => l.name).join(', ')
  const words = chartSummary(series.value, props.range.end - props.range.start)
  return words ? `${t('dt.chart_label', { names })}. ${words}` : t('dt.chart_label', { names })
})
const lastOf = (l: ChartLine) => {
  for (let i = l.points.length - 1; i >= 0; i--) if (Number.isFinite(l.points[i]!.v)) return l.points[i]!.v
  return undefined
}
</script>

<template>
  <div class="hchart">
    <ul class="legend">
      <li v-for="l in lines" :key="l.id">
        <button type="button" class="lbtn" :data-testid="`history-legend-${l.id}`" @click="emit('open', l.id)">
          <span class="swatch" :style="{ background: l.color }"></span>
          <span class="lname">{{ l.name }}</span>
          <span class="lval">{{ lastOf(l) !== undefined ? reading(lastOf(l)!, unit) : '—' }}</span>
        </button>
      </li>
    </ul>
    <div ref="plotEl" class="plot">
      <svg
        v-if="scale"
        :viewBox="`0 0 ${width} ${H}`"
        role="img"
        :aria-label="label"
        :class="{ dragging: !!drag }"
        @pointerdown="onDown"
        @pointermove="onMove"
        @pointerup="onUp"
        @pointercancel="onUp"
        @pointerleave="onLeave"
      >
        <rect v-if="statsUntil !== null" class="stats-zone" :x="LEFT" :y="TOP" :width="Math.max(0, x(statsUntil) - LEFT)" :height="H - TOP - BOTTOM" />
        <g class="grid" aria-hidden="true">
          <g v-for="tk in yTicks" :key="tk.v">
            <line :x1="LEFT" :x2="width - RIGHT" :y1="tk.y" :y2="tk.y" />
            <text :x="LEFT - 6" :y="tk.y + 4" text-anchor="end">{{ tk.label }}</text>
          </g>
          <text v-for="tk in xTicks" :key="tk.t" class="xl" :x="tk.x" :y="H - 6" text-anchor="middle">{{ tk.label }}</text>
        </g>
        <path v-for="p in paths" v-show="p.band" :key="`b-${p.id}`" :d="p.band" :fill="p.color" fill-opacity="0.16" stroke="none" />
        <path v-for="p in paths" :key="p.id" :d="p.d" :stroke="p.color" fill="none" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" />
        <line v-if="tip" class="cross" :x1="tip.x" :x2="tip.x" :y1="TOP" :y2="H - BOTTOM" />
        <rect v-if="drag" class="sel" :x="Math.min(x(drag.from), x(drag.to))" :y="TOP" :width="Math.abs(x(drag.to) - x(drag.from))" :height="H - TOP - BOTTOM" />
      </svg>
      <p v-else class="none">{{ t('hist.no_readings') }}</p>
      <div v-if="tip && !drag" class="tip" :style="{ left: `${Math.min(85, Math.max(15, tip.left))}%` }" role="status">
        <strong>{{ tip.label }}</strong>
        <span v-for="r in tip.rows" :key="r.id"><i class="swatch" :style="{ background: r.color }"></i>{{ r.name }}: {{ reading(r.v!, unit) }}<em v-if="r.stat">{{ t('hist.hourly_mean') }}</em></span>
      </div>
    </div>
    <ChartTable :series="series" :from="range.start" :to="until" :rows="24" :caption="t('ch.caption_averages')" />
  </div>
</template>

<style scoped>
.hchart {
  display: grid;
  gap: 8px;
  min-width: 0;
}
.legend {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 2px 8px;
  font-size: var(--t-s);
}
.lbtn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 32px;
  padding: 0 8px;
  border: 0;
  border-radius: var(--radius-s);
  background: none;
  color: var(--ink);
  max-width: 100%;
}
.lbtn:hover {
  background: var(--selection-soft);
}
.lname {
  color: var(--ink-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.lval {
  font-weight: var(--weight-strong);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.swatch {
  display: inline-block;
  width: 10px;
  height: 10px;
  border-radius: 3px;
  flex: none;
}
.plot {
  position: relative;
}
.plot svg {
  width: 100%;
  height: auto;
  display: block;
  overflow: visible;
  touch-action: pan-y;
  user-select: none;
  cursor: crosshair;
}
.grid line {
  stroke: var(--line);
  stroke-width: 1;
}
.grid text {
  fill: var(--ink-muted);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}
.stats-zone {
  fill: color-mix(in oklab, var(--ink) 4%, transparent);
}
.cross {
  stroke: var(--ink-muted);
  stroke-width: 1;
  stroke-dasharray: 3 3;
}
.sel {
  fill: color-mix(in oklab, var(--accent) 18%, transparent);
  stroke: var(--accent);
  stroke-width: 1;
}
.none {
  color: var(--ink-muted);
  padding: 24px 0;
}
.tip {
  position: absolute;
  top: 0;
  transform: translateX(-50%);
  display: grid;
  gap: 2px;
  padding: 8px 10px;
  border-radius: var(--radius-s);
  background: var(--surface-solid);
  border: 1px solid var(--line);
  box-shadow: var(--shadow);
  font-size: var(--t-s);
  pointer-events: none;
  white-space: nowrap;
  z-index: 2;
  max-width: min(90vw, 360px);
}
.tip span {
  display: flex;
  align-items: center;
  gap: 6px;
  overflow: hidden;
  text-overflow: ellipsis;
}
.tip em {
  color: var(--ink-muted);
  font-style: normal;
  font-size: var(--t-xs);
}
</style>
