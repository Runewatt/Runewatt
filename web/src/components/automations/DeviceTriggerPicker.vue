<script setup lang="ts">
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { findDevice } from '@/ha/registry'
import { actionKey, actionWords, chooseAction, discoveredActions } from '@/automations/deviceTriggers'
import type { Block } from '@/automations/types'
import type { NameOf } from '@/automations/model'

const props = defineProps<{ block: Block; name: NameOf }>()
const emit = defineEmits<{ update: [Block] }>()
const hass = useHass()
const actions = computed(() => discoveredActions(hass.registry, hass.entities))
const devices = computed(() => [...new Map(actions.value.map((a) => [a.deviceId, { id: a.deviceId, name: props.name(a.entityId) }])).values()].sort((a, b) => a.name.localeCompare(b.name)))
// An automation made before its device was joined into another names it by its old id.
const current = computed(() => {
  const id = props.block.device_id ? String(props.block.device_id) : ''
  return id && (findDevice(hass.devices, id)?.id ?? id)
})
const choices = computed(() => actions.value.filter((a) => a.deviceId === current.value))
const selected = computed(() => actionKey({ domain: String(props.block.domain ?? ''), type: String(props.block.type ?? ''), subtype: String(props.block.subtype ?? '') }))
const missing = computed(() => !!props.block.type && !choices.value.some((a) => actionKey(a) === selected.value))
function device(id: string) {
  emit('update', { ...props.block, device_id: id, type: '', subtype: '', domain: 'mqtt' })
}
function action(key: string) {
  const chosen = choices.value.find((a) => actionKey(a) === key)
  if (chosen) emit('update', chooseAction(props.block, chosen))
}
</script>

<template>
  <div class="device-trigger-fields">
    <label class="field">
      <span>{{ t('ak.f.device') }}</span>
      <select class="input" :value="current" @change="device(($event.target as HTMLSelectElement).value)">
        <option value="" disabled>{{ t('dt.choose_device') }}</option>
        <option v-if="current && !devices.some((d) => d.id === current)" :value="current">{{ t('dt.unavailable_device', { id: current }) }}</option>
        <option v-for="d in devices" :key="d.id" :value="d.id">{{ d.name }}</option>
      </select>
    </label>
    <label class="field">
      <span>{{ t('ak.f.what') }}</span>
      <select class="input" :value="block.type ? selected : ''" :disabled="!block.device_id" @change="action(($event.target as HTMLSelectElement).value)">
        <option value="" disabled>{{ t('dt.choose_action') }}</option>
        <option v-if="missing" :value="selected">{{ actionWords({ type: String(block.type), subtype: String(block.subtype ?? '') }) }} — {{ t('dt.not_discovered') }}</option>
        <option v-for="a in choices" :key="actionKey(a)" :value="actionKey(a)">{{ actionWords(a) }}</option>
      </select>
    </label>
    <p v-if="!actions.length" class="help">{{ t('dt.no_actions') }}</p>
  </div>
</template>

<style scoped>
.device-trigger-fields { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 240px), 1fr)); gap: 14px; min-width: 0; }
.field { display: grid; gap: 6px; min-width: 0; }
.input { min-width: 0; max-width: 100%; }
.help { grid-column: 1 / -1; color: var(--muted); }
</style>
