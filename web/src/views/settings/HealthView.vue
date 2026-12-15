<script setup lang="ts">
// Settings › Health: whether the server is well, at a glance, with links to put things right,
// and Restart Runewatt.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { vBusy } from '@/composables/busy'
import { locale, t } from '@/i18n'
import { relativeTime } from '@/utils/entity'
import { bytes, concerns, duration, type HealthReport } from '@/utils/health'

const hass = useHass()
const toasts = useToasts()
const report = ref<HealthReport | null>(null)
/** How far the browser's clock is ahead of the server's, in seconds. */
const skew = ref(0)
const error = ref('')
const loading = ref(false)
const restart = ref<'idle' | 'asking' | 'restarting' | 'late'>('idle')
let alive = true
let lateTimer: ReturnType<typeof setTimeout> | undefined
let wentAway = false

async function load() {
  if (!hass.conn || loading.value) return
  loading.value = true
  try {
    const sent = Date.now()
    const r = await hass.conn.sendMessagePromise<HealthReport>({ type: 'runewatt/health' })
    if (!alive) return
    // The server's clock was read about halfway through the round trip.
    skew.value = Math.round(((sent + Date.now()) / 2 - Date.parse(r.now)) / 1000)
    report.value = r
    error.value = ''
  } catch (e) {
    if (alive) error.value = e instanceof Error ? e.message : String((e as { message?: string })?.message ?? e)
  } finally {
    if (alive) loading.value = false
  }
}
onMounted(load)
onBeforeUnmount(() => { alive = false; clearTimeout(lateTimer) })

const found = computed(() => (report.value ? concerns(report.value, skew.value) : []))
const when = (iso: string) => new Date(iso).toLocaleString(locale.value)
/** How long something has been down, by the server's clock. */
const downFor = (since: string) => duration(Math.max(0, (Date.parse(report.value?.now ?? '') - Date.parse(since)) / 1000))
const diskShare = computed(() => {
  const d = report.value?.disk
  return d && d.total ? Math.round((d.available / d.total) * 100) : null
})

async function doRestart() {
  if (!hass.conn || restart.value !== 'idle') return
  if (!confirm(t('hl.restart_confirm'))) return
  restart.value = 'asking'
  try {
    await hass.conn.sendMessagePromise({ type: 'runewatt/restart', confirm: true })
  } catch (e) {
    restart.value = 'idle'
    toasts.push(e instanceof Error ? e.message : String((e as { message?: string })?.message ?? e), 'error')
    return
  }
  restart.value = 'restarting'
  wentAway = false
  lateTimer = setTimeout(() => { if (restart.value === 'restarting') restart.value = 'late' }, 90_000)
  // The demo has no server to restart.
  if (hass.mode === 'demo') setTimeout(() => finished(), 1500)
}
function finished() {
  clearTimeout(lateTimer)
  restart.value = 'idle'
  toasts.push(t('hl.restarted'), 'success')
  void load()
}
// The app reconnects by itself: the connection drops as the server stops, then comes back.
watch(() => hass.status, (s) => {
  if (restart.value !== 'restarting' && restart.value !== 'late') return
  if (s !== 'connected') wentAway = true
  else if (wentAway) finished()
})
</script>

