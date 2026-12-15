<script setup lang="ts">
// History (docs/ui.md, "History"): what chosen entities, areas or devices did over a window.
// Numeric sensors draw as lines, one chart per unit; everything else as timelines of its states.
// Raw history is kept for days; past it, hourly long-term statistics (mean, low, high) stand in,
// and the page says so. The address holds what's shown, so a view can be bookmarked or shared.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { RouterLink, useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import TargetPicker from '@/components/TargetPicker.vue'
import RangePicker from '@/components/RangePicker.vue'
import HistoryChart, { type ChartLine } from '@/history/HistoryChart.vue'
import HistoryTimelines, { type TimelineRow } from '@/history/HistoryTimelines.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName } from '@/utils/entity'
import { locale, t, type Key } from '@/i18n'
import {
  byUnit,
  COLORS,
  isLive,
  isNumeric,
  MAX_ENTITIES,
  parseQuery,
  rangeOf,
  resolve,
  segments,
  toQuery,
  withStats,
  zoomOut,
  type HistoryState,
  type Range,
  type Selection,
  type StatePoint,
  type StatRow,
} from '@/history/model'
import { load } from '@/history/load'

const hass = useHass()
const ui = useUi()
const route = useRoute()
const router = useRouter()

const state = computed(() => parseQuery(route.query))
const go = (next: HistoryState, replace = false) => {
  const query = toQuery(next)
  return replace ? router.replace({ query }) : router.push({ query })
}

const selection = computed<Selection>({
  get: () => ({ entities: state.value.entities, areas: state.value.areas, devices: state.value.devices }),
  set: (s) => void go({ ...state.value, ...s }, true),
})
const win = computed<Pick<HistoryState, 'preset' | 'start' | 'end'>>({
  get: () => ({ preset: state.value.preset, start: state.value.start, end: state.value.end }),
  set: (w) => void go({ ...selection.value, preset: w.preset, start: w.start, end: w.end }),
})

// A window that ends now moves with the clock.
const now = ref(Date.now())
let ticker: ReturnType<typeof setInterval> | undefined
onMounted(() => (ticker = setInterval(() => (now.value = Date.now()), 30_000)))
onBeforeUnmount(() => clearInterval(ticker))
const range = computed<Range>(() => rangeOf(state.value, now.value))
const live = computed(() => isLive(range.value, now.value))

const all = computed(() =>
  resolve(selection.value, {
    inArea: (a) => (hass.areaGroups.groups.get(a) ?? []).map((e) => e.entity_id),
    ofDevice: (d) =>
      Object.entries(hass.entityDevice)
        .filter(([id, owner]) => owner === d && hass.entities[id])
        .map(([id]) => id),
  }),
)
const capped = computed(() => all.value.length >= MAX_ENTITIES)
const ids = computed(() => all.value)

// Loading: raw history for everything, then statistics where raw history doesn't reach.
const raw = ref(new Map<string, StatePoint[]>())
const stats = ref(new Map<string, StatRow[]>())
const loading = ref(false)
const failed = ref(false)
let asked = 0
async function fetchAll() {
  const c = hass.conn
  const list = ids.value
  const n = ++asked
  if (!c || !list.length) {
    raw.value = new Map()
    stats.value = new Map()
    return
  }
  loading.value = true
  failed.value = false
  try {
    const r = rangeOf(state.value, Date.now())
    const got = await load(c, list, (id, pts) => isNumeric(hass.entities[id], pts), r)
    if (n !== asked) return
    raw.value = got.raw
    stats.value = got.stats
  } catch {
    if (n === asked) failed.value = true
  } finally {
    if (n === asked) loading.value = false
  }
}
// What's asked for changes (not the ticking clock): load again.
const asking = computed(() => JSON.stringify([ids.value, state.value.preset, state.value.start, state.value.end, !!hass.conn]))
watch(asking, fetchAll, { immediate: true })

// New states while the window reaches now are added as they come.
watch(
  () => (live.value ? ids.value.map((id) => hass.entities[id]?.last_updated ?? '').join() : ''),
  () => {
    if (!live.value) return
    let changed = false
    const next = new Map(raw.value)
    for (const id of ids.value) {
      const e = hass.entities[id]
      if (!e) continue
      const at = Date.parse(e.last_updated)
      const pts = next.get(id) ?? []
      const last = pts[pts.length - 1]
      if (!Number.isFinite(at) || (last && (last.t >= at || last.v === e.state))) continue
      next.set(id, [...pts, { t: at, v: e.state }])
      changed = true
    }
    if (changed) raw.value = next
  },
)

