<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { t, type Key } from '@/i18n'
import type { InstalledPlugin, SetupStatus } from '@/plugins/types'
import ConfigForm from './ConfigForm.vue'

const props = defineProps<{ plugin: InstalledPlugin; found?: string[] }>()
const hass = useHass()
const plugins = usePlugins()
const status = ref<SetupStatus | null>(null)
const error = ref('')
const readError = ref('')
const busy = ref(false)
let reading = false
let epoch = 0
const labels: Record<SetupStatus['state'], Key> = {
  installed: 'setup.installed', needs_setup: 'setup.needs_setup', needs_pairing: 'setup.needs_pairing',
  connected: 'setup.connected', unavailable: 'setup.unavailable',
}
const label = computed(() => t(labels[status.value?.state ?? 'installed']))
const canAct = computed(() => status.value?.runtime === 'running' && !busy.value)
const authorization = computed(() => {
  const text = status.value?.authorization_url
  if (status.value?.state !== 'needs_pairing' || !canAct.value || !text || text.length > 4096 || /[\u0000-\u001f\u007f]/.test(text)) return null
  try {
    const url = new URL(text)
    if (url.protocol !== 'https:' || !url.hostname || url.username || url.password || url.hash) return null
    if ([...url.searchParams.keys()].some(key => ['access_token', 'refresh_token', 'id_token', 'client_secret', 'password', 'code', 'token'].includes(key.toLowerCase()))) return null
    return { href: url.href, host: url.hostname }
  } catch { return null }
})

async function refresh() {
  if (reading || busy.value || !hass.conn) return
  const current = epoch
  reading = true
  try {
    const next = await hass.conn.sendMessagePromise<SetupStatus>({ type: 'runewatt/plugins/setup_status', plugin_id: props.plugin.plugin_id })
    if (current === epoch) { status.value = next; readError.value = '' }
  } catch (e) {
    if (current === epoch) { status.value = null; readError.value = e instanceof Error ? e.message : String(e) }
  } finally { reading = false }
}

async function action(service: string) {
  if (!canAct.value || !hass.conn) return
  const current = ++epoch
  busy.value = true
  error.value = ''
  readError.value = ''
  status.value = null // Do not leave an old connected result visible while testing.
  try {
    const next = await hass.conn.sendMessagePromise<SetupStatus>({ type: 'runewatt/plugins/setup_action', plugin_id: props.plugin.plugin_id, service })
    if (current === epoch) { status.value = next; error.value = next.action_error ?? '' }
  } catch (e) {
    if (current === epoch) error.value = e instanceof Error ? e.message : String(e)
  } finally { if (current === epoch) busy.value = false }
}

async function save(config: Record<string, unknown>) {
  if (busy.value) return
  const current = ++epoch
  busy.value = true
  status.value = null
  error.value = ''
  try {
    await plugins.setConfig(props.plugin, config)
  } finally {
    if (current === epoch) { busy.value = false; await refresh() }
  }
}

async function start() {
  if (busy.value) return
  const current = ++epoch
  busy.value = true
  error.value = ''; readError.value = ''; status.value = null
  try { await plugins.setEnabled(props.plugin, true) }
  finally { if (current === epoch) { busy.value = false; await refresh() } }
}

watch(() => props.plugin.plugin_id, () => { epoch++; status.value = null; error.value = ''; readError.value = ''; busy.value = false; void refresh() }, { immediate: true })
const timer = setInterval(() => { void refresh() }, 5000)
onBeforeUnmount(() => { epoch++; clearInterval(timer) })
</script>

<template>
  <section v-if="plugin.setup" class="setup-panel" aria-labelledby="setup-title" data-testid="plugin-setup">
    <header><h3 id="setup-title">{{ t('setup.title') }}</h3><span class="setup-state" :class="{ connected: status?.state === 'connected' }" role="status">{{ busy ? t('setup.working') : label }}</span></header>
    <p>{{ plugin.setup.instructions }}</p>
    <p v-if="status?.state === 'installed'" class="hint">{{ t('setup.unverified') }}</p>
    <p v-if="status?.detail" class="detail">{{ status.detail }}</p>
    <a v-if="authorization" :href="authorization.href" target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer" data-testid="setup-authorization">{{ t('setup.sign_in', { host: authorization.host }) }}</a>
    <p v-if="error || readError" class="error" role="alert">{{ error || readError }}</p>
    <button v-if="status && ['disabled', 'stopped'].includes(status.runtime) && !plugin.revoked" type="button" class="btn btn-ghost" :disabled="busy" @click="start">{{ t('setup.start') }}</button>
    <ConfigForm v-if="plugin.config_schema?.properties && !plugin.config_hidden" :schema="plugin.config_schema" :value="plugin.config ?? {}"
      :secrets="plugin.config_secrets" :found="found" :choices="status?.runtime === 'running' ? status.config_choices : undefined" :busy="busy" @save="save" />
    <div v-for="a in plugin.setup.actions ?? []" :key="a.service" class="setup-action">
      <p>{{ a.description }}</p><button type="button" class="btn btn-ghost" :disabled="!canAct" @click="action(a.service)">{{ a.title }}</button>
    </div>
    <button type="button" class="btn btn-primary" :disabled="!canAct" @click="action(plugin.setup.test_service)">{{ t('setup.test') }}</button>
  </section>
</template>

<style scoped>
.setup-panel { display: grid; gap: 12px; min-width: 0; overflow-wrap: anywhere; }
header { display: flex; gap: 10px; align-items: center; flex-wrap: wrap; }
.setup-state { border-radius: var(--radius-pill); padding: 4px 10px; background: var(--surface-2); font-size: var(--t-xs); }
.connected { color: var(--on); }
p { margin: 0; font-size: var(--t-s); line-height: 1.5; }
.hint { color: var(--ink-muted); }
.error { color: var(--danger); }
.detail, .error { white-space: pre-wrap; }
.setup-action { display: grid; gap: 8px; }
button { justify-self: start; }
</style>
