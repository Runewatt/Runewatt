<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass(), busy = ref(false), code = ref(''), repeats = ref(0), captured = ref(''), failed = ref(false)
const receiver = computed(() => props.entity.attributes.device_class === 'receiver')
const disabled = computed(() => !!hass.stale || hass.mode === 'share' || props.entity.state === 'unavailable')
const valid = computed(() => !!code.value.trim() && new TextEncoder().encode(code.value).length <= 56 * 1024 && Number.isInteger(repeats.value) && repeats.value >= 0 && repeats.value <= 32)
let generation = 0
watch([() => props.entity.entity_id, () => props.entity.attributes.device_class], () => { generation++; code.value = ''; captured.value = ''; failed.value = false; busy.value = false; repeats.value = 0 })
watch([() => props.entity.state, () => props.entity.attributes.has_signal], () => { captured.value = '' })
async function send() {
  if (disabled.value || busy.value || receiver.value || !valid.value) return
  const current = generation; busy.value = true
  try { await hass.callService('infrared', 'send_command', { code: code.value, repeat_count: repeats.value }, { entity_id: props.entity.entity_id }) }
  catch { /* Preserve the code; the store displays delivery failures without retrying. */ }
  finally { if (generation === current) busy.value = false }
}
async function read() {
  if (disabled.value || busy.value || !receiver.value || !hass.conn || !props.entity.attributes.has_signal) return
  const current = generation, state = props.entity.state; busy.value = true; failed.value = false
  try {
    const result = await hass.conn.sendMessagePromise<{ response: { timings: number[]; modulation: number | null; received_at: string } }>({ type: 'call_service', domain: 'infrared', service: 'get_signal', service_data: { received_at: state }, target: { entity_id: props.entity.entity_id }, return_response: true })
    if (current === generation && state === props.entity.state && props.entity.attributes.has_signal) captured.value = JSON.stringify(result.response, null, 2)
  } catch { if (current === generation) failed.value = true }
  finally { if (current === generation) busy.value = false }
}
</script>
<template>
  <section class="infrared-controls" :aria-label="t('infrared.controls')">
    <template v-if="receiver">
      <p>{{ t('infrared.receive_hint') }}</p>
      <p v-if="entity.attributes.has_signal">{{ t('infrared.received', { count: Number(entity.attributes.timing_count) }) }}</p>
      <button v-busy="busy" class="btn" type="button" data-action="read" :disabled="disabled || !entity.attributes.has_signal" @click="read">{{ t('infrared.read') }}</button>
      <p v-if="failed" role="alert">{{ t('infrared.read_failed') }}</p>
      <label v-if="captured">{{ t('infrared.signal') }}<textarea :value="captured" readonly rows="7" /></label>
    </template>
    <form v-else @submit.prevent="send">
      <label>{{ t('infrared.code') }}<textarea v-model="code" rows="4" :disabled="disabled || busy" maxlength="57344" /></label>
      <p class="muted">{{ t('infrared.formats') }}</p>
      <label>{{ t('infrared.repeats') }}<input v-model.number="repeats" type="number" min="0" max="32" step="1" :disabled="disabled || busy" /></label>
      <button v-busy="busy" class="btn" type="submit" data-action="send" :disabled="disabled || !valid">{{ t('infrared.send') }}</button>
    </form>
  </section>
</template>
<style scoped>
.infrared-controls, form, label { display: grid; min-width: 0; gap: 8px; }
.infrared-controls { margin-top: 12px; overflow-wrap: anywhere; }
textarea { box-sizing: border-box; width: 100%; min-width: 0; max-width: 100%; resize: vertical; }
p { margin: 0; } .muted { color: var(--ink-muted); } button { justify-self: start; }
input { width: 6em; }
</style>
