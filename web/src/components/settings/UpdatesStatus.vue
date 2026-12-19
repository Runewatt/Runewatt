<script setup lang="ts">
// Settings › Server › Updates in one compact panel: what's running and what's out, Check now, Update now when a newer
// release is out, whether and when Runewatt updates itself, whether official plugins do, and what the last check did
// with each plugin. It stands in for the
// server_updates and server_update_hour fields, and also sets plugin_auto_update (kept on Plugins › Catalog too).
import { computed, onMounted, ref } from 'vue'
import { RouterLink } from 'vue-router'
import NewPip from '@/components/NewPip.vue'
import { t } from '@/i18n'
import { markSeen, NEW_SETTINGS } from '@/news'
import type { SettingValue } from '@/settings/model'
import { hourText, useUpdates, type PluginOutcome } from '@/settings/updates'
import { usePlugins } from '@/stores/plugins'
import { useServerSettings } from '@/stores/settings'
import { useToasts } from '@/stores/toasts'
import { vBusy } from '@/composables/busy'

const store = useServerSettings()
const plugins = usePlugins()
const toasts = useToasts()
const { view, busy, load, check, install, installBusy, installing, canInstall, state, checked } = useUpdates()

onMounted(async () => {
  await load()
  if (view.value?.plugins?.plugins.length && !plugins.installed.length) void plugins.refresh()
})

const setting = (key: string) => store.view?.settings.find((s) => s.key === key)
const mode = computed(() => String(setting('server_updates')?.value ?? view.value?.mode ?? 'off'))
const hour = computed(() => Number(setting('server_update_hour')?.value ?? view.value?.hour ?? 4))
const autoPlugins = computed(() => setting('plugin_auto_update'))
const saving = computed(() => ['server_updates', 'server_update_hour', 'plugin_auto_update'].some((k) => store.saving.has(k)))

// No "right away": a release that's out has Update now beside it.
const MODES = [
  { v: 'off', label: 'upd.off' },
  { v: 'nightly', label: 'upd.nightly' },
] as const

/** The mode button last pressed, until the server has answered. */
const pressed = ref<string | null>(null)

async function set(key: string, value: SettingValue) {
  if (saving.value) return
  if (key === 'server_updates') pressed.value = String(value)
  const msg = await store.update({ [key]: value }).finally(() => { pressed.value = null })
  if (msg) {
    toasts.push(msg, 'error')
    return
  }
  const news = NEW_SETTINGS[key]
  if (news) markSeen(news)
  await load()
}

const outcomes = computed(() => view.value?.plugins?.plugins ?? [])
const nameOf = (id: string) => plugins.installed.find((p) => p.id === id)?.name ?? id
function outcomeText(o: PluginOutcome): string {
  const vars = { name: nameOf(o.id), from: o.from, to: o.to, reason: o.reason ?? '' }
  if (o.outcome === 'updated') return t('upd.plugin_updated', vars)
  if (o.outcome === 'available') return t('upd.plugin_available', vars)
  if (o.outcome === 'newer_runewatt') return t('upd.plugin_newer', vars)
  return t(o.outcome === 'review' ? 'upd.plugin_review' : 'upd.plugin_failed', vars)
}
/** The plugin's card on the Plugins page, with its update open for review. */
const reviewLink = (o: PluginOutcome) => ({ path: '/plugins', query: { update: o.id } })
</script>

