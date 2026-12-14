<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { stateWord } from '@/utils/entity'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
// One command at a time: the pressed control shows it's working; the others wait.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const a = computed(() => props.entity.attributes)
const disabled = computed(() => props.entity.state === 'unavailable' || !!hass.stale)
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
const min = computed(() => finite(a.value.min_humidity) ? a.value.min_humidity : 0)
const max = computed(() => finite(a.value.max_humidity) ? a.value.max_humidity : 100)
const humidity = ref<number | string>('')
const valid = computed(() => finite(humidity.value) && humidity.value >= min.value && humidity.value <= max.value)
const modes = computed(() => (Number(a.value.supported_features) & 1) && Array.isArray(a.value.available_modes)
  ? a.value.available_modes.filter((v): v is string => typeof v === 'string') : [])
function reset() { humidity.value = finite(a.value.humidity) ? a.value.humidity : '' }
watch([() => props.entity.entity_id, () => props.entity.state, () => a.value.humidity, min, max], reset, { immediate: true })
function send(service: string, data?: Record<string, unknown>) {
  if (disabled.value || busy.any.value) return
  const id = props.entity.entity_id
  void busy.run(service, async () => {
    try { await hass.callService('humidifier', service, data, { entity_id: id }) }
    catch { /* The store presents the error; do not retry a device command automatically. */ }
    finally { if (props.entity.entity_id === id) reset() }
  })
}
function setHumidity() { if (valid.value) send('set_humidity', { humidity: humidity.value }) }
function setMode(event: Event) {
  const el = event.target as HTMLSelectElement, mode = el.value
  el.value = String(a.value.mode ?? '')
  if (modes.value.includes(mode)) send('set_mode', { mode })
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
      <button v-busy="busy.is('set_humidity')" class="btn" type="submit" :disabled="!valid || other('set_humidity')">{{ t('climate.set_humidity') }}</button>
    </form>
    <label v-if="modes.length" class="row">
      <span>{{ t('humidifier.mode') }}</span>
      <span class="pick">
        <select :value="String(a.mode ?? '')" :disabled="other('set_mode')" :aria-busy="busy.is('set_mode') || undefined" @change="setMode">
          <option value="" disabled>{{ t('bc.unknown') }}</option>
          <option v-for="mode in modes" :key="mode" :value="mode">{{ stateWord(mode) }}</option>
        </select>
        <span class="busy-spinner" :class="{ on: busy.is('set_mode') }" aria-hidden="true" />
      </span>
    </label>
    <div class="row power">
      <button v-busy="busy.is('turn_on')" class="btn" type="button" :disabled="entity.state === 'on' || other('turn_on')" @click="send('turn_on')">{{ stateWord('on') }}</button>
      <button v-busy="busy.is('turn_off')" class="btn" type="button" :disabled="entity.state === 'off' || other('turn_off')" @click="send('turn_off')">{{ stateWord('off') }}</button>
    </div>
  </fieldset>
</template>

<style scoped>
.humidity-controls { border: 0; padding: 0; margin: 12px 0 0; min-width: 0; display: grid; gap: 12px; }
.readings, .row { display: flex; flex-wrap: wrap; align-items: end; gap: 10px; justify-content: space-between; }
.row label { display: grid; gap: 5px; min-width: 0; }
input { width: 8em; min-width: 0; max-width: 100%; }
select { flex: 1; min-width: 0; max-width: 100%; }
.pick { display: flex; align-items: center; gap: 6px; flex: 1; min-width: 0; }
.power { justify-content: start; }
</style>
