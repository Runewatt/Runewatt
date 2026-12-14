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
const position = ref<number | string>(''), tilt = ref<number | string>('')
const valid = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v) && v >= 0 && v <= 100
function reset() {
  const a = props.entity.attributes
  position.value = valid(a.current_position) ? a.current_position : ''
  tilt.value = valid(a.current_tilt_position) ? a.current_tilt_position : ''
}
watch([() => props.entity.entity_id, () => props.entity.attributes.current_position, () => props.entity.attributes.current_tilt_position], reset, { immediate: true })
function send(service: string, data?: Record<string, unknown>) {
  if (disabled.value || busy.any.value) return
  void busy.run(service, async () => {
    try { await hass.callService('cover', service, data, { entity_id: props.entity.entity_id }) }
    catch { /* The store displays errors. Never repeat movement commands automatically. */ }
    finally { reset() }
  })
}
function setPosition(isTilt: boolean) {
  const value = isTilt ? tilt.value : position.value
  if (!valid(value)) return
  send(isTilt ? 'set_cover_tilt_position' : 'set_cover_position', { [isTilt ? 'tilt_position' : 'position']: value })
}
</script>

<template>
  <fieldset v-if="features & 244" class="cover-extras xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('cover.controls') }}</legend>
    <form v-if="features & 4" class="position-row" @submit.prevent="setPosition(false)">
      <label>{{ t('cover.position') }} <span class="percent"><input v-model.number="position" type="number" min="0" max="100" step="1" :placeholder="t('bc.unknown')" />%</span></label>
      <button v-busy="busy.is('set_cover_position')" class="btn" type="submit" :disabled="!valid(position) || other('set_cover_position')">{{ t('cover.set_position') }}</button>
    </form>
    <form v-if="features & 128" class="position-row" @submit.prevent="setPosition(true)">
      <label>{{ t('cover.tilt') }} <span class="percent"><input v-model.number="tilt" type="number" min="0" max="100" step="1" :placeholder="t('bc.unknown')" />%</span></label>
      <button v-busy="busy.is('set_cover_tilt_position')" class="btn" type="submit" :disabled="!valid(tilt) || other('set_cover_tilt_position')">{{ t('cover.set_tilt') }}</button>
    </form>
    <div v-if="features & 112" class="tilt-actions" role="group" :aria-label="t('cover.tilt')">
      <button v-if="features & 16" v-busy="busy.is('open_cover_tilt')" class="btn" type="button" :disabled="other('open_cover_tilt')" @click="send('open_cover_tilt')">{{ t('cover.open_tilt') }}</button>
      <button v-if="features & 64" v-busy="busy.is('stop_cover_tilt')" class="btn" type="button" :disabled="other('stop_cover_tilt')" @click="send('stop_cover_tilt')">{{ t('cover.stop_tilt') }}</button>
      <button v-if="features & 32" v-busy="busy.is('close_cover_tilt')" class="btn" type="button" :disabled="other('close_cover_tilt')" @click="send('close_cover_tilt')">{{ t('cover.close_tilt') }}</button>
    </div>
  </fieldset>
</template>

<style scoped>
.cover-extras { border: 0; padding: 0; margin: 12px 0 0; min-width: 0; display: grid; gap: 12px; }
.position-row, .position-row label { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.position-row label { flex: 1; justify-content: space-between; }
.percent { display: inline-flex; align-items: center; gap: 4px; }
input { width: 7em; min-width: 0; }
.tilt-actions { display: flex; flex-wrap: wrap; gap: 8px; }
</style>
