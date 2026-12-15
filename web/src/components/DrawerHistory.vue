<script setup lang="ts">
// The entity view's history: the last 24 hours, 7 days or 30 days. A sensor draws as a line;
// past raw history (kept 10 days by default) hourly statistics stand in, shaded, with their lows
// and highs as a band, and it says so. Anything else is a bar of its states, with a table of its
// changes. "Show in History" opens the History page on the same entity and window.
import { computed, ref, watch } from 'vue'
import { RouterLink, useRouter } from 'vue-router'
import Icon from './Icon.vue'
import NewPip from './NewPip.vue'
import HistoryChart, { type ChartLine } from '@/history/HistoryChart.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useNow } from '@/composables/useNow'
import { vRoving } from '@/composables/roving'
import type { HassEntity } from '@/ha/types'
import { entityName, stateLabel } from '@/utils/entity'
import { chartTime } from '@/utils/chartText'
import { rtf } from '@/utils/time'
import { locale, t, type Key } from '@/i18n'
import { load } from '@/history/load'
import { presetRange, segments, toQuery, withStats, type Range, type StatePoint, type StatRow } from '@/history/model'

export type DrawerSpan = '24h' | '7d' | '30d'
const SPANS: DrawerSpan[] = ['24h', '7d', '30d']
const LABEL: Record<DrawerSpan, Key> = { '24h': 'rng.24h', '7d': 'rng.7d', '30d': 'rng.30d' }

const props = defineProps<{ entity: HassEntity; numeric: boolean }>()
const hass = useHass()
const ui = useUi()
const router = useRouter()
const now = useNow(30_000)

const span = ref<DrawerSpan>('24h')
watch(
  () => props.entity.entity_id,
  () => (span.value = '24h'),
)
const range = computed<Range>(() => presetRange(span.value, now.value))

const raw = ref<StatePoint[]>([])
const stats = ref<StatRow[]>([])
const loading = ref(false)
let asked = 0
let shownId = ''
async function fetch() {
  const c = hass.conn
  const id = props.entity.entity_id
  const n = ++asked
  // A reload of the same entity (another window, a reconnect) keeps its readings on
  // screen until the new ones come, rather than flashing "No readings".
  if (id !== shownId) {
    raw.value = []
    stats.value = []
  }
  shownId = id
  if (!c) return
  loading.value = true
  try {
    const got = await load(c, [id], () => props.numeric, presetRange(span.value, Date.now()))
    if (n !== asked) return
    raw.value = got.raw.get(id) ?? []
    stats.value = got.stats.get(id) ?? []
  } catch {
    // No history:read: the view shows no history.
  } finally {
    if (n === asked) loading.value = false
  }
}
watch([() => props.entity.entity_id, () => span.value, () => props.numeric, () => !!hass.conn] as const, fetch, { immediate: true })

// New states are added as they come.
watch(
  () => props.entity.last_updated,
  () => {
    const at = Date.parse(props.entity.last_updated)
    const last = raw.value[raw.value.length - 1]
    if (!Number.isFinite(at) || loading.value || (last && (last.t >= at || last.v === props.entity.state))) return
    raw.value = [...raw.value, { t: at, v: props.entity.state }]
  },
)

const unit = computed(() => String(props.entity.attributes.unit_of_measurement ?? ''))
const line = computed<ChartLine>(() => ({
  id: props.entity.entity_id,
  name: entityName(props.entity),
  color: 'var(--accent)',
  ...withStats(raw.value, stats.value, range.value),
}))
const statsNote = computed(() =>
  props.numeric && line.value.statsUntil !== null
    ? t('hist.stats_note', { when: new Date(line.value.statsUntil).toLocaleString(locale.value, { dateStyle: 'medium', timeStyle: 'short' }) })
    : '',
)

const bars = computed(() => {
  const r = range.value
  const total = Math.max(1, r.end - r.start)
  return segments(raw.value, r, Math.min(r.end, now.value)).map((s) => ({
    v: s.v,
    left: ((s.from - r.start) / total) * 100,
    width: Math.max(0.4, ((s.to - s.from) / total) * 100),
  }))
})
/** The changes, newest first (at most 200 in the table). */
const changes = computed(() => raw.value.filter((p) => p.t >= range.value.start).slice(-200).reverse())
const activeStates = new Set(['on', 'open', 'playing', 'unlocked', 'heat', 'cool', 'auto', 'opening', 'closing'])
const startLabel = computed(() => (span.value === '24h' ? rtf('short').format(-24, 'hour') : rtf('short').format(span.value === '7d' ? -7 : -30, 'day')))

