<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
// One request at a time: the pressed button shows it's working; the others wait.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const attrs = computed(() => props.entity.attributes)
const disabled = computed(() => !!hass.stale || ['unknown', 'unavailable'].includes(props.entity.state) || attrs.value.in_progress === true)
const installable = computed(() => !!(Number(attrs.value.supported_features) & 1))
const available = computed(() => props.entity.state === 'on' || typeof attrs.value.skipped_version === 'string')
const progress = computed(() => typeof attrs.value.update_percentage === 'number' && Number.isFinite(attrs.value.update_percentage) && attrs.value.update_percentage >= 0 && attrs.value.update_percentage <= 100 ? attrs.value.update_percentage : undefined)
const percent = computed(() => progress.value?.toFixed(Math.min(10, Math.max(0, Number(attrs.value.display_precision) || 0))))
const releaseUrl = computed(() => {
  try { const u = new URL(String(attrs.value.release_url || '')); return ['http:', 'https:'].includes(u.protocol) && !u.username && !u.password ? u.href : undefined } catch { return undefined }
})
// A successful request is not an installation report. Avoid duplicate clicks while waiting.
const sent = ref(false)
watch([() => props.entity.entity_id, () => attrs.value.installed_version, () => attrs.value.latest_version, () => attrs.value.in_progress, () => attrs.value.update_percentage], () => { sent.value = false })
function send(service: 'install' | 'skip' | 'clear_skipped') {
  if (disabled.value || busy.any.value || (service === 'install' && (!installable.value || !available.value || sent.value))) return
  const id = props.entity.entity_id, installed = attrs.value.installed_version, latest = attrs.value.latest_version
  void busy.run(service, async () => {
    try { await hass.callService('update', service, {}, { entity_id: id }); if (service === 'install' && props.entity.entity_id === id && attrs.value.in_progress !== true && attrs.value.installed_version === installed && attrs.value.latest_version === latest) sent.value = true }
    catch { /* Failures stay in the store; never retry an installation automatically. */ }
  })
}
</script>
<template>
  <section class="update-controls" :aria-label="t('device_update.controls')">
    <strong v-if="attrs.title">{{ attrs.title }}</strong>
    <dl>
      <dt>{{ t('device_update.installed') }}</dt><dd>{{ attrs.installed_version ?? t('device_update.unknown') }}</dd>
      <dt>{{ t('device_update.latest') }}</dt><dd>{{ attrs.latest_version ?? t('device_update.unknown') }}</dd>
    </dl>
    <p v-if="attrs.in_progress === true" role="status">{{ t('device_update.installing') }}<span v-if="percent !== undefined"> {{ percent }}%</span></p>
    <progress v-if="attrs.in_progress === true" :value="progress" max="100" :aria-label="t('device_update.progress')" />
    <p v-else-if="sent" role="status">{{ t('device_update.requested') }}</p>
    <p v-if="attrs.skipped_version">{{ t('device_update.skipped', { version: String(attrs.skipped_version) }) }}</p>
    <p v-if="attrs.release_summary" class="summary">{{ attrs.release_summary }}</p>
    <a v-if="releaseUrl" :href="releaseUrl" target="_blank" rel="noopener noreferrer">{{ t('device_update.release_notes') }}</a>
    <p v-if="attrs.mqtt_update_error" class="muted">{{ attrs.mqtt_update_error }}</p>
    <div class="actions">
      <button v-if="installable && available" class="btn" type="button" data-action="install"  v-busy="busy.is('install')" :disabled="disabled || sent || other('install')" @click="send('install')">{{ t('device_update.install') }}</button>
      <button v-if="available && !attrs.skipped_version" class="btn" type="button" data-action="skip"  v-busy="busy.is('skip')" :disabled="disabled || other('skip')" @click="send('skip')">{{ t('device_update.skip') }}</button>
      <button v-if="attrs.skipped_version" class="btn" type="button" data-action="clear_skipped"  v-busy="busy.is('clear_skipped')" :disabled="disabled || other('clear_skipped')" @click="send('clear_skipped')">{{ t('device_update.show') }}</button>
    </div>
  </section>
</template>
<style scoped>
.update-controls { display: grid; min-width: 0; gap: 10px; margin-top: 12px; overflow-wrap: anywhere; }
dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 6px 12px; margin: 0; }
dd, p { margin: 0; } dt, .muted { color: var(--ink-muted); }
.summary { white-space: pre-wrap; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
progress { width: 100%; }
</style>
