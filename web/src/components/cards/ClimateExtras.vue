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
const features = computed(() => Number(a.value.supported_features) || 0)
const disabled = computed(() => props.entity.state === 'unavailable' || !!hass.stale)
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
const min = computed(() => finite(a.value.min_temp) ? a.value.min_temp : 7)
const max = computed(() => finite(a.value.max_temp) ? a.value.max_temp : 35)
const step = computed(() => finite(a.value.target_temp_step) && a.value.target_temp_step > 0 ? a.value.target_temp_step : 0.5)
const minHumidity = computed(() => finite(a.value.min_humidity) ? a.value.min_humidity : 0)
const maxHumidity = computed(() => finite(a.value.max_humidity) ? a.value.max_humidity : 100)
const unit = computed(() => String(a.value.temperature_unit ?? hass.config?.unit_system.temperature ?? '°'))
const low = ref<number | string>(''), high = ref<number | string>(''), humidity = ref<number | string>('')
const canLow = computed(() => a.value.target_temp_low_supported !== false)
const canHigh = computed(() => a.value.target_temp_high_supported !== false)
const validTemp = (v: unknown) => finite(v) && v >= min.value && v <= max.value
const validRange = computed(() => (!canLow.value || validTemp(low.value)) && (!canHigh.value || validTemp(high.value)) && (!canLow.value || !canHigh.value || Number(low.value) <= Number(high.value)))
const validHumidity = computed(() => finite(humidity.value) && humidity.value >= minHumidity.value && humidity.value <= maxHumidity.value)
const options = computed(() => ([
  { key: 'fan_mode', list: 'fan_modes', bit: 8, label: 'climate.fan_mode' },
  { key: 'preset_mode', list: 'preset_modes', bit: 16, label: 'climate.preset' },
  { key: 'swing_mode', list: 'swing_modes', bit: 32, label: 'climate.swing' },
  { key: 'swing_horizontal_mode', list: 'swing_horizontal_modes', bit: 512, label: 'climate.horizontal_swing' },
] as const).filter(o => features.value & o.bit).map(o => ({ ...o, values: Array.isArray(a.value[o.list]) ? (a.value[o.list] as unknown[]).filter((v): v is string => typeof v === 'string') : [] })).filter(o => o.values.length))
const powerOnly = computed(() => !Array.isArray(a.value.hvac_modes) || !a.value.hvac_modes.length)
function reset() {
  low.value = finite(a.value.target_temp_low) ? a.value.target_temp_low : ''
  high.value = finite(a.value.target_temp_high) ? a.value.target_temp_high : ''
  humidity.value = finite(a.value.humidity) ? a.value.humidity : ''
}
watch([() => props.entity.entity_id, () => a.value.target_temp_low, () => a.value.target_temp_high, () => a.value.humidity], reset, { immediate: true })
function send(key: string, service: string, data?: Record<string, unknown>) {
  if (disabled.value || busy.any.value) return
  void busy.run(key, async () => {
    try { await hass.callService('climate', service, data, { entity_id: props.entity.entity_id }) }
    catch { /* The store displays errors; do not automatically repeat HVAC commands. */ }
    finally { reset() }
  })
}
function select(key: string, event: Event) {
  const el = event.target as HTMLSelectElement, value = el.value
  const option = options.value.find(o => o.key === key)
  if (!option?.values.includes(value)) return
  // The device report remains authoritative while the request is in flight.
  el.value = String(a.value[key] ?? '')
  send(key, `set_${key}`, { [key]: value })
}
function setRange() { if (validRange.value) send('range', 'set_temperature', { ...(canLow.value ? { target_temp_low: low.value } : {}), ...(canHigh.value ? { target_temp_high: high.value } : {}) }) }
function setHumidity() { if (validHumidity.value) send('humidity', 'set_humidity', { humidity: humidity.value }) }
</script>

<template>
  <fieldset v-if="features & 574 || (powerOnly && features & 384)" class="climate-extras xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('climate.controls') }}</legend>
    <label v-for="option in options" :key="option.key" class="option-row">
      <span>{{ t(option.label) }}</span>
      <span class="pick">
        <select :value="String(a[option.key] ?? '')" :disabled="other(option.key)" :aria-busy="busy.is(option.key) || undefined" @change="select(option.key, $event)">
          <option value="" disabled>{{ t('bc.unknown') }}</option>
          <option v-for="value in option.values" :key="value" :value="value">{{ stateWord(value) }}</option>
        </select>
        <span class="busy-spinner" :class="{ on: busy.is(option.key) }" aria-hidden="true" />
      </span>
    </label>
    <form v-if="features & 2" class="range-form" @submit.prevent="setRange">
      <label v-if="canLow">{{ t('climate.low_target') }} ({{ unit }})<input v-model.number="low" type="number" :min="min" :max="max" :step="step" :placeholder="t('bc.unknown')" /></label>
      <label v-if="canHigh">{{ t('climate.high_target') }} ({{ unit }})<input v-model.number="high" type="number" :min="min" :max="max" :step="step" :placeholder="t('bc.unknown')" /></label>
      <button v-busy="busy.is('range')" class="btn" type="submit" :disabled="!validRange || other('range')">{{ t('climate.set_range') }}</button>
    </form>
    <form v-if="features & 4" class="option-row" @submit.prevent="setHumidity">
      <label>{{ t('climate.humidity') }} (%)<input v-model.number="humidity" type="number" :min="minHumidity" :max="maxHumidity" step="any" :placeholder="t('bc.unknown')" /></label>
      <button v-busy="busy.is('humidity')" class="btn" type="submit" :disabled="!validHumidity || other('humidity')">{{ t('climate.set_humidity') }}</button>
    </form>
    <div v-if="powerOnly" class="power-actions">
      <button v-if="features & 256" v-busy="busy.is('turn_on')" class="btn" type="button" :disabled="other('turn_on')" @click="send('turn_on', 'turn_on')">{{ stateWord('on') }}</button>
      <button v-if="features & 128" v-busy="busy.is('turn_off')" class="btn" type="button" :disabled="other('turn_off')" @click="send('turn_off', 'turn_off')">{{ stateWord('off') }}</button>
    </div>
  </fieldset>
</template>

<style scoped>
.climate-extras { border: 0; padding: 0; margin: 12px 0 0; min-width: 0; display: grid; gap: 12px; }
.option-row { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
.option-row label, .range-form label { display: grid; gap: 5px; min-width: 0; }
select { min-width: 0; max-width: 100%; flex: 1; }
.pick { display: flex; align-items: center; gap: 6px; flex: 1; min-width: 0; }
input { width: 8em; max-width: 100%; min-width: 0; }
.range-form, .power-actions { display: flex; flex-wrap: wrap; align-items: end; gap: 8px; }
</style>
