<script setup lang="ts">
// Logbook (docs/ui.md, "Logbook"): what changed in the home, newest first, as sentences ("Front
// door opened", "Kitchen light turned off by the Kitchen motion automation"). Entities that change
// all the time (numeric sensors) aren't in it. Filter by area, device or entity and by window;
// while the window reaches now, new entries arrive as they happen. The address holds the filter,
// in the same form as History's, so one links to the other.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { RouterLink, useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import TargetPicker from '@/components/TargetPicker.vue'
import RangePicker from '@/components/RangePicker.vue'
import VirtualList from '@/components/VirtualList.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, iconFor, stateLabel } from '@/utils/entity'
import { locale, t } from '@/i18n'
import { isLive, MAX_ENTITIES, parseQuery, resolve, toQuery, type HistoryState, type Selection } from '@/history/model'
import { BATCH, batches, cause, isContinuous, logbookRange, MAX_ENTRIES, MAX_SPAN, merge, phrase, rows, type LogbookEntry, type Row } from '@/logbook/model'

const ROW = 52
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

const now = ref(Date.now())
let ticker: ReturnType<typeof setInterval> | undefined
onMounted(() => (ticker = setInterval(() => (now.value = Date.now()), 30_000)))
onBeforeUnmount(() => clearInterval(ticker))

const chosen = computed(() => selection.value.entities.length + selection.value.areas.length + selection.value.devices.length > 0)
/** The entities asked about, or null for everything. */
const ids = computed<string[] | null>(() =>
  chosen.value
    ? resolve(selection.value, {
        inArea: (a) => (hass.areaGroups.groups.get(a) ?? []).map((e) => e.entity_id),
        ofDevice: (d) =>
          Object.entries(hass.entityDevice)
            .filter(([, owner]) => owner === d)
            .map(([id]) => id),
      }).filter((id) => !isContinuous(hass.entities[id], id))
    : null,
)

const entries = ref<LogbookEntry[]>([])
const loading = ref(false)
const failed = ref(false)
let asked = 0
let unsubscribe: (() => Promise<void>) | null = null
function stop() {
  const u = unsubscribe
  unsubscribe = null
  if (u) void u().catch(() => {})
}
onBeforeUnmount(stop)

async function fetchAll() {
  stop()
  const c = hass.conn
  const n = ++asked
  const list = ids.value
  entries.value = []
  failed.value = false
  if (!c || (list && !list.length)) return
  loading.value = true
  const r = logbookRange(state.value, Date.now())
  const live = isLive(r, Date.now())
  const startTime = new Date(r.start).toISOString()
  const endTime = new Date(r.end).toISOString()
  const add = (more: LogbookEntry[]) => {
    if (n === asked) entries.value = merge(entries.value, more)
  }
  try {
    if (!list || list.length <= BATCH) {
      const base = { start_time: startTime, ...(list ? { entity_ids: list } : {}) }
      if (live) {
        // One stream: what's happened so far, then each new entry.
        let first = true
        const u = await c.subscribeMessage<{ events: LogbookEntry[] }>((ev) => {
          add(ev.events ?? [])
          if (first && n === asked) loading.value = false
          first = false
        }, { type: 'logbook/event_stream', ...base })
        if (n === asked) unsubscribe = u
        else void u().catch(() => {})
      } else {
        add(await c.sendMessagePromise<LogbookEntry[]>({ type: 'logbook/get_events', ...base, end_time: endTime }))
        if (n === asked) loading.value = false
      }
      return
    }
    // More entities than one request names: listen for new ones (all, filtered here) first, so
    // none fall between, then read the past in batches at once.
    if (live) {
      const want = new Set(list)
      const u = await c.subscribeMessage<{ events: LogbookEntry[] }>((ev) => add((ev.events ?? []).filter((x) => want.has(x.entity_id))), {
        type: 'logbook/event_stream',
        start_time: new Date(Date.now() - 5_000).toISOString(),
      })
      if (n === asked) unsubscribe = u
      else void u().catch(() => {})
    }
    const got = await Promise.all(
      batches(list).map((b) =>
        c.sendMessagePromise<LogbookEntry[]>({ type: 'logbook/get_events', start_time: startTime, entity_ids: b, ...(live ? {} : { end_time: endTime }) }),
      ),
    )
    add(got.flat())
    if (n === asked) loading.value = false
  } catch {
    if (n === asked) {
      failed.value = true
      loading.value = false
    }
  }
}
const asking = computed(() => JSON.stringify([ids.value, state.value.preset, state.value.start, state.value.end, !!hass.conn]))
watch(asking, fetchAll, { immediate: true })

const opened = ref<ReadonlySet<string>>(new Set())
const toggle = (key: string) => {
  const next = new Set(opened.value)
  if (!next.delete(key)) next.add(key)
  opened.value = next
}
const feed = computed<Row[]>(() => rows(entries.value, opened.value))
const firstRun = computed(() => feed.value.find((r) => r.kind === 'flap')?.key)
const full = computed(() => entries.value.length >= MAX_ENTRIES)

