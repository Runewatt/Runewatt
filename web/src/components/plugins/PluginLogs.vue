<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import Sheet from '@/components/Sheet.vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { locale, t } from '@/i18n'
import { vBusy } from '@/composables/busy'

interface LogLine { time: string; level: string; message: string }
const props = defineProps<{ plugin: { id: string; name: string } | null }>()
const emit = defineEmits<{ close: [] }>()
const hass = useHass()
const lines = ref<LogLine[]>([])
const query = ref('')
const severity = ref('all')
const live = ref(true)
const following = ref(true)
const busy = ref(false)
const error = ref('')
const copyStatus = ref('')
const viewport = ref<HTMLElement | null>(null)
let generation = 0
let timer: ReturnType<typeof setTimeout> | undefined
const level = (line: LogLine) => line.level.toLowerCase() === 'warning' ? 'warn' : line.level.toLowerCase()
const needle = computed(() => query.value.trim().toLowerCase())
const filtered = computed(() => lines.value.filter(line => {
  const severityMatches = severity.value === 'all' || (severity.value === 'problems' ? ['error', 'warn'].includes(level(line)) : level(line) === severity.value)
  return severityMatches && (!needle.value || `${line.time} ${line.level} ${line.message}`.toLowerCase().includes(needle.value))
}))
const clock = computed(() => new Intl.DateTimeFormat(locale.value, {
  month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit', fractionalSecondDigits: 3,
}))
function timestamp(time: string) {
  const date = new Date(time)
  return Number.isNaN(date.getTime()) ? time : clock.value.format(date)
}
// Render text nodes, never log-supplied HTML. Literal search also handles regex punctuation.
function parts(text: string) {
  const find = needle.value
  if (!find) return [{ text, match: false }]
  const result: { text: string; match: boolean }[] = []
  const lower = text.toLowerCase()
  let at = 0
  let hit = lower.indexOf(find)
  while (hit >= 0) {
    if (hit > at) result.push({ text: text.slice(at, hit), match: false })
    result.push({ text: text.slice(hit, hit + find.length), match: true })
    at = hit + find.length
    hit = lower.indexOf(find, at)
  }
  if (at < text.length) result.push({ text: text.slice(at), match: false })
  return result
}
function stopTimer() { clearTimeout(timer); timer = undefined }
function schedule() {
  stopTimer()
  if (props.plugin && live.value && !error.value) timer = setTimeout(() => void refresh(true), 5000)
}
function anchor() {
  const el = viewport.value
  if (!el || following.value) return null
  const top = el.getBoundingClientRect().top
  const row = [...el.querySelectorAll<HTMLElement>('[data-log-index]')].find(row => row.getBoundingClientRect().bottom > top)
  const line = row && filtered.value[Number(row.dataset.logIndex)]
  return row && line ? { line, offset: row.getBoundingClientRect().top - top } : null
}
async function refresh(automatic = false) {
  if (!props.plugin || busy.value) return
  stopTimer()
  const request = generation
  const id = props.plugin.id
  busy.value = true
  try {
    if (!hass.conn) throw new Error(t('plog.disconnected'))
    const result = await hass.conn.sendMessagePromise<LogLine[]>({ type: 'runewatt/plugins/logs', plugin_id: id })
    if (request !== generation || (automatic && !live.value)) return
    const before = anchor()
    lines.value = result
    error.value = ''
    await nextTick()
    if (request !== generation) return
    if (following.value) jumpToLatest()
    else if (before && viewport.value) {
      const index = filtered.value.findIndex(line => line.time === before.line.time && line.level === before.line.level && line.message === before.line.message)
      const row = viewport.value.querySelector<HTMLElement>(`[data-log-index="${index}"]`)
      if (row) viewport.value.scrollTop += row.getBoundingClientRect().top - viewport.value.getBoundingClientRect().top - before.offset
    }
  } catch (e) {
    if (request === generation) {
      error.value = e instanceof Error ? e.message : String(e)
      live.value = false // Explicit retry; never loop on permission or connection failures.
    }
  } finally {
    if (request === generation) { busy.value = false; schedule() }
  }
}
function jumpToLatest() {
  following.value = true
  if (viewport.value) viewport.value.scrollTop = viewport.value.scrollHeight
}
function onScroll() {
  const el = viewport.value
  if (el) following.value = el.scrollHeight - el.scrollTop - el.clientHeight < 32
}
function toggleLive() {
  live.value = !live.value
  if (live.value) void refresh()
  else stopTimer()
}
async function copy() {
  const request = generation
  copyStatus.value = ''
  const text = filtered.value.map(line => `${line.time} [${line.level}] ${line.message}`).join('\n')
  try {
    await navigator.clipboard.writeText(text)
    if (request === generation) copyStatus.value = t('plog.copied')
  } catch { if (request === generation) copyStatus.value = t('plog.copy_failed') }
}
watch([query, severity], async () => {
  following.value = false
  copyStatus.value = ''
  await nextTick()
  if (viewport.value) viewport.value.scrollTop = 0
}, { flush: 'sync' })
watch(() => props.plugin?.id, () => {
  generation++
  stopTimer()
  lines.value = []; query.value = ''; severity.value = 'all'; error.value = ''; copyStatus.value = ''
  busy.value = false; live.value = true; following.value = true
  if (props.plugin) void refresh()
}, { immediate: true })
onBeforeUnmount(() => { generation++; stopTimer() })
</script>