const nameOf = (id: string) => (hass.entities[id] ? entityName(hass.entities[id]!) : id)
const unitOf = (id: string) => String(hass.entities[id]?.attributes.unit_of_measurement ?? '')
const numeric = computed(() => new Set(ids.value.filter((id) => isNumeric(hass.entities[id], raw.value.get(id)))))

const charts = computed(() => {
  let color = 0
  return byUnit(
    ids.value.filter((id) => numeric.value.has(id)),
    unitOf,
  ).map((g) => ({
    unit: g.unit,
    lines: g.ids.map((id): ChartLine => {
      const s = withStats(raw.value.get(id) ?? [], stats.value.get(id) ?? [], range.value)
      return { id, name: nameOf(id), color: COLORS[color++ % COLORS.length]!, ...s }
    }),
  }))
})
const timelines = computed<TimelineRow[]>(() =>
  ids.value
    .filter((id) => !numeric.value.has(id))
    .map((id) => ({ id, name: nameOf(id), segments: segments(raw.value.get(id) ?? [], range.value, Math.min(range.value.end, now.value)) })),
)

/** When statistics stand in, up to when (the latest raw start among the lines that use them). */
const statsUntil = computed(() => {
  const ends = charts.value.flatMap((c) => c.lines.map((l) => l.statsUntil)).filter((v): v is number => v !== null)
  return ends.length ? Math.max(...ends) : null
})
const statsNote = computed(() =>
  statsUntil.value === null ? '' : t('hist.stats_note', { when: new Date(statsUntil.value).toLocaleString(locale.value, { dateStyle: 'medium', timeStyle: 'short' }) }),
)
const missing = computed(() => {
  // Numeric entities with nothing at all in the window (no raw history and no statistics).
  return charts.value.flatMap((c) => c.lines).filter((l) => !l.points.length).length
})

function zoom(r: Range) {
  void go({ ...selection.value, preset: 'custom', start: r.start, end: r.end })
}
function unzoom() {
  const r = zoomOut(range.value, Date.now())
  void go({ ...selection.value, preset: 'custom', start: r.start, end: r.end })
}
const empty = computed(() => !ids.value.length)

// Ways in for an empty page: readings people compare across rooms, then the rooms themselves.
const QUICK: { key: Key; domain: string; classes: string[] }[] = [
  { key: 'hist.q_temperature', domain: 'sensor', classes: ['temperature'] },
  { key: 'hist.q_humidity', domain: 'sensor', classes: ['humidity'] },
  { key: 'hist.q_air', domain: 'sensor', classes: ['carbon_dioxide', 'pm25', 'aqi', 'volatile_organic_compounds'] },
  { key: 'hist.q_doors', domain: 'binary_sensor', classes: ['door', 'window', 'garage_door', 'opening'] },
  { key: 'hist.q_motion', domain: 'binary_sensor', classes: ['occupancy', 'presence', 'motion'] },
  { key: 'hist.q_power', domain: 'sensor', classes: ['power'] },
]
/** A camera's detections ("Driveway person") would crowd out the rooms' own sensors. */
const DETECTION = /\b(person|vehicle|animal|package|face|licen[cs]e plate)\b/i
const quick = computed(() => {
  if (!empty.value) return []
  const shown = [...[...hass.areaGroups.groups.values()].flat(), ...hass.areaGroups.ungrouped]
  return QUICK.map((q) => ({
    key: q.key,
    ids: shown
      .filter((e) => e.entity_id.startsWith(q.domain + '.') && q.classes.includes(String(e.attributes.device_class ?? '')) && !DETECTION.test(entityName(e)))
      .map((e) => e.entity_id)
      .slice(0, 16),
  })).filter((q) => q.ids.length)
})
const rooms = computed(() => (empty.value ? hass.areas.filter((a) => hass.areaGroups.groups.get(a.area_id)?.length).slice(0, 16) : []))
function pick(entities: string[], areas: string[] = []) {
  void go({ ...state.value, entities, areas, devices: [] })
}
</script>