<template>
  <section class="health">
    <p class="hint">{{ t('hl.intro') }}<NewPip id="health-restart" /></p>
    <div class="bar">
      <button v-busy="loading" class="btn btn-small btn-ghost" type="button" :disabled="restart !== 'idle'" @click="load"><Icon name="restart" :size="16" />{{ t('tk.refresh') }}</button>
      <button v-busy="restart !== 'idle'" class="btn btn-small btn-danger" type="button" :disabled="!report" data-testid="restart" @click="doRestart"><Icon name="power" :size="16" />{{ t('hl.restart') }}</button>
    </div>
    <p v-if="restart === 'restarting' || restart === 'asking'" class="notice" role="status">{{ t('hl.restarting') }}</p>
    <p v-else-if="restart === 'late'" class="notice warn" role="status">{{ t('hl.restart_late') }}</p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-else-if="loading && !report" class="hint">{{ t('gen.loading') }}</p>

    <template v-if="report">
      <div class="summary" :class="{ ok: !found.length }" data-testid="health-summary">
        <Icon :name="found.length ? 'alert' : 'check'" :size="20" />
        <div>
          <strong>{{ found.length ? t('hl.needs_look', { count: found.length }) : t('hl.all_well') }}</strong>
          <ul v-if="found.length"><li v-for="c in found" :key="c">{{ t(`hl.concern.${c}`) }}</li></ul>
        </div>
      </div>

      <div class="cards">
        <section class="card">
          <h2>{{ t('hl.server') }}</h2>
          <dl>
            <dt>{{ t('hl.version') }}</dt><dd>{{ report.version }}</dd>
            <dt>{{ t('hl.uptime') }}</dt><dd :title="when(report.started_at)">{{ duration(report.uptime_secs) }}</dd>
            <dt>{{ t('hl.updates') }}</dt>
            <dd>
              <template v-if="report.updates.downloaded">{{ t('hl.update_downloaded', { v: report.updates.downloaded }) }}</template>
              <template v-else-if="report.updates.newer">{{ t('hl.update_newer', { v: report.updates.newest ?? '' }) }}</template>
              <template v-else>{{ t('hl.update_current') }}</template>
              <span v-if="report.updates.download_failed" class="bad"> {{ t('hl.update_failed', { v: report.updates.download_failed }) }}</span>
              <RouterLink to="/settings/server" class="more">{{ t('hl.open_updates') }}</RouterLink>
            </dd>
            <dt>{{ t('hl.home') }}</dt><dd>{{ t('hl.counts', { entities: report.counts.entities, automations: report.counts.automations, on: report.counts.automations_on }) }}</dd>
          </dl>
        </section>

        <section class="card">
          <h2>{{ t('hl.clock') }}</h2>
          <dl>
            <dt>{{ t('hl.server_time') }}</dt><dd>{{ when(report.now) }} · {{ report.time_zone }}</dd>
            <dt>{{ t('hl.sync') }}</dt>
            <dd :class="{ bad: report.clock_synced === false }">{{ report.clock_synced === null ? t('hl.sync_unknown') : report.clock_synced ? t('hl.sync_yes') : t('hl.sync_no') }}</dd>
            <dt>{{ t('hl.skew') }}</dt>
            <dd :class="{ bad: Math.abs(skew) > 60 }">{{ Math.abs(skew) <= 2 ? t('hl.skew_none') : skew > 0 ? t('hl.skew_ahead', { s: Math.abs(skew) }) : t('hl.skew_behind', { s: Math.abs(skew) }) }}</dd>
          </dl>
        </section>

        <section class="card">
          <h2>{{ t('hl.storage') }}</h2>
          <dl>
            <dt>{{ t('hl.disk') }}</dt>
            <dd v-if="report.disk" :class="{ bad: found.includes('disk') }">{{ t('hl.disk_free', { free: bytes(report.disk.available), total: bytes(report.disk.total), pct: diskShare ?? 0 }) }}</dd>
            <dd v-else>{{ t('hl.unknown') }}</dd>
            <template v-for="db in report.databases" :key="db.name"><dt class="mono">{{ db.name }}</dt><dd>{{ bytes(db.bytes) }}</dd></template>
          </dl>
        </section>

        <section class="card">
          <h2>{{ t('hl.backups') }}</h2>
          <dl>
            <dt>{{ t('hl.last_backup') }}</dt>
            <dd v-if="report.backups.last_good" :class="{ bad: found.includes('backup') }" :title="when(report.backups.last_good.created)">{{ relativeTime(report.backups.last_good.created) }} · {{ bytes(report.backups.last_good.size) }}</dd>
            <dd v-else class="bad">{{ t('hl.no_backup') }}</dd>
            <template v-if="report.backups.last_run?.error"><dt>{{ t('hl.last_try') }}</dt><dd class="bad">{{ report.backups.last_run.error }}</dd></template>
          </dl>
          <RouterLink to="/settings/backups" class="more">{{ t('hl.open_backups') }}</RouterLink>
        </section>

        <section class="card">
          <h2>{{ t('hl.connections') }}</h2>
          <dl>
            <dt>{{ t('hl.mqtt') }}</dt>
            <dd>{{ !report.mqtt.enabled ? t('hl.off') : report.mqtt.listening ? t('hl.mqtt_on', { at: report.mqtt.listening, n: report.mqtt.clients }) : t('hl.mqtt_not_listening') }}</dd>
            <dt>{{ t('hl.lan_agent') }}</dt>
            <dd v-if="!report.lan_agent.configured">{{ t('hl.not_set') }}</dd>
            <dd v-else-if="report.lan_agent.reachable">{{ t('hl.agent_ok', { at: report.lan_agent.address ?? '' }) }}</dd>
            <dd v-else class="bad">{{ t('hl.agent_down', { at: report.lan_agent.address ?? '' }) }} {{ report.lan_agent.error }}</dd>
          </dl>
        </section>

        <section class="card">
          <h2>{{ t('hl.plugins') }}</h2>
          <p v-if="!report.plugins.enabled" class="hint">{{ t('hl.plugins_off') }}</p>
          <p v-else-if="!report.plugins.problems.length" class="hint">{{ t('hl.plugins_ok', { n: report.plugins.installed }) }}</p>
          <ul v-else class="problems" data-testid="plugin-problems">
            <li v-for="p in report.plugins.problems" :key="p.id">
              <strong>{{ p.name }}</strong>
              <span class="bad">{{ p.needs_setup ? t('hl.needs_setup') : t('hl.crashed') }}</span>
              <span v-if="p.last_error && !p.needs_setup" class="why">{{ p.last_error }}</span>
              <span class="links">
                <RouterLink :to="{ path: '/plugins', query: { plugin: p.id } }">{{ p.needs_setup ? t('hl.set_up') : t('hl.open_plugin') }}</RouterLink>
                <RouterLink :to="{ path: '/plugins', query: { logs: p.id } }">{{ t('hl.plugin_log') }}</RouterLink>
              </span>
            </li>
          </ul>
        </section>
        <section v-if="report.not_answering" class="card">
          <h2>{{ t('hl.not_answering') }}<NewPip id="not-answering" /></h2>
          <p v-if="!report.not_answering.count" class="hint">{{ t('hl.not_answering_none', { min: report.not_answering.after_minutes }) }}</p>
          <ul v-else class="problems" data-testid="not-answering">
            <li v-for="d in report.not_answering.devices" :key="d.device_id ?? d.entity_id">
              <strong>{{ d.name }}</strong>
              <span class="bad" :title="when(d.since)">{{ t('hl.down_for', { time: downFor(d.since) }) }}</span>
              <span v-if="d.device_id" class="links"><RouterLink :to="{ path: '/entities', query: { device: d.device_id } }">{{ t('hl.its_entities') }}</RouterLink></span>
              <span v-else class="why mono">{{ d.entity_id }}</span>
            </li>
            <li v-if="report.not_answering.count > report.not_answering.devices.length" class="hint">{{ t('hl.down_more', { n: report.not_answering.count - report.not_answering.devices.length }) }}</li>
          </ul>
        </section>
      </div>

      <section class="card wide">
        <h2>{{ t('hl.recent') }}</h2>
        <p v-if="!report.recent_problems.length" class="hint">{{ t('hl.recent_none') }}</p>
        <ol v-else class="recent">
          <li v-for="r in report.recent_problems.slice().reverse()" :key="r.seq" :class="`level-${r.level}`">
            <time :datetime="new Date(r.at).toISOString()">{{ relativeTime(new Date(r.at).toISOString()) }}</time>
            <span class="msg">{{ r.message }}</span>
          </li>
        </ol>
        <RouterLink to="/settings/logs" class="more">{{ t('hl.open_logs') }}</RouterLink>
      </section>
    </template>
  </section>
