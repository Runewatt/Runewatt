<script setup lang="ts">
import { computed, ref, useId, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { localDateTime, validOffset } from '@/utils/temporal'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass(), errorId = useId()
const busy = useBusy()
const dirty = ref(false), draft = ref(''), offset = ref('')
const form = ref<HTMLFormElement>()
const exact = ref(false)
const microseconds = computed(() => /\.[0-9]{4,}/.test(draft.value))
const inputType = computed(() => exact.value ? 'text' : domain.value === 'datetime' ? 'datetime-local' : domain.value)
const domain = computed(() => props.entity.entity_id.split('.')[0] ?? '')
const zone = computed(() => hass.config?.time_zone || 'UTC')
const disabled = computed(() => !!hass.stale || props.entity.state === 'unavailable')
const valid = computed(() => !!draft.value && validOffset(offset.value))
const label = computed(() => t(domain.value === 'date' ? 'temporal.date' : domain.value === 'time' ? 'temporal.time' : 'temporal.datetime'))
function reset() {
  draft.value = domain.value === 'datetime' ? localDateTime(props.entity.state, zone.value)
    : ['unknown', 'unavailable'].includes(props.entity.state) ? '' : props.entity.state
  dirty.value = false; offset.value = ''; exact.value = microseconds.value
}
watch([() => props.entity.entity_id, zone], reset, { immediate: true })
watch(() => props.entity.state, () => { if (!dirty.value) reset() })
function save() {
  if (disabled.value || busy.is() || !valid.value || !form.value?.checkValidity() || !['date', 'time', 'datetime'].includes(domain.value)) return
  const id = props.entity.entity_id
  let value = draft.value
  // A service without an offset is interpreted in the home zone by the server.
  // Explicit offsets also let the owner distinguish repeated autumn clock times.
  if (domain.value === 'datetime' && offset.value) {
    if (value.length === 16) value += ':00'
    value += offset.value
  }
  const d = domain.value
  void busy.run(async () => {
    try { await hass.callService(d, 'set_value', { [d]: value }, { entity_id: id }); if (props.entity.entity_id === id) reset() }
    catch { /* Store displays errors; leave the draft available to correct. */ }
  })
}
</script>

<template>
  <form ref="form" class="temporal-control xtras" @submit.prevent="save">
    <fieldset :disabled="disabled">
      <legend class="sr-only">{{ label }}</legend>
      <label>{{ label }}<input v-model="draft" :type="inputType" :data-temporal-value="true" required step="any" :min="domain === 'time' ? undefined : domain === 'date' ? '0001-01-01' : '0001-01-01T00:00'" :max="domain === 'time' ? undefined : domain === 'date' ? '9999-12-31' : '9999-12-31T23:59:59.999999'" @input="dirty = true" /></label>
      <label v-if="domain !== 'date'" class="exact"><input v-model="exact" type="checkbox" :disabled="microseconds" />{{ t('temporal.exact') }}</label>
      <p v-if="exact" class="muted">{{ t('temporal.exact_help') }}</p>
      <p v-if="domain === 'datetime'" class="muted">{{ t('temporal.zone', { zone }) }}</p>
      <details v-if="domain === 'datetime'">
        <summary>{{ t('temporal.offset') }}</summary>
        <label>{{ t('temporal.offset') }}<input v-model="offset" type="text" placeholder="-04:00" maxlength="6" :aria-invalid="!validOffset(offset)" :aria-describedby="!validOffset(offset) ? errorId : undefined" @input="dirty = true" /></label>
        <p class="muted">{{ t('temporal.offset_help') }}</p>
        <p v-if="!validOffset(offset)" :id="errorId" role="alert">{{ t('temporal.invalid_offset') }}</p>
      </details>
      <button v-busy="busy.is()" class="btn" type="submit" :disabled="!valid">{{ t('temporal.set') }}</button>
    </fieldset>
  </form>
</template>

<style scoped>
.temporal-control { margin-top: 12px; min-width: 0; }
fieldset { border: 0; padding: 0; margin: 0; min-width: 0; display: grid; gap: 12px; }
label { display: grid; min-width: 0; gap: 6px; }
input { width: 100%; min-width: 0; max-width: 100%; box-sizing: border-box; }
.exact { display: flex; align-items: center; }
.exact input { width: auto; }
button { justify-self: start; }
p { margin: 0; }
details label { margin-top: 8px; }
</style>
