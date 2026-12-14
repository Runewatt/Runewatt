<script setup lang="ts">
// A device's labels, on its page (Entities filtered to the device). Changes save at once.
import { computed, ref } from 'vue'
import LabelPicker from './LabelPicker.vue'
import NewPip from './NewPip.vue'
import { findDevice } from '@/ha/registry'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'

const props = defineProps<{ deviceId: string }>()
const hass = useHass()
const busy = ref(false)
const device = computed(() => findDevice(hass.devices, props.deviceId))

async function save(labels: string[]) {
  const d = device.value
  if (!d || busy.value) return
  busy.value = true
  try {
    await hass.edit({ type: 'config/device_registry/update', device_id: d.id, labels })
  } catch {
    /* toasted */
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <section v-if="device" class="device-labels" data-testid="device-labels" :aria-label="t('lb.device_labels')">
    <span class="title">{{ t('lb.labels') }}<NewPip id="floors-labels" /></span>
    <LabelPicker :model-value="device.labels ?? []" :disabled="busy" @update:model-value="save" />
  </section>
</template>

<style scoped>
.device-labels { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; margin: 12px 0; }
.title { color: var(--ink-muted); font-size: var(--t-s); font-weight: var(--weight-label); }
</style>
