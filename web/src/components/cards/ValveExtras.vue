<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
// One command at a time: the pressed control shows it's working; the others wait.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const features = computed(() => Number(props.entity.attributes.supported_features) || 0)
const disabled = computed(() => props.entity.state === 'unavailable' || !!hass.stale)
const moving = computed(() => ['opening', 'closing'].includes(props.entity.state))
const valid = (v: unknown): v is number => typeof v === 'number' && Number.isInteger(v) && v >= 0 && v <= 100
const position = ref<number | string>('')
const reported = computed(() => props.entity.attributes.current_position)
function reset() { position.value = valid(reported.value) ? reported.value : '' }
watch([() => props.entity.entity_id, () => props.entity.state, reported, features], reset, { immediate: true })
function send(service: string, bit: number, data?: Record<string, unknown>) {
  if (disabled.value || busy.any.value || !(features.value & bit)) return
  const id = props.entity.entity_id
  void busy.run(service, async () => {
    try { await hass.callService('valve', service, data, { entity_id: id }) }
    catch { /* The store presents errors; never retry valve movement automatically. */ }
    finally { if (props.entity.entity_id === id) reset() }
  })
}
function setPosition() { if (valid(position.value)) send('set_valve_position', 4, { position: position.value }) }
</script>

<template>
  <fieldset v-if="features || entity.attributes.reports_position" class="valve-controls xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('valve.controls') }}</legend>
    <span v-if="entity.attributes.reports_position">{{ t('cover.position') }}: {{ valid(reported) ? `${reported}%` : t('bc.unknown') }}</span>
    <div class="actions">
      <button v-if="features & 1" class="btn" type="button"  v-busy="busy.is('open_valve')" :disabled="(reported === 100 && !moving) || other('open_valve')" @click="send('open_valve', 1)">{{ t('dt.open') }}</button>
      <button v-if="features & 8" class="btn" type="button" v-busy="busy.is('stop_valve')" :disabled="other('stop_valve')" @click="send('stop_valve', 8)">{{ t('dt.stop') }}</button>
      <button v-if="features & 2" class="btn" type="button"  v-busy="busy.is('close_valve')" :disabled="(entity.state === 'closed' && !moving) || other('close_valve')" @click="send('close_valve', 2)">{{ t('dt.close') }}</button>
    </div>
    <form v-if="features & 4" class="position-row" @submit.prevent="setPosition">
      <label>{{ t('cover.position') }} (%)<input v-model.number="position" type="number" min="0" max="100" step="1" :placeholder="t('bc.unknown')" /></label>
      <button v-busy="busy.is('set_valve_position')" class="btn" type="submit" :disabled="!valid(position) || other('set_valve_position')">{{ t('cover.set_position') }}</button>
    </form>
  </fieldset>
</template>

<style scoped>
.valve-controls { border: 0; padding: 0; margin: 12px 0 0; min-width: 0; display: grid; gap: 12px; }
.actions, .position-row { display: flex; flex-wrap: wrap; align-items: end; gap: 8px; }
.position-row label { display: grid; gap: 5px; min-width: 0; }
input { width: 7em; min-width: 0; max-width: 100%; }
</style>
