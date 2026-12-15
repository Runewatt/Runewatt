<script setup lang="ts">
// Settings › Logs: the server's own recent log (info and up, secrets redacted on the server),
// read once and then followed live. Plugins keep their own logs; this page links to them.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { locale, t } from '@/i18n'
import { filterLogs, logLine, mergeLogs, type LogRecord } from '@/utils/serverLog'

const hass = useHass()
const records = ref<LogRecord[]>([])
const query = ref('')
const level = ref<'all' | 'warning' | 'error'>('all')
const live = ref(true)
const loading = ref(false)
const error = ref('')
const status = ref('')
const missed = ref(0)
const viewport = ref<HTMLElement | null>(null)
const following = ref(true)
// Records that arrive while paused (or before the first read returns) wait here.
let pending: LogRecord[] = []
let reading = true
let stop: (() => Promise<void>) | undefined
let alive = true

const shown = computed(() => filterLogs(records.value, level.value, query.value))
const clock = computed(() => new Intl.DateTimeFormat(locale.value, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' }))
const when = (at: number) => clock.value.format(new Date(at))

async function take(incoming: LogRecord[]) {
  records.value = mergeLogs(records.value, incoming)
  await nextTick()
  if (following.value && viewport.value) viewport.value.scrollTop = viewport.value.scrollHeight
}
function onEvent(ev: { records: LogRecord[]; missed?: number }) {
  if (!alive) return
  if (ev.missed) missed.value += ev.missed
  if (reading || !live.value) pending.push(...ev.records)
  else void take(ev.records)
}
async function load() {
  const conn = hass.conn
  if (!conn) return
  loading.value = true
  reading = true
  error.value = ''
  try {
    if (!stop) {
      // Subscribe first so nothing logged during the read is lost; mergeLogs drops repeats.
      const unsubscribe = await conn.subscribeMessage<{ records: LogRecord[]; missed?: number }>(onEvent, { type: 'runewatt/logs/subscribe' })
      if (alive) stop = unsubscribe
      else void unsubscribe().catch(() => {})
    }
    const result = await conn.sendMessagePromise<{ records: LogRecord[] }>({ type: 'runewatt/logs', limit: 2000 })
    if (!alive) return
    records.value = []
    reading = false
    const held = live.value ? pending.splice(0) : []
    await take([...result.records, ...held])
  } catch (e) {
    if (alive) error.value = e instanceof Error ? e.message : String((e as { message?: string })?.message ?? e)
  } finally {
    reading = false
    if (alive) loading.value = false
  }
}
function toggleLive() {
  live.value = !live.value
  if (live.value) void take(pending.splice(0))
}
function onScroll() {
  const el = viewport.value
  if (el) following.value = el.scrollHeight - el.scrollTop - el.clientHeight < 32
}
const text = () => shown.value.map(logLine).join('\n')
async function copy() {
  try {
    await navigator.clipboard.writeText(text())
    status.value = t('plog.copied')
  } catch { status.value = t('plog.copy_failed') }
}
function download() {
  const url = URL.createObjectURL(new Blob([text() + '\n'], { type: 'text/plain' }))
  const a = document.createElement('a')
  a.href = url
  a.download = `runewatt-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')}.log`
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 0)
}
watch([query, level], () => { status.value = '' })
onMounted(load)
onBeforeUnmount(() => { alive = false; void stop?.().catch(() => {}) })
</script>

<template>
  <section class="logs">
    <p class="hint">{{ t('logs.intro') }}<NewPip id="server-logs" /></p>
    <p class="hint">{{ t('logs.plugins_note') }} <RouterLink to="/plugins">{{ t('logs.plugins_link') }}</RouterLink></p>
    <div class="bar">
      <label class="search"><span class="sr-only">{{ t('plog.search') }}</span><Icon name="search" :size="16" /><input v-model="query" type="search" :placeholder="t('plog.search')" spellcheck="false" maxlength="200" /></label>
      <select v-model="level" :aria-label="t('plog.severity')">
        <option value="all">{{ t('plog.all') }}</option>
        <option value="warning">{{ t('plog.problems') }}</option>
        <option value="error">{{ t('plog.errors') }}</option>
      </select>
      <button type="button" class="btn btn-small" :aria-pressed="!live" @click="toggleLive">{{ live ? t('plog.pause') : t('plog.resume') }}</button>
      <button type="button" class="btn btn-small" :disabled="!shown.length" @click="copy">{{ t('plog.copy') }}</button>
      <button type="button" class="btn btn-small" :disabled="!shown.length" @click="download">{{ t('logs.download') }}</button>
    </div>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <div ref="viewport" class="scroll" tabindex="0" role="region" :aria-label="t('plog.messages')" :aria-busy="loading" @scroll="onScroll">
      <p v-if="loading && !records.length" class="hint pad">{{ t('gen.loading') }}</p>
      <p v-else-if="!records.length" class="hint pad">{{ t('logs.empty') }}</p>
      <div v-else-if="!shown.length" class="hint pad"><p>{{ t('plog.no_matches') }}</p><button type="button" class="btn btn-small" @click="query = ''; level = 'all'">{{ t('plog.clear') }}</button></div>
      <ol v-else class="rows" data-testid="log-rows">
        <li v-for="r in shown" :key="r.seq" class="row" :class="`level-${r.level}`">
          <time :datetime="new Date(r.at).toISOString()">{{ when(r.at) }}</time>
          <span class="lvl">{{ r.level }}</span>
          <span class="msg"><span class="target">{{ r.target }}</span> {{ r.message }}</span>
        </li>
      </ol>
    </div>
    <footer class="foot">
      <span><span class="dot" :class="{ on: live && !error }"></span>{{ live ? t('logs.live') : t('plog.paused') }}</span>
      <span>{{ t('plog.count', { shown: shown.length, total: records.length }) }}</span>
      <span v-if="missed">{{ t('logs.missed', { n: missed }) }}</span>
      <span role="status">{{ status }}</span>
    </footer>
  </section>
</template>

<style scoped>
.logs { display: grid; grid-template-columns: minmax(0, 1fr); gap: 12px; min-width: 0; }
.hint { color: var(--ink-muted); font-size: var(--t-s); }
.pad { padding: 24px; }
.sr-only { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; border: 0; }
.bar { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
.search { display: flex; align-items: center; gap: 8px; flex: 1 1 240px; min-width: 0; background: var(--surface); border: 1px solid var(--line); border-radius: var(--radius-s); padding: 0 10px; }
.search:focus-within { outline: 2px solid var(--selection); outline-offset: 2px; }
.search input { width: 100%; min-width: 0; background: transparent; color: var(--ink); border: 0; outline: 0; padding: 8px 0; font: inherit; }
select { padding: 8px 10px; border: 1px solid var(--line); border-radius: var(--radius-s); background: var(--surface); color: var(--ink); font: inherit; }
.error { color: var(--danger); overflow-wrap: anywhere; }
.scroll { height: min(65vh, 720px); overflow: auto; overscroll-behavior: contain; border: 1px solid var(--line); border-radius: var(--radius-m); background: var(--surface); }
/* One set of columns for every row, as wide as the longest time and level in the language shown. */
.rows { list-style: none; margin: 0; padding: 0; font: 13px/1.6 ui-monospace, 'SF Mono', Menlo, Consolas, monospace; display: grid; grid-template-columns: max-content max-content minmax(0, 1fr); }
.row { display: grid; grid-column: 1 / -1; grid-template-columns: subgrid; column-gap: 10px; padding: 6px 12px 6px 9px; border-left: 3px solid transparent; border-bottom: 1px solid var(--line); }
time { color: var(--ink-muted); font-variant-numeric: tabular-nums; white-space: nowrap; }
.lvl { text-transform: uppercase; font-weight: var(--weight-strong); }
.msg { white-space: pre-wrap; overflow-wrap: anywhere; min-width: 0; }
.target { color: var(--ink-muted); }
.level-warning { border-left-color: var(--warn); background: var(--warn-soft); }
.level-warning .lvl { color: var(--warn); }
.level-error { border-left-color: var(--danger); background: var(--danger-soft); }
.level-error .lvl { color: var(--danger); }
.foot { display: flex; flex-wrap: wrap; gap: 8px 16px; font-size: var(--t-xs); color: var(--ink-muted); }
.dot { display: inline-block; width: 7px; height: 7px; margin-right: 6px; border-radius: var(--radius-dot); background: var(--ink-muted); }
.dot.on { background: var(--state-locked); }
@media (max-width: 640px) {
  .search { flex-basis: 100%; }
  .rows { grid-template-columns: minmax(0, 1fr) max-content; }
  .row { gap: 2px 8px; }
  .msg { grid-column: 1 / -1; }
}
</style>