const nameOf = (x: LogbookEntry) => {
  const e = hass.entities[x.entity_id]
  return e ? entityName(e) : (x.name ?? x.entity_id)
}
const iconOf = (x: LogbookEntry) => {
  const e = hass.entities[x.entity_id]
  return e ? iconFor({ ...e, state: x.state }) : 'dot'
}
const dayLabel = (day: number) => {
  const today = new Date(now.value)
  const start = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime()
  if (day === start) return t('rng.today')
  if (day === new Date(start - 43_200_000).setHours(0, 0, 0, 0)) return t('rng.yesterday')
  return new Date(day).toLocaleDateString(locale.value, { weekday: 'long', month: 'long', day: 'numeric' })
}
const timeOf = (x: LogbookEntry) => new Date(x.when * 1000).toLocaleTimeString(locale.value, { hour: 'numeric', minute: '2-digit' })
const stateOf = (x: LogbookEntry, state: string) => {
  const e = hass.entities[x.entity_id]
  return e ? stateLabel({ ...e, state }) : state.replace(/_/g, ' ')
}
const isoOf = (x: LogbookEntry) => new Date(x.when * 1000).toISOString()
const historyLink = computed(() => ({ path: '/history', query: route.query }))
</script>

<template>
  <div class="page logbook">
    <header class="head">
      <div>
        <h1>{{ t('nav.logbook') }}<NewPip id="logbook" /></h1>
        <p class="sub">{{ t('logb.sub') }}</p>
      </div>
      <RouterLink class="btn btn-small" :to="historyLink" data-testid="logbook-to-history"><Icon name="chart" :size="16" />{{ t('logb.to_history') }}</RouterLink>
    </header>

    <section class="controls" :aria-label="t('logb.what')">
      <TargetPicker v-model="selection" :filter="(e) => !isContinuous(e)" />
      <RangePicker v-model="win" :presets="['1h', 'today', 'yesterday', '24h', '7d', '30d']" :now="now" :max-span="MAX_SPAN" />
    </section>

    <p v-if="chosen && (ids?.length ?? 0) >= MAX_ENTITIES" class="note" role="note"><Icon name="info" :size="16" />{{ t('hist.capped', { count: MAX_ENTITIES }) }}</p>
    <p v-if="full" class="note" role="note" data-testid="logbook-full"><Icon name="info" :size="16" />{{ t('logb.full', { count: MAX_ENTRIES }) }}</p>
    <p v-if="failed" class="note warn" role="alert">{{ t('logb.failed') }}</p>

    <section class="card" :aria-label="t('logb.feed')" :aria-busy="loading">
      <p v-if="loading && !entries.length" class="hint">{{ t('logb.loading') }}</p>
      <p v-else-if="!entries.length" class="hint" data-testid="logbook-empty">{{ chosen && !ids?.length ? t('logb.none_chosen') : t('logb.empty') }}</p>
      <VirtualList v-else role="list" :aria-label="t('logb.feed')" :items="feed" :row-height="ROW" :key-of="(r) => r.key" row-role="listitem">
        <template #default="{ item }">
          <h2 v-if="item.kind === 'day'" class="day">{{ dayLabel(item.day) }}</h2>
          <button
            v-else-if="item.kind === 'flap'"
            type="button"
            class="entry flap"
            :aria-expanded="item.open"
            :data-testid="`logbook-flap-${item.entry.entity_id}`"
            @click="toggle(item.key)"
          >
            <span class="ic"><Icon :name="iconOf(item.entry)" :size="16" /></span>
            <span class="what">
              <strong>{{ nameOf(item.entry) }}</strong>
              <NewPip v-if="item.key === firstRun" id="logbook-runs" />
              {{ t('logb.flapped', { a: stateOf(item.entry, item.entry.state), b: stateOf(item.entry, item.other), count: item.count }) }}
            </span>
            <span class="when">
              <time :datetime="isoOf(item.entry)">{{ timeOf(item.entry) }}</time>
              <span class="twist" :class="{ open: item.open }"><Icon name="chevron" :size="14" /></span>
            </span>
          </button>
          <button v-else type="button" class="entry" :class="{ inner: item.inFlap }" :data-testid="`logbook-entry-${item.entry.entity_id}`" @click="ui.openEntity(item.entry.entity_id)">
            <span class="ic"><Icon :name="iconOf(item.entry)" :size="16" /></span>
            <span class="what">
              <strong>{{ nameOf(item.entry) }}</strong> {{ phrase(item.entry.entity_id, item.entry.state, hass.entities[item.entry.entity_id]) }}<span v-if="cause(item.entry)" class="by">{{ ' ' + cause(item.entry) }}</span>
            </span>
            <time class="when" :datetime="isoOf(item.entry)">{{ timeOf(item.entry) }}</time>
          </button>
        </template>
      </VirtualList>
    </section>
  </div>
</template>

<style scoped>
.logbook {
  max-width: 960px;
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
  gap: 4px;
  padding: 12px 16px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
  min-width: 0;
}
.hint {
  color: var(--ink-muted);
  padding: 8px;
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
.day {
  display: flex;
  align-items: flex-end;
  height: 100%;
  padding: 0 8px 8px;
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.entry {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 12px;
  width: 100%;
  height: 100%;
  padding: 0 8px;
  border-radius: var(--radius-m);
  text-align: start;
  font-size: var(--t-s);
  color: var(--ink);
}
.entry:hover {
  background: var(--surface-2);
}
/* A run's own changes, when opened, sit under it. */
.entry.inner {
  padding-inline-start: 28px;
}
.flap .when {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.twist {
  display: grid;
  place-items: center;
  transform: rotate(90deg);
  transition: transform 160ms var(--ease-out);
}
.twist.open {
  transform: rotate(-90deg);
}
.ic {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.what {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.what strong {
  font-weight: var(--weight-strong);
}
.by {
  color: var(--ink-muted);
}
.when {
  color: var(--ink-muted);
  font-variant-numeric: tabular-nums;
}
@media (max-width: 520px) {
  .card {
    padding: 8px;
  }
  .what {
    white-space: normal;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
  }
}
</style>