<template>
  <div class="updates" data-testid="updates-status">
    <div v-if="view" class="status">
      <div class="said">
        <strong data-testid="updates-state">{{ state }}</strong>
        <span class="muted">{{ t('upd.running', { version: view.running }) }} · {{ checked }}</span>
      </div>
      <span class="check">
        <NewPip id="check-updates" />
        <button v-busy="busy" class="btn btn-small" type="button" :disabled="!!installing || installBusy" data-testid="check-updates" @click="check">{{ t('upd.check') }}</button>
        <button v-if="canInstall || installBusy" v-busy="installBusy" class="btn btn-small btn-primary" type="button" data-testid="install-update" @click="install">{{ t('upd.install') }}</button>
      </span>
    </div>
    <p v-if="view?.problem" class="problem" role="alert">{{ t('upd.problem', { problem: view.problem }) }}</p>

    <div class="row">
      <span class="label">{{ t('upd.runewatt') }}<NewPip id="server-updates" /></span>
      <p v-if="view && !view.supported" class="muted">{{ t('upd.unsupported') }}</p>
      <div v-else class="choice">
        <div class="seg" role="radiogroup" v-roving.manual :aria-label="t('upd.runewatt_mode')" data-testid="update-mode">
          <button
            v-for="m in MODES"
            :key="m.v"
            type="button"
            role="radio"
            :aria-checked="mode === m.v"
            v-busy="pressed === m.v"
            @click="mode !== m.v && set('server_updates', m.v)"
          >
            {{ t(m.label) }}
          </button>
        </div>
        <label v-if="mode === 'nightly'" class="hour">
          {{ t('upd.at') }}
          <select :value="hour" :aria-busy="store.saving.has('server_update_hour') || undefined" data-testid="update-hour" @change="set('server_update_hour', Number(($event.target as HTMLSelectElement).value))">
            <option v-for="h in 24" :key="h" :value="h - 1">{{ hourText(h - 1) }}</option>
          </select>
          <span class="busy-spinner" :class="{ on: store.saving.has('server_update_hour') }" aria-hidden="true" />
        </label>
      </div>
    </div>

    <label v-if="autoPlugins" class="row">
      <span class="label">{{ t('upd.plugins') }}</span>
      <span class="switch">
        <input
          type="checkbox"
          role="switch"
          :checked="autoPlugins.value === true"
          :aria-busy="store.saving.has('plugin_auto_update') || undefined"
          data-testid="update-plugins"
          @change="set('plugin_auto_update', ($event.target as HTMLInputElement).checked)"
        />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        {{ t('upd.plugins_auto') }}
        <span class="busy-spinner" :class="{ on: store.saving.has('plugin_auto_update') }" aria-hidden="true" />
      </span>
    </label>

    <ul v-if="outcomes.length" class="outcomes" data-testid="plugin-outcomes">
      <li v-for="o in outcomes" :key="o.id" :class="o.outcome">
        {{ outcomeText(o) }}
        <RouterLink v-if="o.outcome === 'review' || o.outcome === 'available'" :to="reviewLink(o)" data-testid="review-link">{{
          t(o.outcome === 'review' ? 'upd.plugin_review_link' : 'upd.plugin_update_link')
        }}</RouterLink>
      </li>
    </ul>

    <details class="how">
      <summary>{{ t('upd.how') }}</summary>
      <p>{{ t('upd.daily') }}</p>
      <p v-if="setting('server_updates')">{{ setting('server_updates')!.help }}</p>
      <p v-if="autoPlugins">{{ autoPlugins.help }}</p>
    </details>
  </div>
</template>

<style scoped>
.updates {
  display: grid;
  gap: 10px;
  padding: 4px 0 16px;
}
.status {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px 16px;
}
.said {
  display: grid;
  gap: 2px;
  min-width: 0;
}
.muted {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin: 0;
}
.check {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.row {
  display: grid;
  grid-template-columns: minmax(80px, 120px) 1fr;
  align-items: center;
  gap: 8px 16px;
  padding-top: 10px;
  border-top: var(--outline);
}
.label {
  font-weight: var(--weight-strong);
}
.choice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px 12px;
}
.seg {
  display: inline-flex;
  gap: 2px;
  padding: 3px;
  border-radius: var(--radius-pill);
  border: var(--outline);
  background: var(--surface);
}
.seg button {
  min-height: 32px;
  padding: 0 12px;
  border-radius: var(--radius-pill);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.seg button:hover {
  color: var(--ink);
}
.seg button[aria-checked='true'] {
  background: var(--chosen);
  color: var(--chosen-ink);
}
.hour {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--ink-muted);
}
.switch {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  cursor: pointer;
}
.switch input {
  position: absolute;
  opacity: 0;
  width: 1px;
  height: 1px;
}
.track {
  position: relative;
  flex: 0 0 auto;
  width: 40px;
  height: 24px;
  border-radius: var(--radius-pill);
  background: var(--control-off);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--control-edge);
  transition: background-color 160ms, box-shadow 160ms;
}
.thumb {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 18px;
  height: 18px;
  border-radius: var(--radius-dot);
  background: var(--control-knob);
  transition: transform 180ms var(--ease-spring);
}
.switch input:checked + .track {
  background: var(--switch-on-bg);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--switch-on-edge), var(--control-glow, 0 0 transparent);
}
.switch input:checked + .track .thumb {
  transform: translateX(16px);
  background: var(--switch-on-knob);
  box-shadow: var(--knob-glow, none);
}
.switch input:focus-visible + .track {
  outline: var(--focus-w, 2.5px) var(--focus-style, solid) var(--focus);
  outline-offset: 3px;
}
.outcomes {
  margin: 0;
  padding-left: 18px;
  font-size: var(--t-s);
}
.outcomes .failed {
  color: var(--warn);
}
.outcomes a {
  margin-left: 6px;
}
.problem {
  margin: 0;
  color: var(--warn);
  font-size: var(--t-s);
}
.how {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.how summary {
  cursor: pointer;
  width: fit-content;
}
.how p {
  margin: 6px 0 0;
}
@media (max-width: 560px) {
  .row {
    grid-template-columns: 1fr;
  }
}
</style>