<template>
  <Sheet :open="!!plugin" labelledby="plugin-log-title" fullscreen @close="emit('close')">
    <section class="log-viewer">
      <header class="log-header">
        <div class="log-title"><h2 id="plugin-log-title">{{ t('pv.logs_h', { name: plugin?.name ?? '' }) }}</h2><span class="live-status"><span :class="{ active: live && !error }"></span>{{ live ? t('plog.live') : t('plog.paused') }}</span></div>
        <button type="button" class="icon-btn" :aria-label="t('pv.close_logs')" @click="emit('close')"><Icon name="close" /></button>
      </header>
      <div class="log-toolbar">
        <label class="search"><span class="sr-only">{{ t('plog.search') }}</span><Icon name="magnify" /><input v-model="query" data-autofocus type="search" :placeholder="t('plog.search')" spellcheck="false" /></label>
        <label class="level-filter"><span class="sr-only">{{ t('plog.severity') }}</span><select v-model="severity" :aria-label="t('plog.severity')">
          <option value="all">{{ t('plog.all') }}</option><option value="problems">{{ t('plog.problems') }}</option>
          <option value="error">{{ t('plog.errors') }}</option><option value="warn">{{ t('plog.warnings') }}</option>
          <option value="info">{{ t('plog.info') }}</option><option value="debug">{{ t('plog.debug') }}</option><option value="trace">{{ t('plog.trace') }}</option>
        </select></label>
        <button type="button" class="btn btn-small" :aria-pressed="!live" @click="toggleLive">{{ live ? t('plog.pause') : t('plog.resume') }}</button>
        <button v-busy="busy" type="button" class="btn btn-small" @click="refresh()">{{ t('pv.refresh') }}</button>
        <button type="button" class="btn btn-small" :disabled="!filtered.length" @click="copy">{{ t('plog.copy') }}</button>
      </div>
      <p v-if="error" class="log-error" role="alert">{{ error }}</p>
      <div ref="viewport" class="log-scroll" tabindex="0" role="region" :aria-label="t('plog.messages')" :aria-busy="busy" @scroll="onScroll">
        <p v-if="!lines.length" class="empty">{{ busy ? t('pv.reading_logs') : error ? t('plog.unavailable') : t('pv.no_logs') }}</p>
        <div v-else-if="!filtered.length" class="empty"><p>{{ t('plog.no_matches') }}</p><button type="button" class="btn btn-small" @click="query = ''; severity = 'all'">{{ t('plog.clear') }}</button></div>
        <ol v-else class="log-rows">
          <li v-for="(line, index) in filtered" :key="index" :data-log-index="index" class="log-row" :class="`level-${level(line)}`">
            <time :datetime="line.time" :title="line.time">{{ timestamp(line.time) }}</time>
            <span class="log-level">{{ line.level }}</span>
            <span class="log-message"><template v-for="(part, partIndex) in parts(line.message)" :key="partIndex"><mark v-if="part.match">{{ part.text }}</mark><template v-else>{{ part.text }}</template></template></span>
          </li>
        </ol>
      </div>
      <footer class="log-footer">
        <span>{{ t('plog.count', { shown: filtered.length, total: lines.length }) }}</span>
        <span class="log-note">{{ t('pv.logs_note') }}</span>
        <span role="status">{{ copyStatus }}</span>
        <button v-if="!following && filtered.length" class="btn btn-small" type="button" @click="jumpToLatest">{{ t('plog.latest') }}</button>
      </footer>
    </section>
  </Sheet>
