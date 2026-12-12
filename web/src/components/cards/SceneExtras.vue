<script setup lang="ts">
import { computed, ref } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { t } from '@/i18n'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass(), busy = ref(false)
const disabled = computed(() => busy.value || !!hass.stale || props.entity.state === 'unavailable')
async function activate() {
  if (disabled.value) return
  busy.value = true
  try { await hass.callService('scene', 'turn_on', {}, { entity_id: props.entity.entity_id }) }
  catch { /* The store displays the failure; never retry automatically. */ }
  finally { busy.value = false }
}
</script>
<template>
  <button class="btn" type="button" :disabled="disabled" :aria-label="t('sc.activate_named', { name: entityName(entity) })" @click="activate">{{ t('sc.activate') }}</button>
</template>
