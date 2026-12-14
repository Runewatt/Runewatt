<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, stateLabel } from '@/utils/entity'
import { t as tr } from '@/i18n'
import { useAppThemeVars } from '@/themes/appVars'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
// The unlock confirmation is drawn in the app theme, never a dashboard theme.
const appVars = useAppThemeVars()
const ui = useUi()
const name = computed(() => entityName(props.entity, props.areaName))
const locked = computed(() => props.entity.state === 'locked')
const pending = ref(false)
const moving = computed(() => ['locking', 'unlocking', 'opening'].includes(props.entity.state))
const busy = computed(() => pending.value || moving.value || props.entity.state === 'unavailable' || !!hass.stale)

// Unlocking a door is consequential: require a second tap within 3 seconds.
const arming = ref(false)
let t: ReturnType<typeof setTimeout> | null = null
onBeforeUnmount(() => t && clearTimeout(t))
function disarm() {
  arming.value = false
  if (t) clearTimeout(t)
  t = null
}
watch([() => props.entity.entity_id, () => props.entity.state, () => props.entity.attributes.code_format, () => hass.stale], disarm)

async function press() {
  if (busy.value) return
  if (typeof props.entity.attributes.code_format === 'string') {
    disarm()
    ui.openEntity(props.entity.entity_id)
    return
  }
  // On a share link the PIN (or a refusal) follows straight away.
  if (locked.value && !arming.value && hass.mode !== 'share') {
    arming.value = true
    t = setTimeout(() => (arming.value = false), 3000)
    return
  }
  disarm()
  pending.value = true
  try { await hass.callService('lock', locked.value ? 'unlock' : 'lock', undefined, { entity_id: props.entity.entity_id }) }
  catch { /* The store displays the failure. */ }
  finally { pending.value = false }
}

const label = computed(() => {
  if (arming.value) return tr('dt.tap_unlock')
  return stateLabel(props.entity)
})
</script>

<template>
  <article class="tile lock" :class="{ alert: !locked && !busy, arming, pending: pending || moving }" :style="arming ? appVars : undefined" :data-app-theme="arming ? '' : undefined">
    <button class="tile-main" type="button" :disabled="busy && !pending" :aria-busy="pending || undefined" @click="press">
      <span class="tile-icon"><Icon :name="locked || entity.state === 'locking' ? 'lock' : 'unlock'" :size="22" /></span>
      <span class="tile-text">
        <span class="tile-name">{{ name }}</span>
        <span class="tile-state" aria-live="polite">{{ label }}</span>
      </span>
      <span class="visually-hidden">, {{ tr(locked ? 'dt.hint_unlock' : 'dt.hint_lock') }}</span>
    </button>
    <button class="icon-btn tile-more" type="button" :aria-label="tr('dt.details', { name })" @click="ui.openEntity(entity.entity_id)">
      <Icon name="chevron" :size="18" />
    </button>
  </article>
</template>

<style scoped>
.arming {
  background: var(--warn-soft);
  transform: scale(1.015);
}
.arming .tile-icon {
  background: var(--state-open);
  color: var(--bg);
  animation: nudge 400ms var(--ease-spring);
}
@keyframes nudge {
  30% { transform: rotate(-12deg); }
  60% { transform: rotate(10deg); }
}
</style>
