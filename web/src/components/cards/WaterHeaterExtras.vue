<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { stateWord } from '@/utils/entity'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
const busy = ref(false)
const a = computed(() => props.entity.attributes)
const disabled = computed(() => busy.value || props.entity.state === 'unavailable' || !!hass.stale)
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
const features = computed(() => Number(a.value.supported_features) || 0)
const unit = computed(() => typeof a.value.temperature_unit === 'string' ? a.value.temperature_unit : '')
const min = computed(() => finite(a.value.min_temp) ? a.value.min_temp : undefined)
const max = computed(() => finite(a.value.max_temp) ? a.value.max_temp : undefined)
const temperature = ref<number | string>('')
const valid = computed(() => !!(features.value & 1) && finite(temperature.value)
  && (min.value === undefined || temperature.value >= min.value)
  && (max.value === undefined || temperature.value <= max.value))
const modes = computed(() => (features.value & 2) && Array.isArray(a.value.operation_list)
  ? a.value.operation_list.filter((v): v is string => typeof v === 'string') : [])
const mode = computed(() => typeof a.value.operation_mode === 'string' ? a.value.operation_mode
  : modes.value.includes(props.entity.state) ? props.entity.state : '')
function reset() { temperature.value = finite(a.value.temperature) ? a.value.temperature : '' }
watch([() => props.entity.entity_id, () => props.entity.state, () => a.value.temperature, min, max, unit, features], reset, { immediate: true })
async function send(service: string, data?: Record<string, unknown>) {
  if (disabled.value) return
  const id = props.entity.entity_id
  busy.value = true
  try { await hass.callService('water_heater', service, data, { entity_id: id }) }
  catch { /* The store presents the error; device commands are not retried automatically. */ }
  finally { busy.value = false; if (props.entity.entity_id === id) reset() }
}
function setTemperature() { if (valid.value) void send('set_temperature', { temperature: temperature.value }) }
function setMode(event: Event) {
  const el = event.target as HTMLSelectElement, selected = el.value
  el.value = mode.value
  if (modes.value.includes(selected)) void send('set_operation_mode', { operation_mode: selected })
}
</script>

<template>
  <fieldset class="water-heater-controls xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('water_heater.controls') }}</legend>
    <div class="readings">
      <span>{{ t('water_heater.current') }}: {{ finite(a.current_temperature) ? `${a.current_temperature}${unit}` : t('bc.unknown') }}</span>
      <span v-if="!(features & 1)">{{ t('water_heater.target') }}: {{ finite(a.temperature) ? `${a.temperature}${unit}` : t('bc.unknown') }}</span>
    </div>
    <form v-if="features & 1" class="row" @submit.prevent="setTemperature">
      <label>{{ t('water_heater.target') }} {{ unit }}<input v-model.number="temperature" type="number" :min="min" :max="max" step="any" :placeholder="t('bc.unknown')" /></label>
      <button class="btn" type="submit" :disabled="!valid">{{ t('water_heater.set_temperature') }}</button>
    </form>
    <label v-if="modes.length" class="row">
      <span>{{ t('humidifier.mode') }}</span>
      <select :value="mode" @change="setMode">
        <option value="" disabled>{{ t('bc.unknown') }}</option>
        <option v-for="option in modes" :key="option" :value="option">{{ stateWord(option) }}</option>
      </select>
    </label>
    <div v-if="features & 8" class="row power">
      <button class="btn" type="button" @click="send('turn_on')">{{ stateWord('on') }}</button>
      <button class="btn" type="button" @click="send('turn_off')">{{ stateWord('off') }}</button>
    </div>
  </fieldset>
</template>

<style scoped>
.water-heater-controls { border: 0; padding: 0; margin: 12px 0 0; min-width: 0; display: grid; gap: 12px; }
.readings, .row { display: flex; flex-wrap: wrap; align-items: end; gap: 10px; justify-content: space-between; }
.row label { display: grid; gap: 5px; min-width: 0; }
input { width: 8em; min-width: 0; max-width: 100%; }
select { flex: 1; min-width: 0; max-width: 100%; }
.power { justify-content: start; }
</style>
