<script setup lang="ts">
import { computed } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t, type Key } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
// One command at a time: the pressed button shows it's working; the others wait.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const features = computed(() => Number(props.entity.attributes.supported_features) || 0)
const disabled = computed(() => !!hass.stale || props.entity.state === 'unavailable')
const actions: { service: string; bit: number; label: Key }[] = [
  { service: 'start_mowing', bit: 1, label: 'mower.start' },
  { service: 'pause', bit: 2, label: 'dt.pause' },
  { service: 'dock', bit: 4, label: 'vacuum.dock' },
  { service: 'stop', bit: 8, label: 'dt.stop' },
]
function send(service: string, bit: number) {
  if (disabled.value || busy.any.value || !(features.value & bit)) return
  const id = props.entity.entity_id
  void busy.run(service, async () => {
    try { await hass.callService('lawn_mower', service, {}, { entity_id: id }) }
    catch { /* The store displays failures; never retry movement automatically. */ }
  })
}
</script>
<template>
  <fieldset v-if="features" class="mower-controls" :disabled="disabled">
    <legend class="sr-only">{{ t('mower.controls') }}</legend>
    <span v-if="entity.attributes.assumed_state && !['unknown', 'unavailable'].includes(entity.state)" class="estimate">{{ t('mower.estimated') }}</span>
    <template v-for="a in actions" :key="a.service">
      <button v-if="features & a.bit" v-busy="busy.is(a.service)" class="btn" type="button" :data-action="a.service" :disabled="other(a.service)" @click="send(a.service, a.bit)">{{ t(a.label) }}</button>
    </template>
  </fieldset>
</template>
<style scoped>
.estimate { flex-basis: 100%; color: var(--ink-muted); }
.mower-controls { display: flex; flex-wrap: wrap; gap: 8px; min-width: 0; margin: 12px 0 0; padding: 0; border: 0; }
</style>