</template>

<style scoped>
.sr-only { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; border: 0; }
.log-viewer { height: 100%; display: flex; flex-direction: column; min-width: 0; padding: env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left); box-sizing: border-box; }
.log-header, .log-toolbar, .log-footer { display: flex; align-items: center; gap: 12px; padding: 14px 24px; flex: none; min-width: 0; }
.log-header { justify-content: space-between; }
.log-header > .icon-btn { flex: none; }
.log-title { display: flex; flex-wrap: wrap; gap: 8px 16px; align-items: center; min-width: 0; }
h2 { margin: 0; font-size: var(--t-xl); overflow-wrap: anywhere; }
.live-status { display: inline-flex; align-items: center; gap: 6px; color: var(--ink-muted); font-size: var(--t-xs); }
.live-status > span { width: 7px; height: 7px; border-radius: var(--radius-dot); background: var(--ink-muted); }
.live-status > .active { background: var(--state-locked); }
.log-toolbar { flex-wrap: wrap; padding-top: 0; border-bottom: 1px solid var(--line); }
.search { display: flex; align-items: center; gap: 8px; flex: 1 1 260px; min-width: 0; background: var(--surface); border: 1px solid var(--line); border-radius: var(--radius-s); padding: 0 10px; }
.search:focus-within { outline: 2px solid var(--selection); outline-offset: 2px; }
.search input { width: 100%; min-width: 0; background: transparent; color: var(--ink); border: 0; outline: 0; padding: 9px 0; font: inherit; }
.level-filter { min-width: 0; }
select { max-width: 100%; padding: 9px 10px; border: 1px solid var(--line); border-radius: var(--radius-s); background: var(--surface); color: var(--ink); font: inherit; }
.log-scroll { flex: 1 1 auto; min-height: 0; min-width: 0; overflow: auto; overscroll-behavior: contain; overflow-anchor: none; }
.log-rows { list-style: none; padding: 0; margin: 0; font: 13px/1.65 ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }
.log-row { display: grid; grid-template-columns: 22ch 7ch minmax(0, 1fr); gap: 12px; padding: 8px 24px 8px 21px; border-left: 3px solid transparent; border-bottom: 1px solid var(--line); }
time { color: var(--ink-muted); font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }
.log-level { font-weight: var(--weight-strong); text-transform: uppercase; overflow-wrap: anywhere; }
.log-message { white-space: pre-wrap; overflow-wrap: anywhere; min-width: 0; }
.level-warn { border-left-color: var(--warn); background: var(--warn-soft); }
.level-warn .log-level { color: var(--warn); }
.level-error { border-left-color: var(--danger); background: var(--danger-soft); }
.level-error .log-level { color: var(--danger); }
.level-debug .log-level, .level-trace .log-level { color: var(--ink-muted); }
mark { color: var(--ink); background: color-mix(in srgb, var(--warn) 40%, transparent); border-radius: 2px; }
.log-footer { border-top: 1px solid var(--line); flex-wrap: wrap; font-size: var(--t-xs); color: var(--ink-muted); }
.log-note { flex: 1 1 260px; }
.log-footer .btn { margin-left: auto; }
.log-error { padding: 10px 24px; margin: 0; color: var(--danger); background: var(--danger-soft); overflow-wrap: anywhere; }
.empty { padding: 36px 24px; color: var(--ink-muted); }
@media (max-width: 640px) {
  .log-header, .log-toolbar, .log-footer { padding-left: 12px; padding-right: 12px; gap: 8px; }
  .search { flex-basis: 100%; }
  .level-filter { flex: 1 1 160px; }
  .level-filter select { width: 100%; }
  .log-row { grid-template-columns: minmax(0, 1fr) 7ch; padding: 8px 12px 8px 9px; gap: 2px 8px; }
  .log-message { grid-column: 1 / -1; }
  .log-note { flex-basis: 100%; order: 1; }
}
</style>