</template>

<style scoped>
.health { display: grid; gap: 14px; max-width: 1100px; min-width: 0; }
.hint { color: var(--ink-muted); font-size: var(--t-s); }
.bar { display: flex; flex-wrap: wrap; gap: 8px; }
.notice { padding: 10px 14px; border-radius: var(--radius-s); background: var(--surface); border: 1px solid var(--line); }
.notice.warn, .error, .bad { color: var(--danger); }
.summary { display: flex; gap: 12px; align-items: flex-start; padding: 14px 16px; border-radius: var(--radius-l); border: 1px solid var(--warn); background: var(--warn-soft); }
.summary.ok { border-color: var(--line); background: var(--surface); }
.summary ul { margin: 6px 0 0; padding-left: 18px; font-size: var(--t-s); }
.cards { display: grid; gap: 14px; grid-template-columns: repeat(auto-fill, minmax(min(100%, 320px), 1fr)); }
.card { padding: 16px 18px; border: 1px solid var(--line); border-radius: var(--radius-l); background: var(--surface); min-width: 0; display: grid; gap: 10px; align-content: start; }
.card h2 { font-size: var(--t-m, 1rem); margin: 0; }
dl { display: grid; grid-template-columns: minmax(0, max-content) minmax(0, 1fr); gap: 6px 14px; margin: 0; font-size: var(--t-s); }
dt { color: var(--ink-muted); }
dd { margin: 0; overflow-wrap: anywhere; }
.mono, .recent { font-family: ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }
.more { font-size: var(--t-s); margin-left: 6px; }
.problems { list-style: none; margin: 0; padding: 0; display: grid; gap: 10px; font-size: var(--t-s); }
.problems li { display: flex; flex-wrap: wrap; gap: 4px 10px; }
.why { flex-basis: 100%; color: var(--ink-muted); overflow-wrap: anywhere; }
.links { display: flex; gap: 12px; }
.recent { list-style: none; margin: 0; padding: 0; font-size: 13px; }
.recent li { display: grid; grid-template-columns: 12ch minmax(0, 1fr); gap: 10px; padding: 6px 8px; border-left: 3px solid transparent; border-bottom: 1px solid var(--line); }
.recent .msg { white-space: pre-wrap; overflow-wrap: anywhere; }
.recent time { color: var(--ink-muted); }
.level-warning { border-left-color: var(--warn); }
.level-error { border-left-color: var(--danger); }
@media (max-width: 640px) {
  dl { grid-template-columns: minmax(0, 1fr); gap: 2px; }
  dd { margin-bottom: 6px; }
  .recent li { grid-template-columns: minmax(0, 1fr); gap: 2px; }
}
</style>
