<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
const code = ref('')
// One command at a time: the pressed button shows it's working; the others wait.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const hasCode = computed(() => typeof props.entity.attributes.code_format === 'string')
const canOpen = computed(() => (Number(props.entity.attributes.supported_features) & 1) !== 0)
const disabled = computed(() => !!hass.stale || ['unavailable', 'locking', 'unlocking', 'opening'].includes(props.entity.state))
watch([() => props.entity.entity_id, () => props.entity.attributes.code_format], () => { code.value = '' })
function send(service: 'lock' | 'unlock' | 'open') {
  if (disabled.value || busy.any.value || (service === 'open' && !canOpen.value)) return
  const id = props.entity.entity_id
  const data = code.value ? { code: code.value } : undefined
  code.value = ''
  void busy.run(service, async () => {
    try { await hass.callService('lock', service, data, { entity_id: id }) }
    catch { /* The store shows the error. Never repeat a lock command automatically. */ }
  })
}
</script>

<template>
  <fieldset class="lock-controls" :disabled="disabled">
    <legend class="sr-only">{{ t('lock.controls') }}</legend>
    <label v-if="hasCode" class="code">{{ t('lock.code') }}<input v-model="code" type="password" autocomplete="off" maxlength="1024" /></label>
    <details v-else>
      <summary>{{ t('lock.optional_code') }}</summary>
      <label class="code">{{ t('lock.code') }}<input v-model="code" type="password" autocomplete="off" maxlength="1024" /></label>
    </details>
    <div class="actions">
      <button v-busy="busy.is('lock')" class="btn" type="button" :disabled="other('lock')" @click="send('lock')">{{ t('lock.lock') }}</button>
      <button v-busy="busy.is('unlock')" class="btn" type="button" :disabled="other('unlock')" @click="send('unlock')">{{ t('lock.unlock') }}</button>
      <button v-if="canOpen" v-busy="busy.is('open')" class="btn" type="button" :disabled="other('open')" @click="send('open')">{{ t('lock.open') }}</button>
    </div>
  </fieldset>
</template>

<style scoped>
.lock-controls { border: 0; padding: 0; margin: 0; min-width: 0; display: grid; gap: 12px; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
.code { display: grid; gap: 6px; }
.code input { min-width: 0; width: 100%; box-sizing: border-box; }
details .code { margin-top: 8px; }
summary { cursor: pointer; }
</style>
