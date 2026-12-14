<script setup lang="ts">
import { computed, ref, watch, useId } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
import VacuumRooms from './VacuumRooms.vue'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
// One command at a time: the pressed control shows it's working; the others wait.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const paramsErrorId = useId()
const a = computed(() => props.entity.attributes)
const features = computed(() => Number(a.value.supported_features) || 0)
const disabled = computed(() => props.entity.state === 'unavailable' || !!hass.stale)
const speeds = computed(() => (features.value & 32) && Array.isArray(a.value.fan_speed_list)
  ? a.value.fan_speed_list.filter((v): v is string => typeof v === 'string') : [])
const actions = [
  { service: 'start', bit: 8192, label: 'vacuum.start' },
  { service: 'pause', bit: 4, label: 'dt.pause' },
  { service: 'stop', bit: 8, label: 'dt.stop' },
  { service: 'return_to_base', bit: 16, label: 'vacuum.dock' },
  { service: 'clean_spot', bit: 1024, label: 'vacuum.spot' },
  { service: 'locate', bit: 512, label: 'vacuum.locate' },
] as const
const command = ref(''), params = ref('')
const parsed = computed(() => {
  if (!params.value.trim()) return {}
  try {
    const value: unknown = JSON.parse(params.value)
    return value && typeof value === 'object' && !Array.isArray(value) && !Object.hasOwn(value, 'command')
      ? { params: value } : null
  } catch { return null }
})
function reset() { command.value = ''; params.value = '' }
watch([() => props.entity.entity_id, features], reset)
function send(service: string, bit: number, data: Record<string, unknown> = {}) {
  if (disabled.value || busy.any.value || !(features.value & bit)) return
  const id = props.entity.entity_id
  void busy.run(service, async () => {
    try { await hass.callService('vacuum', service, data, { entity_id: id }) }
    catch { /* The store presents errors; movement commands are not retried automatically. */ }
    finally { if (props.entity.entity_id === id) reset() }
  })
}
function speed(event: Event) {
  const el = event.target as HTMLSelectElement, fan_speed = el.value
  el.value = typeof a.value.fan_speed === 'string' ? a.value.fan_speed : ''
  if (speeds.value.includes(fan_speed)) send('set_fan_speed', 32, { fan_speed })
}
function custom() {
  if (command.value.trim() && parsed.value) send('send_command', 256, { command: command.value, ...parsed.value })
}
</script>

<template>
  <fieldset class="vacuum-controls xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('vacuum.controls') }}</legend>
    <div class="actions">
      <template v-for="action in actions" :key="action.service">
        <button v-if="features & action.bit" v-busy="busy.is(action.service)" class="btn" type="button" :data-service="action.service" :disabled="other(action.service)" @click="send(action.service, action.bit)">{{ t(action.label) }}</button>
      </template>
    </div>
    <label v-if="speeds.length">{{ t('vacuum.fan_speed') }}
      <span class="pick">
        <select :value="typeof a.fan_speed === 'string' ? a.fan_speed : ''" :disabled="other('set_fan_speed')" :aria-busy="busy.is('set_fan_speed') || undefined" @change="speed">
          <option value="" disabled>{{ t('bc.unknown') }}</option>
          <option v-for="option in speeds" :key="option" :value="option">{{ option }}</option>
        </select>
        <span class="busy-spinner" :class="{ on: busy.is('set_fan_speed') }" aria-hidden="true" />
      </span>
    </label>
    <VacuumRooms v-if="features & 16384" :key="entity.entity_id" :entity="entity" />
    <details v-if="features & 256">
      <summary>{{ t('vacuum.custom_command') }}</summary>
      <form @submit.prevent="custom">
        <label>{{ t('vacuum.command') }}<input v-model="command" type="text" maxlength="1024" /></label>
        <label>{{ t('vacuum.params') }}<textarea v-model="params" rows="3" spellcheck="false" :aria-invalid="parsed === null" :aria-describedby="parsed === null ? paramsErrorId : undefined" /></label>
        <p v-if="parsed === null" :id="paramsErrorId" role="alert">{{ t('vacuum.invalid_params') }}</p>
        <button v-busy="busy.is('send_command')" class="btn" type="submit" :disabled="!command.trim() || parsed === null || other('send_command')">{{ t('vacuum.send') }}</button>
      </form>
    </details>
  </fieldset>
</template>

<style scoped>
.vacuum-controls { border: 0; padding: 0; margin: 12px 0 0; min-width: 0; display: grid; gap: 12px; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
form, label { display: grid; gap: 6px; min-width: 0; }
form { margin-top: 12px; gap: 12px; }
select, input, textarea { min-width: 0; max-width: 100%; width: 100%; box-sizing: border-box; }
textarea { resize: vertical; }
.pick { display: flex; align-items: center; gap: 6px; min-width: 0; }
form button { justify-self: start; }
p { margin: 0; }
</style>
