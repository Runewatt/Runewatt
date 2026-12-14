<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass(), busy = ref(false), message = ref('')
const disabled = computed(() => !!hass.stale || props.entity.state === 'unavailable')
const valid = computed(() => !!message.value.trim() && new TextEncoder().encode(message.value).length <= 16384)
watch(() => props.entity.entity_id, () => { message.value = '' })
async function send() {
  if (disabled.value || busy.value || !valid.value) return
  const id = props.entity.entity_id
  busy.value = true
  try { await hass.callService('notify', 'send_message', { message: message.value }, { entity_id: id }); if (props.entity.entity_id === id) message.value = '' }
  catch { /* Preserve the draft; uncertain delivery must not trigger a retry. */ }
  finally { busy.value = false }
}
</script>
<template>
  <form class="notify-controls" @submit.prevent="send">
    <label>{{ t('mqtt_actions.message') }}<textarea v-model="message" rows="4" maxlength="16384" :disabled="disabled || busy" /></label>
    <button v-busy="busy" class="btn" type="submit" :disabled="disabled || !valid">{{ t('mqtt_actions.send') }}</button>
  </form>
</template>
<style scoped>
.notify-controls, label { display: grid; min-width: 0; gap: 8px; }
.notify-controls { margin-top: 12px; }
textarea { box-sizing: border-box; width: 100%; min-width: 0; max-width: 100%; resize: vertical; }
button { justify-self: start; }
</style>
