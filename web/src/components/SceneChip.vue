<script setup lang="ts">
import { ref } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from './Icon.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { entityName } from '@/utils/entity'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
const toasts = useToasts()
const flash = ref(0)
const busy = useBusy()

function activate() {
  if (busy.is()) return
  flash.value++
  void busy.run(async () => {
    try {
      await hass.callService('scene', 'turn_on', undefined, { entity_id: props.entity.entity_id })
      toasts.push(`${entityName(props.entity)} is on`, 'success')
    } catch {
      /* error toast already shown */
    }
  })
}
</script>

<template>
  <button v-busy="busy.is()" class="scene" type="button" @click="activate">
    <span :key="flash" class="burst" :class="{ go: flash > 0 }" aria-hidden="true"></span>
    <Icon name="sparkle" :size="18" />
    <span>{{ entityName(entity) }}</span>
  </button>
</template>

<style scoped>
.scene {
  position: relative;
  overflow: hidden;
  isolation: isolate;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-height: 44px;
  padding: 0 18px 0 14px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: var(--outline);
  font-weight: var(--weight-strong);
  transition: transform 200ms var(--ease-spring), background-color 200ms;
}
.scene:hover {
  background: var(--surface-2);
}
.scene:active {
  transform: scale(0.95);
}
.scene .icon {
  color: var(--accent);
}
.burst {
  position: absolute;
  inset: 0;
  z-index: -1;
  background: radial-gradient(circle at 22px 50%, var(--accent-soft), transparent 70%);
  opacity: 0;
}
.burst.go {
  animation: burst 700ms var(--ease-out);
}
@keyframes burst {
  0% { opacity: 1; transform: scale(0.3); }
  100% { opacity: 0; transform: scale(2.4); }
}
</style>
