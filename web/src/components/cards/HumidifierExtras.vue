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
const min = computed(() => finite(a.value.min_humidity) ? a.value.min_humidity : 0)
const max = computed(() => finite(a.value.max_humidity) ? a.value.max_humidity : 100)
const humidity = ref<number | string>('')
const valid = computed(() => finite(humidity.value) && humidity.value >= min.value && humidity.value <= max.value)
const modes = computed(() => (Number(a.value.supported_features) & 1) && Array.isArray(a.value.available_modes)
  ? a.value.available_modes.filter((v): v is string => typeof v === 'string') : [])
function reset() { humidity.value = finite(a.value.humidity) ? a.value.humidity : '' }
watch([() => props.entity.entity_id, () => props.entity.state, () => a.value.humidity, min, max], reset, { immediate: true })
async function send(service: string, data?: Record<string, unknown>) {
  if (disabled.value) return
  const id = props.entity.entity_id
  busy.value = true
  try { await hass.callService('humidifier', service, data, { entity_id: id }) }
  catch { /* The store presents the error; do not retry a device command automatically. */ }
  finally { busy.value = false; if (props.entity.entity_id === id) reset() }
}
function setHumidity() { if (valid.value) void send('set_humidity', { humidity: humidity.value }) }
function setMode(event: Event) {
  const el = event.target as HTMLSelectElement, mode = el.value
  el.value = String(a.value.mode ?? '')
  if (modes.value.includes(mode)) void send('set_mode', { mode })
}
</script>

<template>
  <fieldset class="humidity-controls xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('humidifier.controls') }}</legend>
    <div class="readings">
      <span>{{ t('humidifier.current') }}: {{ finite(a.current_humidity) ? `${a.current_humidity}%` : t('bc.unknown') }}</span>
      <span v-if="typeof a.action === 'string'">{{ stateWord(a.action) }}</span>
    </div>
    <form class="row" @submit.prevent="setHumidity">
      <label>{{ t('climate.humidity') }} (%)<input v-model.number="humidity" type="number" :min="min" :max="max" step="any" :placeholder="t('bc.unknown')" /></label>
      <button class="btn" type="submit" :disabled="!valid">{{ t('climate.set_humidity') }}</button>
    </form>
    <label v-if="modes.length" class="row">
      <span>{{ t('humidifier.mode') }}</span>
      <select :value="String(a.mode ?? '')" @change="setMode">
        <option value="" disabled>{{ t('bc.unknown') }}</option>
        <option v-for="mode in modes" :key="mode" :value="mode">{{ stateWord(mode) }}</option>
      </select>
    </label>
    <div class="row power">
      <button class="btn" type="button" :disabled="entity.state === 'on'" @click="send('turn_on')">{{ stateWord('on') }}</button>
      <button class="btn" type="button" :disabled="entity.state === 'off'" @click="send('turn_off')">{{ stateWord('off') }}</button>
    </div>
  </fieldset>
</template>

<style scoped>
.humidity-controls { border: 0; padding: 0; margin: 12px 0 0; min-width: 0; display: grid; gap: 12px; }
.readings, .row { display: flex; flex-wrap: wrap; align-items: end; gap: 10px; justify-content: space-between; }
.row label { display: grid; gap: 5px; min-width: 0; }
input { width: 8em; min-width: 0; max-width: 100%; }
select { flex: 1; min-width: 0; max-width: 100%; }
.power { justify-content: start; }
</style>
