<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
import { stateWord } from '@/utils/entity'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
// One request at a time: the pressed button shows it's working; the other waits.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const a = computed(() => props.entity.attributes)
const features = computed(() => Number(a.value.supported_features) || 0)
const disabled = computed(() => props.entity.state === 'unavailable' || !!hass.stale)
const tones = computed(() => Array.isArray(a.value.available_tones)
  ? a.value.available_tones.filter((v): v is string | number => typeof v === 'string' || (typeof v === 'number' && Number.isSafeInteger(v))) : [])
const tone = ref(''), duration = ref<number | string>(''), volume = ref<number | string>('')
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
const valid = computed(() => (tone.value === '' || tones.value[Number(tone.value)] !== undefined)
  && (!(features.value & 16) || duration.value === '' || (finite(duration.value) && Number.isSafeInteger(duration.value) && duration.value >= 0))
  && (!(features.value & 8) || volume.value === '' || (finite(volume.value) && volume.value >= 0 && volume.value <= 100)))
function reset() {
  const index = tones.value.findIndex(v => v === a.value.tone)
  tone.value = index >= 0 ? String(index) : ''
  duration.value = finite(a.value.duration) ? a.value.duration : ''
  volume.value = finite(a.value.volume_level) ? Math.round(a.value.volume_level * 10000) / 100 : ''
}
watch([() => props.entity.entity_id, () => props.entity.state, () => a.value.tone, () => a.value.duration, () => a.value.volume_level, tones, features], reset, { immediate: true })
function send(service: 'turn_on' | 'turn_off') {
  if (disabled.value || busy.any.value || !(features.value & (service === 'turn_on' ? 1 : 2))) return
  const data: Record<string, unknown> = {}
  if (service === 'turn_on') {
    if (!valid.value) return
    if ((features.value & 4) && tone.value !== '') data.tone = tones.value[Number(tone.value)]
    if ((features.value & 16) && duration.value !== '') data.duration = duration.value
    if ((features.value & 8) && finite(volume.value)) data.volume_level = volume.value / 100
  }
  const id = props.entity.entity_id
  void busy.run(service, async () => {
    try { await hass.callService('siren', service, data, { entity_id: id }) }
    catch { /* The store presents errors; a siren command must not retry automatically. */ }
    finally { if (props.entity.entity_id === id) reset() }
  })
}
</script>

<template>
  <fieldset class="siren-controls xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('siren.controls') }}</legend>
    <form v-if="features & 1" @submit.prevent="send('turn_on')">
      <label v-if="(features & 4) && tones.length">{{ t('siren.tone') }}
        <select v-model="tone">
          <option value="">{{ t('siren.device_default') }}</option>
          <option v-for="(option, index) in tones" :key="index" :value="String(index)">{{ option }}</option>
        </select>
      </label>
      <div class="row">
        <label v-if="features & 16">{{ t('siren.duration') }}<input v-model.number="duration" name="duration" type="number" min="0" step="1" :placeholder="t('siren.device_default')" /></label>
        <label v-if="features & 8">{{ t('siren.volume') }}<input v-model.number="volume" name="volume" type="number" min="0" max="100" step="any" :placeholder="t('siren.device_default')" /></label>
      </div>
      <button v-busy="busy.is('turn_on')" class="btn on" type="submit" :disabled="!valid || other('turn_on')">{{ stateWord('on') }}</button>
    </form>
    <button v-if="features & 2" v-busy="busy.is('turn_off')" class="btn off" type="button" :disabled="other('turn_off')" @click="send('turn_off')">{{ stateWord('off') }}</button>
  </fieldset>
</template>

<style scoped>
.siren-controls { border: 0; padding: 0; margin: 12px 0 0; min-width: 0; display: grid; gap: 12px; }
form, label { display: grid; gap: 6px; min-width: 0; }
form { gap: 12px; }
.row { display: flex; flex-wrap: wrap; gap: 12px; }
input { width: 10em; min-width: 0; max-width: 100%; }
select { min-width: 0; max-width: 100%; width: 100%; }
button { justify-self: start; }
</style>