const historyLink = computed(() => ({ path: '/history', query: toQuery({ entities: [props.entity.entity_id], areas: [], devices: [], preset: span.value }) }))
function zoom(r: Range) {
  ui.closeEntity()
  void router.push({ path: '/history', query: toQuery({ entities: [props.entity.entity_id], areas: [], devices: [], preset: 'custom', start: r.start, end: r.end }) })
}
const shown = computed(() => props.numeric || bars.value.length > 0 || loading.value)
</script>

<template>
  <section v-if="shown" class="block dh" data-testid="drawer-history" :aria-busy="loading || undefined">
    <div class="dh-head">
      <h3>{{ t('dr.history') }}<NewPip id="drawer-history" /> <span class="busy-spinner" :class="{ on: loading }" aria-hidden="true" /></h3>
      <div class="spans" role="radiogroup" v-roving :aria-label="t('dr.history_window')">
        <button
          v-for="s in SPANS"
          :key="s"
          type="button"
          role="radio"
          class="span"
          :aria-checked="span === s"
          :tabindex="span === s ? 0 : -1"
          :data-testid="`drawer-range-${s}`"
          @click="span = s"
        >{{ t(LABEL[s]) }}</button>
      </div>
    </div>

    <template v-if="numeric">
      <p v-if="statsNote" class="note" role="note" data-testid="drawer-stats-note"><Icon name="info" :size="16" />{{ statsNote }}</p>
      <HistoryChart :lines="[line]" :unit="unit" :range="range" :now="now" @zoom="zoom" />
    </template>
    <template v-else-if="bars.length">
      <div class="timeline" role="img" :aria-label="t('dr.timeline_window', { count: changes.length })">
        <span v-for="(s, i) in bars" :key="i" class="seg" :class="{ on: activeStates.has(s.v) }" :style="{ left: `${s.left}%`, width: `${s.width}%` }" :title="s.v"></span>
      </div>
      <div class="tl-labels"><span>{{ startLabel }}</span><span>{{ t('dr.now') }}</span></div>
      <details class="changes">
        <summary>{{ t('ch.show_table') }}</summary>
        <table>
          <thead><tr><th scope="col">{{ t('ch.time') }}</th><th scope="col">{{ t('ch.state') }}</th></tr></thead>
          <tbody><tr v-for="p in changes" :key="p.t"><th scope="row">{{ chartTime(p.t, range.end - range.start) }}</th><td>{{ stateLabel({ ...entity, state: p.v }) }}</td></tr></tbody>
        </table>
      </details>
    </template>

    <RouterLink class="to-history" :to="historyLink" data-testid="drawer-to-history" @click="ui.closeEntity()"><Icon name="chart" :size="16" />{{ t('dr.show_in_history') }}</RouterLink>
  </section>
</template>

<style scoped>
.dh {
  display: grid;
  gap: 10px;
}
.dh-head {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.dh-head h3 {
  font-size: var(--t-m);
}
.spans {
  display: inline-flex;
  gap: 2px;
  padding: 2px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
}
.span {
  min-height: 28px;
  padding: 2px 10px;
  border-radius: var(--radius-pill);
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.span[aria-checked='true'] {
  background: var(--surface);
  color: var(--ink);
  box-shadow: var(--elev-1);
}
.note {
  display: flex;
  gap: 8px;
  align-items: center;
  padding: 8px 12px;
  border-radius: var(--radius-m);
  background: var(--selection-soft);
  font-size: var(--t-xs);
}
.timeline {
  position: relative;
  height: 28px;
  border-radius: var(--radius-s);
  background: var(--surface-2);
  overflow: hidden;
}
.seg {
  position: absolute;
  top: 0;
  bottom: 0;
}
.seg.on {
  background: var(--on);
}
.changes summary {
  cursor: pointer;
  font-size: var(--t-s);
  color: var(--ink-muted);
  width: fit-content;
}
.changes table {
  width: 100%;
  margin-top: 8px;
  border-collapse: collapse;
  font-size: var(--t-s);
}
.changes th,
.changes td {
  padding: 4px 8px;
  text-align: start;
  border-bottom: 1px solid var(--line);
  font-weight: 400;
}
.tl-labels {
  display: flex;
  justify-content: space-between;
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.to-history {
  justify-self: start;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: var(--t-s);
  color: var(--accent);
}
</style>