<template>
  <div class="page history">
    <header class="head">
      <div>
        <h1>{{ t('nav.history') }}<NewPip id="history" /></h1>
        <p class="sub">{{ t('hist.sub') }}</p>
      </div>
      <RouterLink class="btn btn-small" :to="{ path: '/logbook', query: route.query }" data-testid="history-to-logbook"><Icon name="clock" :size="16" />{{ t('hist.to_logbook') }}</RouterLink>
    </header>

    <section class="controls" :aria-label="t('hist.what')">
      <TargetPicker v-model="selection" />
      <RangePicker v-model="win" :presets="['1h', 'today', 'yesterday', '24h', '7d', '30d']" :now="now" />
    </section>

    <div v-if="empty" class="card empty" data-testid="history-empty">
      <Icon name="chart" :size="28" />
      <div>
        <h2>{{ t('hist.empty_h') }}</h2>
        <p>{{ t('hist.empty') }}</p>
        <div v-if="quick.length || rooms.length" class="quick" role="group" :aria-label="t('hist.quick')" data-testid="history-quick">
          <span>{{ t('hist.quick') }}<NewPip id="history-quick-picks" /></span>
          <button v-for="q in quick" :key="q.key" type="button" class="btn btn-small" @click="pick(q.ids)">{{ t(q.key) }}</button>
          <button v-for="a in rooms" :key="a.area_id" type="button" class="btn btn-small btn-ghost" @click="pick([], [a.area_id])">{{ a.name }}</button>
        </div>
      </div>
    </div>

    <template v-else>
      <p v-if="statsNote" class="note" role="note" data-testid="history-stats-note"><Icon name="info" :size="16" />{{ statsNote }}</p>
      <p v-if="capped" class="note" role="note"><Icon name="info" :size="16" />{{ t('hist.capped', { count: MAX_ENTITIES }) }}</p>
      <p v-if="failed" class="note warn" role="alert">{{ t('hist.failed') }}</p>
      <div class="bar">
        <span class="count" :aria-busy="loading">{{ loading ? t('hist.loading') : t('hist.showing', { count: ids.length }) }}</span>
        <button v-if="state.preset === 'custom'" type="button" class="btn btn-small" data-testid="history-zoom-out" @click="unzoom"><Icon name="minus" :size="16" />{{ t('hist.zoom_out') }}</button>
      </div>

      <section v-for="c in charts" :key="c.unit" class="card" :aria-label="c.unit ? t('hist.chart_in', { unit: c.unit }) : t('hist.chart_plain')" data-testid="history-chart">
        <HistoryChart :lines="c.lines" :unit="c.unit" :range="range" :now="now" @zoom="zoom" @open="ui.openEntity" />
      </section>
      <p v-if="missing && !loading" class="hint">{{ t('hist.some_empty', { count: missing }) }}</p>

      <section v-if="timelines.length" class="card" :aria-label="t('hist.states')" data-testid="history-timelines">
        <h2>{{ t('hist.states') }}</h2>
        <HistoryTimelines :rows="timelines" :range="range" @open="ui.openEntity" />
      </section>
      <p class="hint zoom-hint">{{ t('hist.zoom_hint') }}</p>
    </template>
  </div>
</template>

<style scoped>
.history {
  max-width: 1200px;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 16px;
}
.head {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 20px;
  flex-wrap: wrap;
}
.head h1 {
  font-size: var(--t-3xl);
  font-stretch: 85%;
}
.sub {
  color: var(--ink-muted);
  margin-top: 6px;
  max-width: 62ch;
}
.controls {
  display: grid;
  gap: 12px;
}
.card {
  display: grid;
  gap: 12px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
  min-width: 0;
}
.card h2 {
  font-size: var(--t-l);
}
.empty {
  grid-template-columns: auto 1fr;
  align-items: start;
}
.quick {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 14px;
}
.quick span {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin-inline-end: 4px;
}
.empty p,
.hint {
  color: var(--ink-muted);
}
.note {
  display: flex;
  gap: 8px;
  align-items: center;
  padding: 10px 14px;
  border-radius: var(--radius-m);
  background: var(--selection-soft);
  font-size: var(--t-s);
}
.note.warn {
  background: var(--warn-soft);
}
.bar {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
  min-height: 32px;
}
.count {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.zoom-hint {
  font-size: var(--t-s);
}
@media (hover: none) {
  .zoom-hint {
    display: none;
  }
}
@media (max-width: 520px) {
  .card {
    padding: 16px;
  }
}
</style>
